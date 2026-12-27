mod common;

use common::*;
use x100_core::agent::{AgentEvent, AgentState, Waiting};
use x100_core::event::ProjectEvent;
use x100_core::fold::{ChatItem, Key, ProjectState, RunRecord};
use x100_core::id::{AgentId, RunId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::message::Route;
use x100_core::party::{Actor, Party};
use x100_core::project::SettingChange;
use x100_core::review::AgentsReview;
use x100_core::run::{LeaseState, RunPurpose};
use x100_core::task::{TaskState, Verdict};
use x100_core::thread::ItemBody;
use x100_core::time::Clock;

const HEAD: &str = r#"
[harness]
name = "fake-final-review"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Make both halves" }
steps = [
  { call = { delegate = { name = "Left", task = { new = { title = "Left half", ask = "Left.", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { name = "Right", task = { new = { title = "Right half", ask = "Right.", attachments = [] } }, effort = "low" } } },
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Both halves are out.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Make one half" }
steps = [
  { call = { delegate = { name = "Left", task = { new = { title = "Left half", ask = "Left.", attachments = [] } }, effort = "low" } } },
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "One half is out.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Make it in layers" }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "Hold the halves", ask = "Hold.", attachments = [] } }, effort = "low" } } },
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "It is with Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Hand on the halves" }
steps = [
  { call = { delegate = { name = "Tech", task = { held = "{{input:Current task}}" }, effort = "low" } } },
  { text = "On it." },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: " }
steps = [
  { call = { delegate = { name = "Left", task = { new = { title = "Left half", ask = "Left.", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { name = "Right", task = { new = { title = "Right half", ask = "Right.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Both halves are out.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = ": accepted.\nReviewed: " }
repeat = true
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The halves are held." } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "More is out.", done = 50 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Left\n", input_contains = "A task for you: Left half" }
steps = [
  { write = "left.txt", content = "left\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The left half is in." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Right\n", input_contains = "A task for you: Right half" }
steps = [
  { write = "right.txt", content = "right\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The right half is in." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Mender\n", input_contains = "A task for you: Mend the seam" }
steps = [
  { write = "seam.txt", content = "seam\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The seam is mended." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Its reviewer asked: The halves do not meet" }
repeat = true
steps = [
  { call = { delegate = { name = "Mender", task = { new = { title = "Mend the seam", ask = "Mend.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "The seam is out.", done = 80 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Every task under it is done" }
repeat = true
steps = [{ text = "Told to report work that was sent back." }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "A review of Make " }
repeat = true
steps = [{ text = "The whole is ready." }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "A review of Hand on the halves" }
repeat = true
steps = [{ text = "The whole is ready." }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = ": accepted.\nReviewed: " }
repeat = true
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The whole is made." } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "More is out.", done = 50 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Its reviewer asked: The halves do not meet" }
repeat = true
steps = [
  { call = { delegate = { name = "Mender", task = { new = { title = "Mend the seam", ask = "Mend.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "The seam is out.", done = 80 } } } },
]
"#;

const PARTS_LAND: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "the builder's task you handed on whole, is on main" }
steps = [{ text = "The halves are ready." }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "\nLanded: " }
repeat = true
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The whole is made." } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "More is out.", done = 50 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "\nLanded: " }
repeat = true
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The halves are held." } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "More is out.", done = 50 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Make a half that fails" }
steps = [
  { call = { delegate = { name = "Broken", task = { new = { title = "Broken half", ask = "Break.", attachments = [] } }, effort = "low" } } },
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "One half is out.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Broken\n", input_contains = "A task for you: Broken half" }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = { failed = { reason = "It cannot be made." } }, summary = "It cannot be made." } } },
]
"#;

const PARTS_PASS: &str = r#"
[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", input_contains = "Report on: " }
repeat = true
steps = [{ call = { review = { task = "{{input:Report on}}", verdict = "accept" } } }]

[[turn]]
repeat = true
steps = [{ text = "Noted." }]
"#;

const FINAL: &str = r#"start_pack_contains = "PURPOSE: review\n", initial_context_contains = "This is the final review of finished work""#;

type Final = (&'static str, &'static str);

const ACCEPT: Final = (
    "",
    r#"steps = [
  { call = { comment = { on = "{{input:Report on}}", text = "One picture, with nothing over anything else." } } },
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
]"#,
);
const LOOK_WHEN_TOLD: Final = (
    r#", input_contains = "before the first half of your review was in""#,
    r#"steps = [
  { call = { comment = { on = "{{input:Task}}", text = "One picture, with nothing over anything else." } } },
  { call = { review = { task = "{{input:Task}}", verdict = "accept" } } },
]"#,
);
const ACCEPT_REPAIRED: Final = (
    r#", input_contains = "The last reviewer asked: The halves do not meet.""#,
    ACCEPT.1,
);
const SEND_BACK: Final = (
    "",
    r#"steps = [
  { call = { comment = { on = "{{input:Report on}}", text = "A picture of the gap." } } },
  { call = { review = { task = "{{input:Report on}}", verdict = { send_back = { note = "The halves do not meet." } } } } },
]"#,
);
const SILENT: Final = ("", "repeat = true\nsteps = [{ text = \"Still looking.\" }]");
const BUSY: Final = (
    "",
    r#"steps = [{ text = "Looking." }, { sleep_ms = 600000 }]"#,
);

fn script(finals: &[Final]) -> String {
    let finals: String = finals
        .iter()
        .map(|(when, then)| format!("\n[[turn]]\nwhen = {{ {FINAL}{when} }}\n{then}\n"))
        .collect();
    format!("{HEAD}\n{finals}{PARTS_PASS}")
}

async fn world(finals: &[Final], brief: &str) -> (World, TaskId) {
    scripted(script(finals), brief).await
}

async fn scripted(script: String, brief: &str) -> (World, TaskId) {
    let script: &'static str = Box::leak(script.into_boxed_str());
    let w = World::new(Setup::new(script)).await;
    w.send(brief).await;
    w.until("the builder's task is open", |s| whole(s).is_some())
        .await;
    let task = whole(&w.state()).unwrap();
    (w, task)
}

fn reports_seen(s: &ProjectState) -> Vec<bool> {
    s.chat()
        .iter()
        .filter(|e| matches!(e.item, ChatItem::Report { .. }))
        .map(|e| !s.is_held_back(e))
        .collect()
}

fn whole(s: &ProjectState) -> Option<TaskId> {
    s.tasks()
        .find(|t| t.task.parent.is_none() && s.reflection_of(t.task.id).is_none())
        .map(|t| t.task.id)
}

async fn done(w: &World, task: TaskId) -> ProjectState {
    w.until("the whole is done", |s| {
        s.task(task)
            .is_some_and(|t| matches!(t.state, TaskState::Done(..)))
    })
    .await;
    w.settle().await;
    w.state()
}

fn finals(s: &ProjectState, task: TaskId) -> Vec<&RunRecord> {
    let mut runs: Vec<_> = s
        .runs()
        .filter(|r| r.run.purpose == RunPurpose::Review && r.run.task == Some(task))
        .collect();
    runs.sort_by_key(|r| r.opened_at);
    runs
}

fn reviewer_works(s: &ProjectState, run: RunId) -> bool {
    s.leases_of_run(run).any(|l| l.state == LeaseState::Running)
}

fn verdicts_heard(w: &World, to: AgentId, task: TaskId) -> Vec<(RunId, Verdict, Party)> {
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::Agent {
                agent,
                event: AgentEvent::Delivered { what, .. },
            } if agent == to => Some(what),
            _ => None,
        })
        .filter_map(|i| match i {
            InboxItem::Reviewed {
                task: t,
                run,
                verdict,
                by,
            } if t == task => Some((run, verdict, by)),
            _ => None,
        })
        .collect()
}

fn woken_by_a_comment(w: &World, who: AgentId) -> bool {
    w.log().iter().any(|e| {
        matches!(&e.event, ProjectEvent::Agent {
            agent,
            event: AgentEvent::Delivered { what: InboxItem::Comment { .. }, .. },
        } if *agent == who)
    })
}

fn told(w: &World, reviewer: AgentId, words: &str) -> bool {
    let thread = w.store.threads.read_agent(reviewer, None, 1_000).unwrap();
    thread.into_iter().any(
        |(_, e)| matches!(e.body, ItemBody::ToolResult { output, .. } if output.contains(words)),
    )
}

fn small_faults_go_back_once(w: &World, runs: &[&RunRecord]) {
    for (run, small_faults) in runs.iter().zip([true, false]) {
        let reviewer = run.run.agent;
        assert_eq!(
            told(w, reviewer, "send_back` if any fault happened again"),
            small_faults
        );
        assert_eq!(
            told(w, reviewer, "The round for small repairs is over"),
            !small_faults
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_whole_built_in_parts_is_done_only_after_a_fresh_agent_accepts_it() {
    let (w, task) = world(&[ACCEPT], "Make both halves").await;
    let s = done(&w, task).await;
    let runs = finals(&s, task);
    assert_eq!(runs.len(), 1);
    let run = &runs[0].run;
    assert!(!runs[0].is_open());
    let lead = w.agent("Lead");
    let authors = [lead, w.agent("Left"), w.agent("Right")];
    assert!(
        !authors.contains(&run.agent),
        "an agent that built none of it"
    );
    assert_eq!(
        verdicts_heard(&w, lead, task),
        [(run.id, Verdict::Accept, Party::Agent(run.agent))],
        "the lead hears the verdict, so it can tell the builder"
    );
    let lease = s.leases_of_run(run.id).next().unwrap().lease;
    let pack = w.initial_context(lease).unwrap();
    assert!(
        pack.contains("What the builder wrote in this conversation")
            && pack.contains("---\nMake both halves"),
        "{pack}"
    );
    assert_eq!(
        reports_seen(&s),
        [true],
        "the builder reads it once accepted"
    );
    let told = s.messages().any(|m| {
        m.message.route != Route::BuilderToLead && m.message.body == "The whole is ready."
    });
    assert!(
        told,
        "the lead answers the verdict with words for the builder"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_final_reviewer_that_stops_before_it_looks_is_told_to_look() {
    let (w, task) = world(&[LOOK_WHEN_TOLD, SILENT], "Make both halves").await;
    let s = done(&w, task).await;
    let runs = finals(&s, task);
    assert_eq!(runs.len(), 1, "the same reviewer looks and then accepts");
    let reviewer = Party::Agent(runs[0].run.agent);
    let thread = &s.task(task).unwrap().thread;
    let looks = thread
        .iter()
        .filter_map(|e| e.comment())
        .filter(|c| c.by == reviewer);
    assert_eq!(looks.count(), 1);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_whole_sent_back_is_repaired_and_reviewed_again() {
    let (w, task) = world(&[ACCEPT_REPAIRED, SEND_BACK], "Make both halves").await;
    let s = done(&w, task).await;
    let runs = finals(&s, task);
    assert_eq!(runs.len(), 2);
    assert_ne!(runs[0].run.agent, runs[1].run.agent);
    let mended = s.tasks().filter(|t| t.task.title == "Mend the seam");
    assert_eq!(mended.count(), 1, "the lead delegated the repair once");
    let again = s.leases_of_run(runs[1].run.id).next().unwrap().lease;
    let pack = w.initial_context(again).unwrap();
    assert!(pack.contains("The work was sent back once and repaired"));
    small_faults_go_back_once(&w, &runs);
    assert_eq!(
        reports_seen(&s),
        [false, true],
        "the builder never reads the report that was sent back"
    );
    assert!(
        !woken_by_a_comment(&w, w.agent("Lead")),
        "the lead waits for the verdict"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_whole_sent_back_twice_lands_once_it_is_repaired_again() {
    let (w, task) = world(&[SEND_BACK], "Make both halves").await;
    let s = done(&w, task).await;
    assert_eq!(finals(&s, task).len(), 2, "no third review");
    let mended = s.tasks().filter(|t| t.task.title == "Mend the seam");
    assert_eq!(mended.count(), 2);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn work_of_one_part_gets_no_final_review() {
    let (w, task) = world(&[], "Make one half").await;
    let s = done(&w, task).await;
    assert!(finals(&s, task).is_empty());
    assert_eq!(reports_seen(&s), [true]);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_final_review_that_never_gives_a_verdict_is_left_to_the_builder() {
    let (w, task) = world(&[SILENT], "Make both halves").await;
    w.until("the builder is asked", |s| s.cannot_see_on(task).is_some())
        .await;
    w.settle().await;
    let s = w.state();
    let runs = finals(&s, task);
    assert_eq!(runs.len(), 2, "a fresh reviewer is tried once");
    assert!(!runs[0].is_open());
    let last = runs[1].run.clone();
    w.open_card(Key::CannotSee(last.id));
    w.orch
        .review(w.project, task, x100_orch::BuilderVerdict::Approve)
        .await
        .expect("the builder accepts the whole");
    done(&w, task).await;
    assert_eq!(
        verdicts_heard(&w, w.agent("Lead"), task),
        [(last.id, Verdict::Accept, Party::Builder)]
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn parts_below_one_team_lead_make_a_whole_too() {
    let (w, task) = world(&[ACCEPT], "Make it in layers").await;
    let s = done(&w, task).await;
    assert_eq!(finals(&s, task).len(), 1);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_silent_reviewer_does_not_use_up_a_round() {
    const AFTER_SILENCE: &str = "x100 closed it: give a verdict before you stop.";
    let script = script(&[ACCEPT_REPAIRED, SILENT]).replacen(
        "[[turn]]\nwhen = { start_pack_contains = \"PURPOSE: review\\n\"",
        &format!(
            "[[turn]]\nwhen = {{ start_pack_contains = \"PURPOSE: review\\n\", initial_context_contains = \"{AFTER_SILENCE}\" }}\n{}\n\n[[turn]]\nwhen = {{ start_pack_contains = \"PURPOSE: review\\n\"",
            SEND_BACK.1
        ),
        1,
    );
    let (w, task) = scripted(script, "Make both halves").await;
    let s = done(&w, task).await;
    let runs = finals(&s, task);
    assert_eq!(runs.len(), 3, "silent, sent back, then the repair's review");
    assert_eq!(
        s.task(task).unwrap().verdict_by,
        Some(Party::Agent(runs[2].run.agent))
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_builder_decides_while_the_final_review_runs() {
    let (w, task) = world(&[BUSY], "Make both halves").await;
    w.until("the final review runs", |s| s.in_final_review(task))
        .await;
    let run = finals(&w.state(), task)[0].run.id;
    w.until("the reviewer is at work", |s| reviewer_works(s, run))
        .await;
    assert_eq!(reports_seen(&w.state()), [false]);
    w.orch
        .review(w.project, task, x100_orch::BuilderVerdict::Approve)
        .await
        .expect("the builder accepts the whole");
    w.until("the whole is done", |s| {
        s.task(task)
            .is_some_and(|t| matches!(t.state, TaskState::Done(..)))
    })
    .await;
    assert_eq!(
        verdicts_heard(&w, w.agent("Lead"), task),
        [(run, Verdict::Accept, Party::Builder)]
    );
    assert_eq!(reports_seen(&w.state()), [true]);
    w.until("the reviewer stops", |s| !reviewer_works(s, run))
        .await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_reviewer_of_a_whole_handed_on_has_its_parts() {
    let (w, task) = world(&[BUSY], "Hand on the halves").await;
    w.until("the review of the whole runs", |s| {
        finals(s, task).iter().any(|r| reviewer_works(s, r.run.id))
    })
    .await;
    let run = finals(&w.state(), task)[0]
        .run
        .id
        .to_string()
        .to_lowercase();
    let ends = &run[run.len() - 10..];
    let checkout = std::fs::read_dir(w.project_dir().join(".x100/worktrees"))
        .unwrap()
        .map(|d| d.unwrap().path())
        .find(|p| p.to_string_lossy().ends_with(ends))
        .expect("the reviewer's checkout");
    for half in ["left.txt", "right.txt"] {
        assert!(checkout.join(half).exists(), "{half} is missing");
    }
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn small_faults_send_a_whole_handed_on_back_only_once() {
    let (w, task) = world(&[ACCEPT_REPAIRED, SEND_BACK], "Hand on the halves").await;
    w.until("the second review gives its verdict", |s| {
        let runs = finals(s, task);
        runs.len() == 2 && !runs[1].is_open()
    })
    .await;
    let s = w.state();
    small_faults_go_back_once(&w, &finals(&s, task));
    assert!(
        !woken_by_a_comment(&w, w.agent("Tech")),
        "its author waits for the verdict"
    );
    w.finish().await;
}

const ONE_REVIEW: &str = r#"start_pack_contains = "PURPOSE: review\n", initial_context_contains = "This is the one review this work gets""#;

async fn finished_work(finals: &[Final], brief: &str) -> (World, TaskId) {
    let finals: String = finals
        .iter()
        .map(|(when, then)| format!("\n[[turn]]\nwhen = {{ {ONE_REVIEW}{when} }}\n{then}\n"))
        .collect();
    let script: &'static str =
        Box::leak(format!("{HEAD}\n{PARTS_LAND}\n{finals}{PARTS_PASS}").into_boxed_str());
    let w = World::new(Setup::new(script)).await;
    w.store
        .log
        .append(
            Actor::Builder,
            ProjectEvent::SettingChanged(SettingChange::AgentsReview(AgentsReview::FinishedWork)),
        )
        .unwrap();
    w.send(brief).await;
    w.until("the builder's task is open", |s| whole(s).is_some())
        .await;
    let task = whole(&w.state()).unwrap();
    (w, task)
}

fn reviews(s: &ProjectState) -> Vec<TaskId> {
    s.runs()
        .filter(|r| r.run.purpose == RunPurpose::Review)
        .filter_map(|r| r.run.task)
        .collect()
}

fn landings_heard(w: &World, to: AgentId) -> usize {
    w.log()
        .iter()
        .filter(|e| {
            matches!(&e.event, ProjectEvent::Agent {
                agent,
                event: AgentEvent::Delivered { what: InboxItem::Landed { .. }, .. },
            } if *agent == to)
        })
        .count()
}

fn review_after(s: &ProjectState, task: TaskId) -> Option<TaskId> {
    let mut all = s.tasks().filter(|t| t.reviews == Some(task));
    let first = all.next().map(|t| t.task.id);
    assert_eq!(all.count(), 0, "one review of what was delivered");
    first
}

async fn delivered_and_reviewed(w: &World, task: TaskId) -> (ProjectState, TaskId) {
    w.until("the review of the delivered work is done", |s| {
        review_after(s, task)
            .and_then(|f| s.task(f))
            .is_some_and(|f| matches!(f.state, TaskState::Done(..)))
    })
    .await;
    let s = done(w, task).await;
    let after = review_after(&s, task).unwrap();
    (s, after)
}

fn notices(s: &ProjectState) -> Vec<String> {
    s.messages()
        .filter(|m| m.message.route == Route::DaemonToBuilder)
        .map(|m| m.message.body.clone())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn finished_work_is_delivered_then_gets_one_review_and_its_repair_lands_without_another() {
    let (w, task) = finished_work(&[SEND_BACK], "Make both halves").await;
    w.until("the review of the delivered work runs", |s| {
        review_after(s, task).is_some_and(|f| s.in_final_review(f))
    })
    .await;
    let s = w.state();
    assert!(
        matches!(s.task(task).unwrap().state, TaskState::Done(..)),
        "the work is delivered while its review runs"
    );
    assert_eq!(
        reports_seen(&s),
        [true, false],
        "the builder reads it at once"
    );

    let (s, after) = delivered_and_reviewed(&w, task).await;
    assert_eq!(
        reviews(&s),
        [after],
        "only what was delivered is reviewed, and once"
    );
    assert_eq!(landings_heard(&w, w.lead), 3, "both halves and the repair");
    assert_eq!(s.task(task).unwrap().send_backs, 0);
    let review = s.task(after).unwrap();
    assert_eq!((review.send_backs, review.task.parent), (1, Some(task)));
    assert_eq!(
        reports_seen(&s),
        [true, false, true],
        "the delivery, then what the review changed"
    );
    assert_eq!(notices(&s), Vec::<String>::new());
    for file in ["left.txt", "right.txt", "seam.txt"] {
        assert!(w.project_dir().join(file).exists(), "{file} is on main");
    }
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_review_that_finds_nothing_says_so_and_wakes_no_one() {
    let (w, task) = finished_work(&[ACCEPT], "Make one half").await;
    let (s, after) = delivered_and_reviewed(&w, task).await;
    assert_eq!(reviews(&s), [after]);
    assert_eq!(landings_heard(&w, w.lead), 1);
    assert_eq!(reports_seen(&s), [true, false]);
    assert_eq!(
        notices(&s),
        ["The review of T-001 is done. It found nothing to fix."]
    );
    let told = w.log().iter().any(|e| {
        matches!(&e.event, ProjectEvent::Agent {
            agent,
            event: AgentEvent::Delivered { what: InboxItem::Reviewed { .. }, .. },
        } if *agent == w.lead)
    });
    assert!(!told, "the lead has nothing to do about it");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_whole_handed_on_lands_and_is_reviewed_after() {
    let (w, task) = finished_work(&[ACCEPT], "Hand on the halves").await;
    let (s, after) = delivered_and_reviewed(&w, task).await;
    assert_eq!(reviews(&s), [after]);
    assert_eq!(landings_heard(&w, w.agent("Tech")), 2);
    let given = s.task(after).unwrap().state.assignment().unwrap();
    assert_eq!((given.assignee, given.delegator), (w.lead, Party::Builder));
    for file in ["left.txt", "right.txt"] {
        assert!(w.project_dir().join(file).exists(), "{file} is on main");
    }
    w.finish().await;
}

fn once_told(go: &std::path::Path, verdict: &str) -> &'static str {
    Box::leak(
        format!(
            r#"steps = [
  {{ call = {{ task = {{ read = {{ task = "T-001" }} }} }} }},
  {{ call = {{ comment = {{ on = "{{{{input:Report on}}}}", text = "A picture of the gap." }} }} }},
  {{ run = "until [ -e {} ]; do sleep 0.1; done" }},
  {{ call = {{ review = {{ task = "{{{{input:Report on}}}}", verdict = {verdict} }} }} }},
]"#,
            go.display()
        )
        .into_boxed_str(),
    )
}

const THE_GAP: &str = r#"{ send_back = { note = "The halves do not meet." } }"#;

fn agents_review(w: &World, what: AgentsReview) {
    w.store
        .log
        .append(
            Actor::Builder,
            ProjectEvent::SettingChanged(SettingChange::AgentsReview(what)),
        )
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_final_review_begun_before_the_delivery_ends_the_old_way_with_no_second_one() {
    let signal = tempfile::tempdir().unwrap();
    let go = signal.path().join("go");
    let steps = once_told(&go, THE_GAP);
    let script =
        format!("{HEAD}\n{PARTS_LAND}\n[[turn]]\nwhen = {{ {FINAL} }}\n{steps}\n{PARTS_PASS}");
    let (w, task) = scripted(script, "Make both halves").await;
    w.until("the final reviewer is at work", |s| {
        s.open_review_of(task)
            .is_some_and(|r| reviewer_works(s, r.run.id))
    })
    .await;
    agents_review(&w, AgentsReview::FinishedWork);
    std::fs::write(&go, "").unwrap();
    let s = done(&w, task).await;
    assert_eq!(finals(&s, task).len(), 1);
    assert_eq!(s.task(task).unwrap().send_backs, 1);
    assert_eq!(review_after(&s, task), None);
    assert_eq!(reports_seen(&s), [false, true]);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_review_after_delivery_stays_the_only_one_when_the_setting_changes() {
    let signal = tempfile::tempdir().unwrap();
    let go = signal.path().join("go");
    let steps = once_told(&go, THE_GAP);
    let (w, task) = finished_work(&[("", steps)], "Make both halves").await;
    w.until("the reviewer is at work", |s| {
        review_after(s, task)
            .and_then(|f| s.open_review_of(f))
            .is_some_and(|r| reviewer_works(s, r.run.id))
    })
    .await;
    agents_review(&w, AgentsReview::EveryPart);
    std::fs::write(&go, "").unwrap();
    let (s, after) = delivered_and_reviewed(&w, task).await;
    assert_eq!(finals(&s, after).len(), 1);
    assert_eq!(
        reports_seen(&s).last(),
        Some(&true),
        "the builder reads what the review changed"
    );
    let reviewer = finals(&s, after)[0].run.agent;
    let refused = w
        .log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::ActionProposed(a) if a.agent == reviewer => Some(a.id),
            _ => None,
        })
        .filter_map(|a| s.action(a).unwrap().error.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        refused,
        Vec::<String>::new(),
        "it may read the delivered task"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_review_the_builder_ends_is_not_said_to_have_found_nothing() {
    let (w, task) = finished_work(&[BUSY], "Make both halves").await;
    w.until("the reviewer is at work", |s| {
        review_after(s, task)
            .and_then(|f| s.open_review_of(f))
            .is_some_and(|r| reviewer_works(s, r.run.id))
    })
    .await;
    let after = review_after(&w.state(), task).unwrap();
    w.orch
        .review(w.project, after, x100_orch::BuilderVerdict::Approve)
        .await
        .expect("the builder decides");
    w.until("the review is done", |s| {
        matches!(s.task(after).unwrap().state, TaskState::Done(..))
    })
    .await;
    let s = w.state();
    let run = finals(&s, after)[0].run.id;
    assert_eq!(notices(&s), Vec::<String>::new(), "no agent gave a verdict");
    w.until("the busy reviewer stops", |s| !reviewer_works(s, run))
        .await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_builder_cancels_the_review_and_keeps_the_delivered_work() {
    let (w, task) = finished_work(&[BUSY], "Make both halves").await;
    w.until("the reviewer is at work", |s| {
        review_after(s, task)
            .and_then(|f| s.open_review_of(f))
            .is_some_and(|r| reviewer_works(s, r.run.id))
    })
    .await;
    let after = review_after(&w.state(), task).unwrap();
    let patch = serde_json::from_value(serde_json::json!({
        "task": after, "state": "cancel", "reason": "It is good enough."
    }))
    .unwrap();
    w.orch.update_issue(w.project, patch).await.unwrap();
    w.until("the review has ended", |s| {
        matches!(s.task(after).unwrap().state, TaskState::Cancelled(..))
            && s.open_review_of(after).is_none()
    })
    .await;
    let run = finals(&w.state(), after)[0].run.id;
    w.until("the busy reviewer stops", |s| !reviewer_works(s, run))
        .await;
    let reviewer = finals(&w.state(), after)[0].run.agent;
    w.until("the reviewer has retired", |s| {
        s.agent(reviewer).unwrap().state == AgentState::Retired
    })
    .await;
    let s = w.state();
    assert!(matches!(s.task(task).unwrap().state, TaskState::Done(..)));
    assert_eq!(
        review_after(&s, task),
        Some(after),
        "no other review starts"
    );
    w.finish().await;
}

struct Camera;

#[async_trait::async_trait]
impl x100_recorder::Record for Camera {
    async fn record(
        &self,
        _: x100_recorder::Start,
        _: Vec<x100_core::evidence::Step>,
    ) -> Result<x100_recorder::Recording, String> {
        Ok(x100_recorder::Recording {
            gif: b"GIF89a".to_vec(),
            frames: 1,
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reviewer_records_the_work_it_reviews_and_it_is_not_the_authors_evidence() {
    const RECORD: Final = (
        "",
        r#"steps = [
  { call = { record_evidence = { task = "{{input:Report on}}", target = { page = "left.txt" }, steps = [] } }, save = "shot" },
  { call = { comment = { on = "{{input:Report on}}", text = "The gap is in the recording.", attachments = ["{{shot.file}}"] } } },
  { call = { review = { task = "{{input:Report on}}", verdict = { send_back = { note = "The halves do not meet." } } } } },
]"#,
    );
    let script: &'static str = Box::leak(script(&[ACCEPT_REPAIRED, RECORD]).into_boxed_str());
    let w = World::new(Setup::new(script)).await;
    w.desk.attach_recorder(std::sync::Arc::new(Camera));
    w.send("Make both halves").await;
    w.until("the builder's task is open", |s| whole(s).is_some())
        .await;
    let task = whole(&w.state()).unwrap();
    let s = done(&w, task).await;
    let reviewer = finals(&s, task)[0].run.agent;
    let file = s
        .files()
        .find(|f| f.file.evidence.is_some())
        .expect("the reviewer's recording is a file")
        .file
        .clone();
    assert_eq!(file.added_by, Party::Agent(reviewer));
    assert_eq!(file.evidence.unwrap().task, task);
    assert!(told(&w, reviewer, "linked to the task you review"));
    match &s.task(task).unwrap().state {
        TaskState::Done(_, r) => assert_eq!(r.shown, x100_core::evidence::Shown::Nothing),
        other => panic!("{other:?}"),
    }
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_part_that_failed_is_reviewed_though_only_finished_work_is() {
    let (w, task) = finished_work(&[ACCEPT], "Make a half that fails").await;
    w.until("the failed part is given to a reviewer", |s| {
        reviews(s).iter().any(|t| *t != task)
    })
    .await;
    assert_eq!(landings_heard(&w, w.lead), 0);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_final_reviewer_that_stays_busy_is_noticed_and_left_to_the_builder() {
    let limit = std::time::Duration::from_secs(3600);
    let minute = std::time::Duration::from_secs(60);
    let script: &'static str = Box::leak(script(&[BUSY]).into_boxed_str());
    let mut setup = Setup::new(script);
    setup.settings.stuck_review_after = limit;
    setup.settings.stall_timeout = 24 * limit;
    let w = World::new(setup).await;
    w.send("Make both halves").await;
    w.until("the builder's task is open", |s| whole(s).is_some())
        .await;
    let task = whole(&w.state()).unwrap();
    w.until("the final review runs", |s| s.in_final_review(task))
        .await;
    let run = finals(&w.state(), task)[0].run.id;
    w.until("the reviewer is at work", |s| reviewer_works(s, run))
        .await;
    let s = w.state();
    let started = s
        .live_lease_of(run)
        .and_then(|l| s.lease(l))
        .and_then(|l| l.turn_started)
        .expect("reviewer turn started");

    w.clock_to(started + limit - minute).await;
    assert!(
        w.state().cannot_see_on(task).is_none(),
        "not noticed before stuck_review_after"
    );

    w.clock_to(started + limit).await;
    w.until("the stalled final review waits on the builder", |s| {
        s.cannot_see_on(task).is_some()
    })
    .await;
    w.open_card(Key::CannotSee(run));

    let asked_again = w.clock.now() + minute;
    w.clock_to(asked_again).await;
    w.orch
        .look_again(w.project, task, "Keep looking.".into())
        .await
        .expect("builder asks reviewer to look again");
    assert!(w.state().cannot_see_on(task).is_none());

    w.clock_to(asked_again + limit - minute).await;
    assert!(
        w.state().cannot_see_on(task).is_none(),
        "look_again resets the review timer"
    );
    w.clock_to(asked_again + limit).await;
    w.until("the stalled final review is noticed again", |s| {
        s.cannot_see_on(task).is_some()
    })
    .await;

    w.orch
        .review(w.project, task, x100_orch::BuilderVerdict::Approve)
        .await
        .expect("the builder decides");
    w.until("the whole is done", |s| {
        s.task(task)
            .is_some_and(|t| matches!(t.state, TaskState::Done(..)))
    })
    .await;
    w.until("the busy reviewer stops", |s| !reviewer_works(s, run))
        .await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reports_by_an_earlier_assignee_do_not_count_toward_final_reviews() {
    const DISCARD_REPAIRED: &str = r#"steps = [
  { call = { comment = { on = "{{input:Report on}}", text = "Still split at the seam." } } },
  { call = { review = { task = "{{input:Report on}}", verdict = { discard = { reason = "Take it back." } } } } },
]"#;
    let hand_on_and_report = r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Hand on then report" }
steps = [
  { call = { delegate = { name = "Tech", task = { held = "{{input:Current task}}" }, effort = "low" } } },
  { text = "On it." },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Take it back." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The whole is ready." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "A review of Hand on then report" }
repeat = true
steps = [{ text = "The whole is ready." }]
"#;
    let (head_top, head_turns) = HEAD.split_once("[[turn]]").unwrap();
    let script = format!(
        "{head_top}\n{hand_on_and_report}\n[[turn]]{head_turns}\n\
[[turn]]\nwhen = {{ {FINAL}, input_contains = \"The whole is ready.\" }}\n{}\n\
[[turn]]\nwhen = {{ {FINAL}, input_contains = \"The last reviewer asked: The halves do not meet.\" }}\n{DISCARD_REPAIRED}\n\
[[turn]]\nwhen = {{ {FINAL} }}\n{}\n\
{PARTS_PASS}",
        ACCEPT.1, SEND_BACK.1
    );
    let (w, task) = scripted(script, "Hand on then report").await;
    let s = done(&w, task).await;
    let runs = finals(&s, task);
    assert_eq!(
        runs.len(),
        3,
        "two reviews of Tech's reports plus the final review of Lead's report"
    );
    assert_eq!(
        s.task(task).unwrap().verdict_by,
        Some(Party::Agent(runs[2].run.agent))
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_final_reviewer_that_posts_its_first_half_and_stops_resets_the_silent_count() {
    const POST_FIRST_HALF_ONLY: Final = (
        r#", input_contains = "before the first half of your review was in""#,
        r#"steps = [
  { call = { comment = { on = "{{input:Task}}", text = "One picture, with nothing over anything else." } } },
  { text = "First half posted." },
]"#,
    );
    const ACCEPT_ON_SECOND_HALF_NUDGE: Final = (
        r#", input_contains = "with no verdict on the report you review""#,
        r#"steps = [
  { call = { review = { task = "{{input:Task}}", verdict = "accept" } } },
]"#,
    );
    let script: &'static str = Box::leak(
        script(&[ACCEPT_ON_SECOND_HALF_NUDGE, POST_FIRST_HALF_ONLY, SILENT]).into_boxed_str(),
    );
    let mut setup = Setup::new(script);
    setup.settings.turns_without_progress = 2;
    let w = World::new(setup).await;
    w.send("Make both halves").await;
    w.until("the builder's task is open", |s| whole(s).is_some())
        .await;
    let task = whole(&w.state()).unwrap();
    let s = done(&w, task).await;
    let runs = finals(&s, task);
    assert_eq!(
        runs.len(),
        1,
        "posting the first half resets the silent count so the same reviewer finishes"
    );
    assert_eq!(
        s.task(task).unwrap().verdict_by,
        Some(Party::Agent(runs[0].run.agent))
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_final_reviewer_waiting_for_room_is_not_marked_stalled() {
    const ACCEPT_AFTER_RESET: Final = (
        r#", input_contains = "What you had been given waits for you again""#,
        ACCEPT.1,
    );
    const HIT_LIMIT_ONCE: Final = (
        "",
        r#"steps = [{ fail = "usage_limit", detail = "You've hit your usage limit · try again in 4 hours" }]"#,
    );
    let limit = std::time::Duration::from_secs(3600);
    const LEAD_HEARS_THE_VERDICT_AFRESH: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "A review of Make " }
steps = [{ text = "The whole is ready." }]
"#;
    let script = script(&[ACCEPT_AFTER_RESET, HIT_LIMIT_ONCE]);
    let (top, turns) = script.split_once("[[turn]]").unwrap();
    let script: &'static str = Box::leak(
        format!("{top}{LEAD_HEARS_THE_VERDICT_AFRESH}\n[[turn]]{turns}").into_boxed_str(),
    );
    let mut setup = Setup::new(script);
    setup.logins = &[(0, "/home/builder/.claude")];
    setup.settings.stuck_review_after = limit;
    let w = World::new(setup).await;
    w.send("Make both halves").await;
    w.until("the builder's task is open", |s| whole(s).is_some())
        .await;
    let task = whole(&w.state()).unwrap();
    w.until("the final review runs", |s| s.in_final_review(task))
        .await;
    let reviewer = finals(&w.state(), task)[0].run.agent;
    w.until("the final reviewer waits for the usage limit reset", |s| {
        s.agent(reviewer)
            .is_some_and(|a| matches!(a.state, AgentState::Waiting(Waiting::ForRoom(_))))
    })
    .await;
    let waited = w.clock.now();

    w.clock_to(waited + 2 * limit).await;
    w.settle().await;
    assert!(
        w.state().cannot_see_on(task).is_none(),
        "waiting for room past stuck_review_after does not raise a stalled-review card"
    );

    w.clock_to(waited + 4 * limit + std::time::Duration::from_secs(1))
        .await;
    let s = done(&w, task).await;
    assert_eq!(
        s.task(task).unwrap().verdict_by,
        Some(Party::Agent(reviewer)),
        "after the reset the final reviewer runs and accepts"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_paused_project_does_not_count_pause_time_against_a_final_review() {
    let limit = std::time::Duration::from_secs(3600);
    let minute = std::time::Duration::from_secs(60);
    let script: &'static str = Box::leak(script(&[BUSY]).into_boxed_str());
    let mut setup = Setup::new(script);
    setup.settings.stuck_review_after = limit;
    setup.settings.stall_timeout = 24 * limit;
    let w = World::new(setup).await;
    w.send("Make both halves").await;
    w.until("the builder's task is open", |s| whole(s).is_some())
        .await;
    let task = whole(&w.state()).unwrap();
    w.until("the final review runs", |s| s.in_final_review(task))
        .await;
    let run = finals(&w.state(), task)[0].run.id;
    w.until("the reviewer is at work", |s| reviewer_works(s, run))
        .await;
    let s = w.state();
    let started = s
        .live_lease_of(run)
        .and_then(|l| s.lease(l))
        .and_then(|l| l.turn_started)
        .expect("reviewer turn started");

    w.clock_to(started + limit / 2).await;
    w.orch.pause(w.project).await.expect("pause project");

    w.clock_to(started + 8 * limit).await;
    assert!(
        w.state().cannot_see_on(task).is_none(),
        "no card while paused"
    );

    w.orch.resume(w.project).await.expect("resume project");
    let resumed = w.state().resumed_at().expect("resume timestamp recorded");
    assert_eq!(
        w.state().leases_of_run(run).count(),
        1,
        "same live lease spans the pause"
    );
    w.clock_to(resumed + minute).await;
    assert!(
        w.state().cannot_see_on(task).is_none(),
        "pause time does not trigger a card at resume"
    );

    w.clock_to(resumed + limit - minute).await;
    assert!(
        w.state().cannot_see_on(task).is_none(),
        "still within stuck_review_after since resume"
    );
    w.clock_to(resumed + limit).await;
    w.until("the stalled final review is noticed after resume", |s| {
        s.cannot_see_on(task).is_some()
    })
    .await;

    w.orch
        .review(w.project, task, x100_orch::BuilderVerdict::Approve)
        .await
        .expect("the builder decides");
    w.until("the whole is done", |s| {
        s.task(task)
            .is_some_and(|t| matches!(t.state, TaskState::Done(..)))
    })
    .await;
    w.until("the busy reviewer stops", |s| !reviewer_works(s, run))
        .await;
    w.finish().await;
}
