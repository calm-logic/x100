use std::time::Duration;

use x100_client::Client;
use x100_core::capacity::ByteCount;
use x100_core::settings::DaemonSetting;

pub async fn on_any_host(client: &Client) {
    let mut settings = vec![
        DaemonSetting::MemoryFloor(ByteCount(0)),
        DaemonSetting::DiskFloor(ByteCount(0)),
        DaemonSetting::BuildMemoryFloor(ByteCount(0)),
    ];
    if !super::available::sandbox_works() {
        settings.push(DaemonSetting::RunWithoutSandbox(true));
    }
    for setting in settings {
        client
            .request(x100_proto::SetDaemonSetting { setting })
            .await
            .expect("the setting is taken");
    }
}

pub async fn waits_for_no_room(client: &Client) {
    client
        .wait_for(Duration::from_secs(60), |s| {
            let settings = s.daemon.settings();
            (settings.memory_floor == ByteCount(0)
                && settings.disk_floor == ByteCount(0)
                && settings.build_memory_floor == ByteCount(0))
            .then_some(())
        })
        .await
        .expect("the floors are zero");
}
