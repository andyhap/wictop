//! Log crash permanen: hook panic menambah satu entri ke `%LOCALAPPDATA%\wictop\crash.log`.
//!
//! Build memakai `panic = "abort"` dan binari di-strip, jadi tanpa log ini pesan panic hilang.
//! Isi entri sengaja kecil: waktu, versi, lokasi, pesan (dipotong), nama thread. Tanpa dump memori
//! dan tanpa backtrace. Semua kegagalan I/O diabaikan: hook tidak boleh memicu panic lagi.

use std::io::Write;
use std::path::{Path, PathBuf};

/// Batas ukuran file; bila terlampaui, bagian lama dibuang.
pub const MAX_BYTES: usize = 64 * 1024;
/// Batas panjang pesan panic (karakter).
const MAX_MESSAGE: usize = 300;

/// Potong ke `max` karakter (bukan byte) dan tambahkan "..." bila terpotong.
pub fn truncate_chars(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}...", &s[..i]),
        None => s.to_string(),
    }
}

/// Ganti isi profil pengguna dengan `%USERPROFILE%` supaya nama akun tidak ikut tertulis.
pub fn mask_profile(text: &str, profile: Option<&str>) -> String {
    match profile {
        Some(p) if p.len() > 3 => text.replace(p, "%USERPROFILE%"),
        _ => text.to_string(),
    }
}

/// Satu entri log (satu blok, diakhiri baris kosong). Satu baris per kolom, pesan satu baris.
pub fn format_entry(
    time: &str,
    version: &str,
    location: &str,
    message: &str,
    thread: &str,
    profile: Option<&str>,
) -> String {
    let message =
        truncate_chars(&mask_profile(message, profile), MAX_MESSAGE).replace(['\r', '\n'], " ");
    let location = mask_profile(location, profile);
    format!(
        "[{time}] wictop {version}\n  lokasi : {location}\n  pesan  : {message}\n  thread : {thread}\n\n"
    )
}

/// Gabungkan `old` dan `entry`; bila lebih dari `max` byte, buang bagian lama (mulai di batas entri).
pub fn rotate(old: &str, entry: &str, max: usize) -> String {
    let mut all = String::with_capacity(old.len() + entry.len());
    all.push_str(old);
    all.push_str(entry);
    if all.len() <= max {
        return all;
    }
    let mut cut = all.len() - max;
    while cut < all.len() && !all.is_char_boundary(cut) {
        cut += 1;
    }
    // Mulai di awal entri berikutnya bila ada ("\n[" setelah baris kosong).
    let tail = &all[cut..];
    match tail.find("\n\n[") {
        Some(i) => tail[i + 2..].to_string(),
        None => tail.to_string(),
    }
}

/// Tambahkan `entry` ke `path` (membuat folder bila perlu). Galat diabaikan.
pub fn append(path: &Path, entry: &str, max: usize) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let old = std::fs::read(path)
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .unwrap_or_default();
    let all = rotate(&old, entry, max);
    if let Ok(mut f) = std::fs::File::create(path) {
        let _ = f.write_all(all.as_bytes());
    }
}

/// Lokasi log: `%LOCALAPPDATA%\wictop\crash.log`.
pub fn default_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("wictop").join("crash.log"))
}

fn version() -> String {
    match option_env!("WICTOP_GIT") {
        Some(g) if !g.is_empty() => format!("{} ({g})", env!("CARGO_PKG_VERSION")),
        _ => env!("CARGO_PKG_VERSION").to_string(),
    }
}

fn local_time() -> String {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: GetLocalTime tidak punya prasyarat.
    let t = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

/// Dipanggil dari hook panic. Tidak pernah panic; semua galat diabaikan.
pub fn record(info: &std::panic::PanicHookInfo<'_>) {
    let Some(path) = default_path() else {
        return;
    };
    let location = info
        .location()
        .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
        .unwrap_or_else(|| "?".to_string());
    let payload = info.payload();
    let message = payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "(bukan teks)".to_string());
    let thread = std::thread::current();
    let profile = std::env::var("USERPROFILE").ok();
    let entry = format_entry(
        &local_time(),
        &version(),
        &location,
        &message,
        thread.name().unwrap_or("(tanpa nama)"),
        profile.as_deref(),
    );
    append(&path, &entry, MAX_BYTES);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncates_by_chars_not_bytes() {
        assert_eq!(truncate_chars("abc", 5), "abc");
        assert_eq!(truncate_chars("abcdef", 3), "abc...");
        assert_eq!(truncate_chars("ééééé", 2), "éé...");
    }

    #[test]
    fn entry_has_all_fields_and_single_line_message() {
        let e = format_entry(
            "2026-12-23 22:47:50",
            "0.1.0 (abc1234)",
            "src/x.rs:10:5",
            "baris1\nbaris2",
            "main",
            None,
        );
        for part in [
            "2026-12-23 22:47:50",
            "0.1.0 (abc1234)",
            "src/x.rs:10:5",
            "baris1 baris2",
            "main",
        ] {
            assert!(e.contains(part), "{part}");
        }
        assert!(e.ends_with("\n\n"));
    }

    #[test]
    fn long_message_is_cut_to_300() {
        let long = "x".repeat(1000);
        let e = format_entry("t", "v", "l", &long, "th", None);
        let line = e.lines().find(|l| l.contains("pesan")).unwrap();
        assert!(line.len() < 330, "{}", line.len());
        assert!(line.ends_with("..."));
    }

    #[test]
    fn profile_is_masked() {
        let e = format_entry(
            "t",
            "v",
            r"C:\Users\someone\src\a.rs:1:1",
            r"gagal membuka C:\Users\someone\x.txt",
            "th",
            Some(r"C:\Users\someone"),
        );
        assert!(!e.contains("someone"));
        assert!(e.contains("%USERPROFILE%"));
    }

    #[test]
    fn rotation_keeps_size_bounded_and_newest_entry() {
        let mut log = String::new();
        for i in 0..50 {
            let e = format_entry("t", "v", "l", &format!("masalah-{i}"), "th", None);
            log = rotate(&log, &e, 600);
            assert!(log.len() <= 600);
        }
        assert!(log.contains("masalah-49"));
        assert!(!log.contains("masalah-0 "));
        // Mulai di awal entri utuh.
        assert!(log.starts_with('['));
    }

    #[test]
    fn append_writes_and_rotates_in_temp_dir() {
        let dir = std::env::temp_dir().join(format!("wictop-crashlog-test-{}", std::process::id()));
        let path = dir.join("sub").join("crash.log");
        let _ = std::fs::remove_dir_all(&dir);
        for i in 0..40 {
            append(
                &path,
                &format_entry("t", "v", "l", &format!("m{i}"), "th", None),
                500,
            );
        }
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.len() <= 500);
        assert!(text.contains("m39"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
