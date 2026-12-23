//! Registry HKCU (hanya). Akar kunci bisa diganti supaya tes memakai subkunci uji
//! (`Software\wictop-installer-test\...`) dan tidak menyentuh Run/Uninstall milik pengguna.

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER,
    REG_DWORD, REG_SZ, RRF_RT_REG_SZ,
};

use crate::plan::RegValue;

const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\wictop";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
/// Nama nilai Run milik wictop (satu-satunya nilai Run yang disentuh).
pub const RUN_VALUE: &str = "wictop";

/// Lokasi kunci; produksi = kunci Windows sungguhan, tes = di bawah awalan uji.
#[derive(Clone, Debug)]
pub struct Roots {
    pub uninstall: String,
    pub run: String,
    pub approved: String,
}

impl Roots {
    pub fn system() -> Self {
        Self {
            uninstall: UNINSTALL.into(),
            run: RUN.into(),
            approved: APPROVED.into(),
        }
    }

    #[cfg(test)]
    pub fn test(tag: &str) -> Self {
        let p = format!(r"Software\wictop-installer-test\{tag}");
        Self {
            uninstall: format!(r"{p}\Uninstall\wictop"),
            run: format!(r"{p}\Run"),
            approved: format!(r"{p}\Approved"),
        }
    }

    #[cfg(test)]
    pub fn test_base(tag: &str) -> String {
        format!(r"Software\wictop-installer-test\{tag}")
    }
}

pub fn set_str(key: &str, name: &str, value: &str) -> Result<(), String> {
    let wide: Vec<u16> = value.encode_utf16().chain([0]).collect();
    let (k, n) = (HSTRING::from(key), HSTRING::from(name));
    // SAFETY: panjang dalam byte termasuk NUL penutup; string hidup selama panggilan.
    let st = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(k.as_ptr()),
            PCWSTR(n.as_ptr()),
            REG_SZ.0,
            Some(wide.as_ptr().cast()),
            (wide.len() * 2) as u32,
        )
    };
    st.ok()
        .map_err(|e| format!("registry write failed: {}", e.message()))
}

pub fn set_dword(key: &str, name: &str, value: u32) -> Result<(), String> {
    let (k, n) = (HSTRING::from(key), HSTRING::from(name));
    // SAFETY: 4 byte DWORD; string hidup selama panggilan.
    let st = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(k.as_ptr()),
            PCWSTR(n.as_ptr()),
            REG_DWORD.0,
            Some((&value as *const u32).cast()),
            4,
        )
    };
    st.ok()
        .map_err(|e| format!("registry write failed: {}", e.message()))
}

pub fn set_value(key: &str, name: &str, v: &RegValue) -> Result<(), String> {
    match v {
        RegValue::Str(s) => set_str(key, name, s),
        RegValue::Dword(d) => set_dword(key, name, *d),
    }
}

pub fn get_str(key: &str, name: &str) -> Option<String> {
    let (k, n) = (HSTRING::from(key), HSTRING::from(name));
    let mut size = 0u32;
    // SAFETY: hanya menanyakan ukuran.
    let st = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(k.as_ptr()),
            PCWSTR(n.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    if st != ERROR_SUCCESS || size == 0 {
        return None;
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2)];
    // SAFETY: buf cukup besar untuk `size` byte.
    let st = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(k.as_ptr()),
            PCWSTR(n.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if st != ERROR_SUCCESS {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// Hapus satu nilai; tidak ada = sudah bersih.
pub fn delete_value(key: &str, name: &str) -> Result<(), String> {
    let (k, n) = (HSTRING::from(key), HSTRING::from(name));
    // SAFETY: string hidup selama panggilan.
    let st =
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(n.as_ptr())) };
    if st == ERROR_SUCCESS || st == ERROR_FILE_NOT_FOUND || st == ERROR_PATH_NOT_FOUND {
        Ok(())
    } else {
        Err(format!("registry delete failed ({})", st.0))
    }
}

/// Hapus satu kunci beserta isinya (hanya dipakai untuk kunci Uninstall\wictop milik kita).
pub fn delete_tree(key: &str) -> Result<(), String> {
    let k = HSTRING::from(key);
    // SAFETY: string hidup selama panggilan.
    let st = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr())) };
    if st == ERROR_SUCCESS || st == ERROR_FILE_NOT_FOUND || st == ERROR_PATH_NOT_FOUND {
        Ok(())
    } else {
        Err(format!("registry delete failed ({})", st.0))
    }
}
