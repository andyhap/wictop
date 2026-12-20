use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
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
