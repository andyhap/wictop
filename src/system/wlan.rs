//! Manajer Wi-Fi di atas WLAN API (wlanapi). Satu handle per sesi panel; semua panggilan yang bisa
//! menunggu berjalan di thread pekerja; hasil dan notifikasi ACM masuk ke antrean lalu `Notify`
//! membangunkan thread UI (pola yang sama dengan `radios::set_radio`). Tidak ada polling rapat:
//! daftar dibaca saat `ACM_SCAN_COMPLETE`. SSID dan password tidak pernah dicatat ke log.

use std::ffi::c_void;
use std::sync::{Arc, Mutex};

use windows::core::GUID;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::WiFi::{
    dot11_BSS_type_infrastructure, wlan_connection_mode_profile,
    wlan_notification_acm_connection_attempt_fail, wlan_notification_acm_connection_complete,
    wlan_notification_acm_disconnected, wlan_notification_acm_scan_complete,
    wlan_notification_acm_scan_fail, WlanCloseHandle, WlanConnect, WlanDeleteProfile,
    WlanDisconnect, WlanEnumInterfaces, WlanFreeMemory, WlanGetAvailableNetworkList,
    WlanOpenHandle, WlanRegisterNotification, WlanScan, WlanSetProfile, DOT11_SSID,
    L2_NOTIFICATION_DATA, WLAN_AVAILABLE_NETWORK_CONNECTED, WLAN_AVAILABLE_NETWORK_HAS_PROFILE,
    WLAN_AVAILABLE_NETWORK_INCLUDE_ALL_ADHOC_PROFILES,
    WLAN_AVAILABLE_NETWORK_INCLUDE_ALL_MANUAL_HIDDEN_PROFILES, WLAN_AVAILABLE_NETWORK_LIST,
    WLAN_CONNECTION_NOTIFICATION_DATA, WLAN_CONNECTION_PARAMETERS, WLAN_INTERFACE_INFO_LIST,
    WLAN_NOTIFICATION_SOURCE_ACM, WLAN_NOTIFICATION_SOURCE_NONE, WLAN_PROFILE_USER,
};

use super::wifi_model::{profile_xml, security_of, zeroize, zeroize_wide, NetEntry, Security};
use super::{from_wide, Notify};

const ERROR_ACCESS_DENIED: u32 = 5;
const REASON_UNKNOWN: u32 = 65_537;

/// Kejadian untuk thread UI.
#[derive(Clone, Debug, PartialEq)]
pub enum Evt {
    /// Daftar jaringan terbaru (belum digabung per SSID).
    List(Vec<NetEntry>),
    /// Windows menolak daftar (izin lokasi mati).
    Denied,
    /// Pembacaan daftar gagal (antarmuka hilang, mode pesawat, ...).
    ListFailed,
    ScanDone,
    /// connection_complete / connection_attempt_fail (atau kegagalan memulai).
    ConnResult {
        ssid_raw: Vec<u8>,
        reason: u32,
        attempt_failed: bool,
    },
    Disconnected,
    Forgot,
    /// Hasil pemeriksaan portal tawanan: true = internet bebas.
    Captive(bool),
}

/// Alasan `Wlan::open` gagal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenError {
    NoAdapter,
    Denied,
    Other,
}

struct Shared {
    queue: Mutex<Vec<Evt>>,
    notify: Notify,
    tag: usize,
    guid: GUID,
}

impl Shared {
    fn push(&self, e: Evt) {
        if let Ok(mut q) = self.queue.lock() {
            q.push(e);
        }
        self.notify.post(self.tag);
    }
}

struct Inner {
    handle: HANDLE,
    guid: GUID,
    shared: Arc<Shared>,
    /// Pointer `Arc<Shared>` yang diberikan ke callback; dilepas di `Drop`.
    ctx: *const Shared,
}

// SAFETY: handle WLAN boleh dipakai dari thread mana pun; `ctx` hanya dibaca callback sampai
// dibatalkan di Drop.
unsafe impl Send for Inner {}
unsafe impl Sync for Inner {}

impl Drop for Inner {
    fn drop(&mut self) {
        // SAFETY: batalkan notifikasi dulu (menunggu callback yang berjalan), lalu tutup handle dan
        // lepaskan referensi yang dipinjamkan ke callback.
        unsafe {
            let _ = WlanRegisterNotification(
                self.handle,
                WLAN_NOTIFICATION_SOURCE_NONE,
                true,
                None,
                None,
                None,
                None,
            );
            let _ = WlanCloseHandle(self.handle, None);
            drop(Arc::from_raw(self.ctx));
        }
    }
}

/// Sesi WLAN (handle + registrasi notifikasi). Dibuang = semua dilepas; pekerja yang masih jalan
/// menahan sesi sampai selesai dan hasilnya diabaikan oleh pemilik yang sudah hilang.
#[derive(Clone)]
pub struct Wlan(Arc<Inner>);

unsafe extern "system" fn on_notification(data: *mut L2_NOTIFICATION_DATA, ctx: *mut c_void) {
    if data.is_null() || ctx.is_null() {
        return;
    }
    // SAFETY: `ctx` adalah pointer Arc<Shared> yang tetap hidup sampai registrasi dibatalkan.
    let shared = &*(ctx as *const Shared);
    let d = &*data;
    if d.NotificationSource != WLAN_NOTIFICATION_SOURCE_ACM || d.InterfaceGuid != shared.guid {
        return;
    }
    let code = d.NotificationCode as i32;
    if code == wlan_notification_acm_scan_complete.0 || code == wlan_notification_acm_scan_fail.0 {
        shared.push(Evt::ScanDone);
    } else if code == wlan_notification_acm_connection_complete.0
        || code == wlan_notification_acm_connection_attempt_fail.0
    {
        if d.pData.is_null()
            || (d.dwDataSize as usize) < size_of::<WLAN_CONNECTION_NOTIFICATION_DATA>() - 2
        {
            return;
        }
        let c = &*(d.pData as *const WLAN_CONNECTION_NOTIFICATION_DATA);
        let len = (c.dot11Ssid.uSSIDLength as usize).min(32);
        shared.push(Evt::ConnResult {
            ssid_raw: c.dot11Ssid.ucSSID[..len].to_vec(),
            reason: c.wlanReasonCode,
            attempt_failed: code == wlan_notification_acm_connection_attempt_fail.0,
        });
    } else if code == wlan_notification_acm_disconnected.0 {
        shared.push(Evt::Disconnected);
    }
}

impl Wlan {
    /// Buka handle, pilih antarmuka pertama, daftarkan notifikasi ACM. Blokir singkat: panggil dari
    /// thread pekerja bila perlu (WlanOpenHandle biasanya cepat).
    pub fn open(notify: Notify, tag: usize) -> Result<Wlan, OpenError> {
        // SAFETY: memori daftar antarmuka dibebaskan; handle ditutup pada jalur gagal.
        unsafe {
            let (mut ver, mut handle) = (0u32, HANDLE::default());
            let rc = WlanOpenHandle(2, None, &mut ver, &mut handle);
            if rc != 0 {
                return Err(if rc == ERROR_ACCESS_DENIED {
                    OpenError::Denied
                } else {
                    OpenError::Other
                });
            }
            let mut ifaces: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
            let rc = WlanEnumInterfaces(handle, None, &mut ifaces);
            let mut guid = None;
            if rc == 0 && !ifaces.is_null() {
                let n = (*ifaces).dwNumberOfItems as usize;
                let list = std::slice::from_raw_parts((*ifaces).InterfaceInfo.as_ptr(), n);
                guid = list.first().map(|i| i.InterfaceGuid);
                WlanFreeMemory(ifaces.cast());
            }
            let Some(guid) = guid else {
                let _ = WlanCloseHandle(handle, None);
                return Err(if rc == ERROR_ACCESS_DENIED {
                    OpenError::Denied
                } else {
                    OpenError::NoAdapter
                });
            };
            let shared = Arc::new(Shared {
                queue: Mutex::new(Vec::new()),
                notify,
                tag,
                guid,
            });
            let ctx = Arc::into_raw(shared.clone());
            let rc = WlanRegisterNotification(
                handle,
                WLAN_NOTIFICATION_SOURCE_ACM,
                true,
                Some(on_notification),
                Some(ctx.cast()),
                None,
                None,
            );
            if rc != 0 {
                drop(Arc::from_raw(ctx));
                let _ = WlanCloseHandle(handle, None);
                return Err(OpenError::Other);
            }
            Ok(Wlan(Arc::new(Inner {
                handle,
                guid,
                shared,
                ctx,
            })))
        }
    }

    /// Ambil semua kejadian yang menunggu.
    pub fn drain(&self) -> Vec<Evt> {
        self.0
            .shared
            .queue
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }

    fn spawn(&self, f: impl FnOnce(&Wlan) + Send + 'static) {
        let me = self.clone();
        std::thread::spawn(move || f(&me));
    }

    fn push(&self, e: Evt) {
        self.0.shared.push(e);
    }

    /// Minta pemindaian baru (hasil: `Evt::ScanDone`).
    pub fn scan(&self) {
        self.spawn(|w| {
            // SAFETY: handle dan guid milik sesi; tanpa SSID/IE khusus.
            let rc = unsafe { WlanScan(w.0.handle, &w.0.guid, None, None, None) };
            if rc != 0 {
                // Gagal memindai (mode pesawat, antarmuka sibuk): daftar tetap dibaca.
                w.push(Evt::ScanDone);
            }
        });
    }

    /// Baca daftar jaringan (hasil: `Evt::List`/`Denied`/`ListFailed`).
    pub fn list(&self) {
        self.spawn(|w| {
            // SAFETY: daftar dibebaskan dengan WlanFreeMemory.
            let evt = unsafe {
                let mut nlist: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
                let rc = WlanGetAvailableNetworkList(
                    w.0.handle,
                    &w.0.guid,
                    WLAN_AVAILABLE_NETWORK_INCLUDE_ALL_ADHOC_PROFILES
                        | WLAN_AVAILABLE_NETWORK_INCLUDE_ALL_MANUAL_HIDDEN_PROFILES,
                    None,
                    &mut nlist,
                );
                if rc == ERROR_ACCESS_DENIED {
                    Evt::Denied
                } else if rc != 0 || nlist.is_null() {
                    Evt::ListFailed
                } else {
                    let n = (*nlist).dwNumberOfItems as usize;
                    let nets = std::slice::from_raw_parts((*nlist).Network.as_ptr(), n);
                    let out = nets
                        .iter()
                        .map(|net| {
                            let len = (net.dot11Ssid.uSSIDLength as usize).min(32);
                            let profile = from_wide(&net.strProfileName);
                            NetEntry {
                                ssid_raw: net.dot11Ssid.ucSSID[..len].to_vec(),
                                signal: net.wlanSignalQuality,
                                security: if net.bSecurityEnabled.as_bool() {
                                    security_of(
                                        net.dot11DefaultAuthAlgorithm.0,
                                        net.dot11DefaultCipherAlgorithm.0,
                                    )
                                } else {
                                    Security::Open
                                },
                                known: net.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0,
                                connected: net.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
                                profile: (!profile.is_empty()).then_some(profile),
                            }
                        })
                        .collect();
                    WlanFreeMemory(nlist.cast());
                    Evt::List(out)
                }
            };
            w.push(evt);
        });
    }

    /// Sambung ke profil tersimpan (hasil asinkron lewat `Evt::ConnResult`).
    pub fn connect_profile(&self, profile: String, ssid_raw: Vec<u8>) {
        self.spawn(move |w| {
            if w.connect_by_name(&profile).is_err() {
                w.push(Evt::ConnResult {
                    ssid_raw,
                    reason: REASON_UNKNOWN,
                    attempt_failed: true,
                });
            }
        });
    }

    fn connect_by_name(&self, profile: &str) -> Result<(), u32> {
        let mut wide: Vec<u16> = profile.encode_utf16().chain(Some(0)).collect();
        let params = WLAN_CONNECTION_PARAMETERS {
            wlanConnectionMode: wlan_connection_mode_profile,
            strProfile: windows::core::PCWSTR(wide.as_ptr()),
            pDot11Ssid: std::ptr::null_mut::<DOT11_SSID>(),
            dot11BssType: dot11_BSS_type_infrastructure,
            ..Default::default()
        };
        // SAFETY: parameter menunjuk ke buffer yang hidup selama panggilan.
        let rc = unsafe { WlanConnect(self.0.handle, &self.0.guid, &params, None) };
        zeroize_wide(&mut wide);
        if rc == 0 {
            Ok(())
        } else {
            Err(rc)
        }
    }

    /// Buat profil per-pengguna lalu sambung. `passphrase` dipindahkan dan ditimpa nol setelah
    /// `WlanSetProfile`.
    pub fn connect_new(
        &self,
        ssid_raw: Vec<u8>,
        security: Security,
        mut passphrase: String,
        hidden: bool,
    ) {
        self.spawn(move |w| {
            let fail = |w: &Wlan, reason: u32| {
                w.push(Evt::ConnResult {
                    ssid_raw: ssid_raw.clone(),
                    reason,
                    attempt_failed: true,
                })
            };
            let Some(mut xml) = profile_xml(&ssid_raw, security, &passphrase, hidden) else {
                zeroize(&mut passphrase);
                return fail(w, REASON_UNKNOWN);
            };
            zeroize(&mut passphrase);
            let mut wide: Vec<u16> = xml.encode_utf16().chain(Some(0)).collect();
            zeroize(&mut xml);
            let mut reason = 0u32;
            // SAFETY: XML menunjuk ke buffer yang hidup selama panggilan; ditimpa setelahnya.
            let rc = unsafe {
                WlanSetProfile(
                    w.0.handle,
                    &w.0.guid,
                    WLAN_PROFILE_USER,
                    windows::core::PCWSTR(wide.as_ptr()),
                    windows::core::PCWSTR::null(),
                    true,
                    None,
                    &mut reason,
                )
            };
            zeroize_wide(&mut wide);
            if rc != 0 {
                return fail(w, if reason != 0 { reason } else { REASON_UNKNOWN });
            }
            let name = super::wifi_model::profile_name(&ssid_raw);
            if w.connect_by_name(&name).is_err() {
                fail(w, REASON_UNKNOWN);
            }
        });
    }

    /// Hapus profil (hasil: `Evt::Forgot`).
    pub fn delete_profile(&self, name: String) {
        self.spawn(move |w| {
            let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
            // SAFETY: buffer hidup selama panggilan.
            unsafe {
                let _ = WlanDeleteProfile(
                    w.0.handle,
                    &w.0.guid,
                    windows::core::PCWSTR(wide.as_ptr()),
                    None,
                );
            }
            w.push(Evt::Forgot);
        });
    }

    pub fn disconnect(&self) {
        self.spawn(|w| {
            // SAFETY: handle dan guid milik sesi.
            unsafe {
                let _ = WlanDisconnect(w.0.handle, &w.0.guid, None);
            }
        });
    }

    /// Satu kali setelah tersambung ke jaringan terbuka (hasil: `Evt::Captive`). Tidak mengirim data
    /// pribadi: hanya GET polos ke endpoint uji konektivitas Microsoft.
    pub fn captive_check(&self) {
        self.spawn(|w| {
            let ok =
                super::http::http_get_short("www.msftconnecttest.com", "/connecttest.txt", 3000)
                    .is_some_and(|b| super::wifi_model::captive_ok(&b));
            w.push(Evt::Captive(ok));
        });
    }
}
