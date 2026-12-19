//! Tab Clipboard di pill (spesifikasi 4.5): riwayat hanya di RAM (tidak pernah ditulis ke disk
//! atau dicatat ke log), menghormati format pengecualian password manager, maks 20 entri.

use std::ffi::c_void;
use std::path::PathBuf;

use windows::core::w;
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::Shell::{DragQueryFileW, DROPFILES, HDROP};

/// Jumlah entri maksimum dan batas ukuran per entri (RAM tetap kecil, paling buruk ~5 MB).
/// Yang melebihi batas TIDAK disimpan: entri terpotong akan menempel sebagai data rusak.
pub const MAX_ENTRIES: usize = 20;
pub const MAX_TEXT_CHARS: usize = 131_072;
pub const MAX_FILES: u32 = 256;
pub const VISIBLE_ROWS: usize = 4;
pub const FLASH_MS: u64 = 1200;

const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Payload {
    Text(String),
    Files(Vec<PathBuf>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Teks satu baris (baris baru diratakan) atau nama file untuk tampilan.
    pub preview: String,
    pub payload: Payload,
}

#[derive(Default)]
pub struct History {
    pub entries: Vec<Entry>,
    pub scroll: usize,
    /// Baris yang baru diklik: (indeks entri, waktu berakhir flash "Copied" ms).
    pub flash: Option<(usize, u64)>,
    /// Abaikan satu WM_CLIPBOARDUPDATE berikutnya yang berasal dari klik kita sendiri.
    pub ignore_next: bool,
}

impl History {
    pub fn clear(&mut self) {
        self.entries.clear();
        self.scroll = 0;
        self.flash = None;
    }

    pub fn push(&mut self, entry: Entry) {
        if entry.preview.is_empty() {
            return;
        }
        if let Some(pos) = self.entries.iter().position(|e| e.payload == entry.payload) {
            let item = self.entries.remove(pos);
            self.entries.insert(0, item);
        } else {
            self.entries.insert(0, entry);
            self.entries.truncate(MAX_ENTRIES);
        }
        self.scroll = 0;
        self.flash = None;
    }

    pub fn scroll_by(&mut self, delta: isize) {
        let max = self.entries.len().saturating_sub(VISIBLE_ROWS);
        let next = (self.scroll as isize + delta).clamp(0, max as isize) as usize;
        self.scroll = next;
    }

    /// Baca clipboard saat ini (hanya dipanggil bila config `clipboard = true`), hormati format
    /// pengecualian (ExcludeClipboardContentFromMonitorProcessing, CanIncludeInClipboardHistory=0).
    pub fn capture(&mut self, hwnd: HWND) {
        if self.ignore_next {
            self.ignore_next = false;
            return;
        }
        if let Some(entry) = read_clipboard(hwnd) {
            self.push(entry);
        }
    }

    /// Salin ulang entri ke clipboard dan mulai flash "Copied" 1,2 dtk.
    pub fn copy(&mut self, index: usize, hwnd: HWND, now_ms: u64) -> bool {
        let Some(entry) = self.entries.get(index) else {
            return false;
        };
        if write_clipboard(hwnd, &entry.payload) {
            self.ignore_next = true;
            self.flash = Some((index, now_ms.saturating_add(FLASH_MS)));
            true
        } else {
            false
        }
    }

    /// True bila flash masih aktif pada `now_ms`.
    pub fn is_flashing(&self, index: usize, now_ms: u64) -> bool {
        self.flash
            .is_some_and(|(i, until)| i == index && now_ms < until)
    }

    pub fn expire_flash(&mut self, now_ms: u64) -> bool {
        if self.flash.is_some_and(|(_, until)| now_ms >= until) {
            self.flash = None;
            return true;
        }
        false
    }
}

/// Ratakan baris baru dan spasi beruntun untuk pratinjau satu baris.
pub fn flatten_preview(text: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for ch in text.chars() {
        if ch.is_control() || ch.is_whitespace() {
            if !out.is_empty() {
                space = true;
            }
        } else {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(ch);
            if out.chars().count() >= 120 {
                break;
            }
        }
    }
    out
}

pub fn files_preview(paths: &[PathBuf]) -> String {
    let Some(first) = paths.first() else {
        return String::new();
    };
    let name = first.file_name().and_then(|s| s.to_str()).unwrap_or("File");
    if paths.len() > 1 {
        format!("{name} (+{})", paths.len() - 1)
    } else {
        name.to_string()
    }
}

fn read_clipboard(hwnd: HWND) -> Option<Entry> {
    // SAFETY: OpenClipboard selalu dipasangkan dengan CloseClipboard; GlobalLock dengan GlobalUnlock.
    unsafe {
        // Cek format pengecualian SEBELUM membaca isi clipboard.
        let fmt_exclude =
            RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
        if fmt_exclude != 0 && IsClipboardFormatAvailable(fmt_exclude).is_ok() {
            return None;
        }
        let fmt_ignore = RegisterClipboardFormatW(w!("Clipboard Viewer Ignore"));
        if fmt_ignore != 0 && IsClipboardFormatAvailable(fmt_ignore).is_ok() {
            return None;
        }
        let fmt_history = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));

        // Pendengar lain (mis. riwayat Windows) bisa sedang memegang clipboard.
        if !(0..4).any(|attempt| {
            if attempt > 0 {
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
            OpenClipboard(Some(hwnd)).is_ok()
        }) {
            return None;
        }
        let result = (|| {
            if fmt_history != 0 && IsClipboardFormatAvailable(fmt_history).is_ok() {
                if let Ok(h) = GetClipboardData(fmt_history) {
                    let ptr = GlobalLock(HGLOBAL(h.0));
                    let allow = if !ptr.is_null() {
                        let v = *(ptr as *const u32);
                        let _ = GlobalUnlock(HGLOBAL(h.0));
                        v != 0
                    } else {
                        true
                    };
                    if !allow {
                        return None;
                    }
                }
            }

            if IsClipboardFormatAvailable(CF_HDROP).is_ok() {
                if let Ok(h) = GetClipboardData(CF_HDROP) {
                    let hdrop = HDROP(h.0);
                    let count = DragQueryFileW(hdrop, u32::MAX, None);
                    if count > MAX_FILES {
                        return None;
                    }
                    if count > 0 {
                        let mut paths = Vec::with_capacity(count as usize);
                        let mut buf = [0u16; 1024];
                        for i in 0..count {
                            let len = DragQueryFileW(hdrop, i, Some(&mut buf)) as usize;
                            if len > 0 {
                                paths.push(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
                            }
                        }
                        if !paths.is_empty() {
                            let preview = files_preview(&paths);
                            return Some(Entry {
                                preview,
                                payload: Payload::Files(paths),
                            });
                        }
                    }
                }
            }

            if IsClipboardFormatAvailable(CF_UNICODETEXT).is_ok() {
                if let Ok(h) = GetClipboardData(CF_UNICODETEXT) {
                    let ptr = GlobalLock(HGLOBAL(h.0));
                    if !ptr.is_null() {
                        let mut len = 0usize;
                        let p = ptr as *const u16;
                        while len <= MAX_TEXT_CHARS && *p.add(len) != 0 {
                            len += 1;
                        }
                        if len > MAX_TEXT_CHARS {
                            let _ = GlobalUnlock(HGLOBAL(h.0));
                            return None;
                        }
                        let text = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
                        let _ = GlobalUnlock(HGLOBAL(h.0));
                        let preview = flatten_preview(&text);
                        if !preview.is_empty() {
                            return Some(Entry {
                                preview,
                                payload: Payload::Text(text),
                            });
                        }
                    }
                }
            }
            None
        })();
        let _ = CloseClipboard();
        result
    }
}

fn write_clipboard(hwnd: HWND, payload: &Payload) -> bool {
    // SAFETY: OpenClipboard selalu ditutup; memori GMEM_MOVEABLE diserahkan ke clipboard bila berhasil.
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return false;
        }
        let ok = (|| {
            if EmptyClipboard().is_err() {
                return false;
            }
            match payload {
                Payload::Text(text) => {
                    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
                    let bytes = wide.len() * 2;
                    let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, bytes) else {
                        return false;
                    };
                    let ptr = GlobalLock(hmem);
                    if ptr.is_null() {
                        return false;
                    }
                    std::ptr::copy_nonoverlapping(
                        wide.as_ptr() as *const u8,
                        ptr as *mut u8,
                        bytes,
                    );
                    let _ = GlobalUnlock(hmem);
                    SetClipboardData(CF_UNICODETEXT, Some(HANDLE(hmem.0))).is_ok()
                }
                Payload::Files(paths) => {
                    let mut wide: Vec<u16> = Vec::new();
                    for p in paths {
                        wide.extend(p.as_os_str().to_string_lossy().encode_utf16());
                        wide.push(0);
                    }
                    wide.push(0);
                    let header_size = size_of::<DROPFILES>();
                    let bytes = header_size + wide.len() * 2;
                    let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, bytes) else {
                        return false;
                    };
                    let ptr = GlobalLock(hmem);
                    if ptr.is_null() {
                        return false;
                    }
                    let df = DROPFILES {
                        pFiles: header_size as u32,
                        fWide: true.into(),
                        ..Default::default()
                    };
                    std::ptr::write(ptr as *mut DROPFILES, df);
                    std::ptr::copy_nonoverlapping(
                        wide.as_ptr() as *const c_void,
                        (ptr as *mut u8).add(header_size) as *mut c_void,
                        wide.len() * 2,
                    );
                    let _ = GlobalUnlock(hmem);
                    SetClipboardData(CF_HDROP, Some(HANDLE(hmem.0))).is_ok()
                }
            }
        })();
        let _ = CloseClipboard();
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flatten_dedup_cap_and_scroll() {
        assert_eq!(flatten_preview("  hello\r\n  world\t! "), "hello world !");
        assert_eq!(
            files_preview(&[PathBuf::from(r"C:\a\report.pdf")]),
            "report.pdf"
        );
        assert_eq!(
            files_preview(&[
                PathBuf::from(r"C:\a\one.txt"),
                PathBuf::from(r"C:\a\two.txt")
            ]),
            "one.txt (+1)"
        );

        let mut h = History::default();
        for i in 0..25 {
            h.push(Entry {
                preview: format!("item {i}"),
                payload: Payload::Text(format!("item {i}")),
            });
        }
        assert_eq!(h.entries.len(), MAX_ENTRIES);
        assert_eq!(h.entries[0].preview, "item 24");
        // Duplikat naik ke paling atas tanpa menambah jumlah.
        h.push(Entry {
            preview: "item 10".into(),
            payload: Payload::Text("item 10".into()),
        });
        assert_eq!(h.entries.len(), MAX_ENTRIES);
        assert_eq!(h.entries[0].preview, "item 10");

        h.scroll_by(100);
        assert_eq!(h.scroll, MAX_ENTRIES - VISIBLE_ROWS);
        h.scroll_by(-100);
        assert_eq!(h.scroll, 0);
        h.clear();
        assert!(h.entries.is_empty());
    }
}
