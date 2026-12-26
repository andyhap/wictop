//! When the UI may animate or poll. While the session is locked or disconnected (RDP/console) or the display
//! is off, the stats timer, equalizer, pill animation and frame clock pause; on return they restart and
//! everything is redrawn once in full. State lives in atomics so it can be read from anywhere.

use std::sync::atomic::{AtomicBool, Ordering};

static LOCKED: AtomicBool = AtomicBool::new(false);
static DISCONNECTED: AtomicBool = AtomicBool::new(false);
static DISPLAY_OFF: AtomicBool = AtomicBool::new(false);

// wParam values of WM_WTSSESSION_CHANGE.
const CONSOLE_CONNECT: u32 = 1;
const CONSOLE_DISCONNECT: u32 = 2;
const REMOTE_CONNECT: u32 = 3;
const REMOTE_DISCONNECT: u32 = 4;
const SESSION_LOCK: u32 = 7;
const SESSION_UNLOCK: u32 = 8;

/// Lock/disconnect flags after a `WM_WTSSESSION_CHANGE` event; `None` = event not relevant.
pub fn session_flags(event: u32, locked: bool, disconnected: bool) -> Option<(bool, bool)> {
    match event {
        SESSION_LOCK => Some((true, disconnected)),
        SESSION_UNLOCK => Some((false, disconnected)),
        CONSOLE_DISCONNECT | REMOTE_DISCONNECT => Some((locked, true)),
        CONSOLE_CONNECT | REMOTE_CONNECT => Some((locked, false)),
        _ => None,
    }
}

/// GUID_CONSOLE_DISPLAY_STATE values: 0 off, 1 on, 2 dimmed. Only "off" pauses.
pub fn display_is_off(value: u32) -> bool {
    value == 0
}

/// Fullscreen and a hidden bar are handled by the pill/bar themselves (they don't draw); they are passed in
/// here so all the rules sit in one place.
pub fn may_animate(locked: bool, disconnected: bool, display_off: bool) -> bool {
    !(locked || disconnected || display_off)
}

/// Paused because locked, disconnected, or the display is off?
pub fn paused() -> bool {
    !may_animate(
        LOCKED.load(Ordering::Relaxed),
        DISCONNECTED.load(Ordering::Relaxed),
        DISPLAY_OFF.load(Ordering::Relaxed),
    )
}

/// Apply a session event. true if `paused()` changed.
pub fn session_event(event: u32) -> bool {
    let before = paused();
    if let Some((locked, disconnected)) = session_flags(
        event,
        LOCKED.load(Ordering::Relaxed),
        DISCONNECTED.load(Ordering::Relaxed),
    ) {
        LOCKED.store(locked, Ordering::Relaxed);
        DISCONNECTED.store(disconnected, Ordering::Relaxed);
    }
    paused() != before
}

/// Apply a display state change. true if `paused()` changed.
pub fn display_event(value: u32) -> bool {
    let before = paused();
    DISPLAY_OFF.store(display_is_off(value), Ordering::Relaxed);
    paused() != before
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_unlock_and_disconnect_track_independently() {
        assert_eq!(
            session_flags(SESSION_LOCK, false, false),
            Some((true, false))
        );
        assert_eq!(
            session_flags(SESSION_UNLOCK, true, false),
            Some((false, false))
        );
        assert_eq!(
            session_flags(REMOTE_DISCONNECT, false, false),
            Some((false, true))
        );
        // Reconnecting does not unlock a session that is still locked.
        assert_eq!(
            session_flags(REMOTE_CONNECT, true, true),
            Some((true, false))
        );
        assert_eq!(session_flags(5, false, false), None);
    }

    #[test]
    fn animation_runs_only_when_nothing_pauses_it() {
        assert!(may_animate(false, false, false));
        assert!(!may_animate(true, false, false));
        assert!(!may_animate(false, true, false));
        assert!(!may_animate(false, false, true));
        assert!(display_is_off(0));
        assert!(!display_is_off(1));
        assert!(!display_is_off(2));
    }
}
