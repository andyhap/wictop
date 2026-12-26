//! "Choose picture" dialog (IFileOpenDialog) on its own thread so the bar is not blocked. The result is
//! kept in memory and announced through `Notify`; the path is never logged.

use std::sync::Mutex;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST,
    SIGDN_FILESYSPATH,
};

use super::Notify;

static PICKED: Mutex<Option<String>> = Mutex::new(None);

/// Last picked path (taken once).
pub fn take() -> Option<String> {
    PICKED.lock().ok().and_then(|mut p| p.take())
}

/// Writes `s` as a basic TOML string ("..."), escaping `\` and `"`.
pub fn toml_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// File name (no folder) for display; empty if the path is empty.
pub fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or("").to_string()
}

/// Opens the dialog on a worker thread; `done` is posted only if the user picks a file.
pub fn pick_image(owner: HWND, done: Notify) {
    let owner = owner.0 as isize;
    std::thread::spawn(move || {
        // SAFETY: COM in its own apartment; local dialog object; the string is freed after copying.
        unsafe {
            if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
                return;
            }
            let picked = (|| -> Option<String> {
                let dlg: IFileOpenDialog =
                    CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
                let opts = dlg.GetOptions().ok()?;
                dlg.SetOptions(opts | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST)
                    .ok()?;
                let filters = [
                    COMDLG_FILTERSPEC {
                        pszName: w!("Images"),
                        pszSpec: w!("*.png;*.ico;*.jpg;*.jpeg;*.bmp;*.gif"),
                    },
                    COMDLG_FILTERSPEC {
                        pszName: w!("All files"),
                        pszSpec: w!("*.*"),
                    },
                ];
                dlg.SetFileTypes(&filters).ok()?;
                dlg.SetTitle(&HSTRING::from("Choose a logo")).ok()?;
                dlg.Show(Some(HWND(owner as *mut _))).ok()?;
                let item = dlg.GetResult().ok()?;
                let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
                let path = PCWSTR(name.0).to_string().ok();
                CoTaskMemFree(Some(name.0 as *const _));
                path
            })();
            CoUninitialize();
            if let Some(p) = picked {
                if let Ok(mut slot) = PICKED.lock() {
                    *slot = Some(p);
                }
                done.post(0);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toml_string_escapes_and_round_trips() {
        assert_eq!(toml_string(r"C:\Pics\a.png"), r#""C:\\Pics\\a.png""#);
        assert_eq!(toml_string(r#"a"b"#), r#""a\"b""#);
        let v: toml::Value =
            toml::from_str(&format!("p = {}", toml_string(r#"C:\x "y"\z.png"#))).unwrap();
        assert_eq!(v["p"].as_str(), Some(r#"C:\x "y"\z.png"#));
    }

    #[test]
    fn file_name_only() {
        assert_eq!(file_name(r"C:\Users\me\Pictures\logo.png"), "logo.png");
        assert_eq!(file_name("a/b/c.ico"), "c.ico");
        assert_eq!(file_name(""), "");
    }
}
