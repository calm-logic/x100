mod common;

use common::*;
use x100_core::event::ProjectEvent;
use x100_core::party::Actor;
use x100_core::project::SettingChange;

const SCRIPT: &str = r#"
[harness]
name = "fake-code-mode"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"#;

async fn first_connection_starts_in_code_mode(setting: Option<bool>) -> Vec<bool> {
    let w = World::new(Setup::new(SCRIPT)).await;
    if let Some(on) = setting {
        w.store
            .log
            .append(
                Actor::Builder,
                ProjectEvent::SettingChanged(SettingChange::CodeMode(on)),
            )
            .expect("the builder's setting is taken");
    }
    w.say("Hello").await;
    w.until("the lead has answered", |s| {
        s.agent(w.lead).is_some_and(|a| !a.leases.is_empty()) && quiet(s)
    })
    .await;
    let modes = w.code_modes();
    w.finish().await;
    modes
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_connection_starts_in_code_mode_only_when_the_project_setting_is_on() {
    assert_eq!(first_connection_starts_in_code_mode(None).await, [false]);
    assert_eq!(
        first_connection_starts_in_code_mode(Some(false)).await,
        [false]
    );
    assert_eq!(
        first_connection_starts_in_code_mode(Some(true)).await,
        [true]
    );
}
