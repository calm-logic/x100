//! Brief F: x100's own bookkeeping stays out of agents' way. A wait observes without granting,
//! ancestors observe and comment but do not review, a retry of what is done succeeds, an
//! ambiguous reference names its candidates, and a free note name becomes a slug.

use x100_core::agent::AgentEvent;
use x100_core::comment::Target as CommentTarget;
use x100_core::event::ProjectEvent;
use x100_core::evidence::{EvidenceDraft, EvidenceKind};
use x100_core::message::Route;
use x100_core::party::Party;
use x100_core::spec::SpecPart;
use x100_core::task::{ReviewState, TaskEvent};
use x100_core::tool::{Recipient, SpecRef, Subject};

use crate::tools::MemoryPlan;

use super::*;

fn wait_on(task: TaskId, observe: Subject) -> ToolCall {
    ToolCall::Wait {
        deadline: None,
        task,
        progress: Progress {
            note: "Watching.".into(),
            done: None,
        },
        observe: Some(observe),
    }
}

fn json(plan: &Plan) -> serde_json::Value {
    serde_json::from_str(plan.reply.as_deref().expect("a reply")).expect("JSON")
}

fn opened_a_wait(plan: &Plan) -> bool {
    plan.events.iter().any(|(_, e)| {
        matches!(
            e,
            ProjectEvent::Agent {
                event: AgentEvent::WaitOpened(_),
                ..
            }
        )
    })
}

/// The agent's inbox items, to compare before and after a call.
fn inbox_of(state: &ProjectState, agent: AgentId) -> Vec<x100_core::inbox::InboxItem> {
    state
        .agent(agent)
        .unwrap()
        .items
        .values()
        .cloned()
        .collect()
}

#[test]
fn a_wait_observes_a_task_below_it_and_leaves_it_and_its_recipient_untouched() {
    let mut s = scene();
    let (tech, backend, api, site) = (s.f.tech, s.f.backend, s.f.api, s.f.site);
    // Tech holds the site; the API is below it, with Backend, whose inbox must stay as it is.
    let inbox_before = inbox_of(&s.state, backend);
    let progress_before = s.state.task(api).unwrap().progress.clone();
    let state_before = s.state.task(api).unwrap().state.clone();
    let call = wait_on(site, Subject::Task(api));
    let plan = s
        .call(tech, &call)
        .expect("tech may watch what is below it");
    let reply = json(&plan);
    assert_eq!(reply["observed"]["task"], serde_json::json!(api), "{reply}");
    assert!(reply["observed"]["ends_when"].as_str().unwrap().len() > 10);
    // Its only task event is the note on the caller's own task, never on the subject.
    for (_, e) in &plan.events {
        if let ProjectEvent::Task { task, .. } = e {
            assert_eq!(*task, site, "a note on the subject: {e:?}");
        }
    }
    s.state = s.settles(tech, &call);
    assert_eq!(s.state.task(api).unwrap().progress, progress_before);
    assert_eq!(s.state.task(api).unwrap().state, state_before);
    assert_eq!(inbox_of(&s.state, backend), inbox_before);
    assert_eq!(
        s.state.task(site).unwrap().progress.as_ref().unwrap().note,
        "Watching."
    );
}

#[test]
fn a_wait_never_grants_access_to_what_the_caller_may_not_see() {
    let s = scene();
    let (tech, backend) = (s.f.tech, s.f.backend);
    // Tech may not watch the PRD, in the chief's branch beside its own.
    let refused = s.refused(tech, &wait_on(s.f.site, Subject::Task(s.f.prd)));
    assert!(refused.contains("not one you may watch"), "{refused}");
    // A worker may not watch above it, or in a sibling branch.
    assert!(
        s.refused(backend, &wait_on(s.f.api, Subject::Task(s.f.site)))
            .contains("not one you may watch")
    );
    assert!(
        s.refused(backend, &wait_on(s.f.api, Subject::Task(s.f.landing)))
            .contains("not one you may watch")
    );
    // Nor a message that is not its own, or a job it did not schedule.
    let foreign = s
        .state
        .messages()
        .find(|m| !matches!(m.message.route, Route::Between { from, to } if from == backend || to == backend)
            && !matches!(m.message.route, Route::BuilderToAgent { to } if to == backend))
        .expect("a message of others")
        .message
        .id;
    assert!(
        s.refused(backend, &wait_on(s.f.api, Subject::Message(foreign)))
            .contains("you wait on your own")
    );
    let others_job = [s.f.smoke_job, s.f.recheck_job]
        .into_iter()
        .find(|j| {
            !matches!(&s.state.job(*j).unwrap().job.does,
                x100_core::job::ProjectJob::Wake { scheduled_by, agent, .. } if *scheduled_by == backend || *agent == backend)
        })
        .unwrap();
    assert!(
        s.refused(backend, &wait_on(s.f.api, Subject::Job(others_job)))
            .contains("you wait on your own")
    );
    // The chief sees every task.
    assert!(
        s.call(s.f.ceo, &wait_on(s.f.brief, Subject::Task(s.f.landing)))
            .is_ok()
    );
}

#[test]
fn what_has_happened_already_is_answered_at_once_with_the_state_and_no_wait() {
    let s = scene();
    // The migrations task below the API is Done: nothing to wait for on it.
    let plan = s
        .call(s.f.tech, &wait_on(s.f.site, Subject::Task(s.f.schema)))
        .expect("success, not an error");
    let reply = json(&plan);
    assert!(
        reply["over"].as_str().unwrap().contains("happened already"),
        "{reply}"
    );
    assert_eq!(reply["observed"]["finished"], true);
    assert!(!opened_a_wait(&plan), "no wait is opened for it");
    // One in another state returns that state and what would end it.
    let plan = s
        .call(s.f.tech, &wait_on(s.f.site, Subject::Task(s.f.api)))
        .unwrap();
    let reply = json(&plan);
    assert_eq!(reply["observed"]["finished"], false);
    assert!(
        reply["observed"]["ends_when"]
            .as_str()
            .unwrap()
            .contains("changes were requested"),
        "{reply}"
    );
}

/// A reply the observer is not a party to is not shown: seeing a message's state does not expose a
/// private reply, on the call that finds it already there or one that comes later.
#[test]
fn a_message_shows_its_reply_only_to_a_party_of_the_reply() {
    let mut s = scene();
    let (tech, backend, migrations) = (s.f.tech, s.f.backend, s.f.migrations);
    let ask = ToolCall::Message {
        to: Recipient::Agent(backend),
        body: "How is it going?".into(),
        attachments: vec![],
        in_reply_to: None,
        question: None,
    };
    s.state = s.settles(tech, &ask);
    let asked = s
        .state
        .messages()
        .find(|m| m.message.body == "How is it going?")
        .unwrap()
        .message
        .id;
    // Before any reply: it waits for one, and says what ends the wait.
    let before = json(
        &s.call(tech, &wait_on(s.f.site, Subject::Message(asked)))
            .unwrap(),
    );
    assert_eq!(before["observed"]["finished"], false, "{before}");
    assert!(before["observed"]["reply"].is_null());
    // Backend answers to its own worker instead of back to Tech: a reply Tech is no party to.
    let private = ToolCall::Message {
        to: Recipient::Agent(migrations),
        body: "Private aside.".into(),
        attachments: vec![],
        in_reply_to: Some(asked),
        question: None,
    };
    s.state = s.settles(backend, &private);
    let after = json(
        &s.call(tech, &wait_on(s.f.site, Subject::Message(asked)))
            .unwrap(),
    );
    assert_eq!(after["observed"]["finished"], false, "{after}");
    assert!(after["observed"]["reply"].is_null(), "private: {after}");
    assert!(!after.to_string().contains("Private aside"));
    // The recipient is a party to its own reply and sees it.
    let own = json(
        &s.call(backend, &wait_on(s.f.api, Subject::Message(asked)))
            .unwrap(),
    );
    assert_eq!(own["observed"]["finished"], true, "{own}");
}

/// A three-level handoff: the chief hands a story to Tech, Tech to Platform, Platform to
/// Migrations. Every ancestor watches and comments; only the direct reviewer reviews.
#[test]
fn ancestors_observe_and_comment_but_only_the_direct_reviewer_reviews() {
    let mut s = scene();
    let (ceo, tech) = (s.f.ceo, s.f.tech);
    let epic = s.f.brief;
    let story_call = ToolCall::Delegate {
        to: Delegatee::Child(tech),
        task: under(epic, "Ship the handoff"),
        effort: Effort::High,
        priority: Default::default(),
        models: vec![],
        size: None,
        fresh: false,
    };
    s.state = s.settles(ceo, &story_call);
    let story = s
        .state
        .tasks()
        .find(|t| t.task.title == "Ship the handoff")
        .unwrap()
        .task
        .id;
    let hand_on = |to| ToolCall::Delegate {
        to,
        task: Delegated::Held(story),
        effort: Effort::High,
        priority: Default::default(),
        models: vec![],
        size: None,
        fresh: false,
    };
    let hire = |role: &str, manager| Delegatee::NewWorker {
        role: role.into(),
        charter: "Do it.".into(),
        effort: None,
        manager,
        max_concurrency: None,
    };
    let named =
        |state: &ProjectState, role: &str| state.agents().find(|a| a.role == role).unwrap().id;
    s.state = s.settles(tech, &ToolCall::StartTask { task: story });
    s.state = s.settles(tech, &hand_on(hire("Platform", true)));
    let platform = named(&s.state, "Platform");
    s.state = s.settles(platform, &hand_on(hire("Migrator", false)));
    let migrator = named(&s.state, "Migrator");
    let report = ToolCall::Report {
        task: story,
        outcome: AgentOutcome::Completed,
        summary: "Done.".into(),
        no_evidence: None,
        evidence: vec![],
        coverage: Vec::new(),
    };
    s.state = s.settles(migrator, &report);
    let review = |verdict| ToolCall::Review {
        task: story,
        verdict,
    };
    // Every level above the holder watches it, and comments on it.
    for who in [ceo, tech, platform] {
        assert!(s.state.task(story).is_some());
        assert!(s.observes(who, story), "{who} watches the story");
    }
    // A sibling branch does not.
    assert!(!s.observes(s.f.product, story));
    assert!(!s.observes(s.f.frontend, story));
    // Tech and the chief cannot review what Platform delegated, and Migrator cannot review its own.
    s.refused(migrator, &review(Verdict::Accept));
    for not_the_reviewer in [ceo, tech] {
        let why = s.refused(not_the_reviewer, &review(Verdict::Accept));
        assert!(why.contains("you did not delegate"), "{why}");
        assert!(why.contains("`comment`"), "says what they may do: {why}");
    }
    // Platform, the direct reviewer, accepts; a second accept at once is a no-op explanation.
    let accept = s.call(platform, &review(Verdict::Accept)).unwrap();
    assert!(accept.merge.is_some());
    let mut approved = s.state.clone();
    let mut seq = approved.seq().unwrap().0;
    s.append(&mut approved, &mut seq, accept.events, true);
    assert_eq!(
        approved.task(story).unwrap().state.review(),
        Some(ReviewState::Approved)
    );
    let again = Scene {
        state: approved,
        f: fernleaf(),
        clock: s.clock.clone(),
        dice: s.dice.clone(),
        settings: DaemonSettings::default(),
        pages: Vec::new(),
    };
    let second = again.call(platform, &review(Verdict::Accept)).unwrap();
    assert!(
        second.merge.is_none() && second.events.is_empty(),
        "no second merge"
    );
    assert!(json(&second)["note"].as_str().unwrap().contains("merging"));
    // Tech, above the reviewer, accepts nothing: it is told, and nothing is recorded or merged.
    let by_tech = again.call(tech, &review(Verdict::Accept)).unwrap();
    assert!(by_tech.merge.is_none() && by_tech.events.is_empty());
    assert!(
        json(&by_tech)["note"]
            .as_str()
            .unwrap()
            .contains("not its reviewer")
    );
}

impl Scene {
    /// Whether the agent may watch the task, through a wait that holds a task of its own.
    fn observes(&self, agent: AgentId, task: TaskId) -> bool {
        let held = self
            .state
            .agent(agent)
            .and_then(|a| a.open_tasks.first().copied())
            .unwrap_or(task);
        match self.call(agent, &wait_on(held, Subject::Task(task))) {
            Ok(_) => true,
            Err(why) => {
                !why.contains("not one you may watch")
                    && !why.contains("not yours")
                    && !why.contains("not in progress")
            }
        }
    }
}

#[test]
fn an_early_review_explains_the_state_and_promises_the_report_only_to_its_reviewer() {
    let s = scene();
    // A fresh task Tech gave to Backend, not reported yet.
    let give = ToolCall::Delegate {
        to: Delegatee::Child(s.f.backend),
        task: under(s.f.site, "Add rate limits"),
        effort: Effort::Low,
        priority: Default::default(),
        models: vec![],
        size: None,
        fresh: false,
    };
    let s = Scene {
        state: s.folds(s.f.tech, &give),
        f: fernleaf(),
        clock: s.clock.clone(),
        dice: s.dice.clone(),
        settings: DaemonSettings::default(),
        pages: Vec::new(),
    };
    let task = s
        .state
        .tasks()
        .find(|t| t.task.title == "Add rate limits")
        .unwrap()
        .task
        .id;
    let review = ToolCall::Review {
        task,
        verdict: Verdict::Accept,
    };
    let by_reviewer = s.call(s.f.tech, &review).expect("explained, not refused");
    let note = json(&by_reviewer)["note"].as_str().unwrap().to_owned();
    assert!(by_reviewer.events.is_empty() && by_reviewer.merge.is_none());
    assert!(note.contains("will reach your inbox"), "{note}");
    // The chief watches it from above, and is told whose report it is, with no promise.
    let by_ancestor = s.call(s.f.ceo, &review).expect("explained");
    let note = json(&by_ancestor)["note"].as_str().unwrap().to_owned();
    assert!(note.contains("not its reviewer"), "{note}");
    assert!(!note.contains("reach your inbox"), "{note}");
    // A sibling branch is refused.
    assert!(s.refused(s.f.product, &review).contains("that you may see"));
}

#[test]
fn an_identical_report_retry_returns_what_was_recorded_and_a_different_one_says_how_to_follow_up() {
    let mut s = scene();
    s.pages = vec!["index.html".into()];
    let (tech, backend) = (s.f.tech, s.f.backend);
    let give = ToolCall::Delegate {
        to: Delegatee::Child(backend),
        task: under(s.f.site, "Add rate limits"),
        effort: Effort::Low,
        priority: Default::default(),
        models: vec![],
        size: None,
        fresh: false,
    };
    s.state = s.settles(tech, &give);
    let task = s
        .state
        .tasks()
        .find(|t| t.task.title == "Add rate limits")
        .unwrap()
        .task
        .id;
    s.state = s.settles(backend, &ToolCall::StartTask { task });
    let draft = |summary: &str| EvidenceDraft {
        captured_on: None,
        kind: EvidenceKind::CommandLog {
            command: "cargo test".into(),
            exit_code: Some(0),
        },
        file: None,
        summary: summary.into(),
    };
    let report = |evidence: Vec<EvidenceDraft>, no_evidence: Option<&str>| ToolCall::Report {
        task,
        outcome: AgentOutcome::Completed,
        summary: "Rate limits added.".into(),
        no_evidence: no_evidence.map(str::to_owned),
        evidence,
        coverage: Vec::new(),
    };
    let original = report(vec![draft("Tests pass.")], Some("Server code only."));
    s.state = s.settles(backend, &original);
    assert!(matches!(
        s.state.task(task).unwrap().state,
        TaskState::InReview(..)
    ));

    // The same call again: what was recorded comes back, and nothing more happens.
    let same = s.call(backend, &original).expect("a retry succeeds");
    assert!(
        same.events.is_empty(),
        "no comment, evidence or delivery: {:?}",
        same.events
    );
    assert!(same.merge.is_none() && same.commit.is_empty());
    assert_eq!(json(&same)["already"], "reported");

    // Varying one thing at a time is a different report, refused with how to follow up.
    let corrected = report(
        vec![draft("Tests pass, corrected.")],
        Some("Server code only."),
    );
    let new_reason = report(vec![draft("Tests pass.")], Some("A new reason."));
    let no_reason = report(vec![draft("Tests pass.")], None);
    let no_drafts = report(vec![], Some("Server code only."));
    let as_comment = ToolCall::Comment {
        on: CommentTarget::Task(task),
        body: "Rate limits added.".into(),
        in_reply_to: None,
        mentions: vec![],
        evidence: vec![draft("Tests pass.")],
        request_review: true,
        no_evidence: Some("Server code only.".into()),
        stop: false,
    };
    for (what, call) in [
        ("evidence", &corrected),
        ("reason", &new_reason),
        ("a missing reason", &no_reason),
        ("missing evidence", &no_drafts),
        ("the operation", &as_comment),
    ] {
        let why = s.refused(backend, call);
        assert!(
            why.contains("differs") && why.contains("`comment`"),
            "{what}: {why}"
        );
    }
    let other_summary = ToolCall::Report {
        task,
        outcome: AgentOutcome::Completed,
        summary: "Something else entirely.".into(),
        no_evidence: Some("Server code only.".into()),
        evidence: vec![draft("Tests pass.")],
        coverage: Vec::new(),
    };
    assert!(s.refused(backend, &other_summary).contains("differs"));

    // A review request made by `comment` is retried as that operation, and as nothing else.
    let mut c = scene();
    c.pages = vec!["index.html".into()];
    c.state = c.settles(tech, &give);
    let task = c
        .state
        .tasks()
        .find(|t| t.task.title == "Add rate limits")
        .unwrap()
        .task
        .id;
    c.state = c.settles(backend, &ToolCall::StartTask { task });
    let by_comment = ToolCall::Comment {
        on: CommentTarget::Task(task),
        body: "Rate limits added.".into(),
        in_reply_to: None,
        mentions: vec![],
        evidence: vec![],
        request_review: true,
        no_evidence: Some("Server code only.".into()),
        stop: false,
    };
    c.state = c.settles(backend, &by_comment);
    let again = c.call(backend, &by_comment).unwrap();
    assert!(again.events.is_empty() && again.merge.is_none());
    let as_report = ToolCall::Report {
        task,
        outcome: AgentOutcome::Completed,
        summary: "Rate limits added.".into(),
        no_evidence: Some("Server code only.".into()),
        evidence: vec![],
        coverage: Vec::new(),
    };
    assert!(c.refused(backend, &as_report).contains("differs"));

    // A task Done answers a retry the same way, and another agent's report is still not theirs.
    let schema = s.f.schema;
    let TaskState::Done(a, report) = &s.state.task(schema).unwrap().state else {
        panic!("done")
    };
    let worker = a.assignee;
    let theirs = ToolCall::Report {
        task: schema,
        outcome: AgentOutcome::Completed,
        summary: report.summary.clone(),
        no_evidence: None,
        evidence: vec![],
        coverage: report.coverage.clone(),
    };
    let done = s.call(worker, &theirs).unwrap();
    assert!(done.events.is_empty() && done.merge.is_none());
    s.refused(s.f.product, &theirs);
}

#[test]
fn a_late_progress_note_becomes_the_callers_comment_and_changes_no_state() {
    let s = scene();
    let landing = s.f.landing;
    let TaskState::InReview(a, ..) = &s.state.task(landing).unwrap().state else {
        panic!("in review")
    };
    let worker = a.assignee;
    let note = ToolCall::UpdateTask {
        task: landing,
        progress: Progress {
            note: "Polished the footer.".into(),
            done: None,
        },
        effort: None,
        spec_links: None,
        spec_ids: None,
    };
    let plan = s.call(worker, &note).expect("a late note is not refused");
    let comments: Vec<_> = plan
        .events
        .iter()
        .filter_map(|(_, e)| match e {
            ProjectEvent::Commented(c) => Some(c),
            _ => None,
        })
        .collect();
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].by, Party::Agent(worker));
    assert_eq!(comments[0].on, CommentTarget::Task(landing));
    assert!(comments[0].body.contains("Polished the footer."));
    assert!(
        !plan.events.iter().any(|(_, e)| matches!(
            e,
            ProjectEvent::Task {
                event: TaskEvent::ProgressNoted(_),
                ..
            }
        )),
        "no progress is rewritten"
    );
    // An ancestor's note is its own comment too; a sibling branch's is refused.
    assert!(s.call(s.f.tech, &note).is_ok());
    s.refused(s.f.product, &note);
}

#[test]
fn stop_process_on_an_absent_process_succeeds_only_within_the_callers_own() {
    let mut s = scene();
    let start = ToolCall::StartProcess {
        name: ProcessName("web".into()),
        command: "npm run dev".into(),
        port: None,
    };
    s.state = s.folds(s.f.backend, &start);
    let stop = ToolCall::StopProcess {
        name: ProcessName("web".into()),
    };
    // Frontend has none of that name: it is told so and nothing is stopped.
    let plan = s.call(s.f.frontend, &stop).unwrap();
    assert!(plan.process.is_none() && plan.events.is_empty());
    assert_eq!(json(&plan)["stopped"], false);
    // Backend's own process is stopped.
    let plan = s.call(s.f.backend, &stop).unwrap();
    assert!(plan.process.is_some() && !plan.events.is_empty());
}

#[test]
fn delegating_a_raised_task_at_the_size_it_has_records_no_second_size() {
    let mut s = scene();
    let raise = ToolCall::RaiseTask {
        title: "Sized already".into(),
        ask: "Do it.".into(),
        part: None,
        attachments: vec![],
        parent: Some(s.f.site),
        serves: None,
        spec_links: vec![],
        spec_ids: vec![],
        codebases: vec![],
        size: Some(x100_core::size::Size::new(3).unwrap()),
    };
    s.state = s.folds(s.f.tech, &raise);
    let raised = s
        .state
        .tasks()
        .find(|t| t.task.title == "Sized already")
        .unwrap()
        .task
        .id;
    let give = |size| ToolCall::Delegate {
        to: Delegatee::Child(s.f.backend),
        task: Delegated::Raised(raised),
        effort: Effort::Low,
        priority: Default::default(),
        models: vec![],
        size,
        fresh: false,
    };
    let sizes = |plan: &Plan| {
        plan.events
            .iter()
            .filter(|(_, e)| {
                matches!(
                    e,
                    ProjectEvent::Task {
                        event: TaskEvent::SizeSet { .. },
                        ..
                    }
                )
            })
            .count()
    };
    let equal = s
        .call(
            s.f.tech,
            &give(Some(x100_core::size::Size::new(3).unwrap())),
        )
        .unwrap();
    assert_eq!(sizes(&equal), 0, "an equal size is a no-op");
    let changed = s
        .call(
            s.f.tech,
            &give(Some(x100_core::size::Size::new(4).unwrap())),
        )
        .unwrap();
    assert_eq!(sizes(&changed), 1, "the delegator may change it");
}

#[test]
fn a_parent_is_inferred_only_when_one_candidate_remains_and_otherwise_listed() {
    let mut s = scene();
    // Tech holds the site alone: the parent is inferred.
    let give = |title: &str| ToolCall::Delegate {
        to: Delegatee::Child(s.f.backend),
        task: new_task(title),
        effort: Effort::Low,
        priority: Default::default(),
        models: vec![],
        size: None,
        fresh: false,
    };
    assert!(s.call(s.f.tech, &give("One candidate")).is_ok());
    // A second task held makes it ambiguous: the candidates are listed, none is picked.
    let other = ToolCall::Delegate {
        to: Delegatee::Child(s.f.tech),
        task: under(s.f.brief, "A second story"),
        effort: Effort::High,
        priority: Default::default(),
        models: vec![],
        size: None,
        fresh: false,
    };
    s.state = s.settles(s.f.ceo, &other);
    let second = s
        .state
        .tasks()
        .find(|t| t.task.title == "A second story")
        .unwrap()
        .task
        .id;
    s.state = s.settles(s.f.tech, &ToolCall::StartTask { task: second });
    let why = s.refused(s.f.tech, &give("Two candidates"));
    assert!(why.contains("more than one task"), "{why}");
    assert!(
        why.contains(&s.f.site.to_string()) && why.contains(&second.to_string()),
        "{why}"
    );
}

fn spec_scene() -> Scene {
    let mut s = scene();
    s.state = s.folds(
        s.f.ceo,
        &ToolCall::WriteSpec {
            spec: SpecKind::Prd,
            status: SpecStatus::Draft,
            body: "# PRD\n## Checkout\n- PRD-1: Single-step form\n- PRD-2: Local storage cart\n"
                .into(),
        },
    );
    s
}

fn raise_linking(item: &str, title: &str) -> ToolCall {
    ToolCall::RaiseTask {
        title: title.into(),
        ask: "Do it.".into(),
        part: None,
        attachments: vec![],
        parent: None,
        serves: None,
        spec_links: vec![SpecPart {
            spec: SpecKind::Prd,
            section: None,
            item: Some(item.into()),
        }],
        spec_ids: vec![],
        codebases: vec![],
        size: None,
    }
}

#[test]
fn a_spec_reference_is_exact_then_normalized_and_an_unresolved_one_is_kept_for_correction() {
    let mut s = spec_scene();
    // Exact code: as before.
    let plan = s.call(s.f.ceo, &raise_linking("PRD-2", "Exact")).unwrap();
    assert!(plan.reply.is_none(), "linked and quiet");
    // Case, spacing and punctuation ignored: the one specification it names, linked by id.
    let plan = s.call(s.f.ceo, &raise_linking("prd 2", "Loose")).unwrap();
    let opened = plan
        .events
        .iter()
        .find_map(|(_, e)| match e {
            ProjectEvent::TaskOpened { task, .. } => Some(task.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(opened.spec_ids.len(), 1, "{opened:?}");
    // Nothing matches: raised with the link left open, and said so.
    let plan = s
        .call(s.f.ceo, &raise_linking("PRD-77", "Unlinked"))
        .unwrap();
    assert_eq!(json(&plan)["unresolved"][0], "PRD-77");
    s.state = s.folds(s.f.ceo, &raise_linking("PRD-77", "Unlinked"));
    let unlinked = s
        .state
        .tasks()
        .find(|t| t.task.title == "Unlinked")
        .unwrap()
        .task
        .id;
    // The chief may not take it up until it is linked; linking it once is enough.
    let why = s.refused(s.f.ceo, &ToolCall::StartTask { task: unlinked });
    assert!(why.contains("not linked to a spec yet"), "{why}");
    let link = ToolCall::UpdateTask {
        task: unlinked,
        progress: progress(),
        effort: None,
        spec_links: Some(vec![SpecPart {
            spec: SpecKind::Prd,
            section: None,
            item: Some("PRD-1".into()),
        }]),
        spec_ids: None,
    };
    s.state = s.folds(s.f.ceo, &link);
    assert!(
        s.call(s.f.ceo, &ToolCall::StartTask { task: unlinked })
            .is_ok()
    );
    // Two specifications that normalize alike are listed, not guessed.
    let mut dup = spec_scene();
    let write = |code: &str, title: &str| ToolCall::UpsertSpec {
        id: None,
        doc: x100_core::id::SpecDocId::legacy(SpecKind::Prd),
        code: Some(code.into()),
        title: title.into(),
        body: "b".into(),
        category: "C".into(),
        subcategory: None,
        order: None,
        status: SpecStatus::Approved,
    };
    dup.state = dup.folds(dup.f.ceo, &write("ZED-1", "Twin"));
    dup.state = dup.folds(dup.f.ceo, &write("ZED_1", "Twin two"));
    let why = dup.refused(dup.f.ceo, &raise_linking("zed 1", "Collides"));
    assert!(why.contains("more than one specification"), "{why}");
    assert!(
        why.contains("ZED-1 (") && why.contains("ZED_1 ("),
        "the candidates: {why}"
    );
    let _ = SpecRef("x".into());
}

#[test]
fn a_free_note_name_becomes_a_slug_and_the_reply_says_what_was_used() {
    let s = scene();
    let remember = |name: &str, body: &str| ToolCall::Remember {
        note: x100_core::memory::NoteName(name.into()),
        body: body.into(),
        sources: vec![],
    };
    let used = |plan: Plan| match plan.memory {
        Some(MemoryPlan::Remember {
            note, renamed_from, ..
        }) => (note.0, renamed_from),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        used(
            s.call(s.f.tech, &remember("How We Deploy: v2!", "Use the script."))
                .unwrap()
        ),
        (
            "how-we-deploy-v2.md".into(),
            Some("How We Deploy: v2!".into())
        )
    );
    // A valid name is its own, and is not "renamed".
    assert_eq!(
        used(s.call(s.f.tech, &remember("deploys", "x")).unwrap()),
        ("deploys.md".into(), None)
    );
    // Nothing usable in the name: the body's first words name it.
    assert_eq!(
        used(
            s.call(
                s.f.tech,
                &remember("!!!", "Retry the build twice before paging anyone.")
            )
            .unwrap()
        )
        .0,
        "retry-the-build-twice-before-paging.md"
    );
    // Nothing usable anywhere: refused, saying what to do. The body is still checked.
    assert!(
        s.refused(s.f.tech, &remember("!!!", "???"))
            .contains("name it with")
    );
    assert!(
        s.refused(s.f.tech, &remember("Fine name", "   "))
            .contains("empty")
    );
    // The index's own name is never written over.
    assert_eq!(
        used(s.call(s.f.tech, &remember("INDEX", "x")).unwrap()).0,
        "index-note.md"
    );
}

/// The same words for a task that is not there and one the caller may not see, so what is said
/// names nothing of the task: not its state, nor who reviews it.
#[test]
fn a_refusal_says_nothing_of_a_task_message_or_job_the_caller_may_not_see() {
    let s = scene();
    let (product, backend) = (s.f.product, s.f.backend);
    let absent = TaskId::from_u128(0xdead);
    let same = |a: &str, b: &str, ida: &str, idb: &str| {
        assert_eq!(a.replace(ida, "X"), b.replace(idb, "X"), "{a} / {b}");
    };
    // A sibling branch reviewing a task that awaits review learns nothing of its reviewer.
    let review = |task| ToolCall::Review {
        task,
        verdict: Verdict::Accept,
    };
    let landing = s.f.landing;
    let seen = s.refused(product, &review(landing));
    let none = s.refused(product, &review(absent));
    same(&seen, &none, &landing.to_string(), &absent.to_string());
    assert!(
        !seen.contains("Tech") && !seen.contains(&s.f.tech.to_string()),
        "{seen}"
    );
    // Nor of the state of one that is not awaiting review.
    for task in [s.f.api, s.f.schema, s.f.site] {
        let seen = s.refused(product, &review(task));
        same(&seen, &none, &task.to_string(), &absent.to_string());
        assert!(!seen.contains("hanges") && !seen.contains("Done"), "{seen}");
    }
    // A watch of a task, message or job answers alike for what is absent and what is private.
    let held = s.f.api;
    let refused = |subject| s.refused(backend, &wait_on(held, subject));
    let (landing_seen, task_absent) = (
        refused(Subject::Task(landing)),
        refused(Subject::Task(absent)),
    );
    same(
        &landing_seen,
        &task_absent,
        &landing.to_string(),
        &absent.to_string(),
    );
    let foreign = s
        .state
        .messages()
        .find(|m| !s.party(backend, &m.message.route))
        .unwrap()
        .message
        .id;
    let nothing = x100_core::id::MessageId::from_u128(0xdead);
    same(
        &refused(Subject::Message(foreign)),
        &refused(Subject::Message(nothing)),
        &foreign.to_string(),
        &nothing.to_string(),
    );
    let theirs = [s.f.smoke_job, s.f.recheck_job]
        .into_iter()
        .find(|j| {
            !matches!(&s.state.job(*j).unwrap().job.does,
                x100_core::job::ProjectJob::Wake { scheduled_by, agent, .. } if *scheduled_by == backend || *agent == backend)
        })
        .unwrap();
    let nojob = x100_core::id::JobId::from_u128(0xdead);
    same(
        &refused(Subject::Job(theirs)),
        &refused(Subject::Job(nojob)),
        &theirs.to_string(),
        &nojob.to_string(),
    );
}

impl Scene {
    fn party(&self, agent: AgentId, route: &Route) -> bool {
        match *route {
            Route::Between { from, to } => agent == from || agent == to,
            Route::BuilderToAgent { to } => agent == to,
            _ => agent == self.f.ceo,
        }
    }
}

fn spec_with(body: &str) -> Scene {
    let mut s = scene();
    s.state = s.folds(
        s.f.ceo,
        &ToolCall::WriteSpec {
            spec: SpecKind::Prd,
            status: SpecStatus::Draft,
            body: body.into(),
        },
    );
    s
}

#[test]
fn a_heading_two_sections_share_is_refused_with_both_places_not_guessed() {
    let s = spec_with("# PRD\n## Checkout\n- PRD-1: One\n## checkout\n- PRD-2: Two\n");
    let call = ToolCall::RaiseTask {
        title: "Which".into(),
        ask: "Do it.".into(),
        part: None,
        attachments: vec![],
        parent: None,
        serves: None,
        spec_links: vec![SpecPart {
            spec: SpecKind::Prd,
            section: Some("Checkout".into()),
            item: None,
        }],
        spec_ids: vec![],
        codebases: vec![],
        size: None,
    };
    let why = s.refused(s.f.ceo, &call);
    assert!(why.contains("2 headings"), "{why}");
    assert!(
        why.contains("\"Checkout\" at line 2") && why.contains("\"checkout\" at line 4"),
        "{why}"
    );
}

#[test]
fn an_exact_specification_id_is_taken_before_a_line_item_that_mentions_it() {
    // PRD-2's text holds PRD-1's id, which a substring match would read as PRD-2.
    let doc = x100_core::id::SpecDocId::legacy(SpecKind::Prd);
    let first = x100_core::spec::Specification::legacy_id(doc, "PRD-1");
    let s = spec_with(&format!(
        "# PRD\n## Checkout\n- PRD-1: One\n- PRD-2: Two, see {first} for why\n"
    ));
    assert!(
        s.state.spec_entity(first).is_some(),
        "the legacy item is a specification"
    );
    let plan = s
        .call(s.f.ceo, &raise_linking(&first.to_string(), "By id"))
        .unwrap();
    let opened = plan
        .events
        .iter()
        .find_map(|(_, e)| match e {
            ProjectEvent::TaskOpened { task, .. } => Some(task.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(opened.spec_ids, vec![first]);
    assert!(
        opened.serves.is_none() && opened.also_serves.is_empty(),
        "{opened:?}"
    );
}

#[test]
fn an_unresolved_reference_is_kept_with_the_candidates_the_lookup_offered() {
    let s = spec_scene();
    let plan = s
        .call(s.f.ceo, &raise_linking("PRD-77", "Offered"))
        .unwrap();
    let reply = json(&plan);
    assert!(
        reply["offered"][0]
            .as_str()
            .unwrap()
            .contains("PRD-1: Single-step form"),
        "{reply}"
    );
    let opened = plan
        .events
        .iter()
        .find_map(|(_, e)| match e {
            ProjectEvent::TaskOpened { task, .. } => Some(task.clone()),
            _ => None,
        })
        .unwrap();
    assert!(
        opened.ask.contains("PRD-2: Local storage cart"),
        "{}",
        opened.ask
    );
}
