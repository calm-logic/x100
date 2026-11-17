//! Bakes in `X100_BUILD`, the id of the sources that decide what crosses the wire; see
//! `build_id.rs`.

#[path = "build_id.rs"]
mod build_id;

use std::path::PathBuf;

fn main() {
    let dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("set by cargo"));
    // Cargo watches a directory's every file, and a file added to it.
    for watched in [
        "Cargo.toml",
        "src",
        "../x100-core/Cargo.toml",
        "../x100-core/src",
    ] {
        println!("cargo::rerun-if-changed={}", dir.join(watched).display());
    }
    println!("cargo::rustc-env=X100_BUILD={}", build_id::build_id(&dir));
}
