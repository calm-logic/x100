//! The terminal interface against a daemon of another build, the one the owner ran on 2026-11-14,
//! whose answer to a hello is played here: it says which builds differ and what to do, and exits
//! with its own code, from a single command and from the full screen alike.

#[path = "../../x100-proto/tests/common/old_daemon.rs"]
mod old_daemon;

use std::process::{Command, Stdio};

use old_daemon::old_daemon;
use x100_proto::BUILD;

#[test]
fn a_daemon_of_another_build_is_named_and_x100_exits_with_its_code() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("x100d.sock");
    old_daemon(&socket);
    for args in [&["projects"][..], &[]] {
        let out = Command::new(env!("CARGO_BIN_EXE_x100"))
            .arg("--socket")
            .arg(&socket)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .expect("x100 runs");
        assert_eq!(out.status.code(), Some(5), "{args:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            format!(
                "x100: this x100 is build {BUILD} and the daemon is a build of protocol 1, from \
                 before builds were compared, and they must be the same build: stop the daemon \
                 (x100d) and start x100 again, which starts the daemon built with it\n"
            ),
            "{args:?}"
        );
    }
}
