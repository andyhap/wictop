//! Rekonsiliasi status fullscreen. Pemberitahuan AppBar (ABN_FULLSCREENAPP) bisa hilang atau
//! terlambat (overlay screenshot, game dengan anti-cheat, Explorer restart), sehingga notch
//! tersangkut tersembunyi. Keputusan "benar-benar fullscreen" diambil dari keadaan nyata
//! (`SHQueryUserNotificationState` + jendela latar depan), bukan dari pemberitahuan saja.

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_ACCEPTS_NOTIFICATIONS, QUNS_APP, QUNS_BUSY,
    QUNS_NOT_PRESENT, QUNS_PRESENTATION_MODE, QUNS_QUIET_TIME, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowRect, IsIconic,
};

/// Selang rekonsiliasi saat flag fullscreen menyala.
pub const RECONCILE_MS: u32 = 2000;
/// Berapa bacaan "bukan fullscreen" berturut-turut sebelum flag dilepas (meredam balapan fokus
/// sesaat setelah ABN true).
pub const CLEAR_AFTER: u8 = 2;

/// Status notifikasi pengguna dari shell (nilai yang relevan saja).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quns {
    Busy,
    D3d,
    Presentation,
    Accepts,
    Other,
}

/// Fakta tentang jendela latar depan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Foreground {
    /// Ada jendela, bukan shell/desktop/milik sendiri, tidak diminimalkan, dan menutup penuh
    /// monitor bar.
    pub covers_monitor: bool,
}

/// Keputusan murni: apakah sekarang benar-benar ada aplikasi fullscreen?
///
/// - Presentation: pilihan eksplisit pengguna, dipercaya tanpa melihat jendela.
/// - Busy / D3D fullscreen: shell menganggap ada aplikasi fullscreen, tetapi BUSY juga bisa
///   tertinggal setelah aplikasinya kehilangan fokus atau selesai; karena itu hanya dipercaya
///   bila jendela latar depan memang menutup monitor.
/// - Accepts / QuietTime / NotPresent / App: bukan fullscreen.
/// - Query gagal (`None`): andalkan geometri jendela.
pub fn decide(quns: Option<Quns>, fg: Foreground) -> bool {
    match quns {
        Some(Quns::Presentation) => true,
        Some(Quns::Busy | Quns::D3d) | None => fg.covers_monitor,
        Some(Quns::Accepts | Quns::Other) => false,
    }
}

/// Jendela dengan rect `win` menutup penuh monitor `mon`, dan layak dihitung sebagai aplikasi.
pub fn covers(win: RECT, mon: RECT, minimized: bool, shell_or_own: bool) -> bool {
    !minimized
        && !shell_or_own
        && win.left <= mon.left
        && win.top <= mon.top
        && win.right >= mon.right
        && win.bottom >= mon.bottom
}

/// Penghitung hysteresis: melepas flag hanya setelah `CLEAR_AFTER` bacaan negatif berturut-turut.
#[derive(Default, Debug)]
pub struct Votes(u8);

impl Votes {
    /// Catat satu bacaan; true bila flag harus dilepas sekarang.
    pub fn observe(&mut self, fullscreen: bool) -> bool {
        if fullscreen {
            self.0 = 0;
            return false;
        }
        self.0 = self.0.saturating_add(1);
        self.0 >= CLEAR_AFTER
    }

    pub fn reset(&mut self) {
        self.0 = 0;
    }
}

fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    // SAFETY: buffer lokal.
    let n = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

fn query() -> Option<Quns> {
    // SAFETY: tanpa argumen; hasil hanya dibaca.
    let s = unsafe { SHQueryUserNotificationState() }.ok()?;
    Some(match s {
        x if x == QUNS_BUSY => Quns::Busy,
        x if x == QUNS_RUNNING_D3D_FULL_SCREEN => Quns::D3d,
        x if x == QUNS_PRESENTATION_MODE => Quns::Presentation,
        x if x == QUNS_ACCEPTS_NOTIFICATIONS => Quns::Accepts,
        x if x == QUNS_NOT_PRESENT || x == QUNS_QUIET_TIME || x == QUNS_APP => Quns::Other,
        _ => Quns::Other,
    })
}

fn foreground(own: &[HWND]) -> Foreground {
    // SAFETY: hanya membaca jendela latar depan dan monitor utama.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() || own.contains(&hwnd) {
            return Foreground {
                covers_monitor: false,
            };
        }
        let mut win = RECT::default();
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mon = MonitorFromPoint(Default::default(), MONITOR_DEFAULTTOPRIMARY);
        if GetWindowRect(hwnd, &mut win).is_err() || !GetMonitorInfoW(mon, &mut info).as_bool() {
            return Foreground {
                covers_monitor: false,
            };
        }
        let class = class_of(hwnd);
        let shell = [
            "Progman",
            "WorkerW",
            "Shell_TrayWnd",
            "Shell_SecondaryTrayWnd",
        ]
        .contains(&class.as_str());
        Foreground {
            covers_monitor: covers(win, info.rcMonitor, IsIconic(hwnd).as_bool(), shell),
        }
    }
}

/// Bacaan nyata saat ini; `own` = jendela milik wictop yang tidak boleh dihitung.
pub fn is_fullscreen_now(own: &[HWND]) -> bool {
    decide(query(), foreground(own))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FG: Foreground = Foreground {
        covers_monitor: true,
    };
    const NOFG: Foreground = Foreground {
        covers_monitor: false,
    };

    #[test]
    fn decision_table() {
        let cases = [
            (Some(Quns::Presentation), NOFG, true),
            (Some(Quns::Presentation), FG, true),
            (Some(Quns::Busy), FG, true),
            (Some(Quns::Busy), NOFG, false),
            (Some(Quns::D3d), FG, true),
            (Some(Quns::D3d), NOFG, false),
            (Some(Quns::Accepts), FG, false),
            (Some(Quns::Accepts), NOFG, false),
            (Some(Quns::Other), FG, false),
            (Some(Quns::Other), NOFG, false),
            (None, FG, true),
            (None, NOFG, false),
        ];
        for (q, fg, want) in cases {
            assert_eq!(decide(q, fg), want, "{q:?} {fg:?}");
        }
    }

    fn r(l: i32, t: i32, rr: i32, b: i32) -> RECT {
        RECT {
            left: l,
            top: t,
            right: rr,
            bottom: b,
        }
    }

    #[test]
    fn covers_rules() {
        let mon = r(0, 0, 1920, 1080);
        assert!(covers(r(0, 0, 1920, 1080), mon, false, false));
        assert!(covers(r(-8, -8, 1928, 1088), mon, false, false));
        assert!(
            !covers(r(0, 0, 1920, 1040), mon, false, false),
            "kurang dari penuh"
        );
        assert!(
            !covers(r(0, 0, 1920, 1080), mon, true, false),
            "diminimalkan"
        );
        assert!(
            !covers(r(0, 0, 1920, 1080), mon, false, true),
            "desktop/shell/milik sendiri"
        );
    }

    #[test]
    fn votes_need_consecutive_negatives() {
        let mut v = Votes::default();
        assert!(!v.observe(false));
        assert!(!v.observe(true), "bacaan positif mengulang hitungan");
        assert!(!v.observe(false));
        assert!(v.observe(false));
        v.reset();
        assert!(!v.observe(false));
    }
}
