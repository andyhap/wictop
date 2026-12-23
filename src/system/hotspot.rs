//! Mobile Hotspot lewat API resmi `NetworkOperatorTetheringManager` (profil koneksi internet).
//! Keadaan dibaca hanya saat Pusat Kontrol dibuka/menyegarkan; Start/Stop berjalan di thread
//! sekali pakai dan hasilnya dilaporkan lewat `Notify` (pola yang sama dengan Mode Pesawat).
//! Keputusan klik murni di `click_plan`.

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Networking::Connectivity::NetworkInformation;
use windows::Networking::NetworkOperators::{
    NetworkOperatorTetheringManager, TetheringOperationStatus, TetheringOperationalState,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

use super::Notify;

/// Keadaan hotspot untuk tampilan tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hotspot {
    /// Tak ada profil internet / perangkat tak mendukung.
    Unavailable,
    Off,
    On,
    /// Sedang berpindah (operasi berjalan).
    Busy,
}

/// Apa yang dilakukan klik pada tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    /// Nyalakan (`true`) atau matikan (`false`) di thread pekerja.
    Set(bool),
    /// Buka halaman Settings (tak tersedia, atau percobaan sebelumnya gagal).
    OpenSettings,
    Ignore,
}

/// Keputusan klik: `failed` = operasi terakhir gagal (klik berikutnya membuka Settings).
pub fn click_plan(state: Hotspot, failed: bool) -> Click {
    match state {
        Hotspot::Unavailable => Click::OpenSettings,
        Hotspot::Busy => Click::Ignore,
        _ if failed => Click::OpenSettings,
        Hotspot::On => Click::Set(false),
        Hotspot::Off => Click::Set(true),
    }
}

/// Teks status singkat di tile.
pub fn subtitle(state: Hotspot, failed: bool) -> &'static str {
    match state {
        Hotspot::Unavailable => "Unavailable",
        Hotspot::Busy => "Working…",
        _ if failed => "Failed",
        Hotspot::On => "On",
        Hotspot::Off => "Off",
    }
}

/// Dari (menyala, mati, berpindah) hasil bacaan sistem.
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

/// Operasi terakhir gagal? Dibaca (dan dibersihkan) saat panel menyegarkan diri.
pub fn take_failed() -> bool {
    FAILED.swap(false, Ordering::Relaxed)
}

fn manager() -> Option<NetworkOperatorTetheringManager> {
    let profile = NetworkInformation::GetInternetConnectionProfile().ok()?;
    NetworkOperatorTetheringManager::CreateFromConnectionProfile(&profile).ok()
}

/// Baca keadaan sekarang (hanya dipanggil saat panel dibuka/disegarkan).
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

/// Nyalakan/matikan di thread sekali pakai; `done` dikirim setelah selesai (berhasil atau gagal).
pub fn set(on: bool, done: Notify, tag: usize) {
    std::thread::spawn(move || {
        // SAFETY: inisialisasi COM untuk thread pekerja ini.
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
