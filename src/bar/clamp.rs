//! Jaga agar jendela biasa tidak tertinggal sebagian di bawah menu bar (puncaknya tak terjangkau).
//! Keputusan murni di `clamp_top`; pemanggilnya hanya mengumpulkan fakta jendela.

use windows::Win32::Foundation::{HWND, RECT};

/// Fakta jendela yang menentukan boleh tidaknya dipindah.
#[derive(Clone, Copy, Debug, Default)]
pub struct Flags {
    pub visible: bool,
    pub iconic: bool,
    pub zoomed: bool,
    pub caption: bool,
    pub tool_window: bool,
    pub own_process: bool,
    pub shell: bool,
    /// Sedang diseret/diubah ukurannya (GUI_INMOVESIZE).
    pub dragging: bool,
}

/// Puncak baru (koordinat layar) bila jendela perlu diturunkan ke bawah bar, selain itu `None`.
/// `mon` = rect monitor jendela, `work` = area kerjanya (bar sudah dikurangkan). Ukuran tidak berubah.
pub fn clamp_top(win: RECT, mon: RECT, work: RECT, f: Flags) -> Option<i32> {
    if !f.visible
        || f.iconic
        || f.zoomed
        || !f.caption
        || f.tool_window
        || f.own_process
        || f.shell
        || f.dragging
    {
        return None;
    }
    // Monitor tanpa bar di atas: area kerja mulai di tepi monitor.
    if work.top <= mon.top {
        return None;
    }
    // Menutup seluruh monitor = fullscreen.
    if win.left <= mon.left
        && win.top <= mon.top
        && win.right >= mon.right
        && win.bottom >= mon.bottom
    {
        return None;
    }
    // Hanya bila sebagian besar jendela ada di monitor ini (pusatnya di dalam).
    let (cx, cy) = ((win.left + win.right) / 2, (win.top + win.bottom) / 2);
    if cx < mon.left || cx >= mon.right || cy < mon.top || cy >= mon.bottom {
        return None;
    }
    (win.top < work.top).then_some(work.top)
}

/// Pembatas laju: jendela yang sama tidak dipindah lebih dari sekali per `MIN_GAP_MS`
/// (mencegah tarik-menarik dengan aplikasi yang memaksa posisinya).
pub const MIN_GAP_MS: u64 = 500;

pub fn rate_ok(last: Option<(isize, u64)>, hwnd: HWND, now: u64) -> bool {
    match last {
        Some((h, at)) => h != hwnd.0 as isize || now.saturating_sub(at) >= MIN_GAP_MS,
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l: i32, t: i32, rr: i32, b: i32) -> RECT {
        RECT {
            left: l,
            top: t,
            right: rr,
            bottom: b,
        }
    }
    const MON: RECT = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    const WORK: RECT = RECT {
        left: 0,
        top: 24,
        right: 1920,
        bottom: 1040,
    };
    fn ok() -> Flags {
        Flags {
            visible: true,
            caption: true,
            ..Default::default()
        }
    }

    #[test]
    fn decision_table() {
        let w = |t| r(563, t, 2068, t + 775);
        assert_eq!(clamp_top(r(100, 100, 900, 700), MON, WORK, ok()), None);
        assert_eq!(clamp_top(r(100, 24, 900, 700), MON, WORK, ok()), None);
        assert_eq!(clamp_top(w(-39), MON, WORK, ok()), Some(24));
        assert_eq!(clamp_top(r(100, 10, 900, 700), MON, WORK, ok()), Some(24));
        assert_eq!(clamp_top(r(100, 0, 900, 700), MON, WORK, ok()), Some(24));
    }

    #[test]
    fn excluded_windows() {
        let win = r(100, -30, 900, 700);
        let cases = [
            Flags {
                zoomed: true,
                ..ok()
            },
            Flags {
                iconic: true,
                ..ok()
            },
            Flags {
                visible: false,
                ..ok()
            },
            Flags {
                caption: false,
                ..ok()
            },
            Flags {
                tool_window: true,
                ..ok()
            },
            Flags {
                own_process: true,
                ..ok()
            },
            Flags {
                shell: true,
                ..ok()
            },
            Flags {
                dragging: true,
                ..ok()
            },
        ];
        for f in cases {
            assert_eq!(clamp_top(win, MON, WORK, f), None, "{f:?}");
        }
        assert_eq!(clamp_top(win, MON, WORK, ok()), Some(24));
    }

    #[test]
    fn fullscreen_and_monitor_without_bar() {
        assert_eq!(clamp_top(r(0, 0, 1920, 1080), MON, WORK, ok()), None);
        assert_eq!(clamp_top(r(-8, -8, 1928, 1088), MON, WORK, ok()), None);
        let bare = r(0, 0, 1920, 1040);
        assert_eq!(clamp_top(r(100, -30, 900, 700), MON, bare, ok()), None);
    }

    #[test]
    fn centre_rule_for_windows_half_off_monitor() {
        // Pusat di dalam monitor: dikoreksi.
        assert_eq!(
            clamp_top(r(1500, -20, 2300, 600), MON, WORK, ok()),
            Some(24)
        );
        // Pusat di monitor sebelah kanan: dibiarkan.
        assert_eq!(clamp_top(r(1800, -20, 3000, 600), MON, WORK, ok()), None);
        // Pusat di atas monitor (monitor lain di atas): dibiarkan.
        assert_eq!(clamp_top(r(100, -900, 900, -10), MON, WORK, ok()), None);
    }

    #[test]
    fn rate_limit_per_window() {
        let a = HWND(std::ptr::without_provenance_mut(1));
        let b = HWND(std::ptr::without_provenance_mut(2));
        const A: isize = 1;
        assert!(rate_ok(None, a, 0));
        assert!(!rate_ok(Some((A, 1000)), a, 1400));
        assert!(rate_ok(Some((A, 1000)), a, 1500));
        assert!(rate_ok(Some((A, 1000)), b, 1100));
    }
}
