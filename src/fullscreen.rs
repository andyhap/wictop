//! Fullscreen state reconciliation. AppBar notifications (ABN_FULLSCREENAPP) can be lost or late (screenshot
//! overlays, games with anti-cheat, Explorer restarts), which leaves the notch stuck hidden. "Really
//! fullscreen" is decided from actual state (`SHQueryUserNotificationState` + the foreground window), not
//! from the notification alone.

use windows::Win32::Foundation::{CloseHandle, HWND, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_ACCEPTS_NOTIFICATIONS, QUNS_APP, QUNS_BUSY,
    QUNS_NOT_PRESENT, QUNS_PRESENTATION_MODE, QUNS_QUIET_TIME, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindow, GetWindowLongW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, GWL_EXSTYLE, GWL_STYLE,
    GW_HWNDPREV, WS_CAPTION, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

/// Reconciliation interval while the fullscreen flag is on.
pub const RECONCILE_MS: u32 = 2000;
/// Consecutive "not fullscreen" readings before the flag is released (absorbs a brief focus race right
/// after ABN true).
pub const CLEAR_AFTER: u8 = 2;

/// The shell's user notification state (relevant values only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quns {
    Busy,
    D3d,
    Presentation,
    Accepts,
    Other,
}

/// Facts about the foreground window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Foreground {
    /// A window that isn't shell/desktop/ours, isn't minimized, and fully covers the bar's monitor.
    pub covers_monitor: bool,
}

/// Pure decision: is there really a fullscreen app right now?
///
/// - Presentation: an explicit user choice, trusted without looking at windows.
/// - Busy / D3D fullscreen: the shell thinks an app is fullscreen, but BUSY can linger after that app loses
///   focus or exits, so it is trusted only if the foreground window actually covers the monitor.
/// - Accepts / QuietTime / NotPresent / App: not fullscreen.
/// - Query failed (`None`): rely on window geometry.
pub fn decide(quns: Option<Quns>, fg: Foreground) -> bool {
    match quns {
        Some(Quns::Presentation) => true,
        Some(Quns::Busy | Quns::D3d) | None => fg.covers_monitor,
        Some(Quns::Accepts | Quns::Other) => false,
    }
}

/// Window rect `win` fully covers monitor `mon` and qualifies as an application.
pub fn covers(win: RECT, mon: RECT, minimized: bool, shell_or_own: bool) -> bool {
    !minimized
        && !shell_or_own
        && win.left <= mon.left
        && win.top <= mon.top
        && win.right >= mon.right
        && win.bottom >= mon.bottom
}

/// Hysteresis counter: releases the flag only after `CLEAR_AFTER` consecutive negative readings.
#[derive(Default, Debug)]
pub struct Votes(u8);

impl Votes {
    /// Record one reading; true if the flag should be released now.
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
    // SAFETY: local buffer.
    let n = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

fn query() -> Option<Quns> {
    // SAFETY: no arguments; the result is only read.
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

const SHELL_CLASSES: [&str; 4] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
];

fn primary_rect() -> Option<RECT> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: local struct.
    unsafe {
        let mon = MonitorFromPoint(Default::default(), MONITOR_DEFAULTTOPRIMARY);
        GetMonitorInfoW(mon, &mut info)
            .as_bool()
            .then_some(info.rcMonitor)
    }
}

/// The foreground window if it covers the primary monitor (and qualifies).
fn foreground(own: &[HWND]) -> (Foreground, Option<HWND>) {
    match primary_rect() {
        Some(mon) => foreground_on(mon, own),
        None => (
            Foreground {
                covers_monitor: false,
            },
            None,
        ),
    }
}

/// The foreground window if it covers monitor `mon` (and qualifies).
fn foreground_on(mon: RECT, own: &[HWND]) -> (Foreground, Option<HWND>) {
    let none = (
        Foreground {
            covers_monitor: false,
        },
        None,
    );
    // SAFETY: only reads the foreground window and primary monitor.
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut win = RECT::default();
        if hwnd.is_invalid() || own.contains(&hwnd) || GetWindowRect(hwnd, &mut win).is_err() {
            return none;
        }
        let shell = SHELL_CLASSES.contains(&class_of(hwnd).as_str());
        if covers(win, mon, IsIconic(hwnd).as_bool(), shell) {
            (
                Foreground {
                    covers_monitor: true,
                },
                Some(hwnd),
            )
        } else {
            none
        }
    }
}

/// Facts about one tracked fullscreen window.
#[derive(Clone, Copy, Debug)]
pub struct WindowFacts {
    /// Still exists and is visible.
    pub alive: bool,
    pub iconic: bool,
    pub cloaked: bool,
    pub rect: RECT,
}

/// One window above the fullscreen window in z-order.
#[derive(Clone, Copy, Debug)]
pub struct Above {
    /// Area of its intersection with the primary monitor (square px).
    pub area: i64,
    /// Overlay/tool window/shell/wictop's own: not counted as a cover.
    pub ignorable: bool,
}

/// Is the tracked window still really fullscreen on the primary monitor? Independent of the foreground
/// window: focus moving to another monitor doesn't release it. Covered means another window (not an
/// overlay) above it covers >= 90% of the monitor area.
pub fn still_fullscreen(w: WindowFacts, mon: RECT, above: &[Above]) -> bool {
    if !w.alive || w.iconic || w.cloaked || !covers(w.rect, mon, false, false) {
        return false;
    }
    let mon_area = i64::from(mon.right - mon.left) * i64::from(mon.bottom - mon.top);
    !above
        .iter()
        .any(|a| !a.ignorable && a.area * 10 >= mon_area * 9)
}

/// ABN(false) is accepted unless the tracked fullscreen window is still really fullscreen.
pub fn accept_abn_false(tracked: bool, still: bool) -> bool {
    !(tracked && still)
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut v = 0u32;
    // SAFETY: local buffer the size of the attribute.
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut v as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
        .is_ok()
            && v != 0
    }
}

fn rect_of(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    // SAFETY: local struct; failure = empty rect (covers nothing).
    unsafe {
        let _ = GetWindowRect(hwnd, &mut r);
    }
    r
}

/// Live reading for the tracked fullscreen window. `own` = wictop's windows.
pub fn still_fullscreen_now(hwnd: HWND, own: &[HWND]) -> bool {
    match primary_rect() {
        Some(mon) => still_fullscreen_on(hwnd, mon, own),
        None => false,
    }
}

/// Live reading for the tracked fullscreen window on monitor `mon`.
pub fn still_fullscreen_on(hwnd: HWND, mon: RECT, own: &[HWND]) -> bool {
    // SAFETY: only reads windows and z-order.
    unsafe {
        let facts = WindowFacts {
            alive: IsWindow(Some(hwnd)).as_bool() && IsWindowVisible(hwnd).as_bool(),
            iconic: IsIconic(hwnd).as_bool(),
            cloaked: is_cloaked(hwnd),
            rect: rect_of(hwnd),
        };
        if !facts.alive || facts.iconic || facts.cloaked {
            return false;
        }
        let me = std::process::id();
        let mut above = Vec::new();
        let mut cur = GetWindow(hwnd, GW_HWNDPREV).ok();
        for _ in 0..300 {
            let Some(w) = cur else { break };
            cur = GetWindow(w, GW_HWNDPREV).ok();
            if !IsWindowVisible(w).as_bool() || IsIconic(w).as_bool() || is_cloaked(w) {
                continue;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(w, Some(&mut pid));
            let ex = GetWindowLongW(w, GWL_EXSTYLE) as u32;
            let r = rect_of(w);
            let (iw, ih) = (
                i64::from((r.right.min(mon.right) - r.left.max(mon.left)).max(0)),
                i64::from((r.bottom.min(mon.bottom) - r.top.max(mon.top)).max(0)),
            );
            above.push(Above {
                area: iw * ih,
                ignorable: pid == me
                    || own.contains(&w)
                    || ex & (WS_EX_TRANSPARENT.0 | WS_EX_TOOLWINDOW.0) != 0
                    || SHELL_CLASSES.contains(&class_of(w).as_str()),
            });
        }
        still_fullscreen(facts, mon, &above)
    }
}

/// Result of one step of the ABN(true) gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Confirmed: apply fullscreen.
    Apply,
    /// Not confirmed yet: recheck after this many ms.
    Wait(u32),
    /// Every check failed or was cancelled: discard.
    Drop,
}

/// Gate for ABN(true): the shell sometimes reports false fullscreen (e.g. a Tauri window on a second
/// monitor), so a raw "true" isn't applied until actual state confirms it. If it doesn't match yet (race:
/// the foreground hasn't switched), recheck a few times with a one-shot timer. The gate never yields
/// `Apply` without confirmation.
#[derive(Default, Debug)]
pub struct Gate {
    next: Option<usize>,
}

impl Gate {
    /// Recheck delays after an unconfirmed ABN(true).
    pub const DELAYS_MS: [u32; 4] = [100, 250, 500, 1000];

    #[cfg(test)]
    pub fn pending(&self) -> bool {
        self.next.is_some()
    }

    /// ABN(true) arrived; `confirmed` = the live decision right now.
    pub fn on_abn_true(&mut self, confirmed: bool) -> Step {
        if confirmed {
            self.next = None;
            return Step::Apply;
        }
        self.next = Some(1);
        Step::Wait(Self::DELAYS_MS[0])
    }

    /// The recheck timer fired.
    pub fn on_timer(&mut self, confirmed: bool) -> Step {
        let Some(i) = self.next else {
            return Step::Drop;
        };
        if confirmed {
            self.next = None;
            return Step::Apply;
        }
        match Self::DELAYS_MS.get(i) {
            Some(&ms) => {
                self.next = Some(i + 1);
                Step::Wait(ms)
            }
            None => {
                self.next = None;
                Step::Drop
            }
        }
    }

    /// ABN(false), or the state is already applied: drop what is pending.
    pub fn cancel(&mut self) {
        self.next = None;
    }
}

/// A live reading of the current state.
pub struct Probe {
    pub fullscreen: bool,
    /// Foreground window covering the primary monitor (if any), to track once confirmed.
    pub window: Option<HWND>,
}

/// Live reading now; `own` = wictop's windows, which must not count.
pub fn probe(own: &[HWND]) -> Probe {
    let (fg, window) = foreground(own);
    Probe {
        fullscreen: decide(query(), fg),
        window,
    }
}

/// A window without a title bar exactly the size of the monitor = fullscreen, whatever the shell says
/// (web fullscreen in a WebView, borderless games). Maximized windows don't match: their rect extends past
/// the monitor edges (hidden frame) or stops at the taskbar.
pub fn exact_borderless(win: RECT, mon: RECT, style: u32) -> bool {
    win == mon && style & WS_CAPTION.0 != WS_CAPTION.0
}

/// The fullscreen window on monitor `mon` right now, if any. Primary monitor rule (`decide`): the foreground
/// window fully covers it and the shell doesn't report "Accepts"; plus `exact_borderless`.
/// Cheap: the shell is queried only if the foreground window covers the monitor.
pub fn fullscreen_window_on(mon: RECT, own: &[HWND]) -> Option<HWND> {
    let (fg, window) = foreground_on(mon, own);
    let window = window.filter(|_| fg.covers_monitor)?;
    if decide(query(), fg) {
        return Some(window);
    }
    // SAFETY: only reads the window style.
    let style = unsafe { GetWindowLongW(window, GWL_STYLE) } as u32;
    exact_borderless(rect_of(window), mon, style).then_some(window)
}

/// Does the current foreground window fully cover the primary monitor? A cheap read (no shell query) for
/// polling: notification state is queried only if this is true.
pub fn foreground_covers_monitor(own: &[HWND]) -> bool {
    foreground(own).0.covers_monitor
}

/// Is the current foreground window one of wictop's own?
pub fn foreground_is_own(own: &[HWND]) -> bool {
    // SAFETY: only reads the foreground window.
    own.contains(&unsafe { GetForegroundWindow() })
}

/// Outcome of the foreground path while the flag is off.
pub enum Enter {
    /// `decide` is true: apply now.
    Apply(Probe),
    /// The foreground window covers the monitor but the shell hasn't marked it yet (notification state lags
    /// focus changes by tens of ms): recheck through `Gate`.
    Settle(Probe),
    /// Not a candidate, or no probe needed.
    Ignore,
}

/// Foreground path for while the flag is OFF: a game that shows its window first and takes focus more than
/// ten seconds later has already passed the ABN(true) gate. When the foreground window changes, `probe` is
/// called (only if the flag is off and the foreground isn't ours). The condition to apply is the same as the
/// gate's (`decide`), not relaxed. If the foreground covers the monitor but `decide` isn't true yet, the
/// result is `Settle`: the shell state changes only about 80 ms after the focus change (measured on Silver
/// Palace), so a single reading at the event is too early. A flag already on is handled by reconciliation
/// and ABN(false).
pub fn enter_on_foreground(flag_on: bool, fg_is_own: bool, probe: impl FnOnce() -> Probe) -> Enter {
    if flag_on || fg_is_own {
        return Enter::Ignore;
    }
    let p = probe();
    if p.fullscreen {
        Enter::Apply(p)
    } else if p.window.is_some() {
        Enter::Settle(p)
    } else {
        Enter::Ignore
    }
}

/// Exe name (lowercase) owning the window, or empty if unreadable.
fn exe_name_of(hwnd: HWND) -> String {
    // SAFETY: only reads the window's pid, then the process image name (limited query right).
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            h,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(h);
        if !ok {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit(['\\', '/'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
    }
}

/// Pure: is (class, exe) the shell's Start/Search UI? Measured on Windows 11: Start =
/// `StartMenuExperienceHost.exe`, Search/new Start = `SearchHost.exe`, both class
/// `Windows.UI.Core.CoreWindow`. Toasts (`ShellExperienceHost`) and the touch keyboard (`TextInputHost`)
/// share that class but aren't Start, so the exe is checked too.
pub fn is_start_ui_parts(class: &str, exe_lower: &str) -> bool {
    class == "Windows.UI.Core.CoreWindow"
        && matches!(exe_lower, "startmenuexperiencehost.exe" | "searchhost.exe")
}

/// Is the current foreground window the Start/Search menu (Windows key pressed)?
pub fn foreground_is_start_ui() -> bool {
    // SAFETY: only reads the foreground window.
    let h = unsafe { GetForegroundWindow() };
    if h.is_invalid() {
        return false;
    }
    let class = class_of(h);
    class == "Windows.UI.Core.CoreWindow" && is_start_ui_parts(&class, &exe_name_of(h))
}

/// Reading for reconciliation: the tracked window if there is one, otherwise the old decision.
pub fn is_fullscreen_now(tracked: Option<HWND>, own: &[HWND]) -> bool {
    match tracked {
        Some(w) => still_fullscreen_now(w, own),
        None => probe(own).fullscreen,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_borderless_window_counts_but_maximized_does_not() {
        let mon = RECT {
            left: 1920,
            top: 0,
            right: 3840,
            bottom: 1080,
        };
        let popup = 0x8000_0000u32; // WS_POPUP
        assert!(exact_borderless(mon, mon, popup));
        // Maximized: the 8 px frame extends past the edges, and it has a title bar.
        let maxed = RECT {
            left: 1912,
            top: -8,
            right: 3848,
            bottom: 1088,
        };
        assert!(!exact_borderless(maxed, mon, WS_CAPTION.0));
        assert!(!exact_borderless(maxed, mon, popup));
        // Monitor-sized but still titled (an ordinary window dragged to fit): no.
        assert!(!exact_borderless(mon, mon, WS_CAPTION.0));
    }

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

    const MON: RECT = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };

    fn facts(rect: RECT) -> WindowFacts {
        WindowFacts {
            alive: true,
            iconic: false,
            cloaked: false,
            rect,
        }
    }

    #[test]
    fn still_fullscreen_table() {
        let full = r(0, 0, 1920, 1080);
        let maxed = Above {
            area: 1920 * 1040,
            ignorable: false,
        };
        let small = Above {
            area: 400 * 600,
            ignorable: false,
        };
        let overlay = Above {
            area: 1920 * 1080,
            ignorable: true,
        };
        assert!(still_fullscreen(facts(full), MON, &[]));
        assert!(
            still_fullscreen(facts(full), MON, &[small]),
            "jendela kecil di atas"
        );
        assert!(
            still_fullscreen(facts(full), MON, &[overlay]),
            "overlay diabaikan"
        );
        assert!(
            !still_fullscreen(facts(full), MON, &[maxed]),
            "tertutup maximize"
        );
        assert!(!still_fullscreen(facts(full), MON, &[small, maxed]));
        let mut w = facts(full);
        w.alive = false;
        assert!(!still_fullscreen(w, MON, &[]), "hilang");
        let mut w = facts(full);
        w.iconic = true;
        assert!(!still_fullscreen(w, MON, &[]));
        let mut w = facts(full);
        w.cloaked = true;
        assert!(!still_fullscreen(w, MON, &[]));
        assert!(
            !still_fullscreen(facts(r(0, 0, 1920, 1040)), MON, &[]),
            "tak menutup"
        );
    }

    #[test]
    fn abn_false_ignored_only_while_tracked_window_is_still_fullscreen() {
        assert!(!accept_abn_false(true, true));
        assert!(
            accept_abn_false(true, false),
            "jendela hilang/tertutup/keluar fullscreen"
        );
        assert!(
            accept_abn_false(false, true),
            "tanpa jendela dilacak: logika lama"
        );
        assert!(accept_abn_false(false, false));
    }

    /// Focus moving to another monitor: the fullscreen window still covers, no negative readings.
    /// A legitimate release (covered by a maximized window) still goes through two-reading hysteresis.
    #[test]
    fn focus_on_other_monitor_keeps_flag_but_real_exit_releases() {
        let full = facts(r(0, 0, 1920, 1080));
        let mut v = Votes::default();
        for _ in 0..5 {
            assert!(!v.observe(still_fullscreen(full, MON, &[])));
        }
        let maxed = [Above {
            area: 1920 * 1080,
            ignorable: false,
        }];
        assert!(!v.observe(still_fullscreen(full, MON, &maxed)));
        assert!(v.observe(still_fullscreen(full, MON, &maxed)));
    }

    #[test]
    fn abn_true_acceptance_table() {
        let cases = [
            (Some(Quns::Busy), NOFG, false),
            (Some(Quns::Busy), FG, true),
            (Some(Quns::D3d), FG, true),
            (Some(Quns::D3d), NOFG, false),
            (Some(Quns::Presentation), NOFG, true),
            (Some(Quns::Accepts), FG, false),
            (Some(Quns::Other), FG, false),
        ];
        for (q, fg, want) in cases {
            assert_eq!(decide(q, fg), want, "{q:?} {fg:?}");
        }
    }

    fn probe_of(q: Option<Quns>, fg: Foreground) -> Probe {
        Probe {
            fullscreen: decide(q, fg),
            window: fg.covers_monitor.then(HWND::default),
        }
    }

    /// Flag off + foreground changed: apply only if `decide` is true; the probe isn't called when not needed.
    #[test]
    fn foreground_entry_table() {
        // (flag on, foreground is ours, quns, fg, expected apply, window carried along)
        let cases = [
            (false, false, Some(Quns::Busy), FG, true, true),
            (false, false, Some(Quns::D3d), FG, true, true),
            (false, false, Some(Quns::Busy), NOFG, false, false),
            (false, false, Some(Quns::Accepts), FG, false, false),
            (false, false, Some(Quns::Other), FG, false, false),
            (false, false, Some(Quns::Presentation), NOFG, true, false),
            (false, false, None, FG, true, true),
            (false, false, None, NOFG, false, false),
            (true, false, Some(Quns::Busy), FG, false, false),
            (false, true, Some(Quns::Busy), FG, false, false),
            (false, true, Some(Quns::Presentation), NOFG, false, false),
        ];
        for (on, own, q, fg, want, has_win) in cases {
            let mut probed = false;
            let got = enter_on_foreground(on, own, || {
                probed = true;
                probe_of(q, fg)
            });
            let ctx = format!("on={on} own={own} {q:?} {fg:?}");
            assert_eq!(matches!(got, Enter::Apply(_)), want, "{ctx}");
            if let Enter::Apply(p) = got {
                assert_eq!(p.window.is_some(), has_win, "{ctx}");
            }
            assert_eq!(probed, !on && !own, "probe hanya bila perlu: {ctx}");
        }
    }

    /// Measured: when focus moves to a game, the shell state is still "Other" for ~80 ms. A window covering
    /// the monitor but not yet decided must go to `Settle` (rechecked), not be discarded.
    #[test]
    fn covering_window_with_stale_status_settles() {
        for q in [Some(Quns::Other), Some(Quns::Accepts)] {
            let got = enter_on_foreground(false, false, || probe_of(q, FG));
            assert!(matches!(got, Enter::Settle(_)), "{q:?}");
        }
        // Doesn't cover the monitor (e.g. an ordinary window): no recheck.
        let got = enter_on_foreground(false, false, || probe_of(Some(Quns::Other), NOFG));
        assert!(matches!(got, Enter::Ignore));
        // Flag already on / foreground is ours: no probe at all.
        let got = enter_on_foreground(true, false, || unreachable!());
        assert!(matches!(got, Enter::Ignore));
        let got = enter_on_foreground(false, true, || unreachable!());
        assert!(matches!(got, Enter::Ignore));
    }

    #[test]
    fn start_ui_is_recognised_by_class_and_exe() {
        let core = "Windows.UI.Core.CoreWindow";
        assert!(is_start_ui_parts(core, "searchhost.exe"));
        assert!(is_start_ui_parts(core, "startmenuexperiencehost.exe"));
        // Toast and touch keyboard: same class, not Start.
        assert!(!is_start_ui_parts(core, "shellexperiencehost.exe"));
        assert!(!is_start_ui_parts(core, "textinputhost.exe"));
        // Games and the task switcher (Alt+Tab / Win+Tab) don't bring up the bar.
        assert!(!is_start_ui_parts(
            "UnrealWindow",
            "silverpalaceclient-win64-shipping.exe"
        ));
        assert!(!is_start_ui_parts(
            "XamlExplorerHostIslandWindow",
            "explorer.exe"
        ));
        assert!(!is_start_ui_parts("Windows.UI.Core.CoreWindow", ""));
    }

    #[test]
    fn gate_confirms_immediately() {
        let mut g = Gate::default();
        assert_eq!(g.on_abn_true(true), Step::Apply);
        assert!(!g.pending());
    }

    #[test]
    fn gate_confirms_on_second_recheck() {
        let mut g = Gate::default();
        assert_eq!(g.on_abn_true(false), Step::Wait(100));
        assert!(g.pending());
        assert_eq!(g.on_timer(false), Step::Wait(250));
        assert_eq!(g.on_timer(true), Step::Apply);
        assert!(!g.pending());
    }

    #[test]
    fn gate_drops_after_all_rechecks_fail() {
        let mut g = Gate::default();
        let mut applied = false;
        let mut step = g.on_abn_true(false);
        let mut waits = 0;
        while let Step::Wait(_) = step {
            waits += 1;
            step = g.on_timer(false);
            applied |= step == Step::Apply;
        }
        assert_eq!((waits, step, applied), (4, Step::Drop, false));
        assert!(!g.pending());
        assert_eq!(
            g.on_timer(true),
            Step::Drop,
            "timer nyasar tidak menerapkan"
        );
    }

    #[test]
    fn abn_false_cancels_pending() {
        let mut g = Gate::default();
        g.on_abn_true(false);
        g.cancel();
        assert!(!g.pending());
        assert_eq!(g.on_timer(true), Step::Drop);
    }

    /// Rejected cases never reach Machine: without Apply there is no Event::Fullscreen(true).
    #[test]
    fn rejected_true_never_hides_the_pill() {
        use crate::pill::state::{Event, Machine, Mode};
        let mut m = Machine::default();
        let mut g = Gate::default();
        let mut step = g.on_abn_true(decide(Some(Quns::Busy), NOFG));
        loop {
            match step {
                Step::Apply => {
                    m.handle(Event::Fullscreen(true));
                    break;
                }
                Step::Wait(_) => step = g.on_timer(decide(Some(Quns::Busy), NOFG)),
                Step::Drop => break,
            }
        }
        assert_eq!(m.mode(), Mode::Idle);
    }
}
