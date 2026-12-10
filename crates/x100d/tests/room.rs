mod common;

use common::{DaemonProc, Env, WAIT};
use x100_core::capacity::ByteCount;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_test_daemon_does_not_wait_for_the_host_to_have_memory_and_disk_free() {
    let env = Env::new();
    let _daemon = DaemonProc::spawn(env.daemon_args(std::path::Path::new(env!(
        "CARGO_BIN_EXE_x100d-fake-harness"
    ))));
    let client = env.client().await;
    client
        .wait_for(WAIT, |s| {
            let settings = s.daemon.settings();
            (settings.memory_floor == ByteCount(0) && settings.disk_floor == ByteCount(0))
                .then_some(())
        })
        .await
        .expect("the floors are zero");
}
