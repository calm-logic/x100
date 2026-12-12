use std::fs;
use std::os::unix::fs::symlink;

use x100_store::Git;
use x100_store::git::Blob;

#[test]
fn a_blob_is_read_at_a_commit_and_a_link_out_of_the_tree_is_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("project");
    fs::create_dir_all(p.join("src")).unwrap();
    fs::write(p.join("src/main.rs"), "fn main() {}\n").unwrap();
    fs::write(p.join("logo.png"), b"\x89PNG\r\n\x1a\n\x00\x01").unwrap();
    fs::write(dir.path().join("secret.txt"), "outside\n").unwrap();
    symlink("../secret.txt", p.join("out")).unwrap();
    symlink("src/main.rs", p.join("in")).unwrap();
    let git = Git::new(&p);
    git.prepare().unwrap();

    assert_eq!(
        git.blob("HEAD", "src/main.rs").unwrap(),
        Blob::Found {
            size: 13,
            data: b"fn main() {}\n".to_vec()
        }
    );
    assert!(matches!(
        git.blob("HEAD", "logo.png").unwrap(),
        Blob::Found { size: 10, ref data } if data.len() == 10
    ));
    assert!(matches!(
        git.blob("HEAD", "in").unwrap(),
        Blob::Found { size: 13, .. }
    ));
    assert_eq!(git.blob("HEAD", "out").unwrap(), Blob::OutsideLink);
    assert_eq!(git.blob("HEAD", "src").unwrap(), Blob::Missing);
    assert_eq!(git.blob("HEAD", "nope.rs").unwrap(), Blob::Missing);

    let asked: Vec<String> = ["src/main.rs", "nope", "a\nb", "out", "logo.png"]
        .map(String::from)
        .into();
    let found = git.blobs_exist("HEAD", &asked).unwrap();
    assert_eq!(
        found,
        [
            Blob::Found {
                size: 13,
                data: vec![]
            },
            Blob::Missing,
            Blob::Missing,
            Blob::OutsideLink,
            Blob::Found {
                size: 10,
                data: vec![]
            },
        ]
    );
}
