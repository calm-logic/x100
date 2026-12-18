mod common;
use common::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn work_left_in_the_background_by_a_turn_is_read_again_after_a_restart() {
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
steps = [{ text = "Started it." }, { background = true }]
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
    until(&client, project, "the turn ends", |p| {
        (!working(p) && p.leases().any(|l| l.turns > 0)).then_some(())
    })
    .await;
    daemon.terminate();
    daemon = env.spawn();
    let client = env.client().await;
    let p = caught_up(&client, project).await;
    assert!(p.leases().any(|l| l.turns > 0));
    daemon.terminate();
}
