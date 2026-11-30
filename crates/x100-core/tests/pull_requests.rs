//! PR observations have their own revision and leave task completion with the assigner.
use serde_json::{Value, json};
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::ProjectState;
use x100_core::id::CodebaseId;
use x100_core::party::Actor;
use x100_core::testing::fernleaf;
use x100_core::time::Timestamp;

fn append(state: &mut ProjectState, event: Value) -> Seq {
    let seq = Seq(state.seq().unwrap().0 + 1);
    let envelope = Envelope {
        at: Timestamp::from_millis(12345),
        seq,
        by: Actor::Daemon,
        event: serde_json::from_value::<ProjectEvent>(event).unwrap(),
    };
    state.apply(&envelope).unwrap();
    seq
}

#[test]
fn merge_observation_is_durable_and_does_not_complete_the_task() {
    let f = fernleaf();
    let mut state = ProjectState::fold(&f.log).unwrap();
    let before = state.task(f.site).unwrap().state.clone();
    let id = "prq_00000000000000000000000001";
    let repo = json!({"forge":"github","host":"github.com","namespace":["team"],"name":"site"});
    let refs = json!({"head":"x100/site","target":"main"});
    let rev = append(
        &mut state,
        json!({"pull_request_planned":{
            "id":id, "task":f.site, "codebase":CodebaseId::primary(), "repository":repo, "refs":refs
        }}),
    );
    let observation = json!({"repository":repo,"number":12,"url":"https://github.com/team/site/pull/12",
        "title":"Site","refs":refs,"head":"a".repeat(40),"target_tip":null,"diff":null,
        "status":"merged","merge_commit":"b".repeat(40),"updated_at":1234});
    append(
        &mut state,
        json!({"pull_request_observed":{"pull_request":id,"expected_revision":rev,"observation":observation}}),
    );
    let snapshot = serde_json::to_value(&state).unwrap();
    let restored: ProjectState = serde_json::from_value(snapshot.clone()).unwrap();
    assert_eq!(restored, state);
    assert_eq!(snapshot["pull_requests"][id]["target_sync"], "pending");
    assert_eq!(snapshot["pull_requests"][id]["latest"], observation);
    assert_eq!(restored.task(f.site).unwrap().state, before);
}
