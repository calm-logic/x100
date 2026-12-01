//! An agent's build output (ADD-29): measured after each of its turns, named in its next turn's
//! input once past the daemon's cap, and removed by the daemon when the disk runs low, but only
//! for agents that are idle, and only a cargo target directory.
//!
//! The fake harness builds by writing what cargo writes into its worktree: a `target` with a
//! `CACHEDIR.TAG` that cargo made, and a library as large as it is told.

mod common;

use common::*;
use x100_core::capacity::{ByteCount, Room};
use x100_core::comment::Target;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::AgentId;
use x100_core::settings::DaemonSettings;
use x100_core::task::TaskState;

const TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\\n# This file is a cache directory tag created by cargo.\\n";

/// A turn that builds `kib` KiB into the worktree's `target`, leaves a non-cargo `target` (a Java
/// project's) and a source file beside it, and reports the task. A project ignores its `target`
/// in git, as a cargo project does, unless `tracked`: then the build's output is committed with
/// the rest of the worktree.
fn builds(role: &str, kib: usize, tracked: bool) -> String {
    let ignore = if tracked {
        String::new()
    } else {
        r#"  { write = ".gitignore", content = "/target/\n" },
"#
        .to_owned()
    };
    format!(
        r#"
[[turn]]
when = {{ start_pack_contains = "ROLE: {role}\n", input_contains = "Task: " }}
steps = [
{ignore}  {{ write = "target/CACHEDIR.TAG", content = "{TAG}" }},
  {{ write = "target/debug/.fingerprint/mark", content = "m" }},
  {{ write = "target/debug/deps/libwork.rlib", content = "{big}" }},
  {{ write = "java/target/classes/A.class", content = "{big}" }},
  {{ write = "src/main.rs", content = "fn main() {{}}" }},
  {{ call = {{ report = {{ task = "{{{{input:Task}}}}", outcome = "completed", summary = "Built." }} }} }},
]
"#,
        big = "x".repeat(kib * 1024)
    )
}

const CHIEF: &str = r#"
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Start: " }
steps = [
  { call = { form_team = { leads = [
      { role = "Alpha", charter = "Builds.", effort = { min = "low", max = "high" }, budget = 1000000 },
      { role = "Beta", charter = "Builds.", effort = { min = "low", max = "high" }, budget = 1000000 },
  ] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Alpha}}" }, task = { new = { title = "alpha-work", ask = "Build.", attachments = [] } }, effort = "low" } }, save = "a" },
  { call = { wait = { on = { report = "{{a.task}}" }, task = "{{input:Current task}}", progress = { note = "Alpha builds.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Report on: " }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { delegate = { to = { child = "{{team.Beta}}" }, task = { new = { title = "beta-work", ask = "Build.", attachments = [] } }, effort = "low" } }, save = "b" },
  { call = { wait = { on = { report = "{{b.task}}" }, task = "{{input:Current task}}", progress = { note = "Beta builds.", done = 50 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Report on: " }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Both built." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n" }
repeat = true
steps = [{ text = "Noted." }]
"#;

/// A turn that builds again when asked to, after its work has merged and its build output been
/// taken from its worktree.
fn rebuilds(role: &str, kib: usize) -> String {
    format!(
        r#"
[[turn]]
when = {{ start_pack_contains = "ROLE: {role}\n", input_contains = "build again" }}
repeat = true
steps = [
  {{ write = "target/CACHEDIR.TAG", content = "{TAG}" }},
  {{ write = "target/debug/.fingerprint/mark", content = "m" }},
  {{ write = "target/debug/deps/libwork.rlib", content = "{big}" }},
  {{ text = "Built again." }},
]
"#,
        big = "x".repeat(kib * 1024)
    )
}

/// What each of the two leads does besides building: Alpha stalls mid-turn when told to, so its
/// driver is busy; either writes the input of a turn that asks what it was told to a file, and
/// otherwise rests.
fn script(alpha_kib: usize, beta_kib: usize, tracked: bool) -> String {
    format!(
        r#"
[harness]
name = "fake-builder"

[[model]]
model = "builder"
context_window = 200000
efforts = ["low", "medium", "high"]
price = {{ input = 1.0, output = 5.0 }}

[[turn]]
when = {{ start_pack_contains = "ROLE: Alpha\n", input_contains = "please stall" }}
steps = [{{ text = "Building." }}, {{ stall = true }}]

[[turn]]
when = {{ input_contains = "what you were told" }}
repeat = true
steps = [{{ write = "told.txt", content = "{{{{input}}}}" }}, {{ text = "Noted." }}]
{rebuild_alpha}{rebuild_beta}{alpha}{beta}
[[turn]]
when = {{ start_pack_contains = "ROLE: Alpha\n" }}
repeat = true
steps = [{{ text = "Resting." }}]

[[turn]]
when = {{ start_pack_contains = "ROLE: Beta\n" }}
repeat = true
steps = [{{ text = "Resting." }}]
{CHIEF}"#,
        rebuild_alpha = rebuilds("Alpha", alpha_kib),
        rebuild_beta = rebuilds("Beta", beta_kib),
        alpha = builds("Alpha", alpha_kib, tracked),
        beta = builds("Beta", beta_kib, tracked)
    )
}

async fn world(cap: ByteCount, alpha_kib: usize, beta_kib: usize) -> World {
    world_of(cap, alpha_kib, beta_kib, true).await
}

/// A project that ignores `target` in git, as a cargo project does: a merge of an agent's work
/// takes its `target` away, so a build after the merge is the output left to remove.
async fn world_ignoring(cap: ByteCount, alpha_kib: usize, beta_kib: usize) -> World {
    world_of(cap, alpha_kib, beta_kib, false).await
}

async fn world_of(cap: ByteCount, alpha_kib: usize, beta_kib: usize, tracked: bool) -> World {
    let script = script(alpha_kib, beta_kib, tracked);
    let mut setup = Setup::new(&script);
    setup.settings = DaemonSettings {
        build_output_cap: cap,
        ..setup.settings
    };
    World::new(setup).await
}

/// The worktree an agent builds in: the one for its task (`<agent>-<task>`), or its own.
fn worktree(w: &World, agent: AgentId) -> std::path::PathBuf {
    let base = w.project_dir().join(".x100").join("worktrees");
    let own = agent.to_string();
    let mut found: Vec<_> = std::fs::read_dir(&base)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            name.strip_prefix(&own).is_some_and(|r| r.starts_with('-'))
        })
        .collect();
    found.sort();
    found.pop().unwrap_or_else(|| base.join(own))
}

fn measured(s: &ProjectState, agent: AgentId) -> Option<ByteCount> {
    s.agent(agent)
        .and_then(|a| a.build_output.as_ref())
        .map(|o| o.total())
}

/// Both leads built and reported, and both figures are in the log.
async fn both_built(w: &World) -> (AgentId, AgentId) {
    w.send("Start: build").await;
    let (alpha, beta) = loop {
        let s = w.state();
        let find = |role: &str| s.agents().find(|a| a.role == role).map(|a| a.id);
        if let (Some(a), Some(b)) = (find("Alpha"), find("Beta")) {
            break (a, b);
        }
        w.until("the team is formed", |s| {
            s.agents().any(|a| a.role == "Beta")
        })
        .await;
    };
    w.until("both leads built and the chief finished", |s| {
        measured(s, alpha).is_some()
            && measured(s, beta).is_some()
            && s.tasks()
                .filter(|t| t.task.title == "alpha-work" || t.task.title == "beta-work")
                .all(|t| matches!(t.state, TaskState::Done(..)))
    })
    .await;
    w.settle().await;
    (alpha, beta)
}

fn removals(w: &World) -> Vec<(AgentId, std::path::PathBuf, ByteCount)> {
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::BuildOutputRemoved { agent, path, bytes } => Some((agent, path, bytes)),
            _ => None,
        })
        .collect()
}

fn short_of_disk(w: &World) {
    // 10 GB free: under the 50 GB floor and the 20 GB margin above it.
    *w.room.lock().unwrap() = Some(Room {
        memory_free: ByteCount::gib(32),
        memory_total: ByteCount::gib(64),
        disk_free: ByteCount::gib(10),
        disk_total: ByteCount::gib(1000),
    });
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_end_measures_the_build_output_and_the_next_turn_past_the_cap_names_it() {
    let w = world(ByteCount(64 * 1024), 256, 4).await;
    let (alpha, beta) = both_built(&w).await;
    let s = w.state();

    // Alpha's `target` is a fact in its record: the cargo target, not the Java one beside it.
    let out = s.agent(alpha).unwrap().build_output.clone().unwrap();
    let target = worktree(&w, alpha).join("target");
    assert_eq!(
        out.dirs.iter().map(|d| d.path.clone()).collect::<Vec<_>>(),
        vec![target.clone()]
    );
    assert!(out.total().0 >= 256 * 1024, "{out:?}");
    assert!(out.total().0 < 320 * 1024, "only the cargo target: {out:?}");
    assert!(!out.partial);

    // Beta is under the cap, so a turn to it carries no note. Alpha's would.
    let task = |title: &str| s.tasks().find(|t| t.task.title == title).unwrap().task.id;
    w.orch
        .comment(
            w.project,
            Target::Task(task("beta-work")),
            "Tell me what you were told.".into(),
            None,
            None,
        )
        .await
        .unwrap();
    w.settle().await;
    let told = std::fs::read_to_string(worktree(&w, beta).join("told.txt")).unwrap();
    assert!(told.contains("Tell me what you were told."), "{told}");
    assert!(!told.contains("cargo clean"), "{told}");

    // Over the cap: the same kind of turn names each directory and what to do.
    w.orch
        .comment(
            w.project,
            Target::Task(task("alpha-work")),
            "Tell me what you were told.".into(),
            None,
            None,
        )
        .await
        .unwrap();
    w.settle().await;
    let said = std::fs::read_to_string(worktree(&w, alpha).join("told.txt")).unwrap();
    assert!(said.contains("Tell me what you were told."), "{said}");
    assert!(said.contains("cargo clean"), "{said}");
    assert!(said.contains(&target.display().to_string()), "{said}");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn low_disk_removes_only_the_cargo_target_of_an_agent_that_is_idle() {
    // Alpha is the larger, so it is the first the daemon would take: it is mid-turn, and stays.
    let w = world_ignoring(ByteCount::gib(30), 64, 32).await;
    let (alpha, beta) = both_built(&w).await;
    let s = w.state();
    // Their merges took each worktree's ignored `target`: both build again, as the next task
    // would, and are idle when they are done.
    for title in ["alpha-work", "beta-work"] {
        let task = s.tasks().find(|t| t.task.title == title).unwrap().task.id;
        w.orch
            .comment(
                w.project,
                Target::Task(task),
                "build again".into(),
                None,
                None,
            )
            .await
            .unwrap();
    }
    w.until("both built again", |s| {
        [alpha, beta].iter().all(|a| {
            s.agent(*a)
                .and_then(|a| a.build_output.as_ref())
                .is_some_and(|o| o.dirs.iter().any(|d| d.path.exists()))
        })
    })
    .await;
    w.settle().await;
    let s = w.state();
    let alpha_task = s
        .tasks()
        .find(|t| t.task.title == "alpha-work")
        .unwrap()
        .task
        .id;
    assert!(measured(&s, alpha) > measured(&s, beta));
    w.orch
        .comment(
            w.project,
            Target::Task(alpha_task),
            "please stall".into(),
            None,
            None,
        )
        .await
        .unwrap();
    w.until("Alpha is mid-turn", |s| {
        s.agent(alpha).unwrap().state == x100_core::agent::AgentState::Working
    })
    .await;
    assert!(removals(&w).is_empty(), "the disk was not short yet");

    short_of_disk(&w);
    w.until("Beta's build output is removed", |s| {
        s.agent(beta)
            .unwrap()
            .build_output
            .as_ref()
            .is_some_and(|o| o.dirs.is_empty())
    })
    .await;

    // Beta's cargo target is gone, with a Log entry that says whose, where and how much.
    let beta_target = worktree(&w, beta).join("target");
    assert!(!beta_target.exists());
    let gone = removals(&w);
    assert!(gone.iter().all(|g| g.0 != alpha), "{gone:?}");
    let own: Vec<_> = gone.iter().filter(|g| g.0 == beta).collect();
    assert_eq!(own.len(), 1, "{gone:?}");
    assert_eq!(own[0].1, beta_target);
    assert!(own[0].2.0 >= 32 * 1024, "{:?}", own[0].2);
    let lines = w.log().into_iter().map(|e| e.event).collect::<Vec<_>>();
    assert!(
        lines
            .iter()
            .any(|e| matches!(e, ProjectEvent::BuildOutputRemoved { agent, .. } if *agent == beta))
    );
    // Nothing else of Beta's, and nothing of Alpha's, which is building.
    assert!(worktree(&w, beta).join("src/main.rs").exists());
    assert!(
        worktree(&w, beta)
            .join("java/target/classes/A.class")
            .exists(),
        "a target that is not cargo's is never removed"
    );
    assert!(
        worktree(&w, alpha)
            .join("target/debug/deps/libwork.rlib")
            .exists()
    );
    assert!(
        worktree(&w, alpha)
            .join("java/target/classes/A.class")
            .exists()
    );
    assert!(w.project_dir().join(".git").exists());
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_removed_while_the_disk_has_room() {
    let w = world(ByteCount::gib(30), 64, 32).await;
    let (alpha, beta) = both_built(&w).await;
    // 90 GB free is above the 50 GB floor and the 20 GB margin on it.
    *w.room.lock().unwrap() = Some(Room {
        memory_free: ByteCount::gib(32),
        memory_total: ByteCount::gib(64),
        disk_free: ByteCount::gib(90),
        disk_total: ByteCount::gib(1000),
    });
    w.settle().await;
    assert!(removals(&w).is_empty());
    assert!(worktree(&w, alpha).join("target/CACHEDIR.TAG").exists());
    assert!(worktree(&w, beta).join("target/CACHEDIR.TAG").exists());
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_target_git_tracks_is_left_alone_when_the_disk_is_short_and_the_log_says_why() {
    // Here the build's output is committed with the worktree, as a project that does not ignore
    // `target` would: the files are source as far as git is concerned.
    let w = world_of(ByteCount::gib(30), 64, 32, true).await;
    let (_, beta) = both_built(&w).await;
    short_of_disk(&w);
    let kept = |w: &World| {
        w.log()
            .into_iter()
            .filter_map(|e| match e.event {
                ProjectEvent::BuildOutputKept { agent, path, why } if agent == beta => {
                    Some((path, why))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let target = worktree(&w, beta).join("target");
    for _ in 0..100 {
        if !kept(&w).is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    // A few more passes of the cleanup: still said once, and still there.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert_eq!(
        kept(&w),
        vec![(target.clone(), "git tracks files in it".to_owned())]
    );
    assert!(target.join("CACHEDIR.TAG").exists());
    assert!(target.join("debug/deps/libwork.rlib").exists());
    assert!(
        removals(&w).iter().all(|r| r.0 != beta),
        "{:?}",
        removals(&w)
    );
    w.finish().await;
}
