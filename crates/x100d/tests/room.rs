mod common;

use common::{DaemonProc, Env, any_host::waits_for_no_room};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_test_daemon_does_not_wait_for_the_host_to_have_memory_and_disk_free() {
    let env = Env::new();
    let _daemon = DaemonProc::spawn(env.daemon_args(std::path::Path::new(env!(
        "CARGO_BIN_EXE_x100d-fake-harness"
    ))));
    waits_for_no_room(&env.client().await).await;
}
