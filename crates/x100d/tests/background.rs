mod common;
use common::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_tells_an_agent_whose_turn_left_background_work_running_once() {
    let env = Env::new();
    std::fs::write(
        env.scripts.join("fake.toml"),
        r#"
[harness]
name = "fake-background"
[[model]]
model = "fake-one"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }
[[turn]]
repeat = true
steps = [{ text = "Started it." }, { background = true }, { stall = true }]
"#,
    )
    .unwrap();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = create_project(&client, &env, "build").await;
    client
        .send_chat(project, "Run the build", vec![], None)
        .await
        .unwrap();
    until(&client, project, "the turn leaves work running", |p| {
        p.leases().any(|l| l.background).then_some(())
    })
    .await;
    daemon.terminate();
    daemon = env.spawn();
    let client = env.client().await;
    let p = caught_up(&client, project).await;
    let lead = p.project().unwrap().lead;
    let notices = || async {
        x100_client::thread_view::read_agent_items(&client, project, lead)
            .await
            .unwrap()
            .iter()
            .filter(|e| {
                matches!(&e.body, x100_core::thread::ItemBody::Input { kind: x100_core::thread::InputKind::Delivery, text, .. }
                if text.contains("Every process it had started stopped with it"))
            })
            .count()
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while notices().await == 0 && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    assert_eq!(notices().await, 1, "one notice of the restart");
    daemon.terminate();
}
