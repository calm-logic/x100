//! Evidence on the fake harness, with a recorder that stands in for the browser. A worker builds a
//! page and reports: refused, since the page has no recording. It records one and reports again.
//! The recording is a file of the project linked to the worker's task, its lead reads it named in
//! the report, and the lead's report to the chief and the chief's to the builder carry it too.

mod common;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use common::*;
use x100_core::action::{ActionEvent, Request};
use x100_core::comment::{Said, Target};
use x100_core::event::ProjectEvent;
use x100_core::evidence::{Shown, Step};
use x100_core::task::TaskState;
use x100_core::tool::ToolCall;
use x100_recorder::{Record, Recording, Start};
use x100_store::Git;

/// A 1x1 GIF.
const GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\xff\xff\xff\x00\x00\x00!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";

/// Keeps what it was asked to record, and gives the same GIF each time.
#[derive(Default)]
struct Stand {
    asked: Mutex<Vec<(Start, Vec<Step>)>>,
}

#[async_trait]
impl Record for Stand {
    async fn record(&self, start: Start, steps: Vec<Step>) -> Result<Recording, String> {
        self.asked.lock().unwrap().push((start, steps));
        Ok(Recording {
            gif: GIF.to_vec(),
            frames: 1,
        })
    }
}

const SCRIPT: &str = r##"
[harness]
name = "fake-evidence"

[[model]]
model = "fake-long"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Build the todo page" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds the app.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Todo feature", ask = "A page to add todos.", attachments = [] } }, effort = "low" } }, save = "job" },
  { call = { wait = { on = { report = "{{job.task}}" }, task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Todo feature" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Frontend", charter = "Builds pages." } }, task = { new = { title = "Todo page", ask = "One page to add todos.", attachments = [] } }, effort = "low" } }, save = "job" },
  { call = { wait = { on = { report = "{{job.task}}" }, task = "{{input:Current task}}", progress = { note = "Delegated.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Frontend\n", input_contains = "Todo page" }
steps = [
  { write = "index.html", content = "<form id=add><input id=text><button>Add</button></form><ul id=list></ul>\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Built it." } } },
  { call = { record_evidence = { task = "{{input:Task}}", target = { page = "index.html" }, steps = [{ type = { into = "#text", text = "Buy milk" } }, { click = "#add button" }] } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Built it, recorded." } } },
]

# Tech and the chief accept only a report that names its evidence.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Evidence: todo-page.gif" }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The todo feature is built." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Evidence: todo-page.gif" }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The todo page is built." } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

#[tokio::test(flavor = "multi_thread")]
async fn a_page_is_reported_only_with_its_recording_which_is_a_file_of_its_task() {
    let w = World::new(Setup::new(SCRIPT)).await;
    let stand = Arc::new(Stand::default());
    w.desk.attach_recorder(stand.clone());
    let brief = w.send("Build the todo page").await;
    w.until("the builder's task is done", |s| {
        matches!(s.task(brief).map(|t| &t.state), Some(TaskState::Done(..)))
    })
    .await;
    let s = w.state();
    let frontend = agent(&s, "Frontend");
    let page_task = s
        .tasks()
        .find(|t| t.task.title == "Todo page")
        .unwrap()
        .task
        .id;

    // The first report was refused, before anything was recorded, and said what to do.
    let refusals: Vec<String> = s
        .actions()
        .filter(|a| {
            matches!(&a.action.request, Request::Tool { call: ToolCall::Report { task, .. }, .. } if *task == page_task)
        })
        .filter_map(|a| a.error.clone())
        .collect();
    assert_eq!(refusals.len(), 1, "{refusals:?}");
    assert!(
        refusals[0].contains("changed pages (index.html)"),
        "{}",
        refusals[0]
    );

    // The recording was of the worker's own page, with its steps.
    let asked = stand.asked.lock().unwrap().clone();
    let dir = s.project().unwrap().code_dir.clone().unwrap();
    assert_eq!(
        asked,
        vec![(
            Start::Page {
                root: Git::new(dir).worktree_path(frontend),
                page: "index.html".into(),
            },
            vec![
                Step::Type {
                    into: "#text".into(),
                    text: "Buy milk".into(),
                },
                Step::Click("#add button".into()),
            ],
        )]
    );

    // It is a file of the project, linked to the task, and its bytes are the recording.
    let file = s
        .files()
        .find(|f| {
            s.evidence_of_file(f.file.id)
                .is_some_and(|e| e.item.is_recording())
        })
        .expect("the recording is a file");
    assert_eq!(file.file.name, "todo-page.gif");
    assert_eq!(file.file.media_type, "image/gif");
    assert_eq!(
        s.evidence_of_file(file.file.id).unwrap().item.task,
        page_task
    );
    assert_eq!(file.file.added_by, x100_core::party::Party::Agent(frontend));
    assert_eq!(w.store.files.read(&file.file.hash).unwrap(), GIF);

    // One recording is one evidence item, on its file, and the task's thread shows it once.
    let items: Vec<_> = s.evidences().filter(|e| e.item.task == page_task).collect();
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0].item.file, Some(file.file.id));
    let thread = s.thread(Target::Task(page_task)).unwrap();
    let shown_in_thread = thread
        .iter()
        .filter(|e| matches!(e.said, Said::EvidenceItem { .. }))
        .count();
    assert_eq!(shown_in_thread, 1, "{thread:?}");

    // Every report carries it: the worker's to Tech, Tech's to the chief, and the chief's to the
    // builder.
    let feature = s
        .tasks()
        .find(|t| t.task.title == "Todo feature")
        .unwrap()
        .task
        .id;
    for task in [page_task, feature, brief] {
        let shown = match &s.task(task).unwrap().state {
            TaskState::Done(_, r) => r.shown.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(shown, Shown::Recorded(vec![file.file.id]), "{task}");
    }

    // The recording's action ended once the file was in, after it was let through.
    let recording = s
        .actions()
        .find(|a| {
            matches!(
                a.action.request,
                Request::Tool {
                    call: ToolCall::RecordEvidence { .. },
                    ..
                }
            )
        })
        .unwrap();
    assert!(recording.error.is_none());
    let log = w.log();
    let recorded = log
        .iter()
        .position(|e| matches!(&e.event, ProjectEvent::RecordingAdded { evidence, .. } if evidence.file == Some(file.file.id)))
        .unwrap();
    let ended = log
        .iter()
        .position(|e| {
            matches!(&e.event, ProjectEvent::Action { action, event: ActionEvent::CarriedOut } if *action == recording.action.id)
        })
        .unwrap();
    assert_eq!(ended, recorded + 1);
    w.assert_log_folds();
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_recorder_the_call_fails_and_the_reason_reaches_the_builders_task() {
    const ALONE: &str = r##"
[harness]
name = "fake-no-recorder"

[[model]]
model = "fake-long"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Record it" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds the app.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "The feature", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "job" },
  { call = { wait = { on = { report = "{{job.task}}" }, task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: The feature" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Frontend", charter = "Builds pages." } }, task = { new = { title = "The page", ask = "One page.", attachments = [] } }, effort = "low" } }, save = "job" },
  { call = { wait = { on = { report = "{{job.task}}" }, task = "{{input:Current task}}", progress = { note = "Delegated.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Frontend\n", input_contains = "The page" }
steps = [
  { write = "index.html", content = "<p>hi</p>\n" },
  { call = { record_evidence = { task = "{{input:Task}}", target = { page = "index.html" }, steps = [] } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Done.", no_evidence = "The recorder failed." } } },
]

# Tech and the chief give no reason of their own: the worker's holds for their reports too.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "No evidence" }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Done, unrecorded." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "No evidence" }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Done, unrecorded." } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;
    let w = World::new(Setup::new(ALONE)).await;
    let brief = w.send("Record it").await;
    w.until("the builder's task is done", |s| {
        matches!(s.task(brief).map(|t| &t.state), Some(TaskState::Done(..)))
    })
    .await;
    let s = w.state();
    let failed = s
        .actions()
        .find(|a| {
            matches!(
                a.action.request,
                Request::Tool {
                    call: ToolCall::RecordEvidence { .. },
                    ..
                }
            )
        })
        .unwrap();
    assert_eq!(
        failed.error.as_deref(),
        Some("this daemon cannot record evidence")
    );
    assert!(s.evidences().all(|e| !e.item.is_recording()));
    let page_task = s
        .tasks()
        .find(|t| t.task.title == "The page")
        .unwrap()
        .task
        .id;
    let feature = s
        .tasks()
        .find(|t| t.task.title == "The feature")
        .unwrap()
        .task
        .id;
    for task in [page_task, feature, brief] {
        match &s.task(task).unwrap().state {
            TaskState::Done(_, r) => assert_eq!(
                r.shown,
                Shown::Missing {
                    pages: vec!["index.html".into()],
                    why: "The recorder failed.".into(),
                },
                "{task}"
            ),
            other => panic!("{other:?}"),
        }
    }
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn atomic_comment_with_evidence_and_review_request_sends_one_notification() {
    use x100_core::agent::AgentEvent;
    use x100_core::inbox::InboxItem;
    use x100_core::party::Party;

    const ATOMIC_SCRIPT: &str = r##"
[harness]
name = "fake-atomic-evidence"

[[model]]
model = "fake-long"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Run atomic check" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds the app.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Atomic feature", ask = "Run tests and post evidence.", attachments = [] } }, effort = "low" } }, save = "job" },
  { call = { wait = { on = { report = "{{job.task}}" }, task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Atomic feature" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Runner", charter = "Runs checks." } }, task = { new = { title = "Run suite", ask = "Run cargo test.", attachments = [] } }, effort = "low" } }, save = "job" },
  { call = { wait = { on = { report = "{{job.task}}" }, task = "{{input:Current task}}", progress = { note = "Delegated.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Runner\n", input_contains = "Run suite" }
steps = [
  { call = { comment = { on = "{{input:Task}}", body = "Verified unit tests pass.", evidence = [{ kind = { command_log = { command = "cargo test", exit_code = 0 } }, summary = "All 42 unit tests passed." }], request_review = true } } },
]

# Tech accepts only when the single report notification already carries both the comment body and the evidence summary.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Verified unit tests pass." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Atomic feature verified." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Atomic feature verified." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Done." } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

    let w = World::new(Setup::new(ATOMIC_SCRIPT)).await;
    let brief = w.send("Run atomic check").await;
    w.until("the builder's task is done", |s| {
        matches!(s.task(brief).map(|t| &t.state), Some(TaskState::Done(..)))
    })
    .await;
    w.settle().await;

    let s = w.state();
    let tech = agent(&s, "Tech");
    let runner = agent(&s, "Runner");
    let worker_task = s
        .tasks()
        .find(|t| t.task.title == "Run suite")
        .expect("worker task")
        .task
        .id;

    // Comment and evidence were created together and cross-linked.
    let ev: Vec<_> = s.task_evidences(worker_task).collect();
    assert_eq!(ev.len(), 1, "one evidence item recorded: {ev:?}");
    let ev = &ev[0].item;
    assert_eq!(ev.summary, "All 42 unit tests passed.");
    assert_eq!(ev.by, Party::Agent(runner));
    let comment_id = ev.comment.expect("evidence linked directly to its comment");
    let comment = s
        .thread(x100_core::comment::Target::Task(worker_task))
        .expect("task thread")
        .iter()
        .filter_map(|e| e.comment())
        .find(|c| c.id == comment_id)
        .expect("linked comment exists");
    assert_eq!(comment.body, "Verified unit tests pass.");
    assert_eq!(comment.evidence, vec![ev.id]);

    // Tech received exactly 1 notification (the Report) and 0 separate Comment notifications.
    let log = w.log();
    let tech_reports = log
        .iter()
        .filter(|e| {
            matches!(
                &e.event,
                ProjectEvent::Agent {
                    agent,
                    event: AgentEvent::Delivered {
                        what: InboxItem::Report { task, .. },
                        ..
                    }
                } if *agent == tech && *task == worker_task
            )
        })
        .count();
    let tech_comments = log
        .iter()
        .filter(|e| {
            matches!(
                &e.event,
                ProjectEvent::Agent {
                    agent,
                    event: AgentEvent::Delivered {
                        what: InboxItem::Comment { .. },
                        ..
                    }
                } if *agent == tech
            )
        })
        .count();
    assert_eq!(tech_reports, 1, "exactly one report notification to Tech");
    assert_eq!(
        tech_comments, 0,
        "no separate comment notification when requesting review atomically"
    );

    w.assert_log_folds();
    w.finish().await;
}
