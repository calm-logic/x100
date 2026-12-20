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

fn disk_floors_recorded(env: &Env) -> Vec<(x100_core::party::Actor, ByteCount)> {
    use x100_core::event::DaemonEvent;
    use x100_core::settings::DaemonSetting;
    daemon_log(env)
        .read_after(None, usize::MAX)
        .expect("the daemon's log reads")
        .into_iter()
        .filter_map(|e| match e.event {
            DaemonEvent::SettingChanged(DaemonSetting::DiskFloor(floor)) => Some((e.by, floor)),
            _ => None,
        })
        .collect()
}

fn daemon_log(env: &Env) -> x100_store::DaemonLog {
    let clock = std::sync::Arc::new(x100_core::time::FakeClock::new(
        x100_core::time::Timestamp::from_millis(0),
    ));
    std::fs::create_dir_all(&env.data).unwrap();
    x100_store::open_daemon_log(&env.data, clock).expect("no daemon holds the data directory")
}

async fn disk_floor_of(env: &Env) -> ByteCount {
    let mut options = x100_client::Options::new(env.socket(), "test");
    options.startup_timeout = common::STARTUP;
    let client = x100_client::Client::connect(options)
        .await
        .expect("the daemon answers");
    client
        .wait_for(WAIT, |s| Some(s.daemon.settings().disk_floor))
        .await
        .expect("the settings are read")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_daemon_records_a_disk_floor_of_25_gb_once_and_an_older_one_keeps_its_own() {
    use x100_core::party::Actor;
    use x100_core::settings::NEW_DAEMON_DISK_FLOOR;
    let fake = std::path::Path::new(env!("CARGO_BIN_EXE_x100d-fake-harness"));
    assert_eq!(NEW_DAEMON_DISK_FLOOR, ByteCount::gib(25));

    let env = Env::new();
    for _ in 0..2 {
        let _daemon = DaemonProc::spawn(env.daemon_args(fake));
        assert_eq!(disk_floor_of(&env).await, NEW_DAEMON_DISK_FLOOR);
    }
    assert_eq!(
        disk_floors_recorded(&env),
        vec![(Actor::Daemon, NEW_DAEMON_DISK_FLOOR)]
    );

    let older = Env::new();
    daemon_log(&older)
        .append(
            Actor::Builder,
            x100_core::event::DaemonEvent::SettingChanged(
                x100_core::settings::DaemonSetting::MemoryFloor(ByteCount::gib(2)),
            ),
        )
        .unwrap();
    let _daemon = DaemonProc::spawn(older.daemon_args(fake));
    assert_eq!(disk_floor_of(&older).await, ByteCount::gib(50));
    drop(_daemon);
    assert!(disk_floors_recorded(&older).is_empty());
}
