//! Auto-start per pengguna: HKCU\...\Run. Tidak butuh admin.

use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

const KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const VALUE: PCWSTR = w!("wictop");

pub fn enabled() -> bool {
    // SAFETY: hanya menanyakan keberadaan nilai.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            KEY,
            VALUE,
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        )
        .is_ok()
    }
}

pub fn set(on: bool) -> Result<()> {
    if !on {
        // SAFETY: konstanta string valid.
        let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, VALUE) };
        return if status == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            status.ok()
        };
    }
    let exe = std::env::current_exe()?;
    let command: Vec<u16> = format!("\"{}\"", exe.display())
        .encode_utf16()
        .chain([0])
        .collect();
    // SAFETY: panjang dalam byte termasuk NUL penutup.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            KEY,
            VALUE,
            REG_SZ.0,
            Some(command.as_ptr().cast()),
            (command.len() * 2) as u32,
        )
        .ok()
    }
}
