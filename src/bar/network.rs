//! Network: Wi-Fi (signal strength), wired, or disconnected. A dedicated thread sleeps until
//! NotifyIpInterfaceChange or a WLAN notification wakes it; results go to the bar as messages.
//!
//! Signal strength comes from the WinRT connection profile, not WlanQueryInterface: since Windows 11 24H2
//! the WLAN API refuses without location permission, but reading the number of signal bars is still allowed.

use std::ffi::c_void;
use std::sync::mpsc::{channel, Sender};
use std::sync::OnceLock;
use std::time::Duration;

use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIfTable2, NotifyIpInterfaceChange, IF_TYPE_ETHERNET_CSMACD, MIB_IF_ROW2,
    MIB_IF_TABLE2, MIB_IPINTERFACE_ROW, MIB_NOTIFICATION_TYPE,
};
use windows::Win32::NetworkManagement::Ndis::{IfOperStatusUp, MediaConnectStateConnected};
use windows::Win32::NetworkManagement::WiFi::{
    WlanOpenHandle, WlanRegisterNotification, L2_NOTIFICATION_DATA, WLAN_NOTIFICATION_SOURCE_ACM,
    WLAN_NOTIFICATION_SOURCE_MSM,
};
use windows::Win32::Networking::WinSock::AF_UNSPEC;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

use crate::system::Notify;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Net {
    #[default]
    Offline,
    Wired,
    /// Number of lit arcs: 1..=3.
    Wifi(u8),
}

/// Windows signal bars (0..=5) to number of arcs.
pub fn arcs(bars: u8) -> u8 {
    match bars {
        0..=1 => 1,
        2..=3 => 2,
        _ => 3,
    }
}

pub fn encode(net: Net) -> usize {
    match net {
        Net::Offline => 0,
        Net::Wired => 1,
        Net::Wifi(n) => 10 + n as usize,
    }
}

pub fn decode(value: usize) -> Net {
    match value {
        1 => Net::Wired,
        11..=13 => Net::Wifi((value - 10) as u8),
        _ => Net::Offline,
    }
}

static WAKE: OnceLock<Sender<()>> = OnceLock::new();

/// Starts the watcher (once only); every change is sent to `notify` as `encode(net)`.
pub fn start(notify: Notify) {
    let (sender, receiver) = channel();
    if WAKE.set(sender).is_err() {
        return refresh();
    }
    std::thread::spawn(move || {
        // SAFETY: initializes COM for this thread (WinRT).
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        // Only used to wake the thread; the handle lives until the process exits.
        let _wlan = open_wlan();
        let mut handle = HANDLE::default();
        // SAFETY: static callback; the handle lives until the process exits.
        unsafe {
            let _ = NotifyIpInterfaceChange(AF_UNSPEC, Some(on_ip), None, false, &mut handle);
        }
        let mut last = None;
        loop {
            let now = query();
            if last != Some(now) {
                notify.post(encode(now));
                last = Some(now);
            }
            if receiver.recv().is_err() {
                return;
            }
            // Network changes arrive in bursts: coalesce them into one read.
            std::thread::sleep(Duration::from_millis(1000));
            while receiver.try_recv().is_ok() {}
        }
    });
}

/// Requests a re-read (e.g. after waking from sleep).
pub fn refresh() {
    if let Some(wake) = WAKE.get() {
        let _ = wake.send(());
    }
}

unsafe extern "system" fn on_ip(
    _: *const c_void,
    _: *const MIB_IPINTERFACE_ROW,
    _: MIB_NOTIFICATION_TYPE,
) {
    refresh();
}

unsafe extern "system" fn on_wlan(data: *mut L2_NOTIFICATION_DATA, _: *mut c_void) {
    // SAFETY: data from the WLAN API, valid for the duration of the callback.
    let Some(data) = (unsafe { data.as_ref() }) else {
        return;
    };
    // Periodic scan results do not change the connection.
    const SCANS: [u32; 5] = [7, 8, 18, 19, 26];
    if data.NotificationSource == WLAN_NOTIFICATION_SOURCE_ACM
        && SCANS.contains(&data.NotificationCode)
    {
        return;
    }
    refresh();
}

fn open_wlan() -> Option<HANDLE> {
    let (mut version, mut handle) = (0, HANDLE::default());
    // SAFETY: output goes to a local variable; static callback.
    unsafe {
        if WlanOpenHandle(2, None, &mut version, &mut handle) != 0 {
            return None;
        }
        WlanRegisterNotification(
            handle,
            WLAN_NOTIFICATION_SOURCE_ACM | WLAN_NOTIFICATION_SOURCE_MSM,
            true,
            Some(on_wlan),
            None,
            None,
            None,
        );
    }
    Some(handle)
}

fn query() -> Net {
    if let Some(bars) = wifi_bars() {
        return Net::Wifi(arcs(bars));
    }
    if wired() {
        Net::Wired
    } else {
        Net::Offline
    }
}

/// Signal bars of the connected Wi-Fi (the strongest if there are several).
fn wifi_bars() -> Option<u8> {
    let profiles = NetworkInformation::GetConnectionProfiles().ok()?;
    profiles
        .into_iter()
        .filter(|p| p.IsWlanConnectionProfile().unwrap_or(false))
        .filter(|p| {
            p.GetNetworkConnectivityLevel()
                .is_ok_and(|l| l != NetworkConnectivityLevel::None)
        })
        // Connected without a signal value: assume full.
        .map(|p| p.GetSignalBars().and_then(|b| b.Value()).unwrap_or(5))
        .max()
}

/// Is a physical Ethernet adapter connected? (Virtual adapters such as WSL's vEthernet are ignored.)
pub(crate) fn wired() -> bool {
    // SAFETY: the table is freed with FreeMibTable; indices are bounded by NumEntries.
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut table).is_err() || table.is_null() {
            return false;
        }
        let rows = std::slice::from_raw_parts(
            std::ptr::addr_of!((*table).Table).cast::<MIB_IF_ROW2>(),
            (*table).NumEntries as usize,
        );
        const HARDWARE_INTERFACE: u8 = 1;
        let up = rows.iter().any(|r| {
            r.Type == IF_TYPE_ETHERNET_CSMACD
                && r.InterfaceAndOperStatusFlags._bitfield & HARDWARE_INTERFACE != 0
                && r.OperStatus == IfOperStatusUp
                && r.MediaConnectState == MediaConnectStateConnected
        });
        FreeMibTable(table as *const c_void);
        up
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_to_arcs() {
        assert_eq!((0..=5).map(arcs).collect::<Vec<_>>(), [1, 1, 2, 2, 3, 3]);
    }

    #[test]
    fn message_round_trip() {
        for net in [
            Net::Offline,
            Net::Wired,
            Net::Wifi(1),
            Net::Wifi(2),
            Net::Wifi(3),
        ] {
            assert_eq!(decode(encode(net)), net);
        }
    }
}
