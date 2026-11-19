//! What a start pack and an inbox item say once something they refer to has gone or changed: a
//! removed recording, a report's removed evidence, a comment on a removed file, and a spec section
//! a later revision dropped.

use x100_core::comment::{Comment, Target};
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::evidence::{Evidence, Shown};
use x100_core::file::{ContentHash, FileRef};
use x100_core::id::{CommentId, FileId};
use x100_core::inbox::InboxItem;
use x100_core::party::Actor;
use x100_core::spec::{SpecKind, SpecPart, SpecRevision, SpecStatus};
use x100_core::task::{Opening, Outcome, Report, Task, TaskEvent};
use x100_core::testing::{Fernleaf, fernleaf};

use super::*;

fn scenario() -> (Fernleaf, ProjectState) {
    let f = fernleaf();
    let state = ProjectState::fold(&f.log).expect("the scenario folds");
    (f, state)
}

fn push(state: &mut ProjectState, f: &Fernleaf, by: Actor, event: ProjectEvent) {
    let e = Envelope {
        seq: Seq(state.seq().unwrap().0 + 1),
        at: f.log.last().unwrap().at,
        by,
        event,
    };
    state.apply(&e).expect("folds");
}

fn file(id: FileId, by: AgentId, evidence: Option<TaskId>) -> ProjectEvent {
    ProjectEvent::FileAdded(FileRef {
        id,
        name: format!("{id}.gif"),
        media_type: "image/gif".into(),
        size: 10,
        hash: ContentHash(format!("sha256:{id}")),
        added_by: Party::Agent(by),
        attached_to: None,
        evidence: evidence.map(|task| Evidence {
            task,
            of: "index.html".into(),
            steps: vec![],
        }),
    })
}

fn pack_of(state: &ProjectState, agent: AgentId) -> String {
    let for_ = Pack {
        why: StartReason::Wake,
        workspace: String::new(),
        window_tokens: 200_000,
        share_percent: 10,
    };
    head(state, agent, &for_, None, &history::History::default())
}

#[test]
fn a_removed_recording_leaves_the_start_pack() {
    let (f, mut s) = scenario();
    let before = pack_of(&s, f.backend);
    let gif = FileId::from_u128(950);
    push(
        &mut s,
        &f,
        Actor::Agent(f.backend),
        file(gif, f.backend, Some(f.api)),
    );
    let pack = pack_of(&s, f.backend);
    assert!(pack.contains(&format!("- Recording {gif}.gif")), "{pack}");

    push(
        &mut s,
        &f,
        Actor::Builder,
        ProjectEvent::FileRemoved { file: gif },
    );
    assert_eq!(pack_of(&s, f.backend), before);
}

#[test]
fn a_report_whose_recording_was_removed_says_so_to_its_reviewer() {
    let (f, mut s) = scenario();
    let (kept, gone) = (FileId::from_u128(951), FileId::from_u128(952));
    for id in [kept, gone] {
        push(
            &mut s,
            &f,
            Actor::Agent(f.backend),
            file(id, f.backend, Some(f.api)),
        );
    }
    let report = Report {
        outcome: Outcome::Completed,
        summary: "The API is in.".into(),
        shown: Shown::Recorded(vec![kept, gone]),
    };
    push(
        &mut s,
        &f,
        Actor::Agent(f.backend),
        ProjectEvent::Task {
            task: f.api,
            event: TaskEvent::Reported(report),
        },
    );
    push(
        &mut s,
        &f,
        Actor::Builder,
        ProjectEvent::FileRemoved { file: gone },
    );
    let told = describe(&s, &InboxItem::Report { task: f.api });
    assert!(
        told.contains(&format!("Evidence: {kept}.gif ({kept}"))
            && told.contains("; 1 removed since it was reported")
            && !told.contains(&gone.to_string()),
        "{told}"
    );
}

#[test]
fn a_comment_on_a_file_removed_since_says_there_is_nothing_to_answer() {
    let (f, mut s) = scenario();
    let png = FileId::from_u128(953);
    push(
        &mut s,
        &f,
        Actor::Agent(f.backend),
        file(png, f.backend, None),
    );
    let comment = CommentId::from_u128(954);
    push(
        &mut s,
        &f,
        Actor::Builder,
        ProjectEvent::Commented(Comment {
            id: comment,
            on: Target::File(png),
            by: Party::Builder,
            body: "Is this final?".into(),
            in_reply_to: None,
            at: None,
        }),
    );
    push(
        &mut s,
        &f,
        Actor::Builder,
        ProjectEvent::FileRemoved { file: png },
    );
    let told = describe(
        &s,
        &InboxItem::Comment {
            on: Target::File(png),
            comment,
        },
    );
    assert!(
        told.starts_with(&format!(
            "A comment on {png}, which has since been removed."
        )),
        "{told}"
    );
}

#[test]
fn a_task_whose_section_a_revision_dropped_says_so_in_its_place() {
    let (f, mut s) = scenario();
    let brd = |body: &str, revision| {
        ProjectEvent::SpecWritten(SpecRevision {
            kind: SpecKind::Brd,
            author: f.ceo,
            revision,
            status: SpecStatus::Draft,
            body: body.into(),
        })
    };
    push(
        &mut s,
        &f,
        Actor::Agent(f.ceo),
        brd("# BRD\n## Waitlist\n", 7),
    );
    let task = TaskId::from_u128(955);
    push(
        &mut s,
        &f,
        Actor::Builder,
        ProjectEvent::TaskOpened {
            task: Task {
                id: task,
                title: "The waitlist".into(),
                ask: "Build it.".into(),
                part: None,
                raised_by: Party::Builder,
                attachments: vec![],
                parent: None,
                serves: Some(SpecPart {
                    spec: SpecKind::Brd,
                    section: Some("Waitlist".into()),
                }),
            },
            opening: Opening::Raised,
        },
    );
    assert_eq!(place(&s, task), "Serves: BRD: Waitlist\n");
    push(
        &mut s,
        &f,
        Actor::Agent(f.ceo),
        brd("# BRD\n## Launch\n", 8),
    );
    assert_eq!(
        place(&s, task),
        "Serves: BRD: Waitlist (a section the spec's latest revision no longer has)\n"
    );
}

/// The builder's comment on a lead's story is a signal, and the reflection that follows is given
/// it in the chief's start pack, citing the comment's event and words.
#[test]
fn a_reflection_is_given_the_builders_steering_comment() {
    let (f, mut s) = scenario();
    let daily =
        x100_core::project::SettingChange::ReflectEvery(x100_core::signal::ReflectEvery::Daily);
    push(
        &mut s,
        &f,
        Actor::Builder,
        ProjectEvent::SettingChanged(daily),
    );
    push(
        &mut s,
        &f,
        Actor::Builder,
        ProjectEvent::Commented(Comment {
            id: CommentId::from_u128(955),
            on: Target::Task(f.site),
            by: Party::Builder,
            body: "The hero image is too tall.".into(),
            in_reply_to: None,
            at: None,
        }),
    );
    let said = s.seq().unwrap();
    let clock = x100_core::time::FakeClock::new(f.log.last().unwrap().at);
    let events = crate::reflect::started(&s, &clock, &Vec::new(), |_| {
        Some(x100_core::signal::Trigger::Schedule)
    });
    assert!(!events.is_empty(), "a reflection starts");
    for (by, event) in events {
        push(&mut s, &f, by, event);
    }
    let pack = pack_of(&s, f.ceo);
    assert!(
        pack.contains(&format!("#{} a steering comment from the builder", said.0)),
        "{pack}"
    );
    assert!(pack.contains("The hero image is too tall."), "{pack}");
}

/// A charter the team's history rewrote is the one a lead's or a worker's next start pack gives
/// it, and the old one is gone.
#[test]
fn a_rewritten_charter_is_the_one_the_next_start_pack_gives() {
    use x100_core::action::{
        Action, ActionEvent, ActionKind, Classification, ClassifiedBy, Request, Risk,
    };
    use x100_core::team::{TeamChanged, TeamStep};
    let (f, mut s) = scenario();
    let action = x100_core::id::ActionId::from_u128(0xc4a);
    let rewrites = [
        (f.product, "Only ship small changes, one a round."),
        (f.frontend, "Write the page's copy, and nothing else."),
    ];
    let steps: Vec<TeamStep> = rewrites
        .iter()
        .map(|(agent, to)| TeamStep::Charter {
            agent: *agent,
            from: s.agent(*agent).unwrap().charter.clone(),
            to: (*to).into(),
        })
        .collect();
    let old: Vec<String> = rewrites
        .iter()
        .map(|(a, _)| s.agent(*a).unwrap().charter.clone())
        .collect();
    let cited = s.signals()[0].seq;
    let call = x100_core::tool::ToolCall::ListIntegrations {};
    push(
        &mut s,
        &f,
        Actor::Agent(f.ceo),
        ProjectEvent::ActionProposed(Action {
            id: action,
            agent: f.ceo,
            request: Request::Tool {
                driver: x100_core::id::DriverId::from_u128(0xd),
                call,
            },
        }),
    );
    for event in [
        ActionEvent::Classified(Classification {
            kind: ActionKind::TeamChangeByChief,
            risk: Risk::Low,
            by: ClassifiedBy::Rules,
            why: "test".into(),
        }),
        ActionEvent::Allowed,
    ] {
        push(
            &mut s,
            &f,
            Actor::Daemon,
            ProjectEvent::Action { action, event },
        );
    }
    push(
        &mut s,
        &f,
        Actor::Agent(f.ceo),
        ProjectEvent::TeamChanged(TeamChanged {
            action: Some(action),
            signals: vec![cited],
            why: "The copy was sent back twice.".into(),
            steps,
            reverts: None,
        }),
    );
    for ((agent, new), old) in rewrites.iter().zip(&old) {
        let pack = pack_of(&s, *agent);
        assert!(pack.contains(&format!("CHARTER:\n{new}\n")), "{pack}");
        assert!(
            !pack.contains(old.as_str()),
            "the old charter is gone: {pack}"
        );
    }
}
