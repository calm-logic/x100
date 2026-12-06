#[path = "common/binary.rs"]
mod binary_helper;

use std::os::unix::fs::PermissionsExt;

use x100_proto::BUILD;

#[test]
#[should_panic(expected = "is build")]
fn a_stale_x100d_binary_refuses_the_test_with_a_clear_message() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x100d");
    std::fs::write(
        &path,
        "#!/bin/sh\nif [ \"$1\" = \"build-id\" ]; then echo stale000000000000; exit 0; fi\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    binary_helper::binary_in_dir(dir.path(), "x100d");
}

#[test]
fn check_x100d_build_id_returns_the_daemons_build_on_mismatch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x100d");
    std::fs::write(
        &path,
        "#!/bin/sh\nif [ \"$1\" = \"build-id\" ]; then echo stale000000000000; exit 0; fi\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();

    let err = binary_helper::check_x100d_build_id(&path).unwrap_err();
    assert_eq!(err, "stale000000000000");
}

#[test]
fn check_x100d_build_id_accepts_a_matching_build() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x100d");
    std::fs::write(
        &path,
        format!("#!/bin/sh\nif [ \"$1\" = \"build-id\" ]; then echo {BUILD}; exit 0; fi\nexit 1\n"),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();

    binary_helper::check_x100d_build_id(&path).unwrap();
}
