//! A stale x100d binary is refused with a message that names both builds, before any connection.
//! On main (without the binary helper's build-id check), `binary_in_dir` returns the path
//! silently and the panic below never fires, so the test fails.

#[path = "common/binary.rs"]
mod binary_helper;

use std::os::unix::fs::PermissionsExt;

use x100_proto::BUILD;

/// When the binary helper finds an x100d whose build id differs from this test's, it panics with
/// a message naming both builds and what to run. Without the fix it returns the path silently.
#[test]
#[should_panic(expected = "is build")]
fn a_stale_x100d_binary_refuses_the_test_with_a_clear_message() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x100d");
    // A shell script that prints a fixed stale build id and exits 0, like a real but old x100d.
    std::fs::write(
        &path,
        "#!/bin/sh\nif [ \"$1\" = \"build-id\" ]; then echo stale000000000000; exit 0; fi\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    binary_helper::binary_in_dir(dir.path(), "x100d");
}

/// The error returned by the check carries the daemon's build id as a string.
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

/// A matching build id is accepted without panic.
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
