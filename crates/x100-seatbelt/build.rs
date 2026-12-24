use std::path::PathBuf;
use std::process::Command;

const SOURCE: &str = "ports/ports.c";

fn main() {
    println!("cargo:rerun-if-changed={SOURCE}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        _ => "x86_64",
    };
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    let built = Command::new("cc")
        .args([
            "-dynamiclib",
            "-O2",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-arch",
            arch,
        ])
        .arg("-o")
        .arg(out.join("x100-ports.dylib"))
        .arg(SOURCE)
        .status()
        .expect("the system cc runs");
    assert!(built.success(), "cc could not build {SOURCE}");
}
