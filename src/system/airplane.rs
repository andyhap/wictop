//! Airplane Mode: turns off all radios (Windows.Devices.Radios) and turns back on the ones that were
//! on. The pure decisions are in `plan`/`is_on`; the WinRT worker runs on its own thread.

use std::sync::Mutex;

use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

use super::Notify;

/// Radio kind keys (`RadioKind` values): Wi-Fi and Bluetooth are turned on when nothing is remembered.
const WIFI: i32 = 1;
const BLUETOOTH: i32 = 3;

/// Radio kinds that were on before Airplane Mode was enabled (process memory only).
static REMEMBERED: Mutex<Vec<i32>> = Mutex::new(Vec::new());

/// (kind, on) for one radio.
pub type RadioFlag = (i32, bool);

/// Airplane Mode is active = there are radios and none is on. No radios: None (unavailable).
pub fn is_on(radios: &[RadioFlag]) -> Option<bool> {
    (!radios.is_empty()).then(|| radios.iter().all(|(_, on)| !on))
}

/// Target state per radio: (index, on). `on` = enable Airplane Mode (turn everything off).
/// Enabling: only radios that are on. Disabling: the remembered ones; with no memory or no match,
/// Wi-Fi and Bluetooth.
pub fn plan(airplane: bool, radios: &[RadioFlag], remembered: &[i32]) -> Vec<(usize, bool)> {
    if airplane {
        return radios
            .iter()
            .enumerate()
            .filter(|(_, (_, on))| *on)
            .map(|(i, _)| (i, false))
            .collect();
    }
    let wanted: Vec<i32> = if radios.iter().any(|(k, _)| remembered.contains(k)) {
        remembered.to_vec()
    } else {
        vec![WIFI, BLUETOOTH]
    };
    radios
        .iter()
        .enumerate()
        .filter(|(_, (k, on))| wanted.contains(k) && !on)
        .map(|(i, _)| (i, true))
        .collect()
}

/// Remembers which radio kinds are on (call before turning them off).
pub fn remember(radios: &[RadioFlag]) -> Vec<i32> {
    let mut kinds: Vec<i32> = Vec::new();
    for (k, on) in radios {
        if *on && !kinds.contains(k) {
            kinds.push(*k);
        }
    }
    kinds
}

fn flags(list: &[Radio]) -> Vec<RadioFlag> {
    list.iter()
        .map(|r| {
            (
                r.Kind().map_or(-1, |k| k.0),
                r.State().is_ok_and(|s| s == RadioState::On),
            )
        })
        .collect()
}

/// Reads Airplane Mode state from the radios (None = no radios).
pub fn read() -> Option<bool> {
    let list: Vec<Radio> = Radio::GetRadiosAsync()
        .ok()?
        .get()
        .ok()?
        .into_iter()
        .collect();
    is_on(&flags(&list))
}

/// Toggles Airplane Mode on a one-off thread; `done` is posted when it finishes.
pub fn set(on: bool, done: Notify, tag: usize) {
    std::thread::spawn(move || {
        // SAFETY: COM initialization for this worker thread.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let granted = Radio::RequestAccessAsync()
            .and_then(|op| op.get())
            .is_ok_and(|s| s == RadioAccessStatus::Allowed);
        if granted {
            if let Some(list) = Radio::GetRadiosAsync()
                .ok()
                .and_then(|op| op.get().ok())
                .map(|l| l.into_iter().collect::<Vec<Radio>>())
            {
                let current = flags(&list);
                let kinds = REMEMBERED.lock().map(|g| g.clone()).unwrap_or_default();
                if on {
                    if let Ok(mut g) = REMEMBERED.lock() {
                        *g = remember(&current);
                    }
                }
                for (i, target) in plan(on, &current, &kinds) {
                    let state = if target {
                        RadioState::On
                    } else {
                        RadioState::Off
                    };
                    let _ = list[i].SetStateAsync(state).and_then(|op| op.get());
                }
            }
        }
        done.post(tag);
    });
}

/// Uses the `RadioKind` type so the import is not flagged unused and the constants are kept.
const _: () = {
    assert!(RadioKind::WiFi.0 == WIFI);
    assert!(RadioKind::Bluetooth.0 == BLUETOOTH);
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn airplane_state_comes_from_the_radio_set() {
        assert_eq!(is_on(&[]), None);
        assert_eq!(is_on(&[(1, true), (3, true)]), Some(false));
        assert_eq!(is_on(&[(1, false), (3, true)]), Some(false));
        assert_eq!(is_on(&[(1, false), (3, false)]), Some(true));
    }

    #[test]
    fn turning_on_switches_off_only_radios_that_are_on() {
        let radios = [(1, true), (3, false), (0, true)];
        assert_eq!(plan(true, &radios, &[]), vec![(0, false), (2, false)]);
        assert_eq!(remember(&radios), vec![1, 0]);
        assert!(plan(true, &[(1, false)], &[]).is_empty());
    }

    #[test]
    fn turning_off_restores_remembered_or_wifi_and_bluetooth() {
        let off = [(1, false), (3, false), (0, false)];
        assert_eq!(plan(false, &off, &[1, 0]), vec![(0, true), (2, true)]);
        // Nothing remembered: Wi-Fi and Bluetooth.
        assert_eq!(plan(false, &off, &[]), vec![(0, true), (1, true)]);
        // Memory that matches no radio: the default.
        assert_eq!(plan(false, &off, &[9]), vec![(0, true), (1, true)]);
        // Radios already on are left alone.
        assert_eq!(plan(false, &[(1, true), (3, false)], &[]), vec![(1, true)]);
    }
}
