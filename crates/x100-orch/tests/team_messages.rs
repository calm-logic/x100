mod common;

use common::*;
use x100_core::thread::ItemBody;

const SCRIPT: &str = r#"
[harness]
name = "fake-messaging"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Check direct messages" }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "Stand by", ask = "A message is coming.", attachments = [] } }, effort = "low" } }, save = "t" },
  { call = { message = { to = { agent = "{{t.agent}}" }, body = "Please confirm receipt.", attachments = [] } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Please confirm receipt." }
steps = [{ call = { message = { to = { agent = "{{input:From}}" }, body = "Receipt confirmed.", attachments = [] } } }]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Stand by" }
steps = [{ call = { wait = { task = "{{input:Task}}", progress = { note = "Standing by.", done = 10 } } } }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Receipt confirmed." }
steps = [{ call = { post = { to = "lead", text = "Both messages arrived.", attachments = [] } } }]
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_direct_message_appears_in_the_sending_and_receiving_threads() {
    let w = World::new(Setup::new(SCRIPT)).await;
    w.send("Check direct messages").await;
    w.until("the project lead received the reply", |s| {
        s.messages()
            .any(|m| m.message.body == "Both messages arrived.")
    })
    .await;
    let delegator = agent(&w.state(), "Tech");
    for (agent, sent, received) in [
        (w.lead, "Please confirm receipt.", "Receipt confirmed."),
        (delegator, "Receipt confirmed.", "Please confirm receipt."),
    ] {
        let rows = w.store.threads.read_agent(agent, None, 1000).unwrap();
        assert!(rows.iter().any(|(_, e)| e.parent_call.is_none()
            && matches!(
                &e.body, ItemBody::ToolCall { input, .. } if input.to_string().contains(sent)
            )));
        assert!(rows.iter().any(|(_, e)| e.parent_call.is_none()
            && matches!(
                &e.body, ItemBody::Input { text, .. } if text.contains(received)
            )));
    }
}
