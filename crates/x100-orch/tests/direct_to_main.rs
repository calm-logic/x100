//! Every accepted task lands on main as one squash commit of its own, on the fake harness, real
//! git and the real store. Tech's workers land X, Y and Z on main as Tech accepts each; Tech
//! reports the parent R, the chief sends it back for a follow-up, Tech raises X' under it, X'
//! lands, and R is accepted with nothing more to land. A worker's task sent back takes main in.
//! The landing guard holds a later task that drops an earlier task's lines (the shape that lost
//! T-137), and lets through one that only edits them. A landing that conflicts goes back to its
//! assignee.

mod common;

use std::process::Command;

use common::*;
use x100_core::action::{Decision, Request};
use x100_core::event::ProjectEvent;
use x100_core::fold::{MergeStage, ProjectState};
use x100_core::id::{ActionId, TaskId};
use x100_core::task::{ChangesBy, ReviewState, TaskEvent, TaskState};

const CYCLE: &str = r#"
[harness]
name = "fake-direct"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Build feature R" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Runs the code.", effort = { min = "low", max = "high" }, budget = 10000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Feature R", ask = "Build R in three parts.", attachments = [] } }, effort = "medium" } }, save = "r" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Tech builds R.", done = 10 } } } },
]

# The first report on R is sent back for a follow-up; the second is accepted.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Feature R is done." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = { send_back = { note = "X needs a follow-up part." } } } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "R is back with Tech.", done = 50 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Feature R is done." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
]

# R is back with Tech: it raises X' under R.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "X needs a follow-up part." }
steps = [
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Part X follow-up", ask = "Finish X.", attachments = [] } }, effort = "low" } }, save = "x2" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Coder follows X up.", done = 80 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Feature R" }
steps = [
  { call = { create_worker = { role = "Coder", charter = "Writes parts.", manager = false, max_concurrency = 3 } }, save = "c" },
  { call = { comment = { on = "{{input:Task}}", body = "Coder is on it.\nCoder: {{c.agent}}" } } },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Part X", ask = "Build X.", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Part Y", ask = "Build Y.", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Part Z", ask = "Build Z.", attachments = [] } }, effort = "low" } }, save = "z" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Coder builds the parts.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Part Z, first try." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = { send_back = { note = "Z needs polish." } } } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Coder polishes Z.", done = 60 } } } },
]

# Each finished part is accepted, which lands it on main, and R is reported once nothing under it
# is open: refused until then.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Coder: done." }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Feature R is done." } } },
  { call = { schedule = { when = { once = { at = 1894387600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "The parts land.", done = 70 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "Z needs polish." }
steps = [
  { write = "z.txt", content = "Z, polished\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Part Z polished. Coder: done." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Part X follow-up" }
steps = [
  { write = "x2.txt", content = "X, followed up\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Part X follow-up. Coder: done." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Part X" }
steps = [
  { write = "x.txt", content = "X\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Part X. Coder: done." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Part Y" }
steps = [
  { sleep_ms = 300 },
  { write = "y.txt", content = "Y\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Part Y. Coder: done." } } },
]

# Z reports after X and Y have landed, so its send-back finds main moved on from its start.
[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Part Z" }
steps = [
  { sleep_ms = 2500 },
  { write = "z.txt", content = "Z\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Part Z, first try." } } },
]

# A turn that had nothing to do is nudged, and its agent waits on its inbox again.
[[turn]]
when = { input_contains = "neither reported nor waited on" }
repeat = true
steps = [
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Waiting on the team.", done = 50 } } } },
]

[[turn]]
repeat = true
steps = [{ text = "Nothing for me here." }]
"#;

fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn titled(s: &ProjectState, title: &str) -> TaskId {
    s.tasks()
        .find(|t| t.task.title == title)
        .unwrap_or_else(|| panic!("no task {title}"))
        .task
        .id
}

fn code(s: &ProjectState, task: TaskId) -> String {
    x100_core::task::task_code(x100_core::task_search::number_of(s, task).unwrap())
}

fn done(s: &ProjectState, title: &str) -> bool {
    s.tasks()
        .find(|t| t.task.title == title)
        .is_some_and(|t| matches!(t.state, TaskState::Done(..)))
}

/// Where in the log each task's `Merged` and `Reviewed` events are, in order.
fn seq_of(w: &World, task: TaskId, what: impl Fn(&TaskEvent) -> bool) -> Vec<u64> {
    w.log()
        .into_iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::Task { task: t, event } if *t == task && what(event) => Some(e.seq.0),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn children_land_on_main_as_accepted_and_a_parent_sent_back_closes_after_its_follow_up() {
    let mut setup = Setup::new(CYCLE);
    setup.serial = false;
    let w = World::new(setup).await;
    let dir = w.project_dir();
    let start = git(&dir, &["rev-parse", "HEAD"]);
    w.send("Build feature R").await;
    w.until("R is accepted after its follow-up", |s| {
        done(s, "Feature R") && done(s, "Part X follow-up")
    })
    .await;
    let s = w.state();
    let r = titled(&s, "Feature R");
    let parts: Vec<TaskId> = ["Part X", "Part Y", "Part Z", "Part X follow-up"]
        .iter()
        .map(|t| titled(&s, t))
        .collect();

    // Each part is on main as one commit of its own, "T-<n>: <title>", closing the task.
    let landed = git(
        &dir,
        &["rev-list", "--first-parent", &format!("{start}..HEAD")],
    );
    let landed: Vec<&str> = landed.lines().collect();
    assert_eq!(
        landed.len(),
        4,
        "one commit per part, and none for R: {landed:?}"
    );
    for part in &parts {
        let rec = s.task(*part).unwrap();
        let commit = rec.merged.as_ref().expect("landed");
        assert!(
            landed.contains(&commit.0.as_str()),
            "{} is on main",
            rec.task.title
        );
        let parents = git(&dir, &["rev-list", "--parents", "-n", "1", &commit.0]);
        assert_eq!(parents.split(' ').count(), 2, "a squash, with one parent");
        let message = git(&dir, &["log", "-1", "--format=%B", &commit.0]);
        let c = code(&s, *part);
        assert!(
            message.starts_with(&format!("{c}: {}\n", rec.task.title)),
            "{message}"
        );
        assert!(message.contains(&format!("Closes {c}")), "{message}");
    }
    for f in ["x.txt", "y.txt", "z.txt", "x2.txt"] {
        assert!(dir.join(f).exists(), "{f} is on main");
    }
    assert_eq!(
        std::fs::read_to_string(dir.join("z.txt")).unwrap(),
        "Z, polished\n"
    );

    // X's landing, accepted by Tech, not by the chief, is a merge into main: the after-merge
    // command is owed for it the moment it lands, before anything reaches the chief.
    let x_landed = seq_of(&w, parts[0], |e| matches!(e, TaskEvent::Merged { .. }))[0];
    let mut at_x = ProjectState::default();
    for e in w.log().iter().take_while(|e| e.seq.0 <= x_landed) {
        at_x.apply(e).unwrap();
    }
    assert_eq!(
        at_x.project()
            .unwrap()
            .after_merge
            .merged
            .as_ref()
            .map(|(c, _)| c.clone()),
        s.task(parts[0]).unwrap().merged.clone(),
        "a lead's accept that lands on main is the merge the after-merge command follows"
    );

    // R was sent back once, and closed only after X' landed; accepting it landed nothing.
    let rec = s.task(r).unwrap();
    assert_eq!(rec.send_backs, 1);
    assert!(matches!(rec.state, TaskState::Done(..)));
    let r_done = seq_of(&w, r, |e| matches!(e, TaskEvent::Merged { .. }));
    let follow_up = seq_of(&w, parts[3], |e| matches!(e, TaskEvent::Merged { .. }));
    assert_eq!(r_done.len(), 1);
    assert!(follow_up[0] < r_done[0], "R closes after X' lands");
    assert_eq!(
        rec.merged.as_ref().unwrap().0,
        follow_up_commit(&s, parts[3]),
        "R's close points at main as X' left it: nothing more landed"
    );
    let reports = rec
        .thread
        .iter()
        .filter(|e| matches!(e.said, x100_core::comment::Said::Report { .. }))
        .count();
    assert_eq!(reports, 2, "the thread shows both rounds of R's report");

    // Z, sent back after X and Y landed, took main in on its branch.
    let coder = agent(&s, "Coder");
    let z = parts[2];
    assert!(
        w.log().iter().any(|e| matches!(
            &e.event,
            ProjectEvent::BranchRefreshed { agent, from: x100_core::party::Party::Builder, .. }
                if *agent == coder
        )),
        "the worker's branch took main in when Z came back"
    );
    let z_branch = s
        .task_branches(z)
        .find(|b| b.worker == coder)
        .expect("Z's branch");
    for f in ["x.txt", "y.txt"] {
        assert_eq!(
            git(&dir, &["cat-file", "-t", &format!("{}:{f}", z_branch.name)]),
            "blob",
            "{f} is on Z's branch"
        );
    }
    // No lead branch: nothing named for Tech or the chief holds work.
    let heads = git(&dir, &["for-each-ref", "--format=%(refname)", "refs/x100"]);
    assert!(!heads.contains("refs/x100/settled/"), "{heads}");
    w.finish().await;
}

fn follow_up_commit(s: &ProjectState, task: TaskId) -> String {
    s.task(task).unwrap().merged.as_ref().unwrap().0.clone()
}

const GUARD: &str = r#"
[harness]
name = "fake-guard"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Ship it" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Runs the code.", effort = { min = "low", max = "high" }, budget = 10000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Ship it", ask = "Ship it.", attachments = [] } }, effort = "medium" } }, save = "r" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Tech ships it.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Ship it" }
steps = [
  { call = { create_worker = { role = "Coder", charter = "Writes code.", manager = false, max_concurrency = 1 } }, save = "c" },
  { call = { comment = { on = "{{input:Task}}", body = "Coder: {{c.agent}}" } } },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Add the list", ask = "Add list.txt.", attachments = [] } }, effort = "low" } }, save = "a" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Coder adds the list.", done = 20 } } } },
]

# Once the list has landed, the second task goes out, so its branch starts from main with it.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "The list is added." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Change the list", ask = "@ASK@", attachments = [] } }, effort = "low" } }, save = "b" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Coder changes the list.", done = 40 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "The list is changed." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Add the list" }
steps = [
  { write = "list.txt", content = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The list is added." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Change the list" }
steps = [
  { write = "list.txt", content = "@LIST@" },
  { write = "other.txt", content = "other\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The list is changed." } } },
]

# A turn that had nothing to do is nudged, and its agent waits on its inbox again.
[[turn]]
when = { input_contains = "neither reported nor waited on" }
repeat = true
steps = [
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Waiting on the team.", done = 50 } } } },
]

[[turn]]
repeat = true
steps = [{ text = "Nothing for me here." }]
"#;

/// A later task drops eight of the ten lines the first task landed: T-137's shape.
fn dropping() -> String {
    GUARD
        .replace("@ASK@", "Tidy the list.")
        .replace("@LIST@", "one\\ntwo\\n")
}

/// A later task rewrites every line the first task landed, and keeps their count.
fn editing() -> String {
    GUARD.replace("@ASK@", "Shout the list.").replace(
        "@LIST@",
        "ONE\\nTWO\\nTHREE\\nFOUR\\nFIVE\\nSIX\\nSEVEN\\nEIGHT\\nNINE\\nTEN\\n",
    )
}

fn held_landing(s: &ProjectState, task: TaskId) -> Option<ActionId> {
    s.held_actions()
        .find(|a| a.action.request == Request::Merge { task })
        .map(|a| a.action.id)
}

/// Runs the guard script until the second task's landing is held, and returns the world, the
/// first task, the second and the held landing.
async fn held_drop() -> (World, TaskId, TaskId, ActionId) {
    let script = dropping();
    let w = World::new(Setup::new(&script)).await;
    w.send("Ship it").await;
    w.until("the change's landing is held", |s| {
        s.tasks()
            .find(|t| t.task.title == "Change the list")
            .is_some_and(|t| held_landing(s, t.task.id).is_some())
    })
    .await;
    let s = w.state();
    let (a, b) = (titled(&s, "Add the list"), titled(&s, "Change the list"));
    let action = held_landing(&s, b).unwrap();
    (w, a, b, action)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_landing_that_drops_an_earlier_tasks_lines_is_held_naming_it_and_lands_on_approve() {
    let (w, a, b, action) = held_drop().await;
    let s = w.state();
    let why = &s
        .action(action)
        .unwrap()
        .classification
        .as_ref()
        .unwrap()
        .why;
    let landed: String = s.task(a).unwrap().merged.as_ref().unwrap().0[..8].to_owned();
    assert!(
        why.contains(&format!(
            "{} (Add the list), landed in {landed}",
            code(&s, a)
        )),
        "{why}"
    );
    assert!(why.contains("8 lines"), "{why}");
    assert!(why.contains("list.txt:3: three"), "{why}");
    let dir = w.project_dir();
    let before = git(&dir, &["rev-parse", "HEAD"]);
    w.orch
        .decide(w.project, action, Decision::Approved)
        .await
        .unwrap();
    let s = w.state();
    assert!(matches!(s.task(b).unwrap().state, TaskState::Done(..)));
    assert_ne!(git(&dir, &["rev-parse", "HEAD"]), before, "it landed");
    assert_eq!(
        std::fs::read_to_string(dir.join("list.txt")).unwrap(),
        "one\ntwo\n"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_landing_held_by_the_guard_and_sent_back_lands_nothing() {
    let (w, _a, b, _action) = held_drop().await;
    let dir = w.project_dir();
    let before = git(&dir, &["rev-parse", "HEAD"]);
    w.orch
        .send_back(w.project, b, "Keep the list.".into())
        .await
        .unwrap();
    let s = w.state();
    assert_eq!(
        s.task(b).unwrap().state.review(),
        Some(ReviewState::ChangesRequested(ChangesBy::Builder)),
        "the builder's send back requests changes; it stays In review"
    );
    assert_eq!(git(&dir, &["rev-parse", "HEAD"]), before, "nothing landed");
    assert_eq!(
        std::fs::read_to_string(dir.join("list.txt"))
            .unwrap()
            .lines()
            .count(),
        10
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_that_edits_lines_an_earlier_task_landed_lands_without_a_hold() {
    let script = editing();
    let w = World::new(Setup::new(&script)).await;
    w.send("Ship it").await;
    w.until("the change lands", |s| done(s, "Change the list"))
        .await;
    let s = w.state();
    let b = titled(&s, "Change the list");
    assert!(
        !w.log().iter().any(|e| matches!(
            &e.event,
            ProjectEvent::Action {
                event: x100_core::action::ActionEvent::Held,
                ..
            }
        )),
        "nothing was held"
    );
    assert!(s.task(b).unwrap().merged.is_some());
    assert_eq!(
        std::fs::read_to_string(w.project_dir().join("list.txt")).unwrap(),
        "ONE\nTWO\nTHREE\nFOUR\nFIVE\nSIX\nSEVEN\nEIGHT\nNINE\nTEN\n"
    );
    w.finish().await;
}

const CONFLICT: &str = r#"
[harness]
name = "fake-conflict"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Ship both" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Runs the code.", effort = { min = "low", max = "high" }, budget = 10000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Ship both", ask = "Ship both.", attachments = [] } }, effort = "medium" } }, save = "r" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Tech ships both.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Ship both" }
steps = [
  { call = { create_worker = { role = "Coder", charter = "Writes code.", manager = false, max_concurrency = 2 } }, save = "c" },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "First colour", ask = "Red.", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { to = { child = "{{c.agent}}" }, task = { new = { title = "Second colour", ask = "Blue.", attachments = [] } }, effort = "low" } }, save = "b" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Coder picks colours.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Colour picked." }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: First colour" }
steps = [
  { write = "colour.txt", content = "red\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Colour picked." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n", input_contains = "A task for you: Second colour" }
steps = [
  { sleep_ms = 1500 },
  { write = "colour.txt", content = "blue\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Colour picked." } } },
]

# A turn that had nothing to do is nudged, and its agent waits on its inbox again.
[[turn]]
when = { input_contains = "neither reported nor waited on" }
repeat = true
steps = [
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Waiting on the team.", done = 50 } } } },
]

[[turn]]
repeat = true
steps = [{ text = "Nothing for me here." }]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_landing_that_conflicts_with_main_goes_back_to_its_assignee() {
    let mut setup = Setup::new(CONFLICT);
    setup.serial = false;
    let w = World::new(setup).await;
    w.send("Ship both").await;
    w.until("the second colour's landing fails", |s| {
        s.tasks()
            .find(|t| t.task.title == "Second colour")
            .is_some_and(|t| t.returns > 0)
    })
    .await;
    let s = w.state();
    assert!(done(&s, "First colour"));
    let second = s.task(titled(&s, "Second colour")).unwrap();
    assert_eq!(second.state.worked_by(), Some(agent(&s, "Coder")));
    assert_eq!(
        second.state.review(),
        Some(ReviewState::ChangesRequested(ChangesBy::Conflict)),
        "x100 requests changes for the conflict; it stays In review"
    );
    assert!(
        second
            .conflict
            .as_deref()
            .is_some_and(|c| c.contains("colour.txt")),
        "{:?}",
        second.conflict
    );
    assert_eq!(
        std::fs::read_to_string(w.project_dir().join("colour.txt")).unwrap(),
        "red\n"
    );
    assert!(
        second.merge.is_none()
            || s.merge_of(second.task.id).map(|v| v.stage()) != Some(MergeStage::Landing)
    );
    w.finish().await;
}
