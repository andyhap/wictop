//! Location and writing of wictop's files (`config.toml`, `order.txt`).
//!
//! - ATOMIC writes: write `<name>.tmp` in the same folder, then rename over. The old file is never half
//!   written, even on power loss or a failed write.
//! - Exe folder not writable (e.g. Program Files): config is read/written in `%APPDATA%\wictop`.
//! - Write failures are NOT silent: Settings uses `save_failed()` for a small indicator.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const CONFIG: &str = "config.toml";
static SAVE_FAILED: AtomicBool = AtomicBool::new(false);

/// The last save failed (in every location).
pub fn save_failed() -> bool {
    SAVE_FAILED.load(Ordering::Relaxed)
}

/// Atomic write: `.tmp` in the same folder, then rename over. On failure the old file is intact.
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

/// The folder is writable (tries creating and deleting a small file).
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

/// Picks the config location. Order: (1) next to the exe if the file exists and the folder is writable;
/// (2) `%APPDATA%\wictop` if the file exists there; (3) next to the exe if it exists (read-only); (4) fresh
/// install: next to the exe if writable, else `%APPDATA%\wictop`.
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

/// Writes `content` to `path`; if that fails and `path` isn't in `%APPDATA%\wictop`, tries there.
/// Returns the location written. The result is recorded for `save_failed()`.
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

/// Saves the config (atomic, with the `%APPDATA%\wictop` fallback).
pub fn save_config(content: &str) -> std::io::Result<PathBuf> {
    save_to(&config_path(), appdata_dir().as_deref(), content.as_bytes())
}

/// Saves a companion file (e.g. `order.txt`) in the config folder.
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

/// Reads a companion file: config folder first, then `%APPDATA%\wictop` (where fallback writes land).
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
        write_atomic(&f, b"old").unwrap();
        write_atomic(&f, b"new").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"new");
        assert!(!d.join("config.toml.tmp").exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn failed_write_keeps_the_old_file_intact() {
        let d = temp("fail");
        let f = d.join("config.toml");
        fs::write(&f, b"intact").unwrap();
        // `.tmp` is a folder: File::create fails, so the write fails before the rename.
        fs::create_dir(d.join("config.toml.tmp")).unwrap();
        assert!(write_atomic(&f, b"partial").is_err());
        assert_eq!(fs::read(&f).unwrap(), b"intact");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn unwritable_exe_dir_falls_back_to_appdata() {
        let (exe, app) = (temp("exe"), temp("app"));
        // Fresh install, exe folder not writable -> APPDATA.
        assert_eq!(
            pick(Some(&exe), Some(&app), |_| false),
            app.join("config.toml")
        );
        // Fresh install, writable -> next to the exe.
        assert_eq!(
            pick(Some(&exe), Some(&app), |_| true),
            exe.join("config.toml")
        );
        // File next to the exe but folder not writable, APPDATA empty -> still read from next to the exe.
        fs::write(exe.join("config.toml"), "x").unwrap();
        assert_eq!(
            pick(Some(&exe), Some(&app), |_| false),
            exe.join("config.toml")
        );
        // ...and once APPDATA has a copy, APPDATA wins.
        fs::write(app.join("config.toml"), "y").unwrap();
        assert_eq!(
            pick(Some(&exe), Some(&app), |_| false),
            app.join("config.toml")
        );
        // Writable and present in both places -> next to the exe.
        assert_eq!(
            pick(Some(&exe), Some(&app), |_| true),
            exe.join("config.toml")
        );
        let _ = (fs::remove_dir_all(&exe), fs::remove_dir_all(&app));
    }

    #[test]
    fn save_falls_back_when_the_first_location_fails() {
        let (blocked, app) = (temp("blocked"), temp("app2"));
        // First target fails: `config.toml` is a folder, so renaming over it fails.
        fs::create_dir(blocked.join("config.toml")).unwrap();
        let wrote = save_to(&blocked.join("config.toml"), Some(&app), b"data").unwrap();
        assert_eq!(wrote, app.join("config.toml"));
        assert_eq!(fs::read(&wrote).unwrap(), b"data");
        assert!(!save_failed());
        // Both locations fail -> error and the failure flag is set.
        fs::create_dir(app.join("order.txt")).unwrap();
        fs::create_dir(blocked.join("order.txt")).unwrap();
        assert!(save_to(&blocked.join("order.txt"), Some(&app), b"x").is_err());
        assert!(save_failed());
        let _ = (fs::remove_dir_all(&blocked), fs::remove_dir_all(&app));
    }
}
