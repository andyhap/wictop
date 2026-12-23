//! Kapan UI boleh beranimasi/polling. Saat sesi terkunci, terputus (RDP/konsol) atau layar mati,
//! timer stats, equalizer, animasi pill dan frame clock dijeda; saat kembali dinyalakan lagi dan
//! digambar ulang penuh sekali. Status disimpan di atomic supaya bisa dibaca dari mana saja.

use std::sync::atomic::{AtomicBool, Ordering};

static LOCKED: AtomicBool = AtomicBool::new(false);
static DISCONNECTED: AtomicBool = AtomicBool::new(false);
static DISPLAY_OFF: AtomicBool = AtomicBool::new(false);

// Nilai wParam WM_WTSSESSION_CHANGE.
const CONSOLE_CONNECT: u32 = 1;
const CONSOLE_DISCONNECT: u32 = 2;
const REMOTE_CONNECT: u32 = 3;
const REMOTE_DISCONNECT: u32 = 4;
const SESSION_LOCK: u32 = 7;
const SESSION_UNLOCK: u32 = 8;

/// Kunci sesi / putus sambungan setelah event `WM_WTSSESSION_CHANGE`; `None` = event tak relevan.
pub fn session_flags(event: u32, locked: bool, disconnected: bool) -> Option<(bool, bool)> {
    match event {
        SESSION_LOCK => Some((true, disconnected)),
        SESSION_UNLOCK => Some((false, disconnected)),
        CONSOLE_DISCONNECT | REMOTE_DISCONNECT => Some((locked, true)),
        CONSOLE_CONNECT | REMOTE_CONNECT => Some((locked, false)),
        _ => None,
    }
}

/// Nilai GUID_CONSOLE_DISPLAY_STATE: 0 mati, 1 menyala, 2 redup. Hanya "mati" yang menjeda.
pub fn display_is_off(value: u32) -> bool {
    value == 0
}

/// Pure: animasi/polling boleh berjalan? Fullscreen dan bar tersembunyi sudah ditangani pill/bar
/// sendiri (tidak menggambar), dilaporkan di sini supaya aturan terkumpul di satu tempat.
pub fn may_animate(locked: bool, disconnected: bool, display_off: bool) -> bool {
    !(locked || disconnected || display_off)
}

/// Sedang dijeda (terkunci, terputus, atau layar mati)?
pub fn paused() -> bool {
    !may_animate(
        LOCKED.load(Ordering::Relaxed),
        DISCONNECTED.load(Ordering::Relaxed),
        DISPLAY_OFF.load(Ordering::Relaxed),
    )
}

/// Terapkan event sesi. true bila status `paused()` berubah.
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

/// Terapkan perubahan status layar. true bila status `paused()` berubah.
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
        // Sambung ulang tidak membuka kunci yang masih terkunci.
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
