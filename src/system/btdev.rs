//! Bluetooth sungguhan: DeviceWatcher (klasik + LE, terpasang + belum), sambung/putus, pairing
//! kustom dengan upacara PIN, dan lupakan. Semua panggilan WinRT/Win32 di thread pekerja (MTA);
//! hasil masuk antrean lalu `Notify` membangunkan thread UI (pola `radios::set_radio`).
//! Watcher hanya hidup selama sesi (panel terbuka); `Drop` mencabut handler dan menghentikannya.
//! Nama, alamat, dan PIN perangkat tidak pernah dicatat.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use windows::core::{IInspectable, Interface, HSTRING};
use windows::Devices::Bluetooth::GenericAttributeProfile::GattCommunicationStatus;
use windows::Devices::Bluetooth::{BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::{
    DeviceInformation, DeviceInformationCustomPairing, DeviceInformationUpdate, DevicePairingKinds,
    DevicePairingRequestedEventArgs, DeviceWatcher,
};
use windows::Foundation::{Deferral, IReference, TypedEventHandler};
use windows::Win32::Devices::Bluetooth::{
    BluetoothSetServiceState, BLUETOOTH_ADDRESS, BLUETOOTH_ADDRESS_0, BLUETOOTH_DEVICE_INFO,
    BLUETOOTH_SERVICE_DISABLE, BLUETOOTH_SERVICE_ENABLE,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows_collections::{IIterable, IMapView};
use windows_future::IAsyncOperation;

use super::bt_model::{icon_for_major, pair_result, parse_address, Dev, PairFail, PairKind};
use super::wifi_model::zeroize;
use super::Notify;

const PROP_CONNECTED: &str = "System.Devices.Aep.IsConnected";
const PROP_PAIRED: &str = "System.Devices.Aep.IsPaired";
const PROP_SIGNAL: &str = "System.Devices.Aep.SignalStrength";
const PROP_ADDRESS: &str = "System.Devices.Aep.DeviceAddress";
const PROP_MAJOR: &str = "System.Devices.Aep.Bluetooth.Cod.Major";
/// Persen baterai perangkat Bluetooth (kunci properti yang dikenal komunitas; tak terdokumentasi resmi).
const PROP_BATTERY: &str = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2";

/// Layanan yang di-toggle untuk menyambung/memutus perangkat klasik: A2DP sink, HFP, HSP, HID.
const SERVICES: [u16; 4] = [0x110B, 0x111E, 0x1108, 0x1124];

/// Kejadian untuk thread UI.
#[derive(Clone, Debug, PartialEq)]
pub enum Evt {
    Upsert(Dev),
    Patch {
        id: String,
        connected: Option<bool>,
        paired: Option<bool>,
        signal: Option<i32>,
        battery: Option<u8>,
    },
    /// Perangkat hilang dari watcher; `paired_watcher` = berasal dari watcher perangkat terpasang.
    Remove {
        id: String,
        paired_watcher: bool,
    },
    /// Satu watcher selesai enumerasi awal.
    Enumerated,
    /// Gagal membuat/menjalankan pencarian.
    SearchFailed,
    PairRequest {
        kind: PairKind,
        pin: String,
    },
    PairResult(Result<(), PairFail>),
    LinkResult {
        id: String,
        ok: bool,
    },
    Unpaired(bool),
}

struct PairReq {
    args: DevicePairingRequestedEventArgs,
    deferral: Deferral,
}

// SAFETY: objek WinRT ini agile (boleh dipakai lintas thread).
unsafe impl Send for PairReq {}

struct Shared {
    queue: Mutex<Vec<Evt>>,
    notify: Notify,
    tag: usize,
    closed: AtomicBool,
    pending: Mutex<Option<PairReq>>,
    op: Mutex<Option<IAsyncOperation<windows::Devices::Enumeration::DevicePairingResult>>>,
    cancelled: AtomicBool,
    /// Perangkat LE yang dibuka agar koneksi terjaga selama panel terbuka.
    keep: Mutex<Vec<(String, BluetoothLEDevice)>>,
}

impl Shared {
    fn push(&self, e: Evt) {
        if self.closed.load(Ordering::Relaxed) {
            return;
        }
        if let Ok(mut q) = self.queue.lock() {
            q.push(e);
        }
        self.notify.post(self.tag);
    }
}

struct Watch {
    watcher: DeviceWatcher,
    tokens: [i64; 4],
}

struct Inner {
    shared: Arc<Shared>,
    watchers: Arc<Mutex<Vec<Watch>>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        // Batalkan pairing yang masih jalan, hentikan watcher, dan lepas perangkat LE di thread lain
        // supaya thread UI tidak menunggu.
        self.shared.closed.store(true, Ordering::Relaxed);
        self.shared.cancelled.store(true, Ordering::Relaxed);
        let shared = self.shared.clone();
        let watchers = self.watchers.clone();
        std::thread::spawn(move || {
            cancel_op(&shared);
            if let Ok(mut p) = shared.pending.lock() {
                p.take();
            }
            if let Ok(mut k) = shared.keep.lock() {
                for (_, d) in k.drain(..) {
                    let _ = d.Close();
                }
            }
            if let Ok(mut w) = watchers.lock() {
                for x in w.drain(..) {
                    stop_watch(x);
                }
            }
        });
    }
}

fn stop_watch(w: Watch) {
    let _ = w.watcher.Stop();
    let _ = w.watcher.RemoveAdded(w.tokens[0]);
    let _ = w.watcher.RemoveUpdated(w.tokens[1]);
    let _ = w.watcher.RemoveRemoved(w.tokens[2]);
    let _ = w.watcher.RemoveEnumerationCompleted(w.tokens[3]);
}

fn cancel_op(shared: &Shared) {
    let op = shared.op.lock().ok().and_then(|mut o| o.take());
    if let Some(op) = op {
        let _ = op.Cancel();
    }
}

/// Sesi pencarian + operasi perangkat. Dibuang = semua dihentikan.
#[derive(Clone)]
pub struct BtSession(Arc<Inner>);

// ---------------------------------------------------------------------------------------------
// Properti

type Props = IMapView<HSTRING, IInspectable>;

fn get<T: windows::core::RuntimeType + 'static>(m: &Props, key: &str) -> Option<T>
where
    IReference<T>: Interface,
{
    m.Lookup(&HSTRING::from(key))
        .ok()?
        .cast::<IReference<T>>()
        .ok()?
        .Value()
        .ok()
}

fn prop_bool(m: &Props, k: &str) -> Option<bool> {
    get::<bool>(m, k)
}

fn prop_i32(m: &Props, k: &str) -> Option<i32> {
    get::<i32>(m, k)
}

fn prop_u8(m: &Props, k: &str) -> Option<u8> {
    get::<u8>(m, k)
}

fn prop_major(m: &Props) -> Option<u32> {
    get::<u32>(m, PROP_MAJOR).or_else(|| get::<i32>(m, PROP_MAJOR).map(|v| v as u32))
}

fn prop_str(m: &Props, k: &str) -> Option<String> {
    get::<HSTRING>(m, k).map(|s| s.to_string())
}

fn dev_from(info: &DeviceInformation, le: bool) -> Option<Dev> {
    let id = info.Id().ok()?.to_string();
    let props = info.Properties().ok();
    let address = props
        .as_ref()
        .and_then(|p| prop_str(p, PROP_ADDRESS))
        .and_then(|s| parse_address(&s));
    let mut name = info.Name().map(|n| n.to_string()).unwrap_or_default();
    // Windows memakai alamat sebagai nama bila perangkat tak punya nama.
    if parse_address(&name).is_some() {
        name.clear();
    }
    let paired = info.Pairing().and_then(|p| p.IsPaired()).unwrap_or(false);
    Some(Dev {
        key: address.map_or_else(|| id.clone(), |a| format!("{a:012x}")),
        id,
        name,
        paired,
        connected: props
            .as_ref()
            .and_then(|p| prop_bool(p, PROP_CONNECTED))
            .unwrap_or(false),
        le,
        icon: icon_for_major(props.as_ref().and_then(prop_major).unwrap_or(0)),
        battery: props.as_ref().and_then(|p| prop_u8(p, PROP_BATTERY)),
        signal: props.as_ref().and_then(|p| prop_i32(p, PROP_SIGNAL)),
        address,
    })
}

fn patch_from(u: &DeviceInformationUpdate) -> Option<Evt> {
    let id = u.Id().ok()?.to_string();
    let p = u.Properties().ok()?;
    Some(Evt::Patch {
        id,
        connected: prop_bool(&p, PROP_CONNECTED),
        paired: prop_bool(&p, PROP_PAIRED),
        signal: prop_i32(&p, PROP_SIGNAL),
        battery: prop_u8(&p, PROP_BATTERY),
    })
}

// ---------------------------------------------------------------------------------------------
// Watcher

fn start_watcher(shared: &Arc<Shared>, le: bool, paired: bool) -> windows::core::Result<Watch> {
    let aqs = if le {
        BluetoothLEDevice::GetDeviceSelectorFromPairingState(paired)?
    } else {
        BluetoothDevice::GetDeviceSelectorFromPairingState(paired)?
    };
    let props: Vec<HSTRING> = [
        PROP_CONNECTED,
        PROP_PAIRED,
        PROP_SIGNAL,
        PROP_ADDRESS,
        PROP_MAJOR,
        PROP_BATTERY,
    ]
    .iter()
    .map(|s| HSTRING::from(*s))
    .collect();
    let props = IIterable::<HSTRING>::from(props);
    let watcher = DeviceInformation::CreateWatcherAqsFilterAndAdditionalProperties(&aqs, &props)?;
    let s = shared.clone();
    let added = watcher.Added(&TypedEventHandler::new(
        move |_, info: windows::core::Ref<DeviceInformation>| {
            if let Some(info) = info.as_ref() {
                if let Some(d) = dev_from(info, le) {
                    s.push(Evt::Upsert(d));
                }
            }
            Ok(())
        },
    ))?;
    let s = shared.clone();
    let updated = watcher.Updated(&TypedEventHandler::new(
        move |_, u: windows::core::Ref<DeviceInformationUpdate>| {
            if let Some(e) = u.as_ref().and_then(patch_from) {
                s.push(e);
            }
            Ok(())
        },
    ))?;
    let s = shared.clone();
    let removed = watcher.Removed(&TypedEventHandler::new(
        move |_, u: windows::core::Ref<DeviceInformationUpdate>| {
            if let Some(Ok(id)) = u.as_ref().map(|u| u.Id()) {
                s.push(Evt::Remove {
                    id: id.to_string(),
                    paired_watcher: paired,
                });
            }
            Ok(())
        },
    ))?;
    let s = shared.clone();
    let done = watcher.EnumerationCompleted(&TypedEventHandler::new(
        move |_, _: windows::core::Ref<IInspectable>| {
            s.push(Evt::Enumerated);
            Ok(())
        },
    ))?;
    watcher.Start()?;
    Ok(Watch {
        watcher,
        tokens: [added, updated, removed, done],
    })
}

fn mta() {
    // SAFETY: inisialisasi COM untuk thread pekerja ini.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

impl BtSession {
    /// Mulai pencarian (empat watcher) di thread pekerja.
    pub fn open(notify: Notify, tag: usize) -> BtSession {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Vec::new()),
            notify,
            tag,
            closed: AtomicBool::new(false),
            pending: Mutex::new(None),
            op: Mutex::new(None),
            cancelled: AtomicBool::new(false),
            keep: Mutex::new(Vec::new()),
        });
        let watchers = Arc::new(Mutex::new(Vec::new()));
        let (s, w) = (shared.clone(), watchers.clone());
        std::thread::spawn(move || {
            mta();
            let mut failed = true;
            for (le, paired) in [(false, true), (false, false), (true, true), (true, false)] {
                if s.closed.load(Ordering::Relaxed) {
                    return;
                }
                if let Ok(x) = start_watcher(&s, le, paired) {
                    failed = false;
                    if s.closed.load(Ordering::Relaxed) {
                        stop_watch(x);
                        return;
                    }
                    if let Ok(mut list) = w.lock() {
                        list.push(x);
                    }
                }
            }
            if failed {
                s.push(Evt::SearchFailed);
            }
        });
        BtSession(Arc::new(Inner { shared, watchers }))
    }

    pub fn drain(&self) -> Vec<Evt> {
        self.0
            .shared
            .queue
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }

    /// Sambung (`connect`) atau putus perangkat terpasang. Hasil: `Evt::LinkResult`.
    pub fn link(&self, dev: &Dev, connect: bool) {
        let (s, id, le, addr) = (self.0.shared.clone(), dev.id.clone(), dev.le, dev.address);
        std::thread::spawn(move || {
            mta();
            let ok = if le {
                le_link(&s, &id, connect)
            } else {
                classic_link(&id, addr, connect)
            };
            s.push(Evt::LinkResult { id, ok });
        });
    }

    /// Pasangkan perangkat baru dengan semua upacara; permintaan datang sebagai `Evt::PairRequest`.
    pub fn pair(&self, id: String) {
        let s = self.0.shared.clone();
        s.cancelled.store(false, Ordering::Relaxed);
        std::thread::spawn(move || {
            mta();
            let r = run_pairing(&s, &id);
            s.push(Evt::PairResult(r));
        });
    }

    /// Pengguna menerima upacara (`pin` untuk ProvidePin).
    pub fn accept_pair(&self, mut pin: Option<String>) {
        let req = self.0.shared.pending.lock().ok().and_then(|mut p| p.take());
        if let Some(req) = req {
            let _ = match &pin {
                Some(p) => req.args.AcceptWithPin(&HSTRING::from(p.as_str())),
                None => req.args.Accept(),
            };
            let _ = req.deferral.Complete();
        }
        if let Some(p) = pin.as_mut() {
            zeroize(p);
        }
    }

    /// Batalkan pairing: operasi dibatalkan dan permintaan tertunda dilepas.
    pub fn cancel_pair(&self) {
        self.0.shared.cancelled.store(true, Ordering::Relaxed);
        if let Some(req) = self.0.shared.pending.lock().ok().and_then(|mut p| p.take()) {
            let _ = req.deferral.Complete();
        }
        cancel_op(&self.0.shared);
    }

    pub fn unpair(&self, id: String) {
        let s = self.0.shared.clone();
        std::thread::spawn(move || {
            mta();
            let ok = (|| -> windows::core::Result<bool> {
                let info =
                    DeviceInformation::CreateFromIdAsync(&HSTRING::from(id.as_str()))?.get()?;
                let r = info.Pairing()?.UnpairAsync()?.get()?;
                // 0 = Unpaired, 1 = AlreadyUnpaired
                Ok(matches!(r.Status()?.0, 0 | 1))
            })()
            .unwrap_or(false);
            if let Ok(mut k) = s.keep.lock() {
                k.retain(|(i, _)| *i != id);
            }
            s.push(Evt::Unpaired(ok));
        });
    }
}

fn kind_of(k: DevicePairingKinds) -> Option<PairKind> {
    match k {
        DevicePairingKinds::ConfirmOnly => Some(PairKind::ConfirmOnly),
        DevicePairingKinds::ConfirmPinMatch => Some(PairKind::ConfirmPinMatch),
        DevicePairingKinds::DisplayPin => Some(PairKind::DisplayPin),
        DevicePairingKinds::ProvidePin => Some(PairKind::ProvidePin),
        _ => None,
    }
}

fn run_pairing(s: &Arc<Shared>, id: &str) -> Result<(), PairFail> {
    let custom: DeviceInformationCustomPairing = (|| {
        let info = DeviceInformation::CreateFromIdAsync(&HSTRING::from(id))?.get()?;
        info.Pairing()?.Custom()
    })()
    .map_err(|_| PairFail::Failed)?;
    let sh = s.clone();
    let token = custom
        .PairingRequested(&TypedEventHandler::new(
            move |_, args: windows::core::Ref<DevicePairingRequestedEventArgs>| {
                let Some(args) = args.as_ref() else {
                    return Ok(());
                };
                let Some(kind) = args.PairingKind().ok().and_then(kind_of) else {
                    return Ok(());
                };
                let mut pin = args.Pin().map(|p| p.to_string()).unwrap_or_default();
                sh.push(Evt::PairRequest {
                    kind,
                    pin: pin.clone(),
                });
                zeroize(&mut pin);
                if kind == PairKind::DisplayPin {
                    // Tidak ada yang diterima pengguna: kode ditampilkan, Windows lanjut.
                    let _ = args.Accept();
                } else if let Ok(deferral) = args.GetDeferral() {
                    if let Ok(mut p) = sh.pending.lock() {
                        *p = Some(PairReq {
                            args: args.clone(),
                            deferral,
                        });
                    }
                }
                Ok(())
            },
        ))
        .map_err(|_| PairFail::Failed)?;
    let kinds = DevicePairingKinds::ConfirmOnly
        | DevicePairingKinds::DisplayPin
        | DevicePairingKinds::ProvidePin
        | DevicePairingKinds::ConfirmPinMatch;
    let result = (|| {
        let op = custom.PairAsync(kinds)?;
        if let Ok(mut slot) = s.op.lock() {
            *slot = Some(op.clone());
        }
        op.get()
    })();
    let _ = custom.RemovePairingRequested(token);
    if let Ok(mut slot) = s.op.lock() {
        *slot = None;
    }
    if let Ok(mut p) = s.pending.lock() {
        p.take();
    }
    if s.cancelled.load(Ordering::Relaxed) {
        return Err(PairFail::Cancelled);
    }
    match result.and_then(|r| r.Status()) {
        Ok(st) => pair_result(st.0),
        Err(_) => Err(PairFail::Failed),
    }
}

fn guid_of(short: u16) -> windows::core::GUID {
    windows::core::GUID::from_values(
        short as u32,
        0x0000,
        0x1000,
        [0x80, 0x00, 0x00, 0x80, 0x5F, 0x9B, 0x34, 0xFB],
    )
}

/// Menyambung/memutus perangkat klasik lewat layanan: Windows tidak punya API publik "connect"
/// universal, jadi layanan audio/HID dimatikan lalu dinyalakan (sambung) atau dimatikan (putus).
fn classic_link(id: &str, address: Option<u64>, connect: bool) -> bool {
    let addr = BluetoothDevice::FromIdAsync(&HSTRING::from(id))
        .and_then(|o| o.get())
        .and_then(|d| d.BluetoothAddress())
        .ok()
        .or(address);
    let Some(addr) = addr else {
        return false;
    };
    let info = BLUETOOTH_DEVICE_INFO {
        dwSize: size_of::<BLUETOOTH_DEVICE_INFO>() as u32,
        Address: BLUETOOTH_ADDRESS {
            Anonymous: BLUETOOTH_ADDRESS_0 { ullLong: addr },
        },
        ..Default::default()
    };
    let set = |svc: u16, flag: u32| {
        let g = guid_of(svc);
        // SAFETY: struct dan guid hidup selama panggilan; radio None = semua radio.
        unsafe { BluetoothSetServiceState(None, &info, &g, flag) == 0 }
    };
    let mut ok = false;
    for svc in SERVICES {
        if connect {
            let _ = set(svc, BLUETOOTH_SERVICE_DISABLE);
            ok |= set(svc, BLUETOOTH_SERVICE_ENABLE);
        } else {
            ok |= set(svc, BLUETOOTH_SERVICE_DISABLE);
        }
    }
    ok
}

/// LE/HID: membuka perangkat dan meminta layanan GATT memicu koneksi; objek dijaga selama sesi.
/// Memutus hanya melepas objek (Windows tidak bisa memaksa putus perangkat LE).
fn le_link(s: &Arc<Shared>, id: &str, connect: bool) -> bool {
    if !connect {
        if let Ok(mut k) = s.keep.lock() {
            for (i, d) in k.iter() {
                if i == id {
                    let _ = d.Close();
                }
            }
            k.retain(|(i, _)| i != id);
        }
        return true;
    }
    let r = (|| -> windows::core::Result<(BluetoothLEDevice, bool)> {
        let dev = BluetoothLEDevice::FromIdAsync(&HSTRING::from(id))?.get()?;
        let svc = dev.GetGattServicesAsync()?.get()?;
        let ok = svc.Status()? == GattCommunicationStatus::Success;
        Ok((dev, ok))
    })();
    match r {
        Ok((dev, ok)) => {
            if ok {
                if let Ok(mut k) = s.keep.lock() {
                    k.push((id.to_string(), dev));
                }
            }
            ok
        }
        Err(_) => false,
    }
}
