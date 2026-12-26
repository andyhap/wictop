//! Input language / keyboard layout of the active app.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Globalization::{
    GetLocaleInfoEx, LCIDToLocaleName, LOCALE_SISO3166CTRYNAME, LOCALE_SISO639LANGNAME,
    LOCALE_SLOCALIZEDDISPLAYNAME,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, GetKeyboardLayoutList, HKL};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowThreadProcessId, PostMessageW, WM_INPUTLANGCHANGEREQUEST,
};

use crate::config::InputLabel;
use crate::system::from_wide;

/// Layout active on the thread of window `target`.
pub fn current(target: HWND) -> HKL {
    // SAFETY: a window that is gone yields thread 0 = our own thread's layout.
    unsafe { GetKeyboardLayout(GetWindowThreadProcessId(target, None)) }
}

pub fn installed() -> Vec<HKL> {
    // SAFETY: the first call asks for the count, the second fills a buffer of that size.
    unsafe {
        let n = GetKeyboardLayoutList(None).max(0) as usize;
        let mut list = vec![HKL::default(); n];
        let got = GetKeyboardLayoutList(Some(&mut list)).max(0) as usize;
        list.truncate(got);
        list
    }
}

/// Asks app `target` to switch layout.
pub fn switch(target: HWND, layout: HKL) {
    // SAFETY: message without pointers.
    unsafe {
        let _ = PostMessageW(
            Some(target),
            WM_INPUTLANGCHANGEREQUEST,
            WPARAM(0),
            LPARAM(layout.0 as isize),
        );
    }
}

/// Badge letters: country code ("A" for the US keyboard) or language code ("EN").
pub fn label(layout: HKL, kind: InputLabel) -> String {
    match kind {
        InputLabel::Language => badge(&locale_info(layout, LOCALE_SISO639LANGNAME)),
        InputLabel::Country if us_keyboard(layout) => "A".into(),
        InputLabel::Country => badge(&locale_info(layout, LOCALE_SISO3166CTRYNAME)),
    }
}

/// English (US) with the plain US keyboard.
fn us_keyboard(layout: HKL) -> bool {
    layout.0 as usize & 0xFFFF_FFFF == 0x0409_0409
}

/// Name for the menu, e.g. "English (United States)".
pub fn name(layout: HKL) -> String {
    let name = locale_info(layout, LOCALE_SLOCALIZEDDISPLAYNAME);
    if name.is_empty() {
        format!("{:08X}", layout.0 as usize)
    } else {
        name
    }
}

fn badge(iso: &str) -> String {
    if iso.is_empty() {
        return "?".into();
    }
    iso.chars().take(3).collect::<String>().to_uppercase()
}

fn locale_info(layout: HKL, kind: u32) -> String {
    let language = (layout.0 as usize & 0xFFFF) as u32;
    let mut locale = [0u16; 85];
    let mut out = [0u16; 128];
    // SAFETY: local buffers; LCIDToLocaleName NUL-terminates the locale name.
    unsafe {
        if LCIDToLocaleName(language, Some(&mut locale), 0) == 0 {
            return String::new();
        }
        if GetLocaleInfoEx(PCWSTR(locale.as_ptr()), kind, Some(&mut out)) == 0 {
            return String::new();
        }
    }
    from_wide(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badges() {
        assert_eq!(badge("en"), "EN");
        assert_eq!(badge("haw"), "HAW");
        assert_eq!(badge(""), "?");
        assert!(us_keyboard(HKL(0x0409_0409 as *mut _)));
        assert!(!us_keyboard(HKL(0x0809_0809 as *mut _)));
        assert!(!us_keyboard(HKL(0x0409_0421 as *mut _)));
        assert_eq!(label(HKL(0x0409_0409 as *mut _), InputLabel::Country), "A");
    }
}
