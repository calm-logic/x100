//! A client and a daemon of different builds: the client library ends the connection and names
//! both builds, at the start and when a daemon of another build takes the socket later, and
//! connects again once the daemon is its own build. The other build is the daemon the owner ran
//! on 2026-11-14, whose answer to a hello is played here.

#[path = "../../x100-proto/tests/common/old_daemon.rs"]
mod old_daemon;

mod common;

use common::*;
use old_daemon::old_daemon;
use x100_client::{Change, Client, ClientError, Options};
use x100_proto::{BUILD, PROTOCOL_VERSION};

fn options(env: &Env) -> Options {
    let mut options = Options::new(env.socket(), "test");
    options.startup_timeout = WAIT;
    options
}

#[tokio::test(flavor = "multi_thread")]
async fn a_daemon_of_another_build_is_named_at_the_start_and_nothing_is_shown_from_it() {
    let env = Env::new();
    std::fs::create_dir_all(&env.data).unwrap();
    old_daemon(&env.socket());
    let refused = Client::connect(options(&env)).await.err().expect("refused");
    let ClientError::Mismatch(m) = &refused else {
        panic!("{refused:?}");
    };
    assert_eq!(
        (m.client.protocol, m.daemon.protocol),
        (PROTOCOL_VERSION, 1)
    );
    assert_eq!(
        refused.to_string(),
        format!(
            "this x100 is build {BUILD} and the daemon is a build of protocol 1, from before \
             builds were compared, and they must be the same build: stop the daemon (x100d) and \
             start x100 again, which starts the daemon built with it"
        )
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_daemon_of_another_build_that_takes_the_socket_later_is_named_until_its_own_is_back() {
    let env = Env::new();
    let mut daemon = env.spawn();
    let client = env.client().await;
    assert_eq!(client.mismatch(), None, "the same build connects as before");
    let mut changes = client.changes();

    daemon.terminate();
    old_daemon(&env.socket());
    let m = client
        .wait_for(WAIT, |_| client.mismatch())
        .await
        .expect("the client says the daemon is another build");
    assert_eq!(m.daemon.build, None);
    let mut down = false;
    while let Ok(change) = changes.try_recv() {
        down |= change == Change::Connection { connected: false };
    }
    assert!(down, "the connection is down");

    std::fs::remove_file(env.socket()).unwrap();
    let mut daemon = env.spawn();
    client
        .wait_for(WAIT, |_| client.mismatch().is_none().then_some(()))
        .await
        .expect("its own build is back");
    client
        .request(x100_proto::GetDaemon {})
        .await
        .expect("and is used as before");
    daemon.terminate();
}
