use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use x100_core::event::ProjectEvent;
use x100_core::git::CommitId;
use x100_core::id::RunId;
use x100_core::party::Actor;
use x100_core::run::Lease;
use x100_core::task::{Progress, TaskEvent};
use x100_core::testing::{Fernleaf, fernleaf};
use x100_core::thread::{InputKind, ItemBody, NewThreadItem, ThreadKey};
use x100_core::time::{Clock, FakeClock};

use super::*;

fn store_of(f: &Fernleaf) -> (tempfile::TempDir, ProjectStore) {
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeClock::new(f.log[0].at);
    let clock: Arc<dyn Clock> = Arc::new(fake.clone());
    let store = ProjectStore::open(dir.path(), clock).unwrap();
    for e in &f.log {
        fake.set(e.at).unwrap();
        store.log.append(e.by, e.event.clone()).unwrap();
    }
    (dir, store)
}

fn million(_f: &Fernleaf, task: Option<TaskId>) -> Pack {
    Pack {
        why: LeaseStart::Wake,
        workspace: String::new(),
        window_tokens: 1_000_000,
        share_percent: 50,
        connection_model: None,
        allowed_models: String::new(),
        cap: None,
        task,
    }
}

fn said(f: &Fernleaf, i: usize, text: String) -> NewThreadItem {
    NewThreadItem::for_run(
        &ThreadKey::run(f.backend, f.backend_lease.run),
        f.backend_lease,
        f.backend_lease.run,
        format!("said-{i}"),
        f.log.last().unwrap().at,
        ItemBody::Text { text },
    )
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=x100 test",
            "-c",
            "user.email=test@x100.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn commit_file(dir: &Path, path: &str, text: &str) {
    let file = dir.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
    git(dir, &["add", path]);
    git(dir, &["commit", "-q", "-m", path]);
}

#[test]
fn a_pack_carries_no_diff_of_a_merged_change_and_names_main_where_its_work_lands() {
    let f = fernleaf();
    let (_store_dir, store) = store_of(&f);
    let repo = tempfile::tempdir().unwrap();
    let project = repo.path();
    let g = Git::new(project);
    git(project, &["init", "-q", "-b", "main"]);
    commit_file(project, "README.md", "fernleaf\n");
    let run = store
        .log
        .with_state(|s| s.task_run(f.backend, f.api).map(|r| r.run.id))
        .expect("the backend's run on the api");
    let worktree = g.run_worktree_path(f.backend, run);
    git(
        project,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            &branches::run_branch(f.backend, run),
            worktree.to_str().unwrap(),
        ],
    );
    let base = git(&worktree, &["rev-parse", "HEAD"]).trim().to_owned();
    commit_file(&worktree, "src/api.rs", "pub fn api() {}\n");
    let unrelated = "// a line of somebody else's change\n".repeat(8_000);
    commit_file(project, "src/unrelated.rs", &unrelated);
    git(&worktree, &["merge", "-q", "--no-edit", "main"]);
    store
        .log
        .append(
            Actor::Daemon,
            ProjectEvent::BranchRefreshed {
                agent: f.backend,
                from: Party::Builder,
                commit: CommitId(base),
            },
        )
        .unwrap();

    let split = build_split(&store, None, Some(&g), f.backend, &million(&f, Some(f.api)));
    let full = split.full();
    assert!(!full.contains("unrelated"), "{}", split.initial);
    assert!(full.len() < 100_000, "{}", full.len());
    let into = "main";
    let line = format!(
        "Your work on it lands on `{into}` as one commit when accepted. In your working directory, \
         `git diff --stat {into}...HEAD` lists what you changed and \
         `git diff {into}...HEAD -- <path>` shows one file."
    );
    assert!(split.initial.contains(&line), "{}", split.initial);
    let named = git(&worktree, &["diff", "--stat", &format!("{into}...HEAD")]);
    assert!(named.contains("src/api.rs"), "{named}");
    assert!(!named.contains("unrelated"), "{named}");
}

#[test]
fn a_task_that_merges_into_main_names_no_branch() {
    let f = fernleaf();
    let (_store_dir, store) = store_of(&f);
    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "-q", "-b", "main"]);
    commit_file(repo.path(), "README.md", "fernleaf\n");
    let split = build_split(
        &store,
        None,
        Some(&Git::new(repo.path())),
        f.lead,
        &million(&f, Some(f.brief)),
    );
    assert!(split.initial.contains(&format!("Task: {}", f.brief)));
    assert!(!split.initial.contains("lands on `"), "{}", split.initial);
}

#[test]
fn the_transcript_tail_stays_within_its_cap_on_a_million_token_window() {
    let f = fernleaf();
    let (_store_dir, store) = store_of(&f);
    let mut first_pos = None;
    let mut thread = None;
    for i in 0..2_000 {
        let text = format!("tail entry {i:04} {}", "z".repeat(480));
        let (_, item) = store.threads.upsert(said(&f, i, text)).unwrap();
        first_pos.get_or_insert(item.position.0);
        thread.get_or_insert(item.thread);
    }
    let thread = thread.unwrap();
    let first_pos = first_pos.unwrap();
    let split = build_split(&store, None, None, f.backend, &million(&f, None));
    const HEADING: &str = "YOUR TRANSCRIPT, LATEST LAST:\n";
    let at = split.initial.find(HEADING).expect("a transcript section");
    let tail = &split.initial[at + HEADING.len()..];
    assert!(tail.len() <= TAIL_CHARS, "{}", tail.len());
    assert!(tail.len() > TAIL_CHARS - 1_000, "{}", tail.len());
    let last = tail.lines().last().unwrap();
    let oldest = tail
        .lines()
        .next()
        .and_then(|l| l.strip_prefix("tail entry "))
        .and_then(|l| l[..4].parse::<u64>().ok())
        .expect("the tail starts with an entry");
    assert_eq!(
        last,
        format!(
            "[earlier entries: read them with `thread`, thread = {thread}, before = {}]",
            first_pos + oldest
        )
    );
    assert!(tail.contains("tail entry 1999 "));
}

#[test]
fn a_million_token_models_pack_is_at_most_its_cap() {
    let f = fernleaf();
    let (_store_dir, store) = store_of(&f);
    for i in 0..2_000 {
        let text = format!("tail entry {i:04} {}", "z".repeat(480));
        store.threads.upsert(said(&f, i, text)).unwrap();
    }
    let split = build_split(&store, None, None, f.backend, &million(&f, Some(f.api)));
    let sent = split.system.len() + split.initial.len();
    assert!(sent <= PACK_CHARS, "{sent}");
    assert!(split.initial.contains("YOUR TRANSCRIPT, LATEST LAST"));

    let note = format!("{} NOTE-END", "n".repeat(300_000));
    store
        .log
        .append(
            Actor::Agent(f.backend),
            ProjectEvent::Task {
                task: f.api,
                event: TaskEvent::ProgressNoted(Progress { note, done: None }),
            },
        )
        .unwrap();
    let split = build_split(&store, None, None, f.backend, &million(&f, Some(f.api)));
    let sent = split.system.len() + split.initial.len();
    assert!(sent <= PACK_CHARS, "{sent}");
    assert!(
        split
            .initial
            .ends_with("\n[cut: this start pack is over its budget]\n")
    );
    assert!(!split.initial.contains("NOTE-END"));
}

#[test]
fn a_transcript_of_a_start_pack_alone_has_no_tail() {
    let f = fernleaf();
    let (_store_dir, store) = store_of(&f);
    let pack = NewThreadItem::for_run(
        &ThreadKey::run(f.backend, f.backend_lease.run),
        f.backend_lease,
        f.backend_lease.run,
        "start-pack",
        f.log.last().unwrap().at,
        ItemBody::Input {
            kind: InputKind::StartPack,
            text: "the pack".into(),
            inbox: Vec::new(),
        },
    );
    store.threads.upsert(pack).unwrap();
    let split = build_split(&store, None, None, f.backend, &million(&f, None));
    assert!(
        !split.initial.contains("YOUR TRANSCRIPT"),
        "{}",
        split.initial
    );
}

#[test]
fn other_open_tasks_are_a_line_each_with_the_note_cut() {
    let f = fernleaf();
    let mut state = ProjectState::fold(&f.log).unwrap();
    let mut push = |by: Actor, event: ProjectEvent| {
        let seq = x100_core::event::Seq(state.seq().unwrap().0 + 1);
        let at = f.log.last().unwrap().at;
        state
            .apply(&x100_core::event::Envelope { seq, at, by, event })
            .unwrap();
    };
    let note = format!("first line\n{} NOTE-END", "x".repeat(3_000));
    push(
        Actor::Agent(f.backend),
        ProjectEvent::Task {
            task: f.api,
            event: TaskEvent::ProgressNoted(Progress { note, done: None }),
        },
    );
    push(
        Actor::Agent(f.tech),
        ProjectEvent::TaskOpened {
            task: x100_core::task::Task {
                id: TaskId::from_u128(977),
                title: "Rate limits".into(),
                ask: "Add them.".into(),
                part: None,
                conversation: None,
                raised_by: Party::Agent(f.tech),
                attachments: vec![],
                parent: None,
                specs: vec![],
                codebases: vec![],
            },
            opening: x100_core::task::Opening::Delegated(x100_core::task::Assignment::new(
                Party::Agent(f.tech),
                f.backend,
                x100_core::effort::Effort::Low,
            )),
        },
    );
    push(
        Actor::Agent(f.backend),
        ProjectEvent::Task {
            task: TaskId::from_u128(977),
            event: TaskEvent::Started,
        },
    );
    let (busy, other) = (f.backend, f.api);
    let mut for_ = million(&f, None);
    for_.window_tokens = 200_000;
    let (_, init) = head_split(
        &state,
        busy,
        &for_,
        None,
        None,
        None,
        &history::History::default(),
    );
    const HEADING: &str = "\nYOUR OTHER OPEN TASKS (`task` with `read` gives one in full):\n";
    let at = init
        .find(HEADING)
        .expect("the section, with the read operation");
    let line = init[at + HEADING.len()..]
        .lines()
        .find(|l| l.starts_with(&format!("- {other}:")))
        .expect("the task's line");
    assert!(!line.contains("NOTE-END"), "{line}");
    assert!(
        line.contains(&format!(
            "(first line {}…)",
            "x".repeat(160 - "first line ".len())
        )),
        "{line}"
    );
    assert!(line.len() < 300, "{}", line.len());
}

#[test]
fn a_turns_input_has_an_absolute_cap() {
    assert_eq!(turn_budget(1_000_000, None), 60_000);
    assert_eq!(turn_budget(200_000, None), 60_000);
    assert_eq!(turn_budget(50_000, None), 50_000);
    assert_eq!(turn_budget(1_000_000, Some(30_000)), 30_000);
}

#[test]
fn the_earlier_entries_hint_names_the_thread_of_an_earlier_connection() {
    let f = fernleaf();
    let (_store_dir, store) = store_of(&f);
    let earlier = Lease::first(RunId::from_u128(77_001));
    let earlier_thread = ThreadKey::run(f.backend, earlier.run);
    for i in 0..3 {
        store
            .threads
            .upsert(NewThreadItem::for_run(
                &earlier_thread,
                earlier,
                earlier.run,
                format!("earlier-{i}"),
                f.log.last().unwrap().at,
                ItemBody::Text {
                    text: format!("earlier entry {i}"),
                },
            ))
            .unwrap();
    }
    for i in 0..TRANSCRIPT_ENTRIES as usize {
        store
            .threads
            .upsert(said(&f, i, format!("short {i}")))
            .unwrap();
    }
    let split = build_split(&store, None, None, f.backend, &million(&f, None));
    let last = split.initial.lines().last().unwrap_or_default().to_owned();
    assert_eq!(
        last,
        format!(
            "[earlier entries: read them with `thread`, thread = {earlier_thread}, before = 4]"
        ),
        "{}",
        split.initial
    );
}

#[test]
fn a_public_start_pack_omits_private_schedules_from_calls_and_the_transcript() {
    let mut f = fernleaf();
    let mut b = x100_core::testing::LogBuilder::after(f.log);
    let lead = b
        .state()
        .live_leases()
        .find(|d| d.run.agent == f.lead)
        .unwrap()
        .lease;
    b.turn(lead, 1000, |b| {
        b.lead_writes(lead, "All read.");
    });
    let task = b.open_delegated(
        Party::Builder,
        f.lead,
        "Reflect",
        "Look back.",
        x100_core::effort::Effort::High,
    );
    b.push(
        Actor::Builder,
        ProjectEvent::ReflectionStarted(x100_core::signal::Reflection {
            task,
            trigger: x100_core::signal::Trigger::Builder,
        }),
    );
    b.turn(lead, 1000, |b| {
        b.schedule(
            lead,
            x100_core::job::Schedule::Once {
                at: x100_core::time::Timestamp::from_millis(4_102_444_800_000),
            },
            x100_core::tool::JobRequest::Wake {
                agent: f.lead,
                note: "PRIVATE-ACTION".into(),
            },
        );
        b.report(lead, task, "Done.");
    });
    b.builder_says("Public next step?", None);
    f.log = b.finish();
    let (_dir, store) = store_of(&f);
    let row = NewThreadItem::for_run(
        &ThreadKey::run(f.lead, lead.run),
        lead,
        lead.run,
        "private",
        f.log.last().unwrap().at,
        ItemBody::Text {
            text: "PRIVATE-TRANSCRIPT".into(),
        },
    );
    store.threads.upsert(row).unwrap();
    assert!(
        history::history(&store, f.lead, f.site)
            .calls
            .iter()
            .any(|c| c.line(500, 500).contains("PRIVATE-ACTION"))
    );
    let initial = build_split(&store, None, None, f.lead, &million(&f, Some(f.site))).initial;
    let input = store.log.with_state(|s| {
        let waiting = s.agent(f.lead).unwrap().inbox.waiting().collect();
        let given = s.taken_at_a_start(f.lead, waiting);
        turn_input(s, f.lead, None, &given, &[])
    });
    assert!(!initial.contains("Public next step?"), "{initial}");
    assert!(input.contains("Public next step?"), "{input}");
    assert!(!input.contains("PRIVATE-ACTION"), "{input}");
    assert!(!input.contains("PRIVATE-TRANSCRIPT"), "{input}");
    assert!(!initial.contains("PRIVATE-ACTION"), "{initial}");
    assert!(!initial.contains("PRIVATE-TRANSCRIPT"), "{initial}");
}
