//! The app against a daemon of another build, the one the owner ran on 2026-11-14, whose answer to
//! a hello is played here: where it would show the projects, it says which builds differ and what
//! to do, and shows nothing read from that daemon.

#[path = "../../x100-proto/tests/common/old_daemon.rs"]
mod old_daemon;

use gpui::TestAppContext;
use old_daemon::old_daemon;
use x100_app::other_build;
use x100_client::{Client, ClientError, Options};
use x100_proto::BUILD;

#[test]
fn a_daemon_of_another_build_is_named_where_the_projects_would_be() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("x100d.sock");
    old_daemon(&socket);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let refused = runtime
        .block_on(Client::connect(Options::new(&socket, "x100-app")))
        .err()
        .expect("refused");
    let ClientError::Mismatch(m) = refused else {
        panic!("{refused:?}");
    };

    let cx = TestAppContext::single();
    let window = cx.update(|cx| other_build::open(cx, &m)).expect("a window");
    let shown = cx.read(|cx| window.read(cx).unwrap().message.to_string());
    assert_eq!(
        shown,
        format!(
            "This x100 is build {BUILD} and the daemon is a build of protocol 1, from before \
             builds were compared, and they must be the same build: stop the daemon (x100d) and \
             start x100 again, which starts the daemon built with it."
        )
    );
}
