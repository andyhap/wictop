//! Battery: GetSystemPowerStatus, refreshed by WM_POWERBROADCAST (no polling).

use windows::core::GUID;
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::System::Power::{
    GetSystemPowerStatus, RegisterPowerSettingNotification, UnregisterPowerSettingNotification,
    HPOWERNOTIFY, POWERBROADCAST_SETTING, SYSTEM_POWER_STATUS,
};
use windows::Win32::System::SystemServices::{
    GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING, GUID_CONSOLE_DISPLAY_STATE,
    GUID_POWER_SAVING_STATUS,
};
use windows::Win32::UI::WindowsAndMessaging::DEVICE_NOTIFY_WINDOW_HANDLE;

/// Windows 11 energy saver (24H2+); not in the `windows` crate yet.
const GUID_ENERGY_SAVER_STATUS: GUID = GUID::from_u128(0x550e8400_e29b_41d4_a716_446655440000);
/// Screen brightness (0..=100) from power setting notifications (event-driven, no polling).
const GUID_VIDEO_BRIGHTNESS: GUID = GUID::from_u128(0xaded5e82_b909_4619_9949_f5d71dac0bcb);

/// Brightness percent (0..=100) if the PBT_POWERSETTINGCHANGE lparam is GUID_VIDEO_BRIGHTNESS.
pub fn brightness_from_lparam(lparam: isize) -> Option<u8> {
    if lparam == 0 {
        return None;
    }
    // SAFETY: the WM_POWERBROADCAST(PBT_POWERSETTINGCHANGE) lparam points to a POWERBROADCAST_SETTING.
    let setting = unsafe { &*(lparam as *const POWERBROADCAST_SETTING) };
    if setting.PowerSetting != GUID_VIDEO_BRIGHTNESS || setting.DataLength < 4 {
        return None;
    }
    // SAFETY: DataLength >= 4 guarantees 4 bytes are available in the Data field.
    let val = unsafe { std::ptr::read_unaligned(setting.Data.as_ptr() as *const u32) };
    Some(val.min(100) as u8)
}

/// Display state (0 off, 1 on, 2 dimmed) if the PBT_POWERSETTINGCHANGE lparam is
/// GUID_CONSOLE_DISPLAY_STATE.
pub fn display_from_lparam(lparam: isize) -> Option<u32> {
    if lparam == 0 {
        return None;
    }
    // SAFETY: the WM_POWERBROADCAST(PBT_POWERSETTINGCHANGE) lparam points to a POWERBROADCAST_SETTING.
    let setting = unsafe { &*(lparam as *const POWERBROADCAST_SETTING) };
    if setting.PowerSetting != GUID_CONSOLE_DISPLAY_STATE || setting.DataLength < 4 {
        return None;
    }
    // SAFETY: DataLength >= 4 guarantees 4 bytes are available in the Data field.
    Some(unsafe { std::ptr::read_unaligned(setting.Data.as_ptr() as *const u32) })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Status {
    pub percent: u8,
    pub plugged: bool,
    pub charging: bool,
    pub saver: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tint {
    Normal,
    Low,
    Saver,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Badge {
    None,
    Bolt,
    Plug,
}

/// (fill 0..1, fill color, mark on top of the battery body)
pub fn look(s: &Status) -> (f32, Tint, Badge) {
    let tint = if s.percent <= 20 && !s.charging {
        Tint::Low
    } else if s.saver {
        Tint::Saver
    } else {
        Tint::Normal
    };
    let badge = match (s.charging, s.plugged) {
        (true, _) => Badge::Bolt,
        (false, true) => Badge::Plug,
        _ => Badge::None,
    };
    (s.percent.min(100) as f32 / 100.0, tint, badge)
}

/// None if there is no battery (desktop PC) or its status is unknown.
pub fn read() -> Option<Status> {
    let mut p = SYSTEM_POWER_STATUS::default();
    // SAFETY: output struct.
    unsafe { GetSystemPowerStatus(&mut p) }.ok()?;
    from_raw(&p)
}

fn from_raw(p: &SYSTEM_POWER_STATUS) -> Option<Status> {
    const NO_BATTERY: u8 = 128;
    const UNKNOWN: u8 = 255;
    const CHARGING: u8 = 8;
    if p.BatteryFlag == UNKNOWN || p.BatteryFlag & NO_BATTERY != 0 || p.BatteryLifePercent > 100 {
        return None;
    }
    Some(Status {
        percent: p.BatteryLifePercent,
        plugged: p.ACLineStatus == 1,
        charging: p.BatteryFlag & CHARGING != 0,
        saver: p.SystemStatusFlag == 1,
    })
}

/// Power change subscription for the bar window; unregistered on drop.
pub struct Watch(Vec<HPOWERNOTIFY>);

impl Watch {
    pub fn new(hwnd: HWND) -> Self {
        let guids = [
            GUID_ACDC_POWER_SOURCE,
            GUID_BATTERY_PERCENTAGE_REMAINING,
            GUID_POWER_SAVING_STATUS,
            GUID_ENERGY_SAVER_STATUS,
            GUID_VIDEO_BRIGHTNESS,
            GUID_CONSOLE_DISPLAY_STATE,
        ];
        let handles = guids
            .iter()
            .filter_map(|g| {
                // SAFETY: the hwnd is ours; the GUID lives for the duration of the call.
                unsafe {
                    RegisterPowerSettingNotification(HANDLE(hwnd.0), g, DEVICE_NOTIFY_WINDOW_HANDLE)
                }
                .ok()
            })
            .collect();
        Self(handles)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        for h in self.0.drain(..) {
            // SAFETY: handle from RegisterPowerSettingNotification.
            unsafe {
                let _ = UnregisterPowerSettingNotification(h);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(percent: u8, plugged: bool, charging: bool, saver: bool) -> Status {
        Status {
            percent,
            plugged,
            charging,
            saver,
        }
    }

    #[test]
    fn looks() {
        assert_eq!(
            look(&status(80, false, false, false)),
            (0.8, Tint::Normal, Badge::None)
        );
        assert_eq!(look(&status(20, false, false, false)).1, Tint::Low);
        assert_eq!(look(&status(21, false, false, false)).1, Tint::Normal);
        assert_eq!(
            look(&status(15, true, true, false)),
            (0.15, Tint::Normal, Badge::Bolt)
        );
        assert_eq!(look(&status(15, false, false, true)).1, Tint::Low);
        assert_eq!(look(&status(50, false, false, true)).1, Tint::Saver);
        assert_eq!(look(&status(100, true, false, false)).2, Badge::Plug);
    }

    #[test]
    fn raw_flags() {
        let raw = |flag: u8, percent: u8, ac: u8, saver: u8| SYSTEM_POWER_STATUS {
            ACLineStatus: ac,
            BatteryFlag: flag,
            BatteryLifePercent: percent,
            SystemStatusFlag: saver,
            ..Default::default()
        };
        assert_eq!(from_raw(&raw(128, 255, 1, 0)), None);
        assert_eq!(from_raw(&raw(255, 50, 1, 0)), None);
        assert_eq!(
            from_raw(&raw(8 | 1, 77, 1, 1)),
            Some(status(77, true, true, true))
        );
        assert_eq!(
            from_raw(&raw(2, 30, 0, 0)),
            Some(status(30, false, false, false))
        );
    }
}
