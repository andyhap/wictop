//! Lokasi dan penulisan file milik wictop (`config.toml`, `order.txt`).
//!
//! - Penulisan ATOMIK: tulis ke `<nama>.tmp` di folder yang sama, lalu rename (timpa). File lama
//!   tidak pernah setengah tertulis, walau listrik mati atau penulisan gagal.
//! - Folder exe tak bisa ditulis (mis. Program Files): config dibaca/ditulis di `%APPDATA%\wictop`.
//! - Kegagalan tulis TIDAK diam-diam: `save_failed()` dipakai Settings untuk indikator kecil.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const CONFIG: &str = "config.toml";
static SAVE_FAILED: AtomicBool = AtomicBool::new(false);

/// Penyimpanan terakhir gagal (di semua lokasi).
pub fn save_failed() -> bool {
    SAVE_FAILED.load(Ordering::Relaxed)
}

/// Tulis atomik: `.tmp` di folder yang sama lalu rename menimpa. Gagal = file lama utuh.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let result = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Folder bisa ditulis (coba buat dan hapus file kecil).
fn dir_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".wictop-write-test-{}", std::process::id()));
    let ok = fs::File::create(&probe).is_ok();
    let _ = fs::remove_file(&probe);
    ok
}

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
}

fn appdata_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("wictop"))
}

/// Pilih lokasi config. Urutan: (1) sebelah exe bila file ada dan folder bisa ditulis; (2)
/// `%APPDATA%\wictop` bila filenya ada; (3) sebelah exe bila filenya ada (hanya baca); (4) pasang baru:
/// sebelah exe bila bisa ditulis, kalau tidak `%APPDATA%\wictop`.
pub fn pick(
    exe: Option<&Path>,
    appdata: Option<&Path>,
    writable: impl Fn(&Path) -> bool,
) -> PathBuf {
    let beside = exe.map(|d| d.join(CONFIG));
    let roaming = appdata.map(|d| d.join(CONFIG));
    if let (Some(b), Some(d)) = (&beside, exe) {
        if b.is_file() && writable(d) {
            return b.clone();
        }
    }
    if let Some(r) = roaming.as_ref().filter(|r| r.is_file()) {
        return r.clone();
    }
    if let Some(b) = beside.as_ref().filter(|b| b.is_file()) {
        return b.clone();
    }
    if let (Some(b), Some(d)) = (&beside, exe) {
        if writable(d) {
            return b.clone();
        }
    }
    roaming.or(beside).unwrap_or_else(|| PathBuf::from(CONFIG))
}

pub fn config_path() -> PathBuf {
    pick(exe_dir().as_deref(), appdata_dir().as_deref(), dir_writable)
}

/// Tulis `content` ke `path`; bila gagal dan `path` bukan di `%APPDATA%\wictop`, coba di sana.
/// Mengembalikan lokasi yang berhasil ditulis. Hasil dicatat untuk `save_failed()`.
fn save_to(path: &Path, fallback_dir: Option<&Path>, content: &[u8]) -> std::io::Result<PathBuf> {
    let name = path.file_name().map(PathBuf::from).unwrap_or_default();
    let first = write_atomic(path, content);
    let result = match first {
        Ok(()) => Ok(path.to_path_buf()),
        Err(e) => match fallback_dir {
            Some(dir) if path.parent() != Some(dir) => fs::create_dir_all(dir)
                .and_then(|()| write_atomic(&dir.join(&name), content))
                .map(|()| dir.join(&name))
                .map_err(|_| e),
            _ => Err(e),
        },
    };
    SAVE_FAILED.store(result.is_err(), Ordering::Relaxed);
    result
}

/// Simpan config (atomik, dengan cadangan `%APPDATA%\wictop`).
pub fn save_config(content: &str) -> std::io::Result<PathBuf> {
    save_to(&config_path(), appdata_dir().as_deref(), content.as_bytes())
}

/// Simpan file pendamping config (mis. `order.txt`) di folder config yang sama.
pub fn save_sibling(name: &str, content: &str) -> std::io::Result<PathBuf> {
    let dir = config_path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    save_to(
        &dir.join(name),
        appdata_dir().as_deref(),
        content.as_bytes(),
    )
}

/// Baca file pendamping: folder config dulu, lalu `%APPDATA%\wictop` (hasil cadangan tulis).
pub fn read_sibling(name: &str) -> Option<String> {
    let dir = config_path().parent().map(Path::to_path_buf);
    dir.into_iter()
        .chain(appdata_dir())
        .find_map(|d| fs::read_to_string(d.join(name)).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wictop-persist-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn write_replaces_and_leaves_no_tmp() {
        let d = temp("replace");
        let f = d.join("config.toml");
        write_atomic(&f, b"lama").unwrap();
        write_atomic(&f, b"baru").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"baru");
        assert!(!d.join("config.toml.tmp").exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn failed_write_keeps_the_old_file_intact() {
        let d = temp("fail");
        let f = d.join("config.toml");
        fs::write(&f, b"utuh").unwrap();
        // `.tmp` berupa folder: File::create gagal, jadi penulisan gagal sebelum rename.
        fs::create_dir(d.join("config.toml.tmp")).unwrap();
        assert!(write_atomic(&f, b"setengah").is_err());
        assert_eq!(fs::read(&f).unwrap(), b"utuh");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn unwritable_exe_dir_falls_back_to_appdata() {
        let (exe, app) = (temp("exe"), temp("app"));
        // Pasang baru, folder exe tidak bisa ditulis -> APPDATA.
        assert_eq!(
            pick(Some(&exe), Some(&app), |_| false),
            app.join("config.toml")
        );
        // Pasang baru, bisa ditulis -> sebelah exe.
        assert_eq!(
            pick(Some(&exe), Some(&app), |_| true),
            exe.join("config.toml")
        );
        // File ada sebelah exe tapi folder tak bisa ditulis, APPDATA kosong -> tetap dibaca dari exe.
        fs::write(exe.join("config.toml"), "x").unwrap();
        assert_eq!(
            pick(Some(&exe), Some(&app), |_| false),
            exe.join("config.toml")
        );
        // ...dan begitu APPDATA punya salinan, APPDATA menang.
        fs::write(app.join("config.toml"), "y").unwrap();
        assert_eq!(
            pick(Some(&exe), Some(&app), |_| false),
            app.join("config.toml")
        );
        // Bisa ditulis dan ada di dua tempat -> sebelah exe.
        assert_eq!(
            pick(Some(&exe), Some(&app), |_| true),
            exe.join("config.toml")
        );
        let _ = (fs::remove_dir_all(&exe), fs::remove_dir_all(&app));
    }

    #[test]
    fn save_falls_back_when_the_first_location_fails() {
        let (blocked, app) = (temp("blocked"), temp("app2"));
        // Target pertama gagal: `config.toml` adalah folder sehingga rename menimpanya gagal.
        fs::create_dir(blocked.join("config.toml")).unwrap();
        let wrote = save_to(&blocked.join("config.toml"), Some(&app), b"isi").unwrap();
        assert_eq!(wrote, app.join("config.toml"));
        assert_eq!(fs::read(&wrote).unwrap(), b"isi");
        assert!(!save_failed());
        // Kedua lokasi gagal -> error dan penanda gagal menyala.
        fs::create_dir(app.join("order.txt")).unwrap();
        fs::create_dir(blocked.join("order.txt")).unwrap();
        assert!(save_to(&blocked.join("order.txt"), Some(&app), b"x").is_err());
        assert!(save_failed());
        let _ = (fs::remove_dir_all(&blocked), fs::remove_dir_all(&app));
    }
}
