mod common;

use common::{Run, any_host::waits_for_no_room};

#[test]
fn a_test_daemon_does_not_wait_for_the_host_to_have_memory_and_disk_free() {
    let run = Run::start();
    let client = run.client();
    run.rt.block_on(waits_for_no_room(&client));
}
