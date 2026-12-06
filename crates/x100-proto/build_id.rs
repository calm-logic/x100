use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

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
