//! Things shared by the bar and the pill: cross-thread messages, opening URIs, Windows hotkeys.

pub mod airplane;
pub mod audio;
pub mod brightness;
pub mod bt_model;
pub mod btdev;
pub mod cred;
pub mod geocode;
pub mod hotspot;
pub mod http;
pub mod imagepick;
pub mod keys;
pub mod nightlight;
pub mod radios;
pub mod session;
pub mod suppress;
pub mod tray;
pub mod trayui;
pub mod weather;
pub mod wifi_model;
pub mod wlan;

use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_LWIN,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, PostMessageW, IDOK, MB_DEFBUTTON2, MB_ICONQUESTION, MB_ICONWARNING, MB_OK,
    MB_OKCANCEL, MB_SETFOREGROUND, MB_TOPMOST, SW_SHOWNORMAL,
};

/// A message address that is safe to post to from any thread.
#[derive(Clone, Copy)]
pub struct Notify {
    hwnd: isize,
    message: u32,
}

impl Notify {
    pub fn new(hwnd: HWND, message: u32) -> Self {
        Self {
            hwnd: hwnd.0 as isize,
            message,
        }
    }

    pub fn post(self, value: usize) {
        // SAFETY: PostMessageW is safe from any thread; a window that is already gone just fails.
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.hwnd as *mut _)),
                self.message,
                WPARAM(value),
                LPARAM(0),
            );
        }
    }
}

/// Opens a URI or program through the shell (ms-settings:, notepad.exe, ...).
pub fn open(target: &str, args: Option<&str>) {
    let args = args.map(HSTRING::from);
    // SAFETY: the strings live for the call.
    unsafe {
        ShellExecuteW(
            None,
            None,
            &HSTRING::from(target),
            args.as_ref().unwrap_or(&HSTRING::new()),
            None,
            SW_SHOWNORMAL,
        );
    }
}

/// Opens Windows Quick Settings (Win+A). The single path for the Control Center right-click menu and the
/// "Windows Controls" button.
pub fn open_quick_settings() {
    press_windows(b'A' as u16);
}

/// Windows key + `key` (e.g. Win+A for Quick Settings).
pub fn press_windows(key: u16) {
    let input = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    Default::default()
                },
                ..Default::default()
            },
        },
    };
    let key = VIRTUAL_KEY(key);
    let inputs = [
        input(VK_LWIN, false),
        input(key, false),
        input(key, true),
        input(VK_LWIN, true),
    ];
    // SAFETY: the array lives for the call; the struct size is correct.
    unsafe {
        SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}

pub fn error_box(text: &str) {
    // SAFETY: the strings live for the call.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            w!("wictop"),
            MB_OK | MB_ICONWARNING,
        );
    }
}

pub fn info_box(text: &str) {
    // SAFETY: as above.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            w!("wictop"),
            MB_OK | MB_TOPMOST | MB_SETFOREGROUND,
        );
    }
}

/// OK/Cancel with Cancel as the default button.
pub fn confirm(text: &str) -> bool {
    // SAFETY: as above.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            w!("wictop"),
            MB_OKCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_TOPMOST | MB_SETFOREGROUND,
        ) == IDOK
    }
}

/// Windows touch keyboard: shows it through the TabTip interface; if TabTip is not running, starts it.
pub fn touch_keyboard() {
    use windows::core::{IUnknown, IUnknown_Vtbl, GUID, HRESULT};
    use windows::Win32::System::Com::{
        CoCreateInstance, CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow;

    #[windows_core::interface("37c994e7-432b-4834-a2f7-dce1f13b834b")]
    unsafe trait ITipInvocation: IUnknown {
        fn toggle(&self, window: HWND) -> HRESULT;
    }
    const UI_HOST_NO_LAUNCH: GUID = GUID::from_u128(0x4ce576fa_83dc_4f88_951c_9d0782b4e376);

    // SAFETY: COM is already initialized on the UI thread.
    let toggled = unsafe {
        CoCreateInstance::<_, ITipInvocation>(
            &UI_HOST_NO_LAUNCH,
            None,
            CLSCTX_INPROC_SERVER | CLSCTX_LOCAL_SERVER,
        )
        .map(|tip| tip.toggle(GetDesktopWindow()).is_ok())
        .unwrap_or(false)
    };
    if !toggled {
        let common = std::env::var("CommonProgramFiles")
            .unwrap_or_else(|_| r"C:\Program Files\Common Files".into());
        open(&format!(r"{common}\microsoft shared\ink\TabTip.exe"), None);
    }
}

/// String from a NUL-terminated UTF-16 buffer (or the whole buffer).
pub fn from_wide(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}
