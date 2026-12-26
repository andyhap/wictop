//! UI: install window (standard Win32 controls, DPI-aware via the PerMonitorV2 manifest, no
//! animation) and the uninstall confirmation dialog (TaskDialog). UI text is in English.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Mutex;

use windows::core::{w, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontIndirectW, DeleteObject, COLOR_BTNFACE, HFONT, HGDIOBJ, LOGFONTW,
};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    TaskDialogIndirect, BST_CHECKED, TASKDIALOGCONFIG, TASKDIALOG_BUTTON, TDCBF_CANCEL_BUTTON,
    TDF_ALLOW_DIALOG_CANCELLATION, TDF_VERIFICATION_FLAG_CHECKED,
};
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForWindow, SystemParametersInfoForDpi,
};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::Shell::{SHBrowseForFolderW, SHGetPathFromIDListW, BROWSEINFOW};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::engine::{self, Env};
use crate::plan;

/// STATIC style (missing from windows-rs): left aligned, '&' not interpreted.
const SS_LEFT: i32 = 0;
const SS_NOPREFIX: i32 = 0x80;
const W: i32 = 460;
const H: i32 = 330;
const MARGIN: i32 = 24;
const ID_CHANGE: i32 = 101;
const ID_AUTOSTART: i32 = 102;
const ID_SHORTCUT: i32 = 103;
const ID_PRIMARY: i32 = 104;
const ID_SECONDARY: i32 = 105;
const WM_DONE: u32 = WM_APP + 1;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Ready,
    Working,
    Done,
}

struct Ctl {
    dir: HWND,
    change: HWND,
    autostart: HWND,
    shortcut: HWND,
    status: HWND,
    primary: HWND,
    secondary: HWND,
}

struct State {
    ctl: Ctl,
    stage: Stage,
    dir: PathBuf,
    fonts: Vec<HFONT>,
    payload: &'static [u8],
    config: &'static str,
    version: &'static str,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Result of the install thread (picked up by the window on WM_DONE).
static RESULT: Mutex<Option<Result<(), engine::Fail>>> = Mutex::new(None);

pub fn message(title: &str, text: &str, flags: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    // SAFETY: the strings live for the whole call.
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(title), flags) }
}

pub fn info(text: &str) {
    message("wictop setup", text, MB_OK | MB_ICONINFORMATION);
}

pub fn error(text: &str) {
    message("wictop setup", text, MB_OK | MB_ICONERROR);
}

fn dpi_of(hwnd: HWND) -> i32 {
    // SAFETY: hwnd is ours.
    let d = unsafe { GetDpiForWindow(hwnd) };
    if d == 0 {
        96
    } else {
        d as i32
    }
}

fn sc(v: i32, dpi: i32) -> i32 {
    (v * dpi + 48) / 96
}

fn child(
    parent: HWND,
    class: PCWSTR,
    text: &str,
    style: u32,
    ex: u32,
    id: i32,
    r: (i32, i32, i32, i32),
) -> HWND {
    // SAFETY: standard child control; the strings live for the whole call.
    unsafe {
        let module = GetModuleHandleW(None).unwrap_or_default();
        CreateWindowExW(
            WINDOW_EX_STYLE(ex),
            class,
            &HSTRING::from(text),
            WINDOW_STYLE(style) | WS_CHILD | WS_VISIBLE,
            r.0,
            r.1,
            r.2,
            r.3,
            Some(parent),
            Some(HMENU(id as isize as *mut _)),
            Some(module.into()),
            None,
        )
        .unwrap_or_default()
    }
}

fn set_font(h: HWND, f: HFONT) {
    // SAFETY: the font handle lives as long as the window.
    unsafe {
        SendMessageW(h, WM_SETFONT, Some(WPARAM(f.0 as usize)), Some(LPARAM(1)));
    }
}

fn set_text(h: HWND, s: &str) {
    // SAFETY: the string lives for the whole call.
    unsafe {
        let _ = SetWindowTextW(h, &HSTRING::from(s));
    }
}

fn checked(h: HWND) -> bool {
    // SAFETY: standard message to a checkbox control.
    unsafe { SendMessageW(h, BM_GETCHECK, None, None).0 as u32 == BST_CHECKED.0 }
}

fn fonts_for(dpi: u32) -> (HFONT, HFONT) {
    let mut ncm = NONCLIENTMETRICSW {
        cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    // SAFETY: local struct with the correct cbSize.
    unsafe {
        let _ = SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            ncm.cbSize,
            Some((&mut ncm as *mut NONCLIENTMETRICSW).cast()),
            0,
            dpi,
        );
        let normal = CreateFontIndirectW(&ncm.lfMessageFont);
        let mut big: LOGFONTW = ncm.lfMessageFont;
        big.lfHeight *= 2;
        big.lfWeight = 600;
        (normal, CreateFontIndirectW(&big))
    }
}

/// Install window. Returns the process exit code.
pub fn run_install(
    dir: PathBuf,
    payload: &'static [u8],
    config: &'static str,
    version: &'static str,
) -> i32 {
    // SAFETY: the window and class belong to this process.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let module = GetModuleHandleW(None).unwrap_or_default();
        let icon = LoadIconW(
            Some(module.into()),
            PCWSTR::from_raw(std::ptr::without_provenance(1)),
        )
        .unwrap_or_default();
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: module.into(),
            lpszClassName: w!("WictopSetup"),
            hIcon: icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH(
                (COLOR_BTNFACE.0 + 1) as isize as *mut _,
            ),
            ..Default::default()
        };
        RegisterClassW(&class);
        // System DPI sets the initial size; controls are laid out again with the real window DPI.
        let dpi0 = 96;
        let mut r = RECT {
            left: 0,
            top: 0,
            right: sc(W, dpi0),
            bottom: sc(H, dpi0),
        };
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let _ = AdjustWindowRectExForDpi(&mut r, style, false, WINDOW_EX_STYLE(0), dpi0 as u32);
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("WictopSetup"),
            w!("wictop setup"),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            r.right - r.left,
            r.bottom - r.top,
            None,
            None,
            Some(module.into()),
            None,
        ) else {
            error("Couldn't open the setup window.");
            return engine::E_GENERIC;
        };
        // Size and controls follow the DPI of the monitor the window appears on.
        let dpi = dpi_of(hwnd);
        let mut r = RECT {
            left: 0,
            top: 0,
            right: sc(W, dpi),
            bottom: sc(H, dpi),
        };
        let _ = AdjustWindowRectExForDpi(&mut r, style, false, WINDOW_EX_STYLE(0), dpi as u32);
        let (ww, wh) = (r.right - r.left, r.bottom - r.top);
        let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let _ = SetWindowPos(
            hwnd,
            None,
            (sw - ww) / 2,
            (sh - wh) / 3,
            ww,
            wh,
            SWP_NOZORDER,
        );
        build(hwnd, dpi, dir, payload, config, version);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if !IsDialogMessageW(hwnd, &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        msg.wParam.0 as i32
    }
}

fn build(
    hwnd: HWND,
    dpi: i32,
    dir: PathBuf,
    payload: &'static [u8],
    config: &'static str,
    version: &'static str,
) {
    let (normal, big) = fonts_for(dpi as u32);
    let s = |v: i32| sc(v, dpi);
    let inner = W - 2 * MARGIN;
    let st = |text: &str, y: i32, h: i32, f: HFONT| {
        let c = child(
            hwnd,
            w!("STATIC"),
            text,
            SS_LEFT as u32 | SS_NOPREFIX as u32,
            0,
            -1,
            (s(MARGIN), s(y), s(inner), s(h)),
        );
        set_font(c, f);
        c
    };
    st("wictop", 18, 40, big);
    st(&format!("Version {version}"), 62, 20, normal);
    st("Install location", 96, 20, normal);
    let edit = child(
        hwnd,
        w!("EDIT"),
        &dir.display().to_string(),
        ES_READONLY as u32 | ES_AUTOHSCROLL as u32 | WS_TABSTOP.0,
        WS_EX_CLIENTEDGE.0,
        -1,
        (s(MARGIN), s(118), s(inner - 100), s(26)),
    );
    set_font(edit, normal);
    let change = child(
        hwnd,
        w!("BUTTON"),
        "Change…",
        WS_TABSTOP.0,
        0,
        ID_CHANGE,
        (s(MARGIN + inner - 90), s(117), s(90), s(28)),
    );
    set_font(change, normal);
    let autostart = child(
        hwnd,
        w!("BUTTON"),
        "Run wictop at login",
        BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0,
        0,
        ID_AUTOSTART,
        (s(MARGIN), s(158), s(inner), s(22)),
    );
    let shortcut = child(
        hwnd,
        w!("BUTTON"),
        "Create Start Menu shortcut",
        BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0,
        0,
        ID_SHORTCUT,
        (s(MARGIN), s(186), s(inner), s(22)),
    );
    for c in [autostart, shortcut] {
        set_font(c, normal);
        // SAFETY: standard message to a checkbox.
        unsafe {
            SendMessageW(c, BM_SETCHECK, Some(WPARAM(BST_CHECKED.0 as usize)), None);
        }
    }
    let status = child(
        hwnd,
        w!("STATIC"),
        "Installs for your account only. No administrator rights needed.",
        SS_LEFT as u32 | SS_NOPREFIX as u32,
        0,
        ID_STATUS,
        (s(MARGIN), s(222), s(inner), s(44)),
    );
    set_font(status, normal);
    let primary = child(
        hwnd,
        w!("BUTTON"),
        "Install",
        BS_DEFPUSHBUTTON as u32 | WS_TABSTOP.0,
        0,
        ID_PRIMARY,
        (s(W - MARGIN - 110 - 10 - 100), s(H - 54), s(110), s(32)),
    );
    let secondary = child(
        hwnd,
        w!("BUTTON"),
        "Cancel",
        WS_TABSTOP.0,
        0,
        ID_SECONDARY,
        (s(W - MARGIN - 100), s(H - 54), s(100), s(32)),
    );
    set_font(primary, normal);
    set_font(secondary, normal);
    STATE.with(|c| {
        *c.borrow_mut() = Some(State {
            ctl: Ctl {
                dir: edit,
                change,
                autostart,
                shortcut,
                status,
                primary,
                secondary,
            },
            stage: Stage::Ready,
            dir,
            fonts: vec![normal, big],
            payload,
            config,
            version,
        });
    });
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|c| c.try_borrow_mut().ok().and_then(|mut s| s.as_mut().map(f)))
}

fn browse(owner: HWND) -> Option<PathBuf> {
    let mut name = [0u16; 260];
    let bi = BROWSEINFOW {
        hwndOwner: owner,
        pszDisplayName: PWSTR(name.as_mut_ptr()),
        lpszTitle: w!("Choose the folder where wictop will be installed"),
        ulFlags: 0x0040 | 0x0001, // BIF_NEWDIALOGSTYLE | BIF_RETURNONLYFSDIRS
        ..Default::default()
    };
    // SAFETY: local struct; the PIDL is freed with CoTaskMemFree.
    unsafe {
        let pidl = SHBrowseForFolderW(&bi);
        if pidl.is_null() {
            return None;
        }
        let mut path = [0u16; 260];
        let ok = SHGetPathFromIDListW(pidl, &mut path).as_bool();
        CoTaskMemFree(Some(pidl as *const _));
        let len = path.iter().position(|&c| c == 0).unwrap_or(0);
        ok.then(|| PathBuf::from(String::from_utf16_lossy(&path[..len])))
    }
}

/// Start installing (from the Install button): check the folder, warn about foreign files, run in a thread.
fn start_install(hwnd: HWND) {
    let Some((dir, autostart, shortcut, payload, config, version)) = with_state(|st| {
        (
            st.dir.clone(),
            checked(st.ctl.autostart),
            checked(st.ctl.shortcut),
            st.payload,
            st.config,
            st.version,
        )
    }) else {
        return;
    };
    let dir = match plan::validate_dir(&dir.display().to_string()) {
        Ok(d) => d,
        Err(e) => {
            error(&e.text());
            return;
        }
    };
    let foreign = engine::foreign_in(&dir);
    if !foreign.is_empty() {
        let shown: Vec<&str> = foreign.iter().take(5).map(String::as_str).collect();
        let more = if foreign.len() > 5 { ", …" } else { "" };
        let text = format!(
            "This folder already contains files that don't belong to wictop ({}{more}).\n\nwictop will leave them alone. Install here anyway?",
            shown.join(", ")
        );
        if message(
            "wictop setup",
            &text,
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        ) != IDYES
        {
            return;
        }
    }
    with_state(|st| {
        st.stage = Stage::Working;
        for c in [
            st.ctl.change,
            st.ctl.autostart,
            st.ctl.shortcut,
            st.ctl.primary,
            st.ctl.secondary,
        ] {
            // SAFETY: the control is ours.
            unsafe {
                let _ = EnableWindow(c, false);
            }
        }
        set_text(st.ctl.status, "Installing…");
    });
    let target = hwnd.0 as isize;
    let _ = std::thread::Builder::new()
        .name("wictop-setup-install".into())
        .spawn(move || {
            let env = Env::system(payload, config, version);
            let status = HWND(target as *mut _);
            let progress = move |t: &str| {
                // SAFETY: cross-thread SetWindowTextW is delivered as a message to the UI thread.
                unsafe {
                    let _ = SetWindowTextW(find_status(status), &HSTRING::from(t));
                }
            };
            let result = engine::install(&env, &dir, autostart, shortcut, &progress);
            if let Ok(mut r) = RESULT.lock() {
                *r = Some(result);
            }
            // SAFETY: PostMessageW is thread-safe.
            unsafe {
                let _ = PostMessageW(Some(status), WM_DONE, WPARAM(0), LPARAM(0));
            }
        });
}

/// The status control is found by fixed ID: the handle is kept in STATE (thread local), so the install
/// thread uses the control ID, not STATE.
fn find_status(parent: HWND) -> HWND {
    // SAFETY: GetDlgItem only reads.
    unsafe { GetDlgItem(Some(parent), ID_STATUS).unwrap_or_default() }
}
const ID_STATUS: i32 = 106;

fn finished(hwnd: HWND) {
    let result = RESULT.lock().ok().and_then(|mut r| r.take());
    with_state(|st| match result {
        Some(Ok(())) => {
            st.stage = Stage::Done;
            set_text(
                st.ctl.status,
                &format!("wictop is installed in {}.", st.dir.display()),
            );
            set_text(st.ctl.primary, "Open wictop");
            set_text(st.ctl.secondary, "Close");
            for c in [st.ctl.primary, st.ctl.secondary] {
                // SAFETY: the control is ours.
                unsafe {
                    let _ = EnableWindow(c, true);
                }
            }
        }
        other => {
            st.stage = Stage::Ready;
            let msg = match other {
                Some(Err(f)) => f.msg,
                _ => "Setup failed.".into(),
            };
            set_text(st.ctl.status, &msg);
            for c in [
                st.ctl.change,
                st.ctl.autostart,
                st.ctl.shortcut,
                st.ctl.primary,
                st.ctl.secondary,
            ] {
                // SAFETY: the control is ours.
                unsafe {
                    let _ = EnableWindow(c, true);
                }
            }
        }
    });
    let _ = hwnd;
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as i32;
            let stage = with_state(|s| s.stage).unwrap_or(Stage::Ready);
            match (id, stage) {
                (ID_CHANGE, Stage::Ready) => {
                    if let Some(p) = browse(hwnd) {
                        with_state(|st| {
                            set_text(st.ctl.dir, &p.display().to_string());
                            st.dir = p;
                        });
                    }
                }
                (ID_PRIMARY, Stage::Ready) => start_install(hwnd),
                (ID_PRIMARY, Stage::Done) => {
                    if let Some(dir) = with_state(|s| s.dir.clone()) {
                        let _ = std::process::Command::new(dir.join(plan::EXE))
                            .current_dir(&dir)
                            .spawn();
                    }
                    let _ = DestroyWindow(hwnd);
                }
                (ID_SECONDARY, Stage::Ready | Stage::Done) => {
                    let _ = DestroyWindow(hwnd);
                }
                _ => {}
            }
            return LRESULT(0);
        }
        WM_DONE => {
            finished(hwnd);
            return LRESULT(0);
        }
        WM_CLOSE => {
            // Must not be closed during an install.
            if with_state(|s| s.stage) == Some(Stage::Working) {
                return LRESULT(0);
            }
        }
        WM_DESTROY => {
            let fonts = with_state(|s| std::mem::take(&mut s.fonts)).unwrap_or_default();
            for f in fonts {
                let _ = DeleteObject(HGDIOBJ(f.0));
            }
            PostQuitMessage(0);
            return LRESULT(0);
        }
        _ => {}
    }
    let _ = lparam;
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// Uninstall confirmation dialog. None = cancel; Some(delete_settings).
pub fn confirm_uninstall() -> Option<bool> {
    const ID_REMOVE: i32 = 1001;
    let title = HSTRING::from("wictop setup");
    let main = HSTRING::from("Remove wictop?");
    let content = HSTRING::from(
        "wictop will be closed and removed from this PC. Your settings (config.toml) are kept unless you tick the box below.",
    );
    let check = HSTRING::from("Also delete my settings (config.toml, item order, crash log)");
    let remove = HSTRING::from("Remove");
    let buttons = [TASKDIALOG_BUTTON {
        nButtonID: ID_REMOVE,
        pszButtonText: PCWSTR(remove.as_ptr()),
    }];
    let cfg = TASKDIALOGCONFIG {
        cbSize: std::mem::size_of::<TASKDIALOGCONFIG>() as u32,
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION,
        dwCommonButtons: TDCBF_CANCEL_BUTTON,
        pszWindowTitle: PCWSTR(title.as_ptr()),
        pszMainInstruction: PCWSTR(main.as_ptr()),
        pszContent: PCWSTR(content.as_ptr()),
        cButtons: 1,
        pButtons: buttons.as_ptr(),
        nDefaultButton: ID_REMOVE,
        pszVerificationText: PCWSTR(check.as_ptr()),
        ..Default::default()
    };
    let _ = TDF_VERIFICATION_FLAG_CHECKED; // box starts unchecked (default: keep settings)
    let mut pressed = 0i32;
    let mut verified = windows::core::BOOL(0);
    // SAFETY: all strings and arrays live for the whole call; needs comctl32 v6 (manifest).
    let ok =
        unsafe { TaskDialogIndirect(&cfg, Some(&mut pressed), None, Some(&mut verified)) }.is_ok();
    (ok && pressed == ID_REMOVE).then_some(verified.as_bool())
}
