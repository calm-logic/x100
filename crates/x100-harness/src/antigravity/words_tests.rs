use serde_json::{Value, json};

use super::acp::AntigravityAcp;
use crate::output::ConnectionOutput;
use crate::protocol::{Effects, Input, Protocol};
use crate::replay_store_tests::spec;

fn said(text: &str) -> Value {
    json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": text } })
}

fn thought() -> Value {
    json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "Hm." } })
}

fn texts(updates: &[Value]) -> Vec<String> {
    let price = super::models()[2].levels[0].1;
    let mut agy = AntigravityAcp::new(&spec("gemini-3.8-flash"), price, false);
    let mut fx = Effects::default();
    agy.input(Input::Turn("go".into()), &mut fx).unwrap();
    for update in updates {
        let line = json!({ "jsonrpc": "2.0", "method": "session/update",
            "params": { "update": update } });
        agy.line(&line.to_string(), &mut fx);
    }
    let end = json!({ "jsonrpc": "2.0", "id": 1, "result": { "stopReason": "end_turn" } });
    agy.line(&end.to_string(), &mut fx);
    fx.emit
        .into_iter()
        .filter_map(|out| match out {
            ConnectionOutput::Placed {
                streaming: false,
                output,
                ..
            } => match *output {
                ConnectionOutput::Text(text) => Some(text),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn an_update_that_is_not_a_call_does_not_end_the_text() {
    let call = json!({ "sessionUpdate": "tool_call", "toolCallId": "c", "name": "view_file" });
    let done = json!({ "sessionUpdate": "tool_call_update", "toolCallId": "c",
        "status": "completed" });
    let between = [
        json!({ "sessionUpdate": "usage_update", "used": 1200, "size": 1048576 }),
        json!({ "sessionUpdate": "plan", "entries": [] }),
        json!({ "sessionUpdate": "available_commands_update", "availableCommands": [] }),
        done,
    ];
    for update in between {
        let got = texts(&[
            call.clone(),
            said("Platformer Core Build (T-002) is act"),
            update.clone(),
            said("ively addressing the feedback."),
        ]);
        assert_eq!(
            got,
            ["Platformer Core Build (T-002) is actively addressing the feedback."],
            "{update}"
        );
    }
}

#[test]
fn a_thought_parts_whole_sentences_and_never_one_sentence() {
    let around = |before: &str, after: &str| texts(&[said(before), thought(), said(after)]);
    assert_eq!(
        around("Build T-002 is ", "running."),
        ["Build T-002 is running."]
    );
    assert_eq!(
        around("Build T-002 is run", "ning."),
        ["Build T-002 is running."]
    );
    assert_eq!(around("Looking.", "It runs."), ["Looking.", "It runs."]);
    assert_eq!(
        around("Preview live at http://localhost:3000", "Next is the menu."),
        ["Preview live at http://localhost:3000", "Next is the menu."]
    );
}

#[test]
fn a_call_and_what_the_lead_is_told_end_the_text() {
    let call = json!({ "sessionUpdate": "tool_call", "toolCallId": "c", "name": "view_file" });
    let told = json!({ "sessionUpdate": "user_message_chunk",
        "content": { "type": "text", "text": "And the footer?" } });
    for update in [call, told] {
        let got = texts(&[said("On "), update.clone(), said("it.")]);
        assert_eq!(got, ["On ", "it."], "{update}");
    }
}
