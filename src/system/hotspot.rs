//! Mobile Hotspot through the official `NetworkOperatorTetheringManager` API (internet connection profile).
//! State is read only when Control Center opens or refreshes; Start/Stop run on a one-off thread and the
//! result is reported through `Notify` (same pattern as Airplane Mode).
//! The pure click decision is in `click_plan`.

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Networking::Connectivity::NetworkInformation;
use windows::Networking::NetworkOperators::{
    NetworkOperatorTetheringManager, TetheringOperationStatus, TetheringOperationalState,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

use super::Notify;

/// Hotspot state for the tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hotspot {
    /// No internet profile, or the device does not support it.
    Unavailable,
    Off,
    On,
    /// Switching (operation in progress).
    Busy,
}

/// What a click on the tile does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    /// Turn on (`true`) or off (`false`) on a worker thread.
    Set(bool),
    /// Open the Settings page (unavailable, or the previous attempt failed).
    OpenSettings,
    Ignore,
}

/// Click decision: `failed` = the last operation failed (the next click opens Settings).
pub fn click_plan(state: Hotspot, failed: bool) -> Click {
    match state {
        Hotspot::Unavailable => Click::OpenSettings,
        Hotspot::Busy => Click::Ignore,
        _ if failed => Click::OpenSettings,
        Hotspot::On => Click::Set(false),
        Hotspot::Off => Click::Set(true),
    }
}

/// Short status text on the tile.
pub fn subtitle(state: Hotspot, failed: bool) -> &'static str {
    match state {
        Hotspot::Unavailable => "Unavailable",
        Hotspot::Busy => "Working…",
        _ if failed => "Failed",
        Hotspot::On => "On",
        Hotspot::Off => "Off",
    }
}

/// From the system reading (on, off, switching).
fn from_flags(on: bool, off: bool, moving: bool) -> Hotspot {
    if moving {
        Hotspot::Busy
    } else if on {
        Hotspot::On
    } else if off {
        Hotspot::Off
    } else {
        Hotspot::Unavailable
    }
}

static FAILED: AtomicBool = AtomicBool::new(false);

/// Did the last operation fail? Read (and cleared) when the panel refreshes.
pub fn take_failed() -> bool {
    FAILED.swap(false, Ordering::Relaxed)
}

fn manager() -> Option<NetworkOperatorTetheringManager> {
    let profile = NetworkInformation::GetInternetConnectionProfile().ok()?;
    NetworkOperatorTetheringManager::CreateFromConnectionProfile(&profile).ok()
}

/// Reads the current state (only called when the panel opens or refreshes).
pub fn read() -> Hotspot {
    let state = manager().and_then(|m| m.TetheringOperationalState().ok());
    match state {
        Some(s) => from_flags(
            s == TetheringOperationalState::On,
            s == TetheringOperationalState::Off,
            s == TetheringOperationalState::InTransition,
        ),
        None => Hotspot::Unavailable,
    }
}

/// Toggles on a one-off thread; `done` is posted when it finishes (success or not).
pub fn set(on: bool, done: Notify, tag: usize) {
    std::thread::spawn(move || {
        // SAFETY: COM initialization for this worker thread.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let ok = manager()
            .and_then(|m| {
                if on {
                    m.StartTetheringAsync()
                } else {
                    m.StopTetheringAsync()
                }
                .ok()
            })
            .and_then(|op| op.get().ok())
            .and_then(|r| r.Status().ok())
            .is_some_and(|s| s == TetheringOperationStatus::Success);
        FAILED.store(!ok, Ordering::Relaxed);
        done.post(tag);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_plan_table() {
        assert_eq!(click_plan(Hotspot::Off, false), Click::Set(true));
        assert_eq!(click_plan(Hotspot::On, false), Click::Set(false));
        assert_eq!(click_plan(Hotspot::Busy, false), Click::Ignore);
        assert_eq!(click_plan(Hotspot::Unavailable, false), Click::OpenSettings);
        assert_eq!(
            click_plan(Hotspot::Off, true),
            Click::OpenSettings,
            "setelah gagal"
        );
        assert_eq!(click_plan(Hotspot::Busy, true), Click::Ignore);
    }

    #[test]
    fn subtitles_and_flags() {
        assert_eq!(subtitle(Hotspot::On, false), "On");
        assert_eq!(subtitle(Hotspot::Off, true), "Failed");
        assert_eq!(subtitle(Hotspot::Unavailable, true), "Unavailable");
        assert_eq!(subtitle(Hotspot::Busy, false), "Working…");
        assert_eq!(from_flags(true, false, false), Hotspot::On);
        assert_eq!(from_flags(false, true, false), Hotspot::Off);
        assert_eq!(from_flags(true, false, true), Hotspot::Busy);
        assert_eq!(from_flags(false, false, false), Hotspot::Unavailable);
    }
}
