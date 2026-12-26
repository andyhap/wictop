//! Hides the built-in Windows popups (volume/brightness OSD and toast notification banners), event-driven,
//! while wictop runs, so wictop handles all of them itself.
//!
//! Uses 3 out-of-context `SetWinEventHook`s (`SHOW`, `LOCATIONCHANGE`, `UNCLOAKED`) and moves the popup
//! off screen (`-32000, -32000`) + `SW_HIDE` so Windows cannot make it flicker while re-animating its
//! position. 0% CPU while idle, no registry changes, the bottom taskbar is left alone, and everything is
//! restored when wictop closes.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
    SetThreadPriority, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    THREAD_PRIORITY_HIGHEST,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, FindWindowExW, GetClassNameW, GetMessageW, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsWindow, PeekMessageW, PostThreadMessageW, SetWindowPos,
    ShowWindowAsync, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_SHOW, EVENT_OBJECT_UNCLOAKED, MSG,
    OBJID_WINDOW, PM_NOREMOVE, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    SW_HIDE, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_QUIT,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    Toast,
    Osd,
}

const EVENTS: [u32; 3] = [
    EVENT_OBJECT_SHOW,
    EVENT_OBJECT_LOCATIONCHANGE,
    EVENT_OBJECT_UNCLOAKED,
];

/// Windows windows we moved off screen + their original positions, restored when hiding is turned off,
/// wictop exits, or on panic (global so the panic hook can reach it).
const MOVED_MAX: usize = 128;
static MOVED: Mutex<Vec<(isize, RECT)>> = Mutex::new(Vec::new());

static HIDE_OSD: AtomicBool = AtomicBool::new(false);
static HIDE_TOASTS: AtomicBool = AtomicBool::new(false);
/// Dedicated hook thread: (thread id, handle). Out-of-context hooks are delivered through the installing
/// thread's message queue; on the UI thread the callback can lag a frame while the pill or a menu animates
/// (enough for the Windows flyout to flash when the volume is changed quickly).
static WORKER: Mutex<Option<(u32, std::thread::JoinHandle<()>)>> = Mutex::new(None);

/// Turns hiding of the built-in Windows popups on or off immediately.
pub fn configure(hide_osd: bool, hide_toasts: bool) {
    HIDE_OSD.store(hide_osd, Ordering::Release);
    HIDE_TOASTS.store(hide_toasts, Ordering::Release);
    let want = hide_osd || hide_toasts;
    let active = WORKER.lock().is_ok_and(|w| w.is_some());
    if want && !active {
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("wictop-suppress".into())
            .spawn(move || hook_thread(&tx));
        if let (Ok(handle), Ok(tid)) = (spawned, rx.recv()) {
            if let Ok(mut w) = WORKER.lock() {
                *w = Some((tid, handle));
            }
        }
    } else if !want && active {
        stop();
    } else if !hide_osd || !hide_toasts {
        // One was turned off: restore what was moved (the ones still in use are
        // hidden again the next time they appear).
        restore_moved();
    }
}

fn hook_thread(tx: &std::sync::mpsc::Sender<u32>) {
    // SAFETY: the hooks are installed, pumped and removed on this thread only.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        let hooks = EVENTS.map(|ev| {
            SetWinEventHook(
                ev,
                ev,
                None,
                Some(on_event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        });
        // Ensure the message queue exists before announcing the thread id (PostThreadMessage needs it).
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        let _ = tx.send(GetCurrentThreadId());
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            DispatchMessageW(&msg);
        }
        for h in hooks {
            if !h.is_invalid() {
                let _ = UnhookWinEvent(h);
            }
        }
    }
}

/// Removes all hooks and restores the Windows windows we moved (called on wictop exit, at sign-out,
/// and when hiding is turned off in Settings).
pub fn stop() {
    HIDE_OSD.store(false, Ordering::Release);
    HIDE_TOASTS.store(false, Ordering::Release);
    let worker = WORKER.lock().ok().and_then(|mut w| w.take());
    if let Some((tid, handle)) = worker {
        // SAFETY: WM_QUIT to our own hook thread.
        unsafe {
            let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        let _ = handle.join();
    }
    restore_moved();
}

/// Moves windows still at our off-screen position back to their original position without showing
/// them (Windows shows them itself at the next popup).
pub fn restore_moved() {
    let moved = MOVED
        .lock()
        .map(|mut v| std::mem::take(&mut *v))
        .unwrap_or_default();
    for (raw, orig) in moved {
        let hwnd = HWND(raw as *mut core::ffi::c_void);
        // SAFETY: windows of other processes; IsWindow/GetWindowRect/SetWindowPos are safe for an HWND
        // that may no longer exist.
        unsafe {
            if !IsWindow(Some(hwnd)).as_bool() {
                continue;
            }
            let mut r = RECT::default();
            if GetWindowRect(hwnd, &mut r).is_ok() && r.left <= -30_000 {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    orig.left,
                    orig.top,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
                );
            }
        }
    }
}

/// Remembers a window's original position before moving it (once per window; updated if Windows
/// moves it to a new on-screen position).
fn remember(hwnd: HWND, r: RECT) {
    if let Ok(mut v) = MOVED.lock() {
        let raw = hwnd.0 as isize;
        // Drop windows that no longer exist (HWNDs can be reused) and bound the size.
        v.retain(|(h, _)| {
            // SAFETY: IsWindow is safe for any HWND.
            unsafe { IsWindow(Some(HWND(*h as *mut core::ffi::c_void))).as_bool() }
        });
        if v.len() >= MOVED_MAX {
            v.remove(0);
        }
        match v.iter_mut().find(|(h, _)| *h == raw) {
            Some(slot) => slot.1 = r,
            None => v.push((raw, r)),
        }
    }
}

/// Pure classification (also used by unit tests): is this window the built-in Windows toast banner or
/// volume/brightness OSD? Never matches the taskbar, Alt+Tab or Start.
pub fn classify(
    class: &str,
    title: &str,
    proc_lower: &str,
    has_directui_child: bool,
    dip_w: f32,
    dip_h: f32,
    in_lower_half: bool,
) -> Option<Target> {
    if class == "Windows.UI.Core.CoreWindow" {
        let t = title.trim().to_ascii_lowercase();
        let is_shell = matches!(proc_lower, "shellexperiencehost.exe" | "shellhost.exe");
        if is_shell
            && (t == "new notification"
                || t == "pemberitahuan baru"
                || ((t.contains("notification") || t.contains("pemberitahuan"))
                    && !t.contains("center")
                    && !t.contains("pusat")))
        {
            return Some(Target::Toast);
        }
        return None;
    }

    if class == "NativeHWNDHost" && has_directui_child && proc_lower == "explorer.exe" {
        return Some(Target::Osd);
    }

    if class == "XamlExplorerHostIslandWindow"
        && title.trim().is_empty()
        && proc_lower == "explorer.exe"
        && in_lower_half
        && (100.0..=420.0).contains(&dip_w)
        && (30.0..=160.0).contains(&dip_h)
    {
        return Some(Target::Osd);
    }

    None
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
    let want_osd = HIDE_OSD.load(Ordering::Acquire);
    let want_toasts = HIDE_TOASTS.load(Ordering::Acquire);
    if !want_osd && !want_toasts {
        return;
    }

    // Fast path: check only the 3 window classes used by the Windows OSD/toast.
    let mut cls_buf = [0u16; 64];
    let cls_len = GetClassNameW(hwnd, &mut cls_buf) as usize;
    if cls_len == 0 {
        return;
    }
    let class = String::from_utf16_lossy(&cls_buf[..cls_len]);
    let interesting = (want_toasts && class == "Windows.UI.Core.CoreWindow")
        || (want_osd && (class == "XamlExplorerHostIslandWindow" || class == "NativeHWNDHost"));
    if !interesting {
        return;
    }

    // Already off screen: stop, to avoid triggering LOCATIONCHANGE repeatedly.
    let mut r = RECT::default();
    if GetWindowRect(hwnd, &mut r).is_err() || r.left <= -30_000 {
        return;
    }

    let mut title_buf = [0u16; 128];
    let title_len = GetWindowTextW(hwnd, &mut title_buf) as usize;
    let title = String::from_utf16_lossy(&title_buf[..title_len]);

    let proc_lower = process_exe_lower(hwnd).unwrap_or_default();
    let has_directui = class == "NativeHWNDHost"
        && FindWindowExW(Some(hwnd), None, windows::core::w!("DirectUIHWND"), None)
            .is_ok_and(|c| !c.is_invalid());

    let dpi = GetDpiForWindow(hwnd);
    let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
    let dip_w = (r.right - r.left) as f32 / scale;
    let dip_h = (r.bottom - r.top) as f32 / scale;
    let mid_y = (r.top + r.bottom) / 2;
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let in_lower_half = if GetMonitorInfoW(mon, &mut mi).as_bool() {
        mid_y >= (mi.rcMonitor.top + mi.rcMonitor.bottom) / 2
    } else {
        false
    };

    let matched = classify(
        &class,
        &title,
        &proc_lower,
        has_directui,
        dip_w,
        dip_h,
        in_lower_half,
    );
    let hide = match matched {
        Some(Target::Toast) => want_toasts,
        Some(Target::Osd) => want_osd,
        None => false,
    };
    if hide {
        remember(hwnd, r);
        let _ = SetWindowPos(
            hwnd,
            None,
            -32_000,
            -32_000,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        );
        let _ = ShowWindowAsync(hwnd, SW_HIDE);
    }
}

unsafe fn process_exe_lower(hwnd: HWND) -> Option<String> {
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 {
        return None;
    }
    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
    let mut buf = [0u16; 260];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(
        handle,
        PROCESS_NAME_WIN32,
        windows::core::PWSTR(buf.as_mut_ptr()),
        &mut len,
    )
    .is_ok();
    let _ = CloseHandle(handle);
    if !ok {
        return None;
    }
    let full = String::from_utf16_lossy(&buf[..len as usize]);
    Path::new(&full)
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_osd_and_toast_without_touching_shell_ui() {
        assert_eq!(
            classify(
                "Windows.UI.Core.CoreWindow",
                "New notification",
                "shellexperiencehost.exe",
                false,
                364.0,
                110.0,
                true
            ),
            Some(Target::Toast)
        );
        assert_eq!(
            classify(
                "Windows.UI.Core.CoreWindow",
                "Pemberitahuan baru",
                "shellhost.exe",
                false,
                364.0,
                110.0,
                true
            ),
            Some(Target::Toast)
        );
        assert_eq!(
            classify(
                "Windows.UI.Core.CoreWindow",
                "Notification Center",
                "shellexperiencehost.exe",
                false,
                380.0,
                900.0,
                true
            ),
            None
        );
        assert_eq!(
            classify(
                "XamlExplorerHostIslandWindow",
                "",
                "explorer.exe",
                false,
                200.0,
                52.0,
                true
            ),
            Some(Target::Osd)
        );
        assert_eq!(
            classify(
                "XamlExplorerHostIslandWindow",
                "Task Switching",
                "explorer.exe",
                false,
                200.0,
                52.0,
                true
            ),
            None
        );
        assert_eq!(
            classify(
                "Shell_TrayWnd",
                "",
                "explorer.exe",
                false,
                1920.0,
                48.0,
                true
            ),
            None
        );
        assert_eq!(
            classify(
                "NativeHWNDHost",
                "",
                "explorer.exe",
                true,
                120.0,
                140.0,
                false
            ),
            Some(Target::Osd)
        );
    }
}
