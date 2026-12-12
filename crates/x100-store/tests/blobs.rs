use std::fs;
use std::os::unix::fs::symlink;

use x100_store::Git;
use x100_store::git::Entry;

#[test]
fn entries_at_a_commit_say_file_link_or_folder_and_a_blob_is_its_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("project");
    fs::create_dir_all(p.join("src")).unwrap();
    fs::write(p.join("src/main.rs"), "fn main() {}\n").unwrap();
    fs::write(p.join("logo.png"), b"\x89PNG\r\n\x1a\n\x00\x01").unwrap();
    symlink("../secret.txt", p.join("out")).unwrap();
    let git = Git::new(&p);
    git.prepare().unwrap();

    let asked: Vec<String> = ["src/main.rs", "nope", "out", "logo.png", "-x"]
        .map(String::from)
        .into();
    let found = git.entries("HEAD", &asked).unwrap();
    assert_eq!(found.get("src/main.rs"), Some(&Entry::File { size: 13 }));
    assert_eq!(found.get("logo.png"), Some(&Entry::File { size: 10 }));
    assert_eq!(found.get("out"), Some(&Entry::Link));
    assert_eq!(found.len(), 3, "{found:?}");
    let folder = git.entries("HEAD", &["src".into()]).unwrap();
    assert_eq!(folder.get("src"), Some(&Entry::Dir));

    assert_eq!(
        git.blob("HEAD", "src/main.rs").unwrap().as_deref(),
        Some(&b"fn main() {}\n"[..])
    );
    assert_eq!(
        git.blob("HEAD", "out").unwrap().as_deref(),
        Some(&b"../secret.txt"[..])
    );
    assert_eq!(git.blob("HEAD", "nope").unwrap(), None);
}
