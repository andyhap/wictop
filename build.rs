use std::env;
use std::path::PathBuf;
use std::process::Command;

/// Tanggal sipil UTC (YYYY-MM-DD) dari detik Unix (algoritma Howard Hinnant, domain publik).
fn civil_date(secs: u64) -> String {
    let z = (secs / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Info build untuk dialog About. Gagal apa pun (tanpa git/repo) = variabel tak diset, dialog
/// jatuh ke "Built with Rust"; build tidak pernah gagal karenanya.
fn build_info() {
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=.git/HEAD");
    // Commit baru memindahkan ref cabang, bukan HEAD: pantau juga ref supaya hash di About tak basi.
    println!("cargo:rerun-if-changed=.git/refs/heads");
    println!("cargo:rerun-if-changed=.git/packed-refs");
    let git = Command::new("git")
        .args(["rev-parse", "--short=7", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_hexdigit()));
    if let Some(g) = git {
        println!("cargo:rustc-env=WICTOP_GIT={g}");
    }
    if let Ok(d) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        println!(
            "cargo:rustc-env=WICTOP_BUILD_DATE={}",
            civil_date(d.as_secs())
        );
    }
}

fn main() {
    build_info();
    println!("cargo:rerun-if-changed=assets/wictop.rc");
    println!("cargo:rerun-if-changed=assets/wictop.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let obj = out_dir.join("wictop_res.o");
    let status = Command::new("x86_64-w64-mingw32-windres")
        .args(["assets/wictop.rc", "-O", "coff", "-o"])
        .arg(&obj)
        .status()
        .expect("run x86_64-w64-mingw32-windres");
    assert!(status.success(), "windres failed");
    println!("cargo:rustc-link-arg-bin=wictop={}", obj.display());
}
