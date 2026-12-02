//! Tasks behave like issues (owner, 2026-12-01), on the fake harness, real git and the real
//! store. The chief assigns Feature R to Tech, Pending until x100 starts Tech on it and Tech
//! starts it; Tech assigns Part X to Coder the same way. Coder's report asks for review; Tech
//! requests changes, which wakes Coder and keeps X In review; Coder's comment while it reworks
//! wakes nobody; its next report asks again and wakes Tech with only what is new; Tech approves,
//! x100 lands X on main, and the merge wakes nobody but Tech as the holder of R, whose last open
//! task it was. Cancelling, reassigning, the Open-too-long nudge and a gone assignee are below.
//! Every assertion reads the log.

mod common;

use common::*;
use x100_core::agent::AgentEvent;
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::party::Actor;
use x100_core::stuck::StuckWork;
use x100_core::task::{ChangesBy, ReviewState, TaskState};

const HEAD: &str = r#"
[harness]
name = "fake-issues"

[[model]]
model = "fake-issues"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }
"#;

const FORWARD: &str = r#"
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Build feature R" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Runs the code.", effort = { min = "low", max = "high" }, budget = 10000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Feature R", ask = "Build R.", attachments = [] } }, effort = "medium" } }, save = "r" },
  { call = { wait = { on = { report = "{{r.task}}" }, task = "{{input:Current task}}", progress = { note = "Tech builds R.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Feature R is done." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Current task}}", progress = { note = "R is in.", done = 90 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Your wait is over" }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Feature R is done." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Feature R" }
steps = [
  { call = { start_task = { task = "{{input:Task}}" } } },
  { call = { create_worker = { role = "Coder", charter = "Writes parts.", manager = false } }, save = "c" },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Part X", ask = "Build X.", attachments = [] } }, effort = "low" } }, save = "x" },
  { call = { wait = { on = { report = "{{x.task}}" }, task = "{{input:Current task}}", progress = { note = "Coder builds X.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "X, first try." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = { send_back = { note = "Polish X." } } } } },
  { call = { wait = { on = { report = "{{input:Report on}}" }, task = "{{input:Current task}}", progress = { note = "Coder polishes X.", done = 40 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "X, second try." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { on = { merge = "{{input:Report on}}" }, task = "{{input:Current task}}", progress = { note = "X lands.", done = 80 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "Polish X." }
steps = [
  { call = { comment = { on = "{{input:Task}}", body = "Second note: polishing now." } } },
  { write = "x.txt", content = "X, polished\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "X, second try." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Part X" }
steps = [
  { call = { start_task = { task = "{{input:Task}}" } } },
  { write = "x.txt", content = "X\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "X, first try." } } },
]

[[turn]]
repeat = true
steps = [{ text = "Nothing for me here." }]
"#;

fn titled(s: &ProjectState, title: &str) -> TaskId {
    s.tasks()
        .find(|t| t.task.title == title)
        .unwrap_or_else(|| panic!("no task {title}"))
        .task
        .id
}

/// Each task event of `task` in the log, with the state the fold has it in right after.
fn history(log: &[Envelope<ProjectEvent>], task: TaskId) -> Vec<(u64, String, String)> {
    let mut state = ProjectState::default();
    let mut out = Vec::new();
    for e in log {
        state.apply(e).expect("the log folds");
        let ours = match &e.event {
            ProjectEvent::Task { task: t, event } if *t == task => Some(event.name().to_owned()),
            ProjectEvent::TaskOpened { task: t, .. } if t.id == task => Some("Opened".into()),
            _ => None,
        };
        if let Some(event) = ours {
            let st = &state.task(task).unwrap().state;
            let shown = match st.review() {
                Some(r) => format!("{} ({})", st.name(), r.words()),
                None => st.name().to_owned(),
            };
            out.push((e.seq.0, event, shown));
        }
    }
    out
}

/// What was delivered to `agent`, each with where in the log.
fn delivered(log: &[Envelope<ProjectEvent>], agent: AgentId) -> Vec<(u64, InboxItem)> {
    log.iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::Agent {
                agent: to,
                event: AgentEvent::Delivered { what, .. },
            } if *to == agent => Some((e.seq.0, what.clone())),
            _ => None,
        })
        .collect()
}

/// The state folded up to and including `seq`.
fn state_at(log: &[Envelope<ProjectEvent>], seq: u64) -> ProjectState {
    let mut state = ProjectState::default();
    for e in log.iter().take_while(|e| e.seq.0 <= seq) {
        state.apply(e).expect("the log folds");
    }
    state
}

fn seq_of(history: &[(u64, String, String)], event: &str, nth: usize) -> u64 {
    history
        .iter()
        .filter(|(_, e, _)| e == event)
        .nth(nth)
        .unwrap_or_else(|| panic!("no {event} #{nth} in {history:?}"))
        .0
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_goes_forward_from_pending_to_done_through_review_rounds_and_wakes_only_whose_turn_it_is()
 {
    let w = World::new(Setup::new(&format!("{HEAD}{FORWARD}"))).await;
    w.send("Build feature R").await;
    w.until("R is done", |s| {
        s.tasks()
            .any(|t| t.task.title == "Feature R" && matches!(t.state, TaskState::Done(..)))
    })
    .await;
    let s = w.state();
    let log = w.log();
    let (r, x) = (titled(&s, "Feature R"), titled(&s, "Part X"));
    let (tech, coder) = (agent(&s, "Tech"), agent(&s, "Coder"));

    // Every status X passes, forward only, In review through both rounds.
    let x_history = history(&log, x);
    let states: Vec<&str> = x_history.iter().map(|(_, _, s)| s.as_str()).collect();
    assert_eq!(
        states,
        [
            "Pending",
            "Pending",
            "InProgress",
            "InReview (review requested)",
            "InReview (changes requested)",
            "InReview (review requested)",
            "InReview (approved)",
            "Done",
        ],
        "{x_history:?}"
    );
    let events: Vec<&str> = x_history.iter().map(|(_, e, _)| e.as_str()).collect();
    assert_eq!(
        events,
        [
            "Opened",
            "Scheduled",
            "Started",
            "Reported",
            "Reviewed(SendBack)",
            "Reported",
            "Reviewed(Accept)",
            "Merged",
        ]
    );
    // The worker starts it, and x100 schedules it.
    let actor = |seq: u64| log.iter().find(|e| e.seq.0 == seq).unwrap().by;
    assert_eq!(actor(seq_of(&x_history, "Started", 0)), Actor::Agent(coder));
    assert_eq!(actor(seq_of(&x_history, "Scheduled", 0)), Actor::Daemon);
    // R went the same way under Tech, and is Done once Tech's report is accepted.
    let r_states: Vec<String> = history(&log, r).into_iter().map(|(_, _, s)| s).collect();
    assert_eq!(
        r_states[..3],
        ["Pending", "Pending", "InProgress"],
        "{r_states:?}"
    );
    assert_eq!(r_states.last().map(String::as_str), Some("Done"));

    // Coder is told to start X first, when X is Pending: the item that started it on X says so.
    let to_coder = delivered(&log, coder);
    let (first, item) = to_coder
        .iter()
        .find(|(_, i)| *i == InboxItem::Task { task: x })
        .cloned()
        .expect("x100 started Coder on X");
    let text = x100_orch::pack::describe(&state_at(&log, first), coder, &item);
    assert!(text.contains("It is Pending: call `start_task`"), "{text}");
    // Once it is In progress, the same item tells it nothing of the kind.
    let later = x100_orch::pack::describe(
        &state_at(&log, seq_of(&x_history, "Started", 0)),
        coder,
        &item,
    );
    assert!(!later.contains("call `start_task`"), "{later}");

    // Changes requested wake Coder, and only that while X is In review: the item it is given
    // says what its reviewer asked.
    let sent_back = seq_of(&x_history, "Reviewed(SendBack)", 0);
    let rereport = seq_of(&x_history, "Reported", 1);
    let woken: Vec<_> = to_coder
        .iter()
        .filter(|(seq, _)| *seq > sent_back && *seq < rereport)
        .collect();
    assert_eq!(woken.len(), 1, "{woken:?}");
    assert_eq!(woken[0].1, InboxItem::Task { task: x });
    let told = x100_orch::pack::describe(&state_at(&log, woken[0].0), coder, &woken[0].1);
    assert!(told.contains("changes requested: your turn"), "{told}");
    assert!(told.contains("Its reviewer asked: Polish X."), "{told}");

    // Coder's comment while it reworks wakes nobody; its report asking again wakes Tech, with
    // only what is new since its last review.
    let to_tech = delivered(&log, tech);
    assert!(
        !to_tech.iter().any(|(seq, i)| *seq > sent_back
            && *seq < rereport
            && matches!(i, InboxItem::Comment { .. })),
        "a comment while reworking wakes nobody: {to_tech:?}"
    );
    let (asked, report_item) = to_tech
        .iter()
        .find(|(seq, i)| *seq > rereport && *i == InboxItem::Report { task: x })
        .cloned()
        .expect("asking again wakes the reviewer");
    let news = x100_orch::pack::describe(&state_at(&log, asked), tech, &report_item);
    assert!(news.contains("Review requested again: round 2"), "{news}");
    assert!(news.contains("Second note: polishing now."), "{news}");
    assert!(
        !news.contains("Polish X."),
        "its own note is not news to it: {news}"
    );

    // The merge wakes nobody: Coder sees it at its next turn, and Tech, which accepted it and
    // holds R, is told only by the wait on the merge it chose.
    let merged = seq_of(&x_history, "Merged", 0);
    assert!(
        !to_coder.iter().any(|(seq, _)| *seq >= merged),
        "the worker sees the merge at its next turn: {to_coder:?}"
    );
    let after: Vec<_> = to_tech
        .iter()
        .filter(|(seq, _)| *seq >= merged && *seq < seq_of(&history(&log, r), "Reported", 0))
        .map(|(_, i)| i)
        .collect();
    assert!(
        after
            .iter()
            .all(|i| matches!(i, InboxItem::WaitEnded { .. })),
        "{after:?}"
    );
    w.finish().await;
}

/// Tech gives Coder P, which Coder starts and leaves In progress, and Q, which waits Pending as
/// Coder has no room; Coder2 waits for work. On a wake, Tech does `{THEN}`.
const TEAM: &str = r#"
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Two parts" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Runs the code.", effort = { min = "low", max = "high" }, budget = 10000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Two parts", ask = "Build P and Q.", attachments = [] } }, effort = "medium" } }, save = "k" },
  { call = { wait = { on = { report = "{{k.task}}" }, task = "{{input:Current task}}", progress = { note = "Tech has it.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Now act." }
steps = [
  {THEN}
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Current task}}", progress = { note = "Acted.", done = 50 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Two parts" }
steps = [
  { call = { start_task = { task = "{{input:Task}}" } } },
  { call = { create_worker = { role = "Coder", charter = "Writes parts.", manager = false } }, save = "c" },
  { call = { create_worker = { role = "Helper", charter = "Writes parts too.", manager = false } }, save = "h" },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Part P", ask = "Build P.", attachments = [] } }, effort = "low" } }, save = "p" },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Part Q", ask = "Build Q.", attachments = [] } }, effort = "low" } }, save = "q" },
  { call = { schedule = { when = { once = { at = 1794390000000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Now act.\nP task: {{p.task}}\nQ task: {{q.task}}\nHelper: {{h.agent}}" } } } }, save = "act" },
  { call = { wait = { on = { job = "{{act.job}}" }, task = "{{input:Current task}}", progress = { note = "Parts out.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Helper\n", input_contains = "A task for you: Part P" }
steps = [
  { call = { start_task = { task = "{{input:Task}}" } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Helper finished P." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Part P" }
steps = [
  { call = { start_task = { task = "{{input:Task}}" } } },
  { write = "p.txt", content = "P, begun by Coder\n" },
  { run = "git add -A && git -c user.name=coder -c user.email=coder@x100 commit -qm 'P begun'" },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Task}}", progress = { note = "P begun.", done = 10 } } } },
]

[[turn]]
repeat = true
steps = [{ text = "Nothing for me here." }]
"#;

/// The tasks P and Q, once Coder has started P and Q waits, and then once Tech has done `then`
/// on its wake.
async fn parts(then: &str) -> (World, TaskId, TaskId, u64) {
    let script = format!("{HEAD}{}", TEAM.replace("{THEN}", then));
    let w = World::new(Setup::new(&script)).await;
    w.send("Two parts").await;
    w.until("Coder started P", |s| {
        s.tasks()
            .any(|t| t.task.title == "Part P" && matches!(t.state, TaskState::InProgress(_)))
    })
    .await;
    w.settle().await;
    let s = w.state();
    let (p, q) = (titled(&s, "Part P"), titled(&s, "Part Q"));
    assert!(matches!(s.task(q).unwrap().state, TaskState::Pending(_)));
    assert_eq!(
        s.task(q).unwrap().scheduled,
        None,
        "Coder has no room for Q"
    );
    let before = w.log().last().unwrap().seq.0;
    w.clock_to(x100_core::time::Timestamp::from_millis(1_794_390_000_000))
        .await;
    (w, p, q, before)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_task_wakes_its_worker_only_if_it_had_started_it() {
    let (w, p, q, before) = parts(
        r#"{ call = { cancel_task = { task = "{{input:Q task}}", reason = "Duplicate of P." } } },
  { call = { cancel_task = { task = "{{input:P task}}", reason = "Superseded." } } },"#,
    )
    .await;
    w.until("both are cancelled", |s| {
        [p, q]
            .iter()
            .all(|t| matches!(s.task(*t).unwrap().state, TaskState::Cancelled(..)))
    })
    .await;
    w.settle().await;
    let s = w.state();
    let coder = agent(&s, "Coder");
    assert!(matches!(
        s.task(p).unwrap().state,
        TaskState::Cancelled(Some(_), None)
    ));
    assert!(matches!(
        s.task(q).unwrap().state,
        TaskState::Cancelled(Some(_), None)
    ));
    let log = w.log();
    let woken: Vec<_> = delivered(&log, coder)
        .into_iter()
        .filter(|(seq, _)| *seq > before)
        .map(|(_, i)| i)
        .collect();
    assert_eq!(
        woken,
        [InboxItem::Task { task: p }],
        "P was started, Q was Pending"
    );
    let told = x100_orch::pack::describe(&s, coder, &woken[0]);
    assert!(told.contains("It was cancelled: Superseded."), "{told}");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reassigned_task_keeps_its_status_and_its_branch_goes_to_the_new_assignee() {
    let (w, p, _, _) = parts(
        r#"{ call = { reassign_task = { task = "{{input:P task}}", to = "{{input:Helper}}" } } },"#,
    )
    .await;
    let s = w.state();
    let (coder, helper) = (agent(&s, "Coder"), agent(&s, "Helper"));
    // Still In progress once it is Helper's; x100 starts Helper on it, which reports it.
    w.until(
        "Helper reported P",
        |s| matches!(&s.task(p).unwrap().state, TaskState::InReview(a, ..) if a.assignee == helper),
    )
    .await;
    let s = w.state();
    let log = w.log();
    let p_history = history(&log, p);
    let at = p_history
        .iter()
        .position(|(_, e, _)| e == "Reassigned")
        .expect("P was reassigned");
    assert_eq!(
        p_history[at].2, "InProgress",
        "the status stays: {p_history:?}"
    );
    assert_eq!(p_history[at + 1].1, "Scheduled", "{p_history:?}");
    assert!(
        delivered(&log, helper)
            .iter()
            .any(|(_, i)| *i == InboxItem::Task { task: p })
    );
    // Helper's branch for P starts where Coder's left it: Coder's committed work is on it.
    let theirs = s.task_branches(p).find(|b| b.worker == coder).unwrap();
    let ours = s.task_branches(p).find(|b| b.worker == helper).unwrap();
    let tip = std::process::Command::new("git")
        .arg("-C")
        .arg(w.project_dir())
        .args(["rev-parse", &theirs.name])
        .output()
        .unwrap();
    assert_eq!(
        ours.base.0,
        String::from_utf8_lossy(&tip.stdout).trim(),
        "Helper's branch starts at the tip of Coder's"
    );
    assert_eq!(
        read(&task_worktree(&w.project_dir(), helper, p).join("p.txt")).as_deref(),
        Some("P, begun by Coder\n")
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gone_assignee_is_raised_to_the_reviewer_and_the_status_stays() {
    let (w, p, _, _) = parts("").await;
    let s = w.state();
    let (tech, coder) = (agent(&s, "Tech"), agent(&s, "Coder"));
    w.orch
        .stop(w.project, x100_core::control::StopTarget::Agent(coder))
        .await
        .expect("Coder is stopped");
    let gone = |s: &ProjectState| {
        delivered_in(s, tech).any(|i| {
            matches!(i, InboxItem::Stuck { work, .. }
                if work.iter().any(|w| matches!(w, StuckWork::Gone { task, agent, retired: false, .. }
                    if *task == p && *agent == coder)))
        })
    };
    w.clock_to(x100_core::time::Timestamp::from_millis(1_794_391_000_000))
        .await;
    w.until("Tech hears Coder is gone", gone).await;
    let s = w.state();
    assert!(
        matches!(s.task(p).unwrap().state, TaskState::InProgress(_)),
        "the status stays"
    );
    w.finish().await;
}

/// Every item ever delivered to `agent`, handled or not.
fn delivered_in(s: &ProjectState, agent: AgentId) -> impl Iterator<Item = &InboxItem> {
    s.agent(agent).into_iter().flat_map(|a| a.items.values())
}

const OPEN: &str = r#"
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Some ideas" }
steps = [
  { call = { raise_task = { title = "Idea one", ask = "Maybe.", attachments = [], parent = "{{input:Current task}}" } } },
  { call = { raise_task = { title = "Idea two", ask = "Maybe.", attachments = [], parent = "{{input:Current task}}" } } },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Current task}}", progress = { note = "Ideas raised.", done = 10 } } } },
]

[[turn]]
repeat = true
steps = [{ text = "Nothing for me here." }]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn tasks_open_too_long_reach_the_chief_in_one_batched_nudge() {
    let w = World::new(Setup::new(&format!("{HEAD}{OPEN}"))).await;
    w.send("Some ideas").await;
    w.until("two ideas are Open", |s| {
        s.tasks()
            .filter(|t| matches!(t.state, TaskState::Open))
            .count()
            == 2
    })
    .await;
    w.settle().await;
    let ceo = w.agent("Chief");
    let nudges = |w: &World| {
        delivered(&w.log(), ceo)
            .into_iter()
            .filter_map(|(_, i)| match i {
                InboxItem::Stuck { work, .. } => Some(work),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    w.clock_to(x100_core::time::Timestamp::from_millis(
        START.as_millis() + 23 * 3_600_000,
    ))
    .await;
    w.settle().await;
    assert!(nudges(&w).is_empty(), "not yet a day");
    w.clock_to(x100_core::time::Timestamp::from_millis(
        START.as_millis() + 25 * 3_600_000,
    ))
    .await;
    w.settle().await;
    let told = nudges(&w);
    assert_eq!(told.len(), 1, "one nudge: {told:?}");
    let s = w.state();
    match &told[0][..] {
        [StuckWork::Open { tasks, .. }] => {
            assert_eq!(tasks.len(), 2);
            assert!(tasks.contains(&titled(&s, "Idea one")));
            assert!(tasks.contains(&titled(&s, "Idea two")));
        }
        other => panic!("{other:?}"),
    }
    w.finish().await;
}

/// A failing check, a conflict and main moving each request changes of the worker by x100,
/// and the task stays In review: the wording each item uses.
#[test]
fn x100s_reasons_for_changes_read_as_the_board_shows_them() {
    assert_eq!(ChangesBy::Check.words(), "check failed");
    assert_eq!(ChangesBy::Conflict.words(), "conflict");
    assert_eq!(ChangesBy::Rebase.words(), "needs rebase");
    assert!(ReviewState::ChangesRequested(ChangesBy::Rebase).workers_turn());
    assert!(!ReviewState::Requested.workers_turn());
}

const GIVES_UP: &str = r#"
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Try the impossible" }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = { failed = { reason = "It cannot be done here." } }, summary = "No way to do it." } } },
]

[[turn]]
repeat = true
steps = [{ text = "Nothing for me here." }]
"#;

/// The chief's report on the builder's own task stays In review when it failed, and the builder
/// approves or cancels it from its list (T-265 offered only `stop`).
async fn chiefs_failed_report() -> (World, TaskId) {
    let w = World::new(Setup::new(&format!("{HEAD}{GIVES_UP}"))).await;
    let task = w.send("Try the impossible").await;
    w.until("the chief reported it failed", |s| {
        s.task(task).unwrap().state.review() == Some(ReviewState::Requested)
    })
    .await;
    w.settle().await;
    let s = w.state();
    let listed = s
        .waiting()
        .into_iter()
        .find(|i| i.key() == x100_core::fold::Key::GaveUp(task))
        .expect("the failed report waits for the builder");
    assert_eq!(
        listed.acts(),
        [
            x100_core::fold::Act::Approve,
            x100_core::fold::Act::Cancel,
            x100_core::fold::Act::LookAtAgent
        ]
    );
    (w, task)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_builder_cancels_the_chiefs_failed_report() {
    let (w, task) = chiefs_failed_report().await;
    let refused = w
        .orch
        .review(
            w.project,
            task,
            x100_orch::BuilderVerdict::Cancel {
                reason: "  ".into(),
            },
        )
        .await;
    assert!(refused.is_err(), "a cancel says why");
    w.orch
        .review(
            w.project,
            task,
            x100_orch::BuilderVerdict::Cancel {
                reason: "Not worth it.".into(),
            },
        )
        .await
        .expect("cancelled");
    let s = w.state();
    let rec = s.task(task).unwrap();
    assert!(matches!(rec.state, TaskState::Cancelled(Some(_), Some(_))));
    assert_eq!(rec.discarded.as_deref(), Some("Not worth it."));
    assert!(
        !s.waiting()
            .iter()
            .any(|i| i.key() == x100_core::fold::Key::GaveUp(task))
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_builder_approves_the_chiefs_failed_report_and_it_is_done() {
    let (w, task) = chiefs_failed_report().await;
    w.orch
        .review(w.project, task, x100_orch::BuilderVerdict::Approve)
        .await
        .expect("approved");
    w.until("the task is Done", |s| {
        matches!(s.task(task).unwrap().state, TaskState::Done(..))
    })
    .await;
    // Approving again is refused: there is nothing left to review.
    assert!(
        w.orch
            .review(w.project, task, x100_orch::BuilderVerdict::Approve)
            .await
            .is_err()
    );
    w.finish().await;
}
