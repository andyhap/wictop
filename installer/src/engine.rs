//! Pasang/copot. Semua lokasi (registry, %APPDATA%, Start Menu, ...) datang dari `Env` sehingga tes
//! (semuanya #[ignore]) bisa memakai subkunci dan folder sementara.

use std::fs;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::plan::{self, ConfigPlan, RunAction};
use crate::{proc, reg, shortcut};

pub const E_GENERIC: i32 = 1;
pub const E_ARGS: i32 = 2;
pub const E_FOREIGN: i32 = 3;
pub const E_RUNNING: i32 = 4;
pub const E_NO_PAYLOAD: i32 = 5;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug)]
pub struct Fail {
    pub msg: String,
    pub code: i32,
}

impl Fail {
    pub fn new(code: i32, msg: impl Into<String>) -> Self {
        Self {
            code,
            msg: msg.into(),
        }
    }
}

fn io(what: &str, e: std::io::Error) -> Fail {
    Fail::new(E_GENERIC, format!("{what}: {e}"))
}

pub struct Env<'a> {
    pub reg: reg::Roots,
    /// `%APPDATA%\wictop` (lokasi config cadangan yang juga dibaca wictop).
    pub roaming: Option<PathBuf>,
    /// `%LOCALAPPDATA%\wictop` (crash.log).
    pub local_data: Option<PathBuf>,
    /// `...\Start Menu\Programs`.
    pub programs: Option<PathBuf>,
    pub payload: &'a [u8],
    pub default_config: &'a str,
    pub version: &'a str,
    pub setup_exe: PathBuf,
    pub stop_timeout: Duration,
    /// Saat copot, minta wictop menghapus task startup High priority miliknya. Tes: mati (payload palsu).
    pub remove_task: bool,
}

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

impl<'a> Env<'a> {
    pub fn system(payload: &'a [u8], default_config: &'a str, version: &'a str) -> Self {
        Self {
            reg: reg::Roots::system(),
            roaming: env_dir("APPDATA").map(|d| d.join("wictop")),
            local_data: env_dir("LOCALAPPDATA").map(|d| d.join("wictop")),
            programs: env_dir("APPDATA").map(|d| d.join(r"Microsoft\Windows\Start Menu\Programs")),
            payload,
            default_config,
            version,
            setup_exe: std::env::current_exe().unwrap_or_default(),
            stop_timeout: Duration::from_secs(10),
            remove_task: true,
        }
    }

    fn lnk(&self) -> Option<PathBuf> {
        self.programs.as_ref().map(|p| p.join("wictop.lnk"))
    }

    /// Folder pasang yang tercatat di registry (pemasangan sebelumnya / yang dicopot).
    pub fn installed_dir(&self) -> Option<PathBuf> {
        reg::get_str(&self.reg.uninstall, "InstallLocation")
            .and_then(|s| plan::validate_dir(&s).ok())
    }
}

/// Tulis atomik: `.tmp` lalu rename (menimpa).
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let r = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    r
}

/// Nama isi folder (kosong bila folder belum ada).
pub fn list_names(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

pub fn foreign_in(dir: &Path) -> Vec<String> {
    plan::foreign_files(&list_names(dir))
}

/// Pasang atau perbarui. `progress` menerima teks langkah.
pub fn install(
    env: &Env,
    dir: &Path,
    autostart: bool,
    shortcut_on: bool,
    progress: &dyn Fn(&str),
) -> Result<(), Fail> {
    if env.payload.is_empty() {
        return Err(Fail::new(
            E_NO_PAYLOAD,
            "This setup was built without wictop.exe inside.",
        ));
    }
    if let Err(e) = plan::validate_dir(&dir.display().to_string()) {
        return Err(Fail::new(E_ARGS, e.text()));
    }
    let exe = dir.join(plan::EXE);
    let previous = env.installed_dir();
    let update = exe.is_file();

    progress("Closing wictop…");
    proc::stop(dir, env.stop_timeout).map_err(|m| Fail::new(E_RUNNING, m))?;

    progress("Copying files…");
    fs::create_dir_all(dir).map_err(|e| io("couldn't create the install folder", e))?;
    let prev = dir.join(plan::PREV_EXE);
    let mut kept_prev = false;
    if update {
        let _ = fs::remove_file(&prev);
        kept_prev = fs::rename(&exe, &prev).is_ok();
    }
    if let Err(e) = write_atomic(&exe, env.payload) {
        if kept_prev {
            let _ = fs::rename(&prev, &exe);
        }
        return Err(io("couldn't write wictop.exe", e));
    }

    progress("Writing settings…");
    let beside = dir.join(plan::CONFIG).is_file();
    let roaming = env
        .roaming
        .as_ref()
        .is_some_and(|d| d.join(plan::CONFIG).is_file());
    if plan::config_plan(beside, roaming) == ConfigPlan::Write {
        write_atomic(&dir.join(plan::CONFIG), env.default_config.as_bytes())
            .map_err(|e| io("couldn't write config.toml", e))?;
    }

    let uninstaller = dir.join(plan::UNINSTALLER);
    if !plan::same_path(
        &env.setup_exe.display().to_string(),
        &uninstaller.display().to_string(),
    ) {
        let bytes = fs::read(&env.setup_exe).map_err(|e| io("couldn't read the installer", e))?;
        write_atomic(&uninstaller, &bytes).map_err(|e| io("couldn't write uninstall.exe", e))?;
    }

    progress("Registering…");
    let size_kb = u32::try_from(env.payload.len() * 2 / 1024).unwrap_or(u32::MAX);
    for (name, v) in plan::uninstall_values(dir, env.version, size_kb) {
        reg::set_value(&env.reg.uninstall, name, &v).map_err(|m| Fail::new(E_GENERIC, m))?;
    }

    let existing = reg::get_str(&env.reg.run, reg::RUN_VALUE);
    let prev_exe = previous.map(|p| p.join(plan::EXE).display().to_string());
    let new_exe = exe.display().to_string();
    match plan::run_action(
        existing.as_deref(),
        &new_exe,
        prev_exe.as_deref(),
        autostart,
    ) {
        RunAction::Set => {
            reg::set_str(&env.reg.run, reg::RUN_VALUE, &plan::run_command(&exe))
                .map_err(|m| Fail::new(E_GENERIC, m))?;
            // Seperti `wictop --autostart on`: tanpa nilai StartupApproved = diaktifkan.
            reg::delete_value(&env.reg.approved, reg::RUN_VALUE)
                .map_err(|m| Fail::new(E_GENERIC, m))?;
        }
        RunAction::Remove => {
            reg::delete_value(&env.reg.run, reg::RUN_VALUE).map_err(|m| Fail::new(E_GENERIC, m))?;
            reg::delete_value(&env.reg.approved, reg::RUN_VALUE)
                .map_err(|m| Fail::new(E_GENERIC, m))?;
        }
        RunAction::Leave => {}
    }

    if let Some(lnk) = env.lnk() {
        if shortcut_on {
            progress("Creating shortcut…");
            if let Some(parent) = lnk.parent() {
                let _ = fs::create_dir_all(parent);
            }
            shortcut::create(&lnk, &exe, dir, "wictop").map_err(|m| Fail::new(E_GENERIC, m))?;
        } else {
            let _ = fs::remove_file(&lnk);
        }
    }
    Ok(())
}

/// Hasil pencopotan untuk dilaporkan.
pub struct Removed {
    /// Folder pasang masih berisi sesuatu (config yang disimpan, berkas asing).
    pub dir_left: bool,
}

fn remove_if_file(p: &Path) {
    if p.is_file() {
        let _ = fs::remove_file(p);
    }
}

fn rmdir_if_empty(p: &Path) -> bool {
    fs::remove_dir(p).is_ok()
}

/// Copot. `purge` = hapus juga pengaturan (config.toml, order.txt, crash.log).
/// uninstall.exe sendiri dihapus belakangan lewat `schedule_self_delete`.
pub fn uninstall(
    env: &Env,
    dir: &Path,
    purge: bool,
    progress: &dyn Fn(&str),
) -> Result<Removed, Fail> {
    progress("Closing wictop…");
    proc::stop(dir, env.stop_timeout).map_err(|m| Fail::new(E_RUNNING, m))?;

    let exe = dir.join(plan::EXE);
    if env.remove_task {
        progress("Removing startup task…");
        // Task Scheduler diurus wictop sendiri (COM); gagal tidak menghentikan pencopotan.
        proc::remove_startup_task(&exe, Duration::from_secs(5));
    }

    progress("Removing files…");
    for f in [
        plan::EXE,
        plan::PREV_EXE,
        "wictop.exe.tmp",
        "uninstall.exe.tmp",
    ] {
        remove_if_file(&dir.join(f));
    }

    if let Some(lnk) = env.lnk() {
        remove_if_file(&lnk);
    }

    let exe_s = exe.display().to_string();
    if plan::run_removable(
        reg::get_str(&env.reg.run, reg::RUN_VALUE).as_deref(),
        &exe_s,
    ) {
        reg::delete_value(&env.reg.run, reg::RUN_VALUE).map_err(|m| Fail::new(E_GENERIC, m))?;
        reg::delete_value(&env.reg.approved, reg::RUN_VALUE)
            .map_err(|m| Fail::new(E_GENERIC, m))?;
    }
    reg::delete_tree(&env.reg.uninstall).map_err(|m| Fail::new(E_GENERIC, m))?;

    if purge {
        progress("Removing settings…");
        for f in [plan::CONFIG, plan::ORDER] {
            remove_if_file(&dir.join(f));
            remove_if_file(&dir.join(format!("{f}.tmp")));
        }
        if let Some(r) = &env.roaming {
            for f in [plan::CONFIG, plan::ORDER] {
                remove_if_file(&r.join(f));
                remove_if_file(&r.join(format!("{f}.tmp")));
            }
            rmdir_if_empty(r);
        }
        if let Some(l) = &env.local_data {
            for name in list_names(l) {
                if name.to_ascii_lowercase().starts_with("crash.log") {
                    remove_if_file(&l.join(name));
                }
            }
            rmdir_if_empty(l);
        }
    }
    // uninstall.exe masih berjalan: folder dibersihkan oleh perintah tunda; di sini hanya laporan.
    let left: Vec<String> = list_names(dir)
        .into_iter()
        .filter(|n| !n.eq_ignore_ascii_case(plan::UNINSTALLER))
        .collect();
    Ok(Removed {
        dir_left: !left.is_empty(),
    })
}

/// Hapus uninstall.exe (dan folder bila kosong) sesudah proses ini keluar: `cmd /c` tersembunyi dengan
/// jeda ping; tidak ada jendela konsol yang berkedip.
pub fn schedule_self_delete(setup_exe: &Path, dir: &Path) {
    let inside = setup_exe
        .parent()
        .is_some_and(|p| plan::same_path(&p.display().to_string(), &dir.display().to_string()));
    if !inside {
        return;
    }
    let _ = std::process::Command::new("cmd.exe")
        .raw_arg(plan::cleanup_args(setup_exe, dir))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lingkungan uji: subkunci `Software\wictop-installer-test\<tag>` dan folder temp.
    fn test_env<'a>(tag: &str, base: &Path, payload: &'a [u8]) -> Env<'a> {
        let setup = base.join("setup-src.exe");
        fs::write(&setup, b"fake-setup").unwrap();
        Env {
            reg: reg::Roots::test(tag),
            roaming: Some(base.join("roaming")),
            local_data: Some(base.join("local")),
            programs: Some(base.join("programs")),
            payload,
            default_config: "# test config\n",
            version: "9.9.9",
            setup_exe: setup,
            stop_timeout: Duration::from_millis(500),
            remove_task: false,
        }
    }

    fn temp_base(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "wictop-installer-test-{tag}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn cleanup(tag: &str, base: &Path) {
        let _ = reg::delete_tree(&reg::Roots::test_base(tag));
        let _ = fs::remove_dir_all(base);
    }

    /// JANGAN dijalankan otomatis (menyentuh HKCU uji dan folder temp):
    /// `installer/build.sh test --release -- --ignored real_install_update_uninstall_roundtrip`
    #[test]
    #[ignore]
    fn real_install_update_uninstall_roundtrip() {
        let tag = "roundtrip";
        let base = temp_base(tag);
        let dir = base.join("Program Files Like").join("wictop");
        let env = test_env(tag, &base, b"payload-v1");
        let _ = reg::delete_tree(&reg::Roots::test_base(tag));

        install(&env, &dir, true, true, &|_| {}).unwrap();
        assert_eq!(fs::read(dir.join("wictop.exe")).unwrap(), b"payload-v1");
        assert!(dir.join("uninstall.exe").is_file() && dir.join("config.toml").is_file());
        assert!(!dir.join("wictop-prev.exe").exists(), "bukan pembaruan");
        assert_eq!(
            reg::get_str(&env.reg.uninstall, "DisplayVersion").as_deref(),
            Some("9.9.9")
        );
        assert_eq!(
            reg::get_str(&env.reg.run, "wictop"),
            Some(plan::run_command(&dir.join("wictop.exe")))
        );
        assert!(base.join("programs").join("wictop.lnk").is_file());

        // Pembaruan: config pengguna tidak ditimpa, exe lama disimpan.
        fs::write(dir.join("config.toml"), "# user\n").unwrap();
        fs::write(dir.join("notes.txt"), "mine").unwrap();
        let env2 = test_env(tag, &base, b"payload-v2");
        install(&env2, &dir, false, false, &|_| {}).unwrap();
        assert_eq!(fs::read(dir.join("wictop.exe")).unwrap(), b"payload-v2");
        assert_eq!(
            fs::read(dir.join("wictop-prev.exe")).unwrap(),
            b"payload-v1"
        );
        assert_eq!(
            fs::read_to_string(dir.join("config.toml")).unwrap(),
            "# user\n"
        );
        assert!(
            reg::get_str(&env.reg.run, "wictop").is_none(),
            "tidak dicentang: nilai Run dibersihkan"
        );
        assert!(!base.join("programs").join("wictop.lnk").exists());

        // Copot, simpan pengaturan: berkas asing dan config tetap.
        uninstall(&env2, &dir, false, &|_| {}).unwrap();
        assert!(!dir.join("wictop.exe").exists() && !dir.join("wictop-prev.exe").exists());
        assert!(dir.join("config.toml").is_file() && dir.join("notes.txt").is_file());
        assert!(reg::get_str(&env.reg.uninstall, "DisplayName").is_none());

        // Copot + hapus pengaturan.
        install(&env2, &dir, true, false, &|_| {}).unwrap();
        uninstall(&env2, &dir, true, &|_| {}).unwrap();
        assert!(!dir.join("config.toml").exists() && dir.join("notes.txt").is_file());
        cleanup(tag, &base);
    }

    /// Config di %APPDATA% (roaming) yang sudah ada: installer tidak membuat config kedua.
    #[test]
    #[ignore]
    fn real_install_keeps_roaming_config_single() {
        let tag = "roaming";
        let base = temp_base(tag);
        fs::create_dir_all(base.join("roaming")).unwrap();
        fs::write(base.join("roaming").join("config.toml"), "# roaming\n").unwrap();
        let dir = base.join("app");
        let env = test_env(tag, &base, b"x");
        install(&env, &dir, false, false, &|_| {}).unwrap();
        assert!(!dir.join("config.toml").exists());
        cleanup(tag, &base);
    }

    /// Nilai Run milik aplikasi lain/portabel tidak disentuh saat Run tidak dicentang.
    #[test]
    #[ignore]
    fn real_install_leaves_foreign_run_value() {
        let tag = "foreignrun";
        let base = temp_base(tag);
        let env = test_env(tag, &base, b"x");
        reg::set_str(&env.reg.run, "wictop", r#""C:\elsewhere\wictop.exe""#).unwrap();
        install(&env, &base.join("app"), false, false, &|_| {}).unwrap();
        assert_eq!(
            reg::get_str(&env.reg.run, "wictop").as_deref(),
            Some(r#""C:\elsewhere\wictop.exe""#)
        );
        cleanup(tag, &base);
    }
}
