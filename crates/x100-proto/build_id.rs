//! The build id: a hash of the sources that decide what crosses the wire, which are x100-proto's
//! types and x100-core's records, events and folds. `build.rs` bakes it in as `X100_BUILD`, and a
//! test checks that it still matches the sources.
//!
//! Line endings are hashed as `\n`, so a Windows checkout of the same commit, whose files git may
//! have given `\r\n`, has the same id as the WSL checkout its daemon was built from.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// Every file the id covers, under `manifest_dir`, the x100-proto crate's directory.
pub fn sources(manifest_dir: &Path) -> Vec<PathBuf> {
    let core = manifest_dir.join("../x100-core");
    let mut files = vec![manifest_dir.join("Cargo.toml"), core.join("Cargo.toml")];
    walk(&manifest_dir.join("src"), &mut files);
    walk(&core.join("src"), &mut files);
    files
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|e| e.expect("a directory entry").path())
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}

/// The id of the sources under `manifest_dir`: 12 hex digits.
pub fn build_id(manifest_dir: &Path) -> String {
    let mut hash = Sha256::new();
    for file in sources(manifest_dir) {
        let rel = file.strip_prefix(manifest_dir).unwrap_or(&file);
        let rel: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        hash.update(rel.join("/").as_bytes());
        hash.update([0]);
        let text = std::fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        let text: Vec<u8> = text.into_iter().filter(|b| *b != b'\r').collect();
        hash.update((text.len() as u64).to_le_bytes());
        hash.update(&text);
    }
    hash.finalize()[..6]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
