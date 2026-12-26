//! Wi-Fi and Bluetooth radios (Windows.Devices.Radios), Wi-Fi info without location permission
//! (NetworkInformation), and paired Bluetooth devices.
//! Shared by the Wi-Fi panel, the Bluetooth panel and Control Center; called only when a panel opens
//! (0% CPU while closed).

use windows::Devices::Radios::{Radio, RadioKind, RadioState};
use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation};
use windows::Win32::Devices::Bluetooth::{
    BluetoothFindDeviceClose, BluetoothFindFirstDevice, BluetoothFindNextDevice,
    BLUETOOTH_DEVICE_INFO, BLUETOOTH_DEVICE_SEARCH_PARAMS,
};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

use super::{from_wide, Notify};
use crate::bar::network;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RadioPower {
    #[default]
    Unavailable,
    Off,
    On,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WifiState {
    pub radio: RadioPower,
    pub ethernet: bool,
    /// (profile name/SSID, arc count 1..=3) from NetworkInformation (works without location permission).
    pub connected: Option<(String, u8)>,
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

/// Reads Wi-Fi / Bluetooth radio state through WinRT (no location permission).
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

/// Toggles a radio on a one-off thread so the UI thread does not stall; posts `done` when finished.
pub fn set_radio(kind: RadioKind, on: bool, done: Notify, tag: usize) {
    std::thread::spawn(move || {
        // SAFETY: COM initialization for this worker thread.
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

/// Reads the current Wi-Fi state (safe even when Windows location permission is off).
pub fn read_wifi() -> WifiState {
    let radio = wifi_radio();
    let ethernet = network::wired();
    let connected = connected_wifi_profile();
    WifiState {
        radio,
        ethernet,
        connected,
    }
}

/// Currently connected Wi-Fi profile via NetworkInformation (needs no location permission).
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

/// Reads Bluetooth radio state and paired devices (without the slow inquiry scan).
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
    // SAFETY: dwSize is set; the search handle is always closed with BluetoothFindDeviceClose.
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
    // Connected devices go first.
    out.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| a.name.cmp(&b.name))
    });
    out.truncate(8);
    out
}

/// Segoe Fluent Icons glyph for a Bluetooth Major Device Class (bits 8..12).
pub fn bt_icon(class_of_device: u32) -> &'static str {
    let major = (class_of_device >> 8) & 0x1F;
    match major {
        2 => "\u{E8EA}", // Phone
        4 => "\u{E7F6}", // Audio / Headphones
        5 => "\u{E962}", // Peripheral (Mouse/Keyboard)
        _ => "\u{E702}", // Bluetooth generic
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
    }
}
