//! Bahasa input / layout keyboard aplikasi aktif.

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

/// Layout yang aktif di thread jendela `target`.
pub fn current(target: HWND) -> HKL {
    // SAFETY: jendela yang sudah hilang memberi thread 0 = layout thread kita sendiri.
    unsafe { GetKeyboardLayout(GetWindowThreadProcessId(target, None)) }
}

pub fn installed() -> Vec<HKL> {
    // SAFETY: panggilan pertama menanyakan jumlah, kedua mengisi buffer seukuran itu.
    unsafe {
        let n = GetKeyboardLayoutList(None).max(0) as usize;
        let mut list = vec![HKL::default(); n];
        let got = GetKeyboardLayoutList(Some(&mut list)).max(0) as usize;
        list.truncate(got);
        list
    }
}

/// Minta aplikasi `target` berganti layout.
pub fn switch(target: HWND, layout: HKL) {
    // SAFETY: pesan tanpa pointer.
    unsafe {
        let _ = PostMessageW(
            Some(target),
            WM_INPUTLANGCHANGEREQUEST,
            WPARAM(0),
            LPARAM(layout.0 as isize),
        );
    }
}

/// Huruf badge: kode negara ("A" untuk keyboard US) atau kode bahasa ("EN").
pub fn label(layout: HKL, kind: InputLabel) -> String {
    match kind {
        InputLabel::Language => badge(&locale_info(layout, LOCALE_SISO639LANGNAME)),
        InputLabel::Country if us_keyboard(layout) => "A".into(),
        InputLabel::Country => badge(&locale_info(layout, LOCALE_SISO3166CTRYNAME)),
    }
}

/// Bahasa Inggris (AS) dengan keyboard US biasa.
fn us_keyboard(layout: HKL) -> bool {
    layout.0 as usize & 0xFFFF_FFFF == 0x0409_0409
}

/// Nama untuk menu, mis. "English (United States)".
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
    // SAFETY: buffer lokal; nama locale diakhiri NUL oleh LCIDToLocaleName.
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
