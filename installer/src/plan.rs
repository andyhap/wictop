//! Logika murni installer (tanpa registry/berkas/jendela): argumen, jalur, nilai registry, keputusan.
//! Semua yang bisa salah diputuskan di sini supaya teruji tanpa menyentuh mesin.

use std::path::{Path, PathBuf};

pub const APP: &str = "wictop";
pub const PUBLISHER: &str = "andyhap";
pub const EXE: &str = "wictop.exe";
pub const PREV_EXE: &str = "wictop-prev.exe";
pub const UNINSTALLER: &str = "uninstall.exe";
pub const CONFIG: &str = "config.toml";
pub const ORDER: &str = "order.txt";

// ---------- argumen ----------

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct InstallArgs {
    pub silent: bool,
    pub dir: Option<String>,
    pub autostart: bool,
    pub shortcut: bool,
    /// Boleh memasang di folder yang berisi berkas bukan milik wictop (mode senyap menolak tanpa ini).
    pub allow_existing: bool,
    /// Mode senyap: jalankan wictop terpasang setelah selesai (dipakai pembaruan dari About).
    pub run_after: bool,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct UninstallArgs {
    pub silent: bool,
    /// Mode senyap: hapus juga pengaturan (bawaan: disimpan).
    pub purge: bool,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Cmd {
    Install(InstallArgs),
    Uninstall(UninstallArgs),
    Help,
}

pub fn parse_args(args: &[String]) -> Result<Cmd, String> {
    let mut install = InstallArgs {
        silent: false,
        dir: None,
        autostart: true,
        shortcut: true,
        allow_existing: false,
        run_after: false,
    };
    let (mut uninstall, mut purge) = (false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "/S" | "/s" | "--silent" => install.silent = true,
            "--uninstall" => uninstall = true,
            "--purge" => purge = true,
            "--no-autostart" => install.autostart = false,
            "--no-shortcut" => install.shortcut = false,
            "--allow-existing" => install.allow_existing = true,
            "--run" => install.run_after = true,
            "--help" | "-h" | "/?" => return Ok(Cmd::Help),
            "--dir" => {
                let v = it.next().ok_or("--dir needs a path")?;
                install.dir = Some(v.clone());
            }
            other => match other.strip_prefix("--dir=") {
                Some(v) => install.dir = Some(v.trim_matches('"').to_string()),
                None => return Err(format!("unknown argument: {other}")),
            },
        }
    }
    if uninstall {
        let only_uninstall_flags = install.dir.is_none()
            && install.autostart
            && install.shortcut
            && !install.allow_existing
            && !install.run_after;
        if !only_uninstall_flags {
            return Err("install options cannot be used with --uninstall".into());
        }
        return Ok(Cmd::Uninstall(UninstallArgs {
            silent: install.silent,
            purge,
        }));
    }
    if purge {
        return Err("--purge only applies to --uninstall".into());
    }
    Ok(Cmd::Install(install))
}

// ---------- jalur ----------

#[derive(Debug, PartialEq, Eq)]
pub enum DirError {
    Empty,
    NotAbsolute,
    Root,
    BadChar(char),
    Dots,
}

impl DirError {
    pub fn text(&self) -> String {
        match self {
            Self::Empty => "Choose an install folder.".into(),
            Self::NotAbsolute => "The install folder must be a full path like C:\\Folder.".into(),
            Self::Root => "Choose a folder, not a whole drive.".into(),
            Self::BadChar(c) => {
                format!("The install folder contains a character that is not allowed: {c}")
            }
            Self::Dots => "The install folder cannot contain \"..\".".into(),
        }
    }
}

/// Jalur pasang yang sah: path lengkap berhuruf drive, tanpa karakter yang merusak perintah shell,
/// bukan akar drive, tanpa "..". Hasil dinormalkan (garis miring balik, tanpa pemisah di ujung).
pub fn validate_dir(input: &str) -> Result<PathBuf, DirError> {
    let s = input.trim();
    if s.is_empty() {
        return Err(DirError::Empty);
    }
    if let Some(c) = s.chars().find(|c| {
        c.is_control() || matches!(c, '"' | '%' | '&' | '^' | '<' | '>' | '|' | '?' | '*')
    }) {
        return Err(DirError::BadChar(c));
    }
    let n = s.replace('/', "\\");
    let b = n.as_bytes();
    if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || b[2] != b'\\' {
        return Err(DirError::NotAbsolute);
    }
    if n[2..].contains(':') {
        return Err(DirError::BadChar(':'));
    }
    let trimmed = n.trim_end_matches('\\');
    if trimmed.len() <= 2 {
        return Err(DirError::Root);
    }
    if trimmed.split('\\').any(|p| p == "..") {
        return Err(DirError::Dots);
    }
    Ok(PathBuf::from(trimmed))
}

/// `%LOCALAPPDATA%\Programs\wictop`.
pub fn default_dir(local_app_data: Option<&str>) -> Option<PathBuf> {
    let base = local_app_data.filter(|s| !s.is_empty())?;
    Some(PathBuf::from(base).join("Programs").join(APP))
}

/// Nama berkas milik wictop/installer (sisanya dianggap asing).
pub fn is_ours(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    [EXE, PREV_EXE, UNINSTALLER, CONFIG, ORDER]
        .iter()
        .any(|o| n == *o || n == format!("{o}.tmp"))
}

/// Isi folder pasang yang BUKAN milik kita (peringatkan; jangan pernah dihapus).
pub fn foreign_files(names: &[String]) -> Vec<String> {
    names.iter().filter(|n| !is_ours(n)).cloned().collect()
}

pub fn same_path(a: &str, b: &str) -> bool {
    a.replace('/', "\\")
        .eq_ignore_ascii_case(&b.replace('/', "\\"))
}

// ---------- registry / perintah ----------

/// Perintah Run (identik dengan `autostart::command_for` di wictop): path diapit kutip.
pub fn run_command(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

/// Path exe dari isi nilai Run (dengan atau tanpa kutip; argumen sesudahnya diabaikan).
pub fn exe_of(command: &str) -> &str {
    let c = command.trim();
    if let Some(rest) = c.strip_prefix('"') {
        rest.split('"').next().unwrap_or(rest)
    } else {
        c.split_whitespace().next().unwrap_or(c)
    }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum RegValue {
    Str(String),
    Dword(u32),
}

/// Nilai kunci Uninstall\wictop. `size_kb` = perkiraan ukuran terpasang.
pub fn uninstall_values(dir: &Path, version: &str, size_kb: u32) -> Vec<(&'static str, RegValue)> {
    use RegValue::{Dword, Str};
    let uninstaller = dir.join(UNINSTALLER);
    let q = run_command(&uninstaller);
    vec![
        ("DisplayName", Str(APP.into())),
        ("DisplayVersion", Str(version.into())),
        ("Publisher", Str(PUBLISHER.into())),
        ("InstallLocation", Str(dir.display().to_string())),
        ("DisplayIcon", Str(format!("{},0", dir.join(EXE).display()))),
        ("UninstallString", Str(format!("{q} --uninstall"))),
        (
            "QuietUninstallString",
            Str(format!("{q} --uninstall --silent")),
        ),
        ("NoModify", Dword(1)),
        ("NoRepair", Dword(1)),
        ("EstimatedSize", Dword(size_kb)),
    ]
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum RunAction {
    Set,
    Remove,
    Leave,
}

/// Keputusan nilai Run\wictop. Dicentang: selalu tulis ke exe terpasang. Tidak dicentang: hapus
/// hanya bila nilai yang ada menunjuk exe baru atau exe pemasangan sebelumnya (jangan menggantung);
/// nilai yang menunjuk tempat lain (mis. salinan portabel) dibiarkan.
pub fn run_action(
    existing: Option<&str>,
    new_exe: &str,
    prev_exe: Option<&str>,
    want: bool,
) -> RunAction {
    if want {
        return RunAction::Set;
    }
    let Some(cmd) = existing else {
        return RunAction::Leave;
    };
    let target = exe_of(cmd);
    if same_path(target, new_exe) || prev_exe.is_some_and(|p| same_path(target, p)) {
        RunAction::Remove
    } else {
        RunAction::Leave
    }
}

/// Saat mencopot: hapus nilai Run hanya bila menunjuk exe ini.
pub fn run_removable(existing: Option<&str>, exe: &str) -> bool {
    existing.is_some_and(|c| same_path(exe_of(c), exe))
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum ConfigPlan {
    Write,
    Keep,
}

/// Cermin `persist::pick` wictop: config dibaca dari sebelah exe bila ada, lalu `%APPDATA%\wictop` bila
/// ada; pasang baru dibuat sebelah exe. Jadi tulis config bawaan HANYA bila keduanya belum ada
/// (jangan membuat config kedua, jangan menimpa).
pub fn config_plan(beside_exe_exists: bool, roaming_exists: bool) -> ConfigPlan {
    if beside_exe_exists || roaming_exists {
        ConfigPlan::Keep
    } else {
        ConfigPlan::Write
    }
}

/// Argumen mentah untuk `cmd.exe` yang menghapus uninstall.exe setelah proses ini keluar, lalu
/// mencoba menghapus folder (rmdir tanpa /s: hanya bila sudah kosong). Jalur sudah divalidasi
/// (tanpa kutip, %, &, ^).
pub fn cleanup_args(uninstaller: &Path, dir: &Path) -> String {
    format!(
        "/c ping -n 3 127.0.0.1 >nul & del /f /q \"{}\" & rmdir \"{}\"",
        uninstaller.display(),
        dir.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn args_install_defaults_and_flags() {
        let Ok(Cmd::Install(i)) = parse_args(&a(&[])) else {
            panic!()
        };
        assert!(!i.silent && i.autostart && i.shortcut && i.dir.is_none() && !i.allow_existing);
        let Ok(Cmd::Install(i)) = parse_args(&a(&[
            "/S",
            "--dir",
            r"D:\Apps\wictop",
            "--no-autostart",
            "--no-shortcut",
            "--allow-existing",
        ])) else {
            panic!()
        };
        assert!(i.silent && !i.autostart && !i.shortcut && i.allow_existing);
        assert_eq!(i.dir.as_deref(), Some(r"D:\Apps\wictop"));
        let Ok(Cmd::Install(i)) = parse_args(&a(&["--silent", r#"--dir=D:\x y"#])) else {
            panic!()
        };
        assert!(i.silent);
        assert_eq!(i.dir.as_deref(), Some(r"D:\x y"));
        assert_eq!(parse_args(&a(&["--help"])), Ok(Cmd::Help));
    }

    #[test]
    fn args_run_flag_is_install_only() {
        let Ok(Cmd::Install(i)) = parse_args(&a(&["/S", "--run"])) else {
            panic!()
        };
        assert!(i.silent && i.run_after);
        let Ok(Cmd::Install(i)) = parse_args(&a(&["/S"])) else {
            panic!()
        };
        assert!(!i.run_after);
        assert!(parse_args(&a(&["--uninstall", "--run"])).is_err());
    }

    #[test]
    fn args_uninstall_and_errors() {
        assert_eq!(
            parse_args(&a(&["--uninstall"])),
            Ok(Cmd::Uninstall(UninstallArgs {
                silent: false,
                purge: false
            }))
        );
        assert_eq!(
            parse_args(&a(&["--uninstall", "--silent", "--purge"])),
            Ok(Cmd::Uninstall(UninstallArgs {
                silent: true,
                purge: true
            }))
        );
        assert!(parse_args(&a(&["--uninstall", "--dir", r"C:\x"])).is_err());
        assert!(parse_args(&a(&["--purge"])).is_err());
        assert!(parse_args(&a(&["--dir"])).is_err());
        assert!(parse_args(&a(&["--wat"])).is_err());
    }

    #[test]
    fn dir_validation() {
        assert_eq!(
            validate_dir(r"C:\Users\x\Programs\wictop\").unwrap(),
            PathBuf::from(r"C:\Users\x\Programs\wictop")
        );
        assert_eq!(
            validate_dir("D:/Apps/wic top").unwrap(),
            PathBuf::from(r"D:\Apps\wic top")
        );
        assert_eq!(validate_dir("  "), Err(DirError::Empty));
        assert_eq!(validate_dir(r"wictop"), Err(DirError::NotAbsolute));
        assert_eq!(
            validate_dir(r"\\server\share\x"),
            Err(DirError::NotAbsolute)
        );
        assert_eq!(validate_dir(r"C:\"), Err(DirError::Root));
        assert_eq!(validate_dir(r"C:"), Err(DirError::NotAbsolute));
        assert_eq!(validate_dir(r"C:\a\..\b"), Err(DirError::Dots));
        for bad in [
            r#"C:\a"b"#,
            r"C:\a%PATH%",
            r"C:\a&b",
            r"C:\a^b",
            r"C:\a|b",
            "C:\\a\nb",
            r"C:\a:b",
        ] {
            assert!(
                matches!(validate_dir(bad), Err(DirError::BadChar(_))),
                "{bad}"
            );
        }
        assert!(!DirError::BadChar('%').text().is_empty());
    }

    #[test]
    fn default_location() {
        assert_eq!(
            default_dir(Some(r"C:\Users\x\AppData\Local")).unwrap(),
            PathBuf::from(r"C:\Users\x\AppData\Local")
                .join("Programs")
                .join("wictop")
        );
        assert!(default_dir(None).is_none() && default_dir(Some("")).is_none());
    }

    #[test]
    fn foreign_file_detection() {
        assert!(is_ours("WICTOP.EXE") && is_ours("config.toml.tmp") && is_ours("uninstall.exe"));
        assert!(!is_ours("run.bat") && !is_ours("notes.txt") && !is_ours("wictop.exe.bak"));
        let names = a(&[
            "wictop.exe",
            "config.toml",
            "start.bat",
            "wictop-prev.exe",
            "Docs",
        ]);
        assert_eq!(foreign_files(&names), a(&["start.bat", "Docs"]));
        assert!(foreign_files(&a(&[])).is_empty());
    }

    #[test]
    fn run_command_is_quoted_like_wictop() {
        let p = Path::new(r"C:\Users\Some One\AppData\Local\Programs\wictop\wictop.exe");
        let c = run_command(p);
        assert_eq!(
            c,
            r#""C:\Users\Some One\AppData\Local\Programs\wictop\wictop.exe""#
        );
        assert_eq!(exe_of(&c), p.display().to_string());
        assert_eq!(exe_of(r"C:\a\b.exe --x"), r"C:\a\b.exe");
    }

    #[test]
    fn uninstall_registry_values() {
        let dir = Path::new(r"C:\Users\Some One\Programs\wictop");
        let v = uninstall_values(dir, "0.1.0", 4096);
        let get = |k: &str| {
            v.iter()
                .find(|(n, _)| *n == k)
                .map(|(_, x)| x.clone())
                .unwrap()
        };
        assert_eq!(get("DisplayName"), RegValue::Str("wictop".into()));
        assert_eq!(get("Publisher"), RegValue::Str("andyhap".into()));
        assert_eq!(get("DisplayVersion"), RegValue::Str("0.1.0".into()));
        assert_eq!(
            get("InstallLocation"),
            RegValue::Str(dir.display().to_string())
        );
        assert_eq!(
            get("UninstallString"),
            RegValue::Str(
                r#""C:\Users\Some One\Programs\wictop\uninstall.exe" --uninstall"#.into()
            )
        );
        assert_eq!(
            get("QuietUninstallString"),
            RegValue::Str(
                r#""C:\Users\Some One\Programs\wictop\uninstall.exe" --uninstall --silent"#.into()
            )
        );
        assert_eq!(get("NoModify"), RegValue::Dword(1));
        assert_eq!(get("NoRepair"), RegValue::Dword(1));
        assert_eq!(get("EstimatedSize"), RegValue::Dword(4096));
        assert!(matches!(get("DisplayIcon"), RegValue::Str(s) if s.ends_with(r"wictop.exe,0")));
    }

    #[test]
    fn run_value_decisions() {
        let new = r"C:\P\wictop\wictop.exe";
        let old = r"D:\Old\wictop.exe";
        let portable = r"C:\tools\wictop\wictop.exe";
        // Dicentang: selalu tulis.
        assert_eq!(run_action(None, new, None, true), RunAction::Set);
        assert_eq!(
            run_action(Some(&format!("\"{portable}\"")), new, None, true),
            RunAction::Set
        );
        // Tidak dicentang: hanya nilai yang menunjuk exe kita (baru/lama) dihapus.
        assert_eq!(run_action(None, new, None, false), RunAction::Leave);
        assert_eq!(
            run_action(Some(&format!("\"{new}\"")), new, None, false),
            RunAction::Remove
        );
        assert_eq!(
            run_action(Some(&format!("\"{old}\"")), new, Some(old), false),
            RunAction::Remove
        );
        assert_eq!(
            run_action(Some(&format!("\"{portable}\"")), new, Some(old), false),
            RunAction::Leave
        );
        assert_eq!(
            run_action(
                Some(&format!("\"{}\"", new.to_lowercase())),
                new,
                None,
                false
            ),
            RunAction::Remove
        );
        assert!(run_removable(Some(&format!("\"{new}\"")), new));
        assert!(!run_removable(Some(&format!("\"{portable}\"")), new));
        assert!(!run_removable(None, new));
    }

    #[test]
    fn config_is_never_overwritten_or_duplicated() {
        assert_eq!(config_plan(false, false), ConfigPlan::Write);
        assert_eq!(config_plan(true, false), ConfigPlan::Keep);
        assert_eq!(
            config_plan(false, true),
            ConfigPlan::Keep,
            "tidak membuat config kedua"
        );
        assert_eq!(config_plan(true, true), ConfigPlan::Keep);
    }

    #[test]
    fn cleanup_command_removes_only_uninstaller_then_empty_dir() {
        let s = cleanup_args(
            Path::new(r"C:\A B\wictop\uninstall.exe"),
            Path::new(r"C:\A B\wictop"),
        );
        assert!(s.starts_with("/c ping -n 3 127.0.0.1 >nul & del /f /q "));
        assert!(s.contains(r#"del /f /q "C:\A B\wictop\uninstall.exe""#));
        assert!(s.ends_with(r#"rmdir "C:\A B\wictop""#));
        assert!(!s.contains("/s"), "rmdir tanpa /s");
    }
}
