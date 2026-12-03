//! The coverage a completed report carries and how its reviewer reads it, and who reads a merge
//! request, as the folded state alone decides them.

use x100_core::event::ProjectEvent;
use x100_core::evidence::{EvidenceItem, EvidenceKind};
use x100_core::git::CommitId;
use x100_core::id::{EnvironmentId, EvidenceId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::party::{Actor, Party};
use x100_core::review::{ChangeSummary, Changed, FileStatus};
use x100_core::spec::{SpecKind, SpecPart};
use x100_core::task::{Covered, Ran, TaskEvent};
use x100_core::tool::{AgentOutcome, ToolCall};

use super::{Scene, scene};

fn report(task: TaskId, coverage: Vec<Covered>) -> ToolCall {
    ToolCall::Report {
        task,
        outcome: AgentOutcome::Completed,
        summary: "Converter done.".into(),
        no_evidence: None,
        evidence: vec![],
        coverage,
    }
}

fn item(text: &str) -> SpecPart {
    SpecPart {
        spec: SpecKind::Prd,
        section: Some("Export".into()),
        item: Some(text.into()),
    }
}

fn covered(requirement: &str, spec: Option<&str>, met: bool) -> Covered {
    Covered {
        requirement: requirement.into(),
        spec: spec.map(Into::into),
        met,
        how: "converted a sample of my own".into(),
        evidence: vec![],
        ran: Some(Ran {
            command: "cargo test convert".into(),
            result: "12 passed".into(),
        }),
    }
}

/// The scene with Backend's API linked to two PRD line items, as its delegator would link them.
fn linked(s: &mut Scene) {
    let mut state = s.state.clone();
    let mut seq = state.seq().unwrap().0;
    let links = vec![
        item("PRD-3 Non-Latin text converts"),
        item("PRD-4 Tables kept"),
    ];
    s.append(
        &mut state,
        &mut seq,
        vec![(
            Actor::Agent(s.f.tech),
            ProjectEvent::Task {
                task: s.f.api,
                event: TaskEvent::SpecLinksSet(links),
            },
        )],
        false,
    );
    s.state = state;
}

#[test]
fn a_report_that_leaves_out_a_linked_spec_item_is_refused_naming_it() {
    let mut s = scene();
    linked(&mut s);
    let (backend, api) = (s.f.backend, s.f.api);
    let refused = s.refused(backend, &report(api, vec![]));
    assert!(
        refused.contains("\"PRD: Export > PRD-3 Non-Latin text converts\"")
            && refused.contains("\"PRD: Export > PRD-4 Tables kept\""),
        "{refused}"
    );
    let one = s.refused(
        backend,
        &report(api, vec![covered("Non-Latin text", Some("PRD-3"), true)]),
    );
    assert!(!one.contains("PRD-3"), "{one}");
    assert!(one.contains("PRD-4 Tables kept"), "{one}");
    // An item not met is reported as not met: the report goes.
    let both = vec![
        covered("Non-Latin text", Some("PRD-3"), true),
        covered("Tables", Some("prd-4"), false),
    ];
    s.call(backend, &report(api, both.clone()))
        .expect("every linked item is covered");
    // Evidence the project does not have is refused, never shown to a reviewer as if it were.
    let mut made_up = both;
    made_up[0].evidence = vec![EvidenceId::from_u128(0xe71)];
    let refused = s.refused(backend, &report(api, made_up));
    assert!(refused.contains("names evidence evi_"), "{refused}");
    // A failed report names no coverage.
    let failed = ToolCall::Report {
        task: api,
        outcome: AgentOutcome::Failed {
            reason: "Blocked.".into(),
        },
        summary: "Blocked.".into(),
        no_evidence: None,
        evidence: vec![],
        coverage: vec![],
    };
    s.call(backend, &failed).expect("a failed report goes");
}

#[test]
fn the_reviewer_sees_an_item_not_met_first_and_the_merge_request() {
    let mut s = scene();
    linked(&mut s);
    let (backend, tech, api) = (s.f.backend, s.f.tech, s.f.api);
    let evidence = EvidenceItem {
        id: EvidenceId::from_u128(0xe7),
        task: api,
        comment: None,
        captured_on: EnvironmentId::from_u128(1),
        by: Party::Agent(backend),
        kind: EvidenceKind::CommandLog {
            command: "./convert sample-ja.md".into(),
            exit_code: Some(0),
        },
        file: None,
        summary: "Japanese text converts".into(),
    };
    let mut state = s.state.clone();
    let mut seq = state.seq().unwrap().0;
    s.append(
        &mut state,
        &mut seq,
        vec![(
            Actor::Agent(backend),
            ProjectEvent::EvidenceRecorded(evidence.clone()),
        )],
        false,
    );
    s.state = state;
    let mut met = covered("Non-Latin text converts", Some("PRD-3"), true);
    met.evidence = vec![evidence.id];
    met.ran = None;
    let unmet = covered("Tables kept", Some("PRD-4"), false);
    let plan = s
        .call(backend, &report(api, vec![met, unmet]))
        .expect("covered");
    // The desk puts the merge request on the report once its commit is made.
    let changed: Vec<Changed> = (0..14)
        .map(|n| Changed {
            path: format!("src/f{n}.rs"),
            old_path: None,
            status: if n == 0 {
                FileStatus::Deleted
            } else {
                FileStatus::Modified
            },
            added: Some(n),
            removed: Some(1),
            page: 0,
        })
        .collect();
    let change = ChangeSummary::of(
        format!("x100/{backend}-{api}"),
        CommitId("b".repeat(40)),
        CommitId("c".repeat(40)),
        &changed,
    );
    let events = plan
        .events
        .into_iter()
        .map(|(by, mut e)| {
            if let ProjectEvent::Task {
                event: TaskEvent::Reported(r),
                ..
            } = &mut e
            {
                r.change = Some(Box::new(change.clone()));
            }
            (by, e)
        })
        .collect();
    let mut state = s.state.clone();
    let mut seq = state.seq().unwrap().0;
    s.append(&mut state, &mut seq, events, false);
    let text = crate::pack::describe(&state, tech, &InboxItem::Report { task: api });
    let unmet_at = text.find("NOT MET: Tables kept (PRD-4)").expect(&text);
    let met_at = text
        .find("met: Non-Latin text converts (PRD-3)")
        .expect(&text);
    assert!(unmet_at < met_at, "the item not met comes first: {text}");
    for words in [
        "Coverage, 1 of 2 NOT MET:",
        "Shown by: evi_",
        "Shown by: ran `cargo test convert`: 12 passed.",
        &format!(
            "Merge request: x100/{backend}-{api} at cccccccccccc, against main at bbbbbbbbbbbb: 14 files, +91 -14."
        ),
        "  src/f0.rs deleted +0 -1",
        "  src/f11.rs modified +11 -1",
        "  and 2 more files, +25 -2, not listed.",
        "`read_merge_request`",
        "git diff bbbbbbbbbbbb cccccccccccc",
        "Read the merge request before you accept",
    ] {
        assert!(text.contains(words), "{words:?} is not in: {text}");
    }
    assert!(!text.contains("src/f12.rs"), "{text}");
}

#[test]
fn only_a_delegator_above_the_task_reads_its_merge_request() {
    let s = scene();
    let api = s.f.api;
    let call = ToolCall::ReadMergeRequest {
        task: api,
        page: None,
        file: None,
    };
    // The worker that holds it and a lead elsewhere are refused; the chief, above Tech's
    // story, is not refused for who it is.
    assert!(
        s.refused(s.f.backend, &call).contains("managers"),
        "{}",
        s.refused(s.f.backend, &call)
    );
    let product = s.refused(s.f.product, &call);
    assert!(product.contains("you did not delegate task"), "{product}");
    for reader in [s.f.tech, s.f.ceo] {
        let said = s.refused(reader, &call);
        assert!(said.contains("did not read the repository"), "{said}");
    }
}

/// The tools say the rules where they are used: `review` to read the work first and never accept
/// what cannot be seen, `report` to give coverage, and every tool that writes an ask or a
/// requirement to name the inputs that make it hard.
#[test]
fn the_tool_texts_carry_the_review_coverage_and_hard_input_rules() {
    use crate::tools::{HARD_INPUTS, Tool};
    let review = Tool::Review.description();
    for words in [
        "Read the merge request before you accept",
        "`read_merge_request`",
        "send back any required item not met, missing, or with no evidence",
        "Refuse a diff that deletes work outside the task's scope.",
        "If you cannot see the work, that is an x100 blocker to report up to the builder, never \
         a reason to accept on the worker's word.",
    ] {
        assert!(review.contains(words), "{words:?} is not in: {review}");
    }
    let report = Tool::Report.description();
    for words in [
        "Completed work gives `coverage`",
        "every spec item the task links (a report that leaves one out is refused)",
        "with inputs of your own and not only the happy path",
        "A known limit that breaks something the ask requires is not met, not a footnote.",
    ] {
        assert!(report.contains(words), "{words:?} is not in: {report}");
    }
    for tool in [
        Tool::Delegate,
        Tool::RaiseTask,
        Tool::WriteSpec,
        Tool::UpsertSpec,
        Tool::WriteSpecDoc,
    ] {
        assert!(
            tool.description().contains(HARD_INPUTS),
            "{} does not name the hard inputs",
            tool.name()
        );
    }
    assert!(!Tool::Report.description().contains(HARD_INPUTS));
    assert!(
        Tool::Delegate
            .description()
            .ends_with(x100_core::size::guidance()),
        "the tools that take a size still end with the scale"
    );
}
