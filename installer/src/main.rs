//! wictop-setup: pasang, perbarui, dan copot wictop untuk pengguna saat ini (tanpa admin).
//! Lihat docs/installer.md. Tanpa argumen = jendela pasang; `--uninstall` = pencopotan;
//! `/S` atau `--silent` = tanpa UI (kode keluar 0 = sukses).

#![windows_subsystem = "windows"]

mod engine;
mod plan;
mod proc;
mod reg;
mod shortcut;
mod ui;

use plan::{Cmd, InstallArgs, UninstallArgs};

/// exe wictop yang disematkan (kosong pada build tanpa `WICTOP_EXE`, mis. clippy/test).
static PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.exe"));
const DEFAULT_CONFIG: &str = include_str!("../../config.toml");
const VERSION: &str = env!("WICTOP_VERSION");

const USAGE: &str = "wictop-setup\n\n\
  (no arguments)   open the installer\n\
  /S, --silent     no window (exit code 0 = success)\n\
  --dir <path>     install folder\n\
  --no-autostart   don't run wictop at login\n\
  --no-shortcut    no Start Menu shortcut\n\
  --allow-existing install even if the folder has other files\n\
  --run            with /S: start wictop again afterwards (used by updates)\n\
  --uninstall      remove wictop (add --silent; --purge also deletes settings)";

fn main() {
    std::process::exit(run());
}

/// Catatan galat mode senyap (hanya pesan; tanpa token/isi pribadi): %TEMP%\wictop-setup.log.
fn log_failure(text: &str) {
    use std::io::Write;
    let path = std::env::temp_dir().join("wictop-setup.log");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{text}");
    }
}

fn run() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match plan::parse_args(&args) {
        Ok(Cmd::Help) => {
            ui::info(USAGE);
            0
        }
        Ok(Cmd::Install(a)) => install(a),
        Ok(Cmd::Uninstall(a)) => uninstall(a),
        Err(e) => {
            let silent = args
                .iter()
                .any(|a| matches!(a.as_str(), "/S" | "/s" | "--silent"));
            if silent {
                log_failure(&e);
            } else {
                ui::error(&format!("{e}\n\n{USAGE}"));
            }
            engine::E_ARGS
        }
    }
}

fn env() -> engine::Env<'static> {
    engine::Env::system(PAYLOAD, DEFAULT_CONFIG, VERSION)
}

fn default_dir() -> Option<std::path::PathBuf> {
    // Pembaruan memakai folder terpasang; pasang baru memakai folder bawaan.
    env()
        .installed_dir()
        .or_else(|| plan::default_dir(std::env::var("LOCALAPPDATA").ok().as_deref()))
}

fn install(a: InstallArgs) -> i32 {
    let chosen = match &a.dir {
        Some(d) => plan::validate_dir(d).map_err(|e| e.text()),
        None => {
            default_dir().ok_or_else(|| "Couldn't find your local app data folder.".to_string())
        }
    };
    if !a.silent {
        return match chosen {
            Ok(dir) => ui::run_install(dir, PAYLOAD, DEFAULT_CONFIG, VERSION),
            Err(e) => {
                ui::error(&e);
                engine::E_ARGS
            }
        };
    }
    let run_dir = chosen.as_ref().ok().cloned();
    let result = chosen.map_err(|m| engine::Fail::new(engine::E_ARGS, m)).and_then(|dir| {
        let foreign = engine::foreign_in(&dir);
        if !foreign.is_empty() && !a.allow_existing {
            return Err(engine::Fail::new(
                engine::E_FOREIGN,
                "The install folder contains files that are not wictop's; use --allow-existing to install anyway.",
            ));
        }
        engine::install(&env(), &dir, a.autostart, a.shortcut, &|_| {})
    });
    // Berhasil atau gagal: wictop tetap dijalankan lagi (yang lama bila pemasangan gagal) supaya
    // pembaruan dari About tidak meninggalkan pengguna tanpa menu bar.
    if a.run_after {
        if let Some(dir) = &run_dir {
            proc::launch(dir);
        }
    }
    match result {
        Ok(()) => 0,
        Err(f) => {
            log_failure(&f.msg);
            f.code
        }
    }
}

fn uninstall(a: UninstallArgs) -> i32 {
    let env = env();
    let Some(dir) = env.installed_dir() else {
        if a.silent {
            log_failure("wictop is not installed.");
        } else {
            ui::info("wictop is not installed for this account.");
        }
        return engine::E_GENERIC;
    };
    let purge = if a.silent {
        a.purge
    } else {
        match ui::confirm_uninstall() {
            Some(p) => p,
            None => return 0,
        }
    };
    match engine::uninstall(&env, &dir, purge, &|_| {}) {
        Ok(r) => {
            engine::schedule_self_delete(&env.setup_exe, &dir);
            if !a.silent {
                let kept = if r.dir_left {
                    "\n\nThe install folder still holds your settings or other files, so it was left in place."
                } else {
                    ""
                };
                ui::info(&format!("wictop was removed.{kept}"));
            }
            0
        }
        Err(f) => {
            if a.silent {
                log_failure(&f.msg);
            } else {
                ui::error(&f.msg);
            }
            f.code
        }
    }
}
