//! - Copies the wictop exe (env `WICTOP_EXE`) to OUT_DIR as the embedded payload; without the env var
//!   (e.g. clippy/test) the payload is empty and the installer refuses to install.
//! - Installer version = wictop version (read from ../Cargo.toml).
//! - Links resources (icon + asInvoker/DPI/comctl 6 manifest) through windres.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=WICTOP_EXE");
    println!("cargo:rerun-if-changed=../Cargo.toml");
    println!("cargo:rerun-if-changed=../config.toml");
    println!("cargo:rerun-if-changed=installer.rc");
    println!("cargo:rerun-if-changed=installer.manifest");
    println!("cargo:rerun-if-changed=../assets/wictop.ico");
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));

    match env::var("WICTOP_EXE") {
        Ok(p) if !p.is_empty() => {
            println!("cargo:rerun-if-changed={p}");
            fs::copy(&p, out.join("payload.exe"))
                .unwrap_or_else(|e| panic!("salin WICTOP_EXE: {e}"));
        }
        _ => fs::write(out.join("payload.exe"), b"").expect("payload kosong"),
    }

    let manifest = fs::read_to_string("../Cargo.toml").expect("baca ../Cargo.toml");
    let version = manifest
        .lines()
        .skip_while(|l| l.trim() != "[package]")
        .skip(1)
        .take_while(|l| !l.trim_start().starts_with('['))
        .find_map(|l| {
            let l = l.trim();
            l.strip_prefix("version").map(|r| {
                r.trim_start()
                    .trim_start_matches('=')
                    .trim()
                    .trim_matches('"')
                    .to_string()
            })
        })
        .expect("version di ../Cargo.toml");
    println!("cargo:rustc-env=WICTOP_VERSION={version}");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let obj = out.join("setup_res.o");
    let status = Command::new("x86_64-w64-mingw32-windres")
        .args(["installer.rc", "-O", "coff", "-o"])
        .arg(&obj)
        .status()
        .expect("jalankan x86_64-w64-mingw32-windres");
    assert!(status.success(), "windres gagal");
    println!("cargo:rustc-link-arg-bin=wictop-setup={}", obj.display());
}
