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
  { call = { form_team = { team_leads = [{ role = "Tech", charter = "Runs the code.", effort = { min = "low", max = "high" }, budget = 10000000 }] } }, save = "team" },
  { call = { message = { to = { agent = "{{team.Tech}}" }, body = "Please confirm receipt.", attachments = [] } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Please confirm receipt." }
steps = [{ call = { message = { to = { agent = "{{input:From}}" }, body = "Receipt confirmed.", attachments = [] } } }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Receipt confirmed." }
steps = [{ call = { post = { to = "lead", text = "Both messages arrived.", attachments = [] } } }]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_direct_message_appears_in_the_sending_and_receiving_threads() {
    let w = World::new(Setup::new(SCRIPT)).await;
    w.send("Check direct messages").await;
    w.until("the project lead received the reply", |s| {
        s.messages()
            .any(|m| m.message.body == "Both messages arrived.")
    })
    .await;
    let team_lead = agent(&w.state(), "Tech");
    for (agent, sent, received) in [
        (w.lead, "Please confirm receipt.", "Receipt confirmed."),
        (team_lead, "Receipt confirmed.", "Please confirm receipt."),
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
