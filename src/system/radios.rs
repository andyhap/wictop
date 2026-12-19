//! Radio Wi-Fi & Bluetooth (Windows.Devices.Radios), info Wi-Fi tanpa izin lokasi
//! (NetworkInformation + profil tersimpan bila diizinkan), dan perangkat Bluetooth terpasang.
//! Dipakai bersama panel Wi-Fi, panel Bluetooth, dan Control Center; hanya dipanggil saat
//! panel dibuka (0% CPU saat tertutup).

use windows::core::{HSTRING, PCWSTR};
use windows::Devices::Radios::{Radio, RadioKind, RadioState};
use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation};
use windows::Win32::Devices::Bluetooth::{
    BluetoothFindDeviceClose, BluetoothFindFirstDevice, BluetoothFindNextDevice,
    BLUETOOTH_DEVICE_INFO, BLUETOOTH_DEVICE_SEARCH_PARAMS,
};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::WiFi::{
    wlan_connection_mode_profile, WlanCloseHandle, WlanConnect, WlanDisconnect, WlanEnumInterfaces,
    WlanFreeMemory, WlanGetAvailableNetworkList, WlanGetProfileList, WlanOpenHandle,
    WLAN_AVAILABLE_NETWORK_LIST, WLAN_CONNECTION_PARAMETERS, WLAN_INTERFACE_INFO_LIST,
    WLAN_PROFILE_INFO_LIST,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

use super::{from_wide, Notify};
use crate::bar::network;

const ERROR_ACCESS_DENIED: u32 = 5;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RadioPower {
    #[default]
    Unavailable,
    Off,
    On,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal: u32,
    pub secure: bool,
    pub known: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WifiState {
    pub radio: RadioPower,
    pub ethernet: bool,
    /// (nama profil/SSID, jumlah busur 1..=3) dari NetworkInformation (jalan tanpa izin lokasi).
    pub connected: Option<(String, u8)>,
    /// Jaringan sekitar (bila diizinkan Windows); kosong bila izin lokasi mati.
    pub available: Vec<WifiNetwork>,
    /// Profil tersimpan (bila WlanGetProfileList diizinkan tanpa lokasi).
    pub saved: Vec<String>,
    /// True bila Windows menolak daftar jaringan sekitar karena izin lokasi mati.
    pub location_denied: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BtDevice {
    pub name: String,
    pub connected: bool,
    pub icon: &'static str,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BtState {
    pub radio: RadioPower,
    pub devices: Vec<BtDevice>,
}

/// Baca status radio Wi-Fi / Bluetooth via WinRT (tanpa izin lokasi).
pub fn radio_power(kind: RadioKind) -> RadioPower {
    let Ok(op) = Radio::GetRadiosAsync() else {
        return RadioPower::Unavailable;
    };
    let Ok(list) = op.get() else {
        return RadioPower::Unavailable;
    };
    for radio in list {
        if radio.Kind().ok() == Some(kind) {
            return match radio.State().ok() {
                Some(RadioState::On) => RadioPower::On,
                Some(RadioState::Off) => RadioPower::Off,
                _ => RadioPower::Unavailable,
            };
        }
    }
    RadioPower::Unavailable
}

pub fn wifi_radio() -> RadioPower {
    radio_power(RadioKind::WiFi)
}

pub fn bluetooth_radio() -> RadioPower {
    radio_power(RadioKind::Bluetooth)
}

/// Nyalakan/matikan radio di thread sekali pakai agar thread UI tidak macet; kirim `done` saat selesai.
pub fn set_radio(kind: RadioKind, on: bool, done: Notify, tag: usize) {
    std::thread::spawn(move || {
        // SAFETY: inisialisasi COM untuk thread pekerja ini.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        if let Ok(list) = Radio::GetRadiosAsync().and_then(|op| op.get()) {
            let target = if on { RadioState::On } else { RadioState::Off };
            for radio in list {
                if radio.Kind().ok() == Some(kind) {
                    let _ = radio.SetStateAsync(target).and_then(|op| op.get());
                    break;
                }
            }
        }
        done.post(tag);
    });
}

/// Baca keadaan Wi-Fi saat ini (aman dipanggil walau izin lokasi Windows dimatikan).
pub fn read_wifi() -> WifiState {
    let radio = wifi_radio();
    let ethernet = network::wired();
    let connected = connected_wifi_profile();
    let mut state = WifiState {
        radio,
        ethernet,
        connected: connected.clone(),
        available: Vec::new(),
        saved: Vec::new(),
        location_denied: false,
    };
    if radio != RadioPower::On {
        return state;
    }
    let connected_name = connected.as_ref().map(|(s, _)| s.as_str());
    query_wlan(&mut state, connected_name);
    state
}

/// Profil Wi-Fi yang sedang tersambung via NetworkInformation (tidak butuh izin lokasi).
fn connected_wifi_profile() -> Option<(String, u8)> {
    let profiles = NetworkInformation::GetConnectionProfiles().ok()?;
    let mut best: Option<(String, u8)> = None;
    for p in profiles {
        if !p.IsWlanConnectionProfile().unwrap_or(false) {
            continue;
        }
        if !p
            .GetNetworkConnectivityLevel()
            .is_ok_and(|l| l != NetworkConnectivityLevel::None)
        {
            continue;
        }
        let name = p
            .ProfileName()
            .map(|s| s.to_string())
            .unwrap_or_else(|_| "Wi-Fi".into());
        let bars = p.GetSignalBars().and_then(|b| b.Value()).unwrap_or(5);
        let arcs = network::arcs(bars);
        if best.as_ref().is_none_or(|(_, b)| arcs > *b) {
            best = Some((name, arcs));
        }
    }
    best
}

/// Coba baca daftar jaringan sekitar & profil tersimpan via WLAN API.
/// Bila Windows menolak (ERROR_ACCESS_DENIED karena izin lokasi mati), tandai `location_denied`.
fn query_wlan(state: &mut WifiState, connected: Option<&str>) {
    // SAFETY: semua memori WLAN dibebaskan dengan WlanFreeMemory dan handle ditutup WlanCloseHandle.
    unsafe {
        let (mut ver, mut handle) = (0u32, HANDLE::default());
        if WlanOpenHandle(2, None, &mut ver, &mut handle) != 0 {
            return;
        }
        let mut ifaces: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        let rc = WlanEnumInterfaces(handle, None, &mut ifaces);
        if rc == 0 && !ifaces.is_null() {
            let count = (*ifaces).dwNumberOfItems as usize;
            let list = std::slice::from_raw_parts((*ifaces).InterfaceInfo.as_ptr(), count);
            if let Some(iface) = list.first() {
                let guid = &iface.InterfaceGuid;

                // 1. Profil tersimpan (sering tetap bisa dibaca atau ditolak tergantung build Win11).
                let mut plist: *mut WLAN_PROFILE_INFO_LIST = std::ptr::null_mut();
                if WlanGetProfileList(handle, guid, None, &mut plist) == 0 && !plist.is_null() {
                    let n = (*plist).dwNumberOfItems as usize;
                    let items = std::slice::from_raw_parts((*plist).ProfileInfo.as_ptr(), n);
                    for item in items {
                        let name = from_wide(&item.strProfileName);
                        if !name.is_empty()
                            && connected != Some(name.as_str())
                            && !state.saved.contains(&name)
                        {
                            state.saved.push(name);
                        }
                    }
                    state.saved.truncate(8);
                    WlanFreeMemory(plist.cast());
                }

                // 2. Daftar jaringan sekitar (ditolak ERROR_ACCESS_DENIED bila izin lokasi mati).
                let mut nlist: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
                let rc_avail = WlanGetAvailableNetworkList(handle, guid, 0, None, &mut nlist);
                if rc_avail == ERROR_ACCESS_DENIED {
                    state.location_denied = true;
                } else if rc_avail == 0 && !nlist.is_null() {
                    let n = (*nlist).dwNumberOfItems as usize;
                    let nets = std::slice::from_raw_parts((*nlist).Network.as_ptr(), n);
                    for net in nets {
                        let len = (net.dot11Ssid.uSSIDLength as usize).min(32);
                        let ssid = String::from_utf8_lossy(&net.dot11Ssid.ucSSID[..len])
                            .trim()
                            .to_string();
                        if ssid.is_empty() || connected == Some(ssid.as_str()) {
                            continue;
                        }
                        if state.available.iter().any(|x| x.ssid == ssid) {
                            continue;
                        }
                        let profile = from_wide(&net.strProfileName);
                        state.available.push(WifiNetwork {
                            ssid,
                            signal: net.wlanSignalQuality,
                            secure: net.bSecurityEnabled.as_bool(),
                            known: !profile.is_empty(),
                        });
                    }
                    state.available.sort_by(|a, b| {
                        b.known.cmp(&a.known).then_with(|| b.signal.cmp(&a.signal))
                    });
                    state.available.truncate(8);
                    WlanFreeMemory(nlist.cast());
                }
            }
            WlanFreeMemory(ifaces.cast());
        } else if rc == ERROR_ACCESS_DENIED {
            state.location_denied = true;
        }
        let _ = WlanCloseHandle(handle, None);
    }
}

/// Sambungkan ke profil Wi-Fi tersimpan di thread sekali pakai.
pub fn connect_profile(profile: String, done: Notify, tag: usize) {
    std::thread::spawn(move || {
        // SAFETY: handle dan memori WLAN dibebaskan sebelum keluar.
        unsafe {
            let (mut ver, mut handle) = (0u32, HANDLE::default());
            if WlanOpenHandle(2, None, &mut ver, &mut handle) == 0 {
                let mut ifaces: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
                if WlanEnumInterfaces(handle, None, &mut ifaces) == 0 && !ifaces.is_null() {
                    let count = (*ifaces).dwNumberOfItems as usize;
                    let list = std::slice::from_raw_parts((*ifaces).InterfaceInfo.as_ptr(), count);
                    if let Some(iface) = list.first() {
                        let wide = HSTRING::from(&profile);
                        let params = WLAN_CONNECTION_PARAMETERS {
                            wlanConnectionMode: wlan_connection_mode_profile,
                            strProfile: PCWSTR(wide.as_ptr()),
                            ..Default::default()
                        };
                        let _ = WlanConnect(handle, &iface.InterfaceGuid, &params, None);
                    }
                    WlanFreeMemory(ifaces.cast());
                }
                let _ = WlanCloseHandle(handle, None);
            }
        }
        done.post(tag);
    });
}

/// Putus koneksi Wi-Fi saat ini (bila diizinkan).
pub fn disconnect_wifi(done: Notify, tag: usize) {
    std::thread::spawn(move || {
        // SAFETY: handle dan memori WLAN dibebaskan sebelum keluar.
        unsafe {
            let (mut ver, mut handle) = (0u32, HANDLE::default());
            if WlanOpenHandle(2, None, &mut ver, &mut handle) == 0 {
                let mut ifaces: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
                if WlanEnumInterfaces(handle, None, &mut ifaces) == 0 && !ifaces.is_null() {
                    let count = (*ifaces).dwNumberOfItems as usize;
                    let list = std::slice::from_raw_parts((*ifaces).InterfaceInfo.as_ptr(), count);
                    if let Some(iface) = list.first() {
                        let _ = WlanDisconnect(handle, &iface.InterfaceGuid, None);
                    }
                    WlanFreeMemory(ifaces.cast());
                }
                let _ = WlanCloseHandle(handle, None);
            }
        }
        done.post(tag);
    });
}

/// Baca status radio Bluetooth dan daftar perangkat yang dipasangkan (tanpa inquiry scan lambat).
pub fn read_bluetooth() -> BtState {
    let radio = bluetooth_radio();
    let devices = if radio == RadioPower::On {
        paired_bluetooth_devices()
    } else {
        Vec::new()
    };
    BtState { radio, devices }
}

fn paired_bluetooth_devices() -> Vec<BtDevice> {
    let mut out = Vec::new();
    let params = BLUETOOTH_DEVICE_SEARCH_PARAMS {
        dwSize: size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32,
        fReturnAuthenticated: true.into(),
        fReturnRemembered: true.into(),
        fReturnUnknown: false.into(),
        fReturnConnected: true.into(),
        fIssueInquiry: false.into(),
        cTimeoutMultiplier: 0,
        hRadio: HANDLE::default(),
    };
    let mut info = BLUETOOTH_DEVICE_INFO {
        dwSize: size_of::<BLUETOOTH_DEVICE_INFO>() as u32,
        ..Default::default()
    };
    // SAFETY: dwSize sudah diisi; handle pencarian selalu ditutup dengan BluetoothFindDeviceClose.
    unsafe {
        let Ok(find) = BluetoothFindFirstDevice(&params, &mut info) else {
            return out;
        };
        loop {
            let name = from_wide(&info.szName);
            if !name.is_empty() {
                out.push(BtDevice {
                    name,
                    connected: info.fConnected.as_bool(),
                    icon: bt_icon(info.ulClassofDevice),
                });
            }
            if BluetoothFindNextDevice(find, &mut info).is_err() {
                break;
            }
        }
        let _ = BluetoothFindDeviceClose(find);
    }
    // Perangkat yang tersambung ditaruh di atas.
    out.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| a.name.cmp(&b.name))
    });
    out.truncate(8);
    out
}

/// Pilih ikon Segoe Fluent Icons dari Major Device Class Bluetooth (bit 8..12).
pub fn bt_icon(class_of_device: u32) -> &'static str {
    let major = (class_of_device >> 8) & 0x1F;
    match major {
        2 => "\u{E8EA}", // Phone
        4 => "\u{E7F6}", // Audio / Headphones
        5 => "\u{E962}", // Peripheral (Mouse/Keyboard)
        _ => "\u{E702}", // Bluetooth generic
    }
}

/// Pilih ikon sinyal Wi-Fi Segoe Fluent Icons dari jumlah busur 1..=3.
pub fn wifi_icon(arcs: u8) -> &'static str {
    match arcs {
        0..=1 => "\u{E872}",
        2 => "\u{E873}",
        _ => "\u{E701}",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_icons_and_signal_glyphs() {
        assert_eq!(bt_icon(4 << 8), "\u{E7F6}");
        assert_eq!(bt_icon(2 << 8), "\u{E8EA}");
        assert_eq!(bt_icon(5 << 8), "\u{E962}");
        assert_eq!(bt_icon(0), "\u{E702}");
        assert_eq!(wifi_icon(1), "\u{E872}");
        assert_eq!(wifi_icon(2), "\u{E873}");
        assert_eq!(wifi_icon(3), "\u{E701}");
    }
}
