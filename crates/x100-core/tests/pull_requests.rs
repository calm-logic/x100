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

#[test]
fn approval_belongs_to_the_authorized_reviewer_and_the_exact_target() {
    use x100_core::task::TaskEvent;
    let f = fernleaf();
    let task = f.competitors;
    let report = f.log.iter().position(|e| matches!(e.event, ProjectEvent::Task { task: t, event: TaskEvent::Reported(_) } if t == task)).unwrap();
    let mut state = ProjectState::fold(&f.log[..=report]).unwrap();
    let id = "prq_00000000000000000000000001";
    let repo = json!({"forge":"github","host":"github.com","namespace":["team"],"name":"site"});
    let refs = json!({"head":"x100/site","target":"x100/product"});
    let rev = append(
        &mut state,
        json!({"pull_request_planned":{
            "id":id,"task":task,"codebase":CodebaseId::primary(),"repository":repo,"refs":refs
        }}),
    );
    let head = "a".repeat(40);
    let target = "b".repeat(40);
    let mut observation = json!({"repository":repo,"number":12,"url":"https://github.com/team/site/pull/12",
        "title":"Site","refs":refs,"head":head,"target_tip":target,"diff":null,
        "status":"approved","merge_commit":null,"updated_at":1234});
    let rev = append(
        &mut state,
        json!({"pull_request_observed":{
            "pull_request":id,"expected_revision":rev,"observation":observation
        }}),
    );
    let approval = |reviewer| {
        json!({"pull_request_approved":{
            "pull_request":id,"expected_revision":rev,"reviewer":{"agent":reviewer},
            "forge_actor":"external-reviewer","pair":{"head":head,"target":target}
        }})
    };
    let denied = Envelope {
        seq: Seq(rev.0 + 1),
        by: Actor::Daemon,
        at: Timestamp::from_millis(12345),
        event: serde_json::from_value(approval(f.research)).unwrap(),
    };
    assert!(state.apply(&denied).is_err());
    let rev = append(&mut state, approval(f.product));
    let record = &serde_json::to_value(&state).unwrap()["pull_requests"][id];
    assert_eq!(record["reviewed"][0]["agent"], json!(f.product));
    assert_eq!(record["reviewed_by_forge_actor"], "external-reviewer");
    observation["target_tip"] = json!("c".repeat(40));
    observation["updated_at"] = json!(1235);
    append(
        &mut state,
        json!({"pull_request_observed":{
            "pull_request":id,"expected_revision":rev,"observation":observation
        }}),
    );
    let record = &serde_json::to_value(&state).unwrap()["pull_requests"][id];
    assert!(record["reviewed"].is_null());
    assert!(record["reviewed_by_forge_actor"].is_null());
}
