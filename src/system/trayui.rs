//! Native tray icon actions (left click = Invoke, right click = the app's own context menu) through UI
//! Automation on the Windows 11 notification area, without injection and without changing the taskbar.
//!
//! On Windows 11 hidden icons exist only in the overflow flyout ("Show hidden icons"), and that flyout
//! window is created only when opened. So, only when the user picks an item in the wictop dropdown, the
//! flyout is opened briefly, moved off screen as soon as it appears, the action runs, and the flyout is
//! closed again. Its original position is restored on every path (success, failure, timeout); a copy is
//! also kept in `MOVED` so it is restored when wictop exits.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::core::{w, Interface, BSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, POINT, RECT, WAIT_OBJECT_0};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation, IUIAutomationElement, IUIAutomationElement3,
    IUIAutomationInvokePattern, SetWinEventHook, TreeScope_Descendants, UIA_AutomationIdPropertyId,
    UIA_ClassNamePropertyId, UIA_InvokePatternId, UnhookWinEvent, HWINEVENTHOOK,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, DispatchMessageW, FindWindowW, GetAncestor, GetClassNameW,
    GetCursorPos, GetForegroundWindow, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId,
    IsWindow, IsWindowVisible, MsgWaitForMultipleObjects, PeekMessageW, SetForegroundWindow,
    SetWindowPos, TranslateMessage, EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE,
    EVENT_OBJECT_SHOW, EVENT_SYSTEM_MENUPOPUPEND, EVENT_SYSTEM_MENUPOPUPSTART, GA_ROOT, GWL_STYLE,
    MSG, OBJID_WINDOW, PM_REMOVE, QS_ALLINPUT, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WS_POPUP,
};

const OVERFLOW_CLASS: windows::core::PCWSTR = w!("TopLevelWindowForOverflowXamlIsland");
const OFFSCREEN: i32 = -32_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    /// Left click: the Invoke pattern on the icon button (Windows forwards it to the app).
    Left,
    /// Right click: `ShowContextMenu` (Windows asks the app to show its own menu).
    Right,
}

/// Action outcome, so an unreachable icon can be reported honestly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Icon found in the visible tray area.
    DoneVisible(String),
    /// Icon found in the briefly opened overflow flyout.
    DoneOverflow(String),
    NotFound,
    Failed(String),
}

/// The overflow flyout we are moving + its original position (also restored on exit).
static MOVED: Mutex<Option<(isize, RECT)>> = Mutex::new(None);

/// Does the UIA button name match one of the hints (display name, tooltip, exe name)?
/// Case-insensitive, first line of the name only, hints of at least 3 characters.
pub fn matches(uia_name: &str, hints: &[String]) -> bool {
    let name = normalize(uia_name.lines().next().unwrap_or(""));
    if name.is_empty() {
        return false;
    }
    hints.iter().any(|h| {
        let h = normalize(h);
        // Exe descriptions often end in " Tray" ("Vanguard Tray") while the button does not
        // ("Riot Vanguard"): also try without the suffix.
        let short = h.strip_suffix(" tray").unwrap_or(&h).trim().to_string();
        let hit = [h.as_str(), short.as_str()].into_iter().any(|h| {
            // The button name contains the hint ("Tailscale: Connected…" ⊇ "tailscale"), or a longer
            // hint contains the button name (exe description ⊇ button name).
            h.chars().count() >= 3
                && (name.contains(h) || (name.chars().count() >= 5 && h.contains(name.as_str())))
        });
        hit
    })
}

/// Lowercase, without trademark symbols (®, ™, ©) or double spaces: the button name "Intel® Driver …"
/// must match ProductName "Intel Driver …".
fn normalize(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .filter(|c| !matches!(c, '®' | '™' | '©'))
        .collect::<String>()
        .to_lowercase();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Runs the action on the tray icon matching `hints`. Blocks for up to ~1.5 s; call on a worker
/// thread (not the UI thread).
pub fn perform(hints: &[String], action: Action) -> Outcome {
    // SAFETY: MTA COM on this worker thread; released at the end.
    let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    let prev = focus_before_action();
    let out = run(hints, action, prev).unwrap_or_else(|e| Outcome::Failed(e.message()));
    restore_overflow();
    give_back_focus(prev, action);
    if init {
        // SAFETY: pairs with CoInitializeEx above.
        unsafe { CoUninitialize() };
    }
    out
}

fn run(hints: &[String], action: Action, prev: HWND) -> windows::core::Result<Outcome> {
    // SAFETY: standard COM/Win32 calls; UIA elements stay on this thread.
    unsafe {
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        let tray = FindWindowW(w!("Shell_TrayWnd"), None)?;
        let tray_el = uia.ElementFromHandle(tray)?;
        let mut explorer = 0u32;
        GetWindowThreadProcessId(tray, Some(&mut explorer));
        // The user just clicked the wictop dropdown, so wictop holds the foreground right.
        // Pass it to explorer so it (and tray apps through it) may show menus in front; without
        // this, a menu can be delayed by several seconds while the foreground is locked.
        let _ = AllowSetForegroundWindow(explorer);
        // Right click: watch for the app's Win32 popup menu during this action only.
        MENU.set(MenuWatch::default());
        let _menu_hook = (action == Action::Right).then(|| {
            Unhook1(SetWinEventHook(
                EVENT_SYSTEM_MENUPOPUPSTART,
                EVENT_SYSTEM_MENUPOPUPEND,
                None,
                Some(on_menu),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            ))
        });

        // An icon already visible on the taskbar: act directly.
        let visible = find_item(&uia, &tray_el, hints)?;
        if let Some((el, name)) = visible {
            act(&el, action)?;
            return Ok(Outcome::DoneVisible(name));
        }

        // Overflow flyout already opened by the user: use it as is, don't move it.
        if let Ok(h) = FindWindowW(OVERFLOW_CLASS, None) {
            if IsWindowVisible(h).as_bool() {
                if let Some((el, name)) = find_item(&uia, &uia.ElementFromHandle(h)?, hints)? {
                    act(&el, action)?;
                    return Ok(Outcome::DoneOverflow(name));
                }
                return Ok(Outcome::NotFound);
            }
        }

        // Open the flyout briefly off screen.
        let Some(chevron) = find_chevron(&uia, &tray_el)? else {
            return Ok(Outcome::NotFound);
        };
        let hooks = [EVENT_OBJECT_SHOW, EVENT_OBJECT_LOCATIONCHANGE].map(|ev| {
            SetWinEventHook(
                ev,
                ev,
                None,
                Some(on_event),
                explorer,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        });
        let _unhook = Unhook(hooks);
        // Separate guard: if wictop is killed while the flyout is hidden off screen, it closes
        // the flyout so the Windows chevron still needs only one click.
        spawn_guard(prev);
        invoke(&chevron)?;

        let deadline = Instant::now() + Duration::from_millis(900);
        let mut found = None;
        while Instant::now() < deadline {
            pump(Duration::from_millis(15));
            if let Ok(h) = FindWindowW(OVERFLOW_CLASS, None) {
                hide_overflow(h);
                if let Some(hit) = find_item(&uia, &uia.ElementFromHandle(h)?, hints)? {
                    found = Some(hit);
                    break;
                }
            }
        }
        let Some((el, name)) = found else {
            close_overflow(&chevron);
            return Ok(Outcome::NotFound);
        };
        // Right click: watch for the app's popup window (WinForms/XAML menu, not explorer's) that
        // appears after the action; once all are gone the menu is done and the flyout can close.
        POPUPS.with_borrow_mut(|p| {
            *p = PopupWatch {
                explorer,
                ..Default::default()
            }
        });
        let _popup_hook = (action == Action::Right).then(|| {
            Unhook1(SetWinEventHook(
                EVENT_OBJECT_SHOW,
                EVENT_OBJECT_HIDE,
                None,
                Some(on_popup),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            ))
        });
        let acted = act(&el, action);
        if action == Action::Right {
            // The app's context menu is open: closing the flyout with the chevron would move focus
            // and close the menu. Let the flyout (still off screen) close by itself once the menu
            // is done; after 15 s, force it closed with the chevron.
            // For a Win32 menu (#32768) the flyout is closed as soon as the menu ends, so the Windows
            // chevron does not need two clicks.
            // Non-Win32 menus (WinForms, XAML) raise no menu events, but the app holds the foreground
            // while the menu is open; once the foreground returns to the taskbar, the menu is done.
            let end = Instant::now() + Duration::from_secs(15);
            let mut app_focused = false;
            while Instant::now() < end && overflow_open() {
                let m = MENU.get();
                if m.seen && m.open <= 0 {
                    break;
                }
                let fg = GetForegroundWindow();
                if !fg.is_invalid() && !is_shell_tray(fg) {
                    app_focused = true;
                } else if app_focused && is_shell_tray(fg) {
                    break;
                }
                if POPUPS.with_borrow(|p| p.seen && p.open.is_empty()) {
                    break;
                }
                pump(Duration::from_millis(50));
            }
        } else {
            // Give the app time to receive the message from Windows before the flyout closes.
            pump(Duration::from_millis(120));
        }
        close_overflow(&chevron);
        acted?;
        Ok(Outcome::DoneOverflow(name))
    }
}

/// Invoke through UI Automation makes the taskbar the foreground window and gives the chevron keyboard
/// focus (leaving a "Show hidden icons" tooltip on screen). If focus is still on the taskbar after the
/// action, hand it back to the previous window. Left clicks get a delay first, because apps usually open
/// their own window a moment later and that window must stay in front.
fn give_back_focus(prev: HWND, action: Action) {
    // SAFETY: only reads the window class and calls SetForegroundWindow on an existing window.
    unsafe {
        if prev.is_invalid() || !IsWindow(Some(prev)).as_bool() || is_shell_tray(prev) {
            return;
        }
        let wait = match action {
            Action::Left => Duration::from_millis(500),
            Action::Right => Duration::ZERO,
        };
        let end = Instant::now() + wait;
        loop {
            if !is_shell_tray(GetForegroundWindow()) {
                return;
            }
            if Instant::now() >= end {
                break;
            }
            pump(Duration::from_millis(25));
        }
        let _ = SetForegroundWindow(prev);
    }
}

/// The user's foreground window before the action. The just-clicked wictop dropdown stays active for a
/// moment, then returns focus to the previous window as it closes; wait briefly so that window is
/// recorded, not the dropdown that is about to vanish.
fn focus_before_action() -> HWND {
    let own = std::process::id();
    let end = Instant::now() + Duration::from_millis(300);
    loop {
        // SAFETY: only reads the foreground window handle and its owner pid.
        let (fg, pid) = unsafe {
            let fg = GetForegroundWindow();
            let mut pid = 0u32;
            GetWindowThreadProcessId(fg, Some(&mut pid));
            (fg, pid)
        };
        if pid != own || Instant::now() >= end {
            return fg;
        }
        pump(Duration::from_millis(10));
    }
}

fn spawn_guard(prev: HWND) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let _ = std::process::Command::new(exe)
        .args([
            "--tray-guard".to_string(),
            std::process::id().to_string(),
            (prev.0 as isize).to_string(),
        ])
        .spawn();
}

/// Guard process (`wictop --tray-guard <pid> <focus-hwnd>`): waits on wictop process `pid`. If it ends
/// while the overflow flyout is still open off screen, closes the flyout with the chevron and returns
/// focus to the user's window. Exits once the flyout is no longer hidden (action finished normally), if
/// the flyout never appears within 3 s, or after 30 s.
pub fn guard(pid: u32, prev: HWND) {
    // SAFETY: the process handle is only used to wait; closed before exiting.
    unsafe {
        let Ok(proc) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
            return;
        };
        let start = Instant::now();
        let mut seen = false;
        let died = loop {
            if WaitForSingleObject(proc, 100) == WAIT_OBJECT_0 {
                break true;
            }
            let hidden = hidden_overflow();
            if hidden {
                seen = true;
            } else if seen || start.elapsed() > Duration::from_secs(3) {
                break false;
            }
            if start.elapsed() > Duration::from_secs(30) {
                break false;
            }
        };
        let _ = CloseHandle(proc);
        if !died || !hidden_overflow() {
            return;
        }
        let init = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        if let Ok(uia) =
            CoCreateInstance::<_, IUIAutomation>(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
        {
            if let Ok(tray) = FindWindowW(w!("Shell_TrayWnd"), None) {
                if let Ok(Some(chevron)) = uia
                    .ElementFromHandle(tray)
                    .and_then(|el| find_chevron(&uia, &el))
                {
                    let _ = invoke(&chevron);
                    pump(Duration::from_millis(200));
                }
            }
        }
        give_back_focus(prev, Action::Right);
        if init {
            CoUninitialize();
        }
    }
}

/// The overflow flyout is visible but off screen (moved by wictop).
fn hidden_overflow() -> bool {
    // SAFETY: FindWindowW/IsWindowVisible/GetWindowRect have no preconditions.
    unsafe {
        let Ok(h) = FindWindowW(OVERFLOW_CLASS, None) else {
            return false;
        };
        let mut r = RECT::default();
        IsWindowVisible(h).as_bool()
            && GetWindowRect(h, &mut r).is_ok()
            && r.left <= OFFSCREEN + 2_000
    }
}

/// A shell taskbar or flyout window (not an app window).
fn is_shell_tray(hwnd: HWND) -> bool {
    if hwnd.is_invalid() {
        return false;
    }
    let mut buf = [0u16; 64];
    // SAFETY: local buffer.
    let n = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    let class = String::from_utf16_lossy(&buf[..n]);
    matches!(
        class.as_str(),
        "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "TopLevelWindowForOverflowXamlIsland"
    )
}

/// App popup menu status during one right-click action.
#[derive(Clone, Copy, Default)]
struct MenuWatch {
    seen: bool,
    open: i32,
}

thread_local! {
    static MENU: std::cell::Cell<MenuWatch> = const { std::cell::Cell::new(MenuWatch { seen: false, open: 0 }) };
}

/// Top-level popup windows of apps (not explorer) shown during the right-click action.
#[derive(Default)]
struct PopupWatch {
    explorer: u32,
    seen: bool,
    open: Vec<isize>,
}

thread_local! {
    static POPUPS: std::cell::RefCell<PopupWatch> = std::cell::RefCell::new(PopupWatch::default());
}

unsafe extern "system" fn on_popup(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != OBJID_WINDOW.0 || id_child != 0 || hwnd.is_invalid() {
        return;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    POPUPS.with_borrow_mut(|p| {
        if pid == 0 || pid == p.explorer {
            return;
        }
        let key = hwnd.0 as isize;
        if event == EVENT_OBJECT_SHOW {
            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            if style & WS_POPUP.0 != 0
                && GetAncestor(hwnd, GA_ROOT) == hwnd
                && !p.open.contains(&key)
            {
                p.seen = true;
                p.open.push(key);
            }
        } else if event == EVENT_OBJECT_HIDE {
            p.open.retain(|&h| h != key);
        }
    });
}

struct Unhook1(HWINEVENTHOOK);

impl Drop for Unhook1 {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: the hook is created on this thread.
            unsafe {
                let _ = UnhookWinEvent(self.0);
            }
        }
    }
}

/// App context menu opened or closed. Some apps (e.g. Tailscale) place their menu at the tray icon's
/// position; an overflow icon is off screen, so the menu lands in a screen corner. A menu that appears
/// far from the cursor is moved to the cursor (inside that monitor's work area).
unsafe extern "system" fn on_menu(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    let mut m = MENU.get();
    if event == EVENT_SYSTEM_MENUPOPUPSTART {
        (m.seen, m.open) = (true, m.open + 1);
        MENU.set(m);
        if !hwnd.is_invalid() {
            place_menu_near_cursor(hwnd);
        }
    } else if event == EVENT_SYSTEM_MENUPOPUPEND {
        m.open -= 1;
        MENU.set(m);
    }
}

unsafe fn place_menu_near_cursor(menu: HWND) {
    let mut cur = POINT::default();
    let mut r = RECT::default();
    if GetCursorPos(&mut cur).is_err() || GetWindowRect(menu, &mut r).is_err() {
        return;
    }
    let near = cur.x >= r.left - 64
        && cur.x <= r.right + 64
        && cur.y >= r.top - 64
        && cur.y <= r.bottom + 64;
    if near {
        return;
    }
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(MonitorFromPoint(cur, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
        return;
    }
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let work = mi.rcWork;
    let x = if cur.x + w > work.right {
        (cur.x - w).max(work.left)
    } else {
        cur.x
    };
    let y = if cur.y + h > work.bottom {
        (work.bottom - h).max(work.top)
    } else {
        cur.y
    };
    let _ = SetWindowPos(
        menu,
        None,
        x,
        y,
        0,
        0,
        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
    );
}

struct Unhook([HWINEVENTHOOK; 2]);

impl Drop for Unhook {
    fn drop(&mut self) {
        for h in self.0 {
            if !h.is_invalid() {
                // SAFETY: the hook is created on this thread.
                unsafe {
                    let _ = UnhookWinEvent(h);
                }
            }
        }
    }
}

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != OBJID_WINDOW.0 || id_child != 0 || hwnd.is_invalid() {
        return;
    }
    let mut buf = [0u16; 48];
    let n = GetClassNameW(hwnd, &mut buf) as usize;
    if String::from_utf16_lossy(&buf[..n]) == "TopLevelWindowForOverflowXamlIsland" {
        hide_overflow(hwnd);
    }
}

/// Moves the flyout off screen and remembers its original position (once per opening).
fn hide_overflow(h: HWND) {
    // SAFETY: explorer's window; GetWindowRect/SetWindowPos are safe for any HWND.
    unsafe {
        let mut r = RECT::default();
        if GetWindowRect(h, &mut r).is_err() || r.left <= OFFSCREEN + 2_000 {
            return;
        }
        if let Ok(mut slot) = MOVED.lock() {
            *slot = Some((h.0 as isize, r));
        }
        let _ = SetWindowPos(
            h,
            None,
            OFFSCREEN,
            OFFSCREEN,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

fn overflow_open() -> bool {
    // SAFETY: FindWindowW/IsWindowVisible have no preconditions.
    unsafe { FindWindowW(OVERFLOW_CLASS, None).is_ok_and(|h| IsWindowVisible(h).as_bool()) }
}

/// Closes the flyout with the chevron if still visible, then restores its position.
fn close_overflow(chevron: &IUIAutomationElement) {
    if overflow_open() {
        let _ = invoke(chevron);
        let end = Instant::now() + Duration::from_millis(600);
        while overflow_open() && Instant::now() < end {
            pump(Duration::from_millis(15));
        }
    }
    restore_overflow();
}

/// Puts the flyout we moved back where it was (if the window still exists and is still off screen).
/// Safe to call repeatedly and from any thread (also when wictop exits).
pub fn restore_overflow() {
    let Some((raw, orig)) = MOVED.lock().ok().and_then(|mut s| s.take()) else {
        return;
    };
    let h = HWND(raw as *mut core::ffi::c_void);
    // SAFETY: see hide_overflow.
    unsafe {
        if !IsWindow(Some(h)).as_bool() {
            return;
        }
        let mut r = RECT::default();
        if GetWindowRect(h, &mut r).is_ok() && r.left <= OFFSCREEN + 2_000 {
            let _ = SetWindowPos(
                h,
                None,
                orig.left,
                orig.top,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

/// Pumps messages (out-of-context WinEvent hooks are delivered through this thread's queue).
fn pump(d: Duration) {
    let end = Instant::now() + d;
    // SAFETY: ordinary message loop owned by this thread.
    unsafe {
        loop {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let now = Instant::now();
            if now >= end {
                break;
            }
            let left = (end - now).as_millis().min(50) as u32;
            MsgWaitForMultipleObjects(None, false, left.max(1), QS_ALLINPUT);
        }
    }
}

unsafe fn find_item(
    uia: &IUIAutomation,
    root: &IUIAutomationElement,
    hints: &[String],
) -> windows::core::Result<Option<(IUIAutomationElement, String)>> {
    let cond = uia.CreatePropertyCondition(
        UIA_AutomationIdPropertyId,
        &VARIANT::from(BSTR::from("NotifyItemIcon")),
    )?;
    let all = root.FindAll(TreeScope_Descendants, &cond)?;
    // Take the last match: an icon left by a dead process (not yet cleaned up by explorer) sits before
    // the same app's new icon, and an action on the ghost icon reaches nothing.
    let mut found = None;
    for i in 0..all.Length()? {
        let el = all.GetElement(i)?;
        let name = el.CurrentName().map(|b| b.to_string()).unwrap_or_default();
        if matches(&name, hints) {
            found = Some((el, name));
        }
    }
    Ok(found)
}

/// Names of the tray icon buttons reachable without opening the flyout (for diagnostics).
pub fn visible_names() -> Vec<String> {
    // SAFETY: see run().
    unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let names = (|| -> windows::core::Result<Vec<String>> {
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            let tray = uia.ElementFromHandle(FindWindowW(w!("Shell_TrayWnd"), None)?)?;
            let cond = uia.CreatePropertyCondition(
                UIA_AutomationIdPropertyId,
                &VARIANT::from(BSTR::from("NotifyItemIcon")),
            )?;
            let all = tray.FindAll(TreeScope_Descendants, &cond)?;
            let mut out = Vec::new();
            for i in 0..all.Length()? {
                out.push(all.GetElement(i)?.CurrentName()?.to_string());
            }
            Ok(out)
        })()
        .unwrap_or_default();
        if init {
            CoUninitialize();
        }
        names
    }
}

/// "Show hidden icons" chevron: the SystemTray.NormalButton with AutomationId SystemTrayIcon
/// (the button name is localized, so it is not used).
unsafe fn find_chevron(
    uia: &IUIAutomation,
    tray: &IUIAutomationElement,
) -> windows::core::Result<Option<IUIAutomationElement>> {
    let cond = uia.CreateAndCondition(
        &uia.CreatePropertyCondition(
            UIA_ClassNamePropertyId,
            &VARIANT::from(BSTR::from("SystemTray.NormalButton")),
        )?,
        &uia.CreatePropertyCondition(
            UIA_AutomationIdPropertyId,
            &VARIANT::from(BSTR::from("SystemTrayIcon")),
        )?,
    )?;
    tray.FindFirst(TreeScope_Descendants, &cond)
        .map(Some)
        .or(Ok(None))
}

fn invoke(el: &IUIAutomationElement) -> windows::core::Result<()> {
    // SAFETY: this element's Invoke pattern.
    unsafe {
        el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?
            .Invoke()
    }
}

fn act(el: &IUIAutomationElement, action: Action) -> windows::core::Result<()> {
    match action {
        Action::Left => invoke(el),
        // SAFETY: IUIAutomationElement3 is available since Windows 8.1.
        Action::Right => unsafe { el.cast::<IUIAutomationElement3>()?.ShowContextMenu() },
    }
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn tray_names_match_hints() {
        let h = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(matches(
            "Tailscale: Connected. Click for options.",
            &h(&["tailscale-ipn", "Tailscale"])
        ));
        assert!(matches("NVIDIA Settings", &h(&["NVIDIA Settings"])));
        assert!(matches("Limusic", &h(&["Limusic Beta", "limusic"])));
        assert!(!matches("Riot Vanguard", &h(&["vgtray", ""])));
        assert!(matches("Riot Vanguard", &h(&["vgtray", "Riot Vanguard"])));
        assert!(matches(
            "Intel® Driver & Support Assistant",
            &h(&["DSATray", "Intel® Driver & Support Assistant Tray"])
        ));
        // Real value from the exe version info (no "®", ending in " Tray").
        assert!(matches(
            "Intel® Driver & Support Assistant",
            &h(&["DSATray", "Intel Driver & Support Assistant"])
        ));
        assert!(matches("Riot Vanguard", &h(&["vgtray", "Vanguard Tray"])));
        assert!(!matches("", &h(&["abc"])));
        assert!(!matches("Steam", &h(&["st"])));
    }
}
