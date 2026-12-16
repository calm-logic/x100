use std::net::SocketAddr;

use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::evidence::{Evidence, MAX_STEPS, Shown, Step, Target};
use x100_core::file::{ContentHash, FileRef};
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, FileId, TaskId};
use x100_core::party::{Actor, Party};
use x100_core::process::{Exposed, Process, ProcessName};
use x100_core::task::{TaskState, Verdict};
use x100_core::tool::{AgentOutcome, ToolCall};
use x100_recorder::Start;
use x100_store::Git;

use super::{Scene, scene};

fn report(task: TaskId, no_evidence: Option<&str>) -> ToolCall {
    ToolCall::Report {
        post: None,
        task,
        outcome: AgentOutcome::Completed,
        summary: "Done.".into(),
        no_evidence: no_evidence.map(Into::into),
        evidence: vec![],
        coverage: Vec::new(),
    }
}

fn record(task: TaskId, target: Target) -> ToolCall {
    ToolCall::RecordEvidence {
        task,
        target,
        steps: vec![Step::Click("#add".into())],
    }
}

fn tech_reports(s: &mut Scene) -> ProjectState {
    let before = s.state.clone();
    let api = s.f.api;
    if s.state.task(api).unwrap().state.worked_by() == Some(s.f.backend) {
        s.state = s.folds(s.f.backend, &report(api, None));
    }
    s.state = s.reviews(api, Verdict::Accept);
    for task in [s.f.landing, api] {
        if matches!(
            s.state.task(task).unwrap().state,
            TaskState::InReview(_, _, x100_core::task::ReviewState::Approved)
        ) {
            merged(s, task);
        }
    }
    let after = s.folds(s.f.tech, &report(s.f.site, None));
    s.state = before;
    after
}

fn merged(s: &mut Scene, task: TaskId) {
    push(
        s,
        vec![(
            Actor::Daemon,
            ProjectEvent::Task {
                task,
                event: x100_core::task::TaskEvent::Merged {
                    commit: x100_core::git::CommitId("1".repeat(40)),
                },
            },
        )],
    );
}

fn push(s: &mut Scene, events: Vec<(Actor, ProjectEvent)>) {
    let at = s.f.log.last().unwrap().at;
    for (by, event) in events {
        let seq = s.state.seq().unwrap().0 + 1;
        let e = Envelope {
            seq: Seq(seq),
            at,
            by,
            event,
        };
        s.state.apply(&e).expect("folds");
    }
}

fn evidence_by(s: &mut Scene, agent: AgentId, task: TaskId, id: u128) -> FileId {
    let file = FileRef {
        id: FileId::from_u128(id),
        name: "api.gif".into(),
        media_type: "image/gif".into(),
        size: 10,
        hash: ContentHash(format!("sha256:{id}")),
        added_by: Party::Agent(agent),
        attached_to: None,
        evidence: Some(Evidence {
            task,
            of: "index.html".into(),
            steps: vec![Step::Click("#add".into())],
        }),
    };
    push(
        s,
        vec![(Actor::Agent(agent), ProjectEvent::FileAdded(file))],
    );
    FileId::from_u128(id)
}

fn reported(state: &ProjectState, task: TaskId) -> Shown {
    match &state.task(task).unwrap().state {
        TaskState::InReview(_, r, _) | TaskState::Done(_, r) => r.shown.clone(),
        other => panic!("not reported: {other:?}"),
    }
}

#[test]
fn work_that_changed_pages_is_not_reported_without_a_recording_or_a_reason() {
    let mut s = scene();
    s.pages = vec!["web/index.html".into(), "web/app.css".into()];
    let why = s.refused(s.f.backend, &report(s.f.api, None));
    assert!(
        why.contains("changed pages (web/index.html, web/app.css)"),
        "{why}"
    );
    assert!(why.contains("record_evidence"), "{why}");
    assert!(why.contains("no_evidence"), "{why}");

    assert!(
        s.refused(s.f.backend, &report(s.f.api, Some("  ")))
            .contains("record_evidence")
    );

    let after = s.folds(
        s.f.backend,
        &report(s.f.api, Some("No browser on this machine.")),
    );
    assert_eq!(
        reported(&after, s.f.api),
        Shown::Missing {
            pages: s.pages.clone(),
            why: "No browser on this machine.".into(),
        }
    );
}

#[test]
fn work_that_changed_no_pages_needs_no_recording() {
    let s = scene();
    let after = s.folds(s.f.backend, &report(s.f.api, None));
    assert_eq!(reported(&after, s.f.api), Shown::Nothing);
    let mut s = scene();
    s.pages = vec!["index.html".into()];
    let failed = ToolCall::Report {
        post: None,
        task: s.f.api,
        outcome: AgentOutcome::Failed {
            reason: "Blocked.".into(),
        },
        summary: "Blocked.".into(),
        no_evidence: None,
        evidence: vec![],
        coverage: Vec::new(),
    };
    assert_eq!(
        reported(&s.folds(s.f.backend, &failed), s.f.api),
        Shown::Nothing
    );
}

#[test]
fn a_recording_in_the_reported_branch_is_the_reports_evidence() {
    let mut s = scene();
    s.pages = vec!["web/index.html".into()];
    let file = {
        let (a, t) = (s.f.backend, s.f.api);
        evidence_by(&mut s, a, t, 900)
    };
    let after = s.folds(s.f.backend, &report(s.f.api, None));
    assert_eq!(reported(&after, s.f.api), Shown::Recorded(vec![file]));

    let after = tech_reports(&mut s);
    assert_eq!(reported(&after, s.f.site), Shown::Recorded(vec![file]));

    let mut s = scene();
    s.pages = vec!["web/index.html".into()];
    {
        let (a, t) = (s.f.research, s.f.competitors);
        evidence_by(&mut s, a, t, 901)
    };
    assert!(
        s.refused(s.f.backend, &report(s.f.api, None))
            .contains("record_evidence")
    );
}

#[test]
fn a_removed_recording_is_no_reports_evidence() {
    let mut s = scene();
    s.pages = vec!["web/index.html".into()];
    let (kept, gone) = {
        let (a, t) = (s.f.backend, s.f.api);
        (
            evidence_by(&mut s, a, t, 903),
            evidence_by(&mut s, a, t, 904),
        )
    };
    push(
        &mut s,
        vec![(Actor::Builder, ProjectEvent::FileRemoved { file: gone })],
    );
    let after = s.folds(s.f.backend, &report(s.f.api, None));
    assert_eq!(reported(&after, s.f.api), Shown::Recorded(vec![kept]));
    let after = tech_reports(&mut s);
    assert_eq!(
        reported(&after, s.f.site),
        Shown::Recorded(vec![kept]),
        "nor of the report above it"
    );

    push(
        &mut s,
        vec![(Actor::Builder, ProjectEvent::FileRemoved { file: kept })],
    );
    assert!(
        s.refused(s.f.backend, &report(s.f.api, None))
            .contains("record_evidence"),
        "with every recording removed, the work has none"
    );
}

#[test]
fn a_reason_given_below_holds_for_the_report_above_it() {
    let mut s = scene();
    s.pages = vec!["web/index.html".into()];
    s.state = s.folds(s.f.backend, &report(s.f.api, Some("No browser here.")));
    let after = tech_reports(&mut s);
    assert_eq!(
        reported(&after, s.f.site),
        Shown::Missing {
            pages: s.pages.clone(),
            why: "No browser here.".into(),
        }
    );
}

#[test]
fn a_recording_starts_only_at_the_projects_own_address_or_a_page_of_the_agents() {
    let mut s = scene();
    let url = "http://127.0.0.1:40123/";
    let why = s.refused(s.f.backend, &record(s.f.api, Target::Url(url.into())));
    assert!(why.contains("not an address this project exposed"), "{why}");

    let name = ProcessName("web".into());
    let backend = s.f.backend;
    push(
        &mut s,
        vec![
            (
                Actor::Agent(backend),
                ProjectEvent::ProcessStarted(Process {
                    agent: backend,
                    name: name.clone(),
                    command: "npm start".into(),
                }),
            ),
            (
                Actor::Daemon,
                ProjectEvent::PortExposed {
                    agent: backend,
                    name,
                    exposed: Exposed {
                        port: 3000,
                        address: "127.0.0.1:40123".parse::<SocketAddr>().unwrap(),
                    },
                },
            ),
        ],
    );
    let plan = s
        .call(
            s.f.backend,
            &record(s.f.api, Target::Url(format!("{url}todos"))),
        )
        .expect("an exposed address");
    let job = plan.record.expect("a recording");
    assert_eq!(job.start, Start::Url(format!("{url}todos")));
    assert_eq!(job.evidence.task, s.f.api);
    assert!(plan.events.is_empty(), "the file comes when it is made");

    for page in ["../secret.env", "/etc/passwd", ""] {
        let why = s.refused(s.f.backend, &record(s.f.api, Target::Page(page.into())));
        assert!(
            why.contains("not a path inside your working directory"),
            "{page}: {why}"
        );
    }
    let plan = s
        .call(
            s.f.backend,
            &record(s.f.api, Target::Page("web/index.html".into())),
        )
        .unwrap();
    let dir = s.state.project().unwrap().code_dir.clone().unwrap();
    assert_eq!(
        plan.record.unwrap().start,
        Start::Page {
            root: Git::new(dir).worktree_path(s.f.backend),
            page: "web/index.html".into(),
        }
    );
}

#[test]
fn a_recording_is_of_a_task_the_caller_holds_and_steps_that_can_be_played() {
    let s = scene();
    let page = || Target::Page("index.html".into());
    assert!(
        s.refused(s.f.product, &record(s.f.api, page()))
            .contains("not yours")
    );
    let too_many = ToolCall::RecordEvidence {
        task: s.f.api,
        target: page(),
        steps: vec![Step::Wait(10); MAX_STEPS + 1],
    };
    assert!(s.refused(s.f.backend, &too_many).contains("at most"));
    let bad = ToolCall::RecordEvidence {
        task: s.f.api,
        target: page(),
        steps: vec![Step::Click("#a".into()), Step::Visit("elsewhere".into())],
    };
    let why = s.refused(s.f.backend, &bad);
    assert!(why.starts_with("step 2 (open elsewhere)"), "{why}");
}

#[test]
fn a_second_recording_of_a_task_gets_a_name_of_its_own() {
    let mut s = scene();
    let page = Target::Page("index.html".into());
    let first = s.call(s.f.backend, &record(s.f.api, page.clone())).unwrap();
    let title = &s.state.task(s.f.api).unwrap().task.title;
    let name = first.record.unwrap().name;
    assert!(
        name.ends_with(".gif") && !name.contains(' '),
        "{title} as {name}"
    );
    {
        let (a, t) = (s.f.backend, s.f.api);
        evidence_by(&mut s, a, t, 902)
    };
    let second = s.call(s.f.backend, &record(s.f.api, page)).unwrap();
    assert_eq!(second.record.unwrap().name, name.replace(".gif", "-2.gif"));
}

#[test]
fn a_single_comment_can_complete_work_and_mark_its_images_or_all_files_as_evidence() {
    let mut s = scene();
    let agent = s.f.backend;
    let task = s.f.api;
    let files = [FileId::from_u128(888), FileId::from_u128(889)];
    for (id, name, media) in [
        (files[0], "wide.png", "image/png"),
        (files[1], "build.txt", "text/plain"),
    ] {
        let file = FileRef {
            id,
            name: name.into(),
            media_type: media.into(),
            size: 10,
            hash: ContentHash(format!("sha256:{id}")),
            added_by: Party::Agent(agent),
            attached_to: None,
            evidence: None,
        };
        push(
            &mut s,
            vec![(Actor::Agent(agent), ProjectEvent::FileAdded(file))],
        );
    }
    let post = |files: &[FileId], all| {
        ToolCall::from_model(serde_json::json!({"comment":{"on":task,"text":"Verified.","attachments":files,"status":"done","contains_evidence":all}})).unwrap()
    };
    for all in [false, true] {
        let after = s.folds(agent, &post(&files, all));
        let _ = reported(&after, task);
        let comments = after
            .task(task)
            .unwrap()
            .thread
            .iter()
            .filter_map(|entry| match &entry.said {
                x100_core::comment::Said::Comment(c) if c.body == "Verified." => Some(c),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].attachments, files);
        assert_eq!(comments[0].evidence.len(), if all { 2 } else { 1 });
    }
    let missing = FileId::from_u128(990);
    let error = s.refused(agent, &post(&[files[0], missing], true));
    assert!(error.contains(&missing.to_string()), "{error}");
}
