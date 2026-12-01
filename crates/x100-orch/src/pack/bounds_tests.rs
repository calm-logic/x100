//! How big a start pack and a turn get on a million-token window. Six of nine agents' first
//! prompts were over 200,000 characters, and models with a 200,000-token window refused them as
//! too long: a diff from where the task began counted everything the branch had merged since, the
//! transcript tail took whatever the budget left, and each other open task carried its whole note.

use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use x100_core::event::ProjectEvent;
use x100_core::git::CommitId;
use x100_core::party::Actor;
use x100_core::task::{Progress, TaskEvent};
use x100_core::testing::{Fernleaf, fernleaf};
use x100_core::time::{Clock, FakeClock};
use x100_core::transcript::Entry;

use super::*;

/// The fernleaf project in a store of its own, which the caller keeps alive with the directory.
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

/// A pack on a million-token window at half of it, the daemon's default share.
fn million(f: &Fernleaf, task: Option<TaskId>) -> Pack {
    Pack {
        why: StartReason::Wake,
        workspace: String::new(),
        window_tokens: 1_000_000,
        share_percent: 50,
        driver_model: None,
        allowed_drivers: String::new(),
        now: f.log.last().unwrap().at,
        cap: None,
        task,
    }
}

fn said(f: &Fernleaf, text: String) -> Entry {
    Entry {
        at: f.log.last().unwrap().at,
        driver: f.backend_driver,
        item: Item::Text { text },
    }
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

/// The backend worker's branch for its task has merged a 300,000-character change from main since
/// the task began. The pack names the branch its work merges into and the git commands that show
/// that work, and carries none of the change; the command it names lists the worker's file alone.
#[test]
fn a_pack_carries_no_diff_of_a_merged_change_and_names_the_branch_its_work_merges_into() {
    let f = fernleaf();
    let (_store_dir, store) = store_of(&f);
    let repo = tempfile::tempdir().unwrap();
    let project = repo.path();
    let g = Git::new(project);
    git(project, &["init", "-q", "-b", "main"]);
    commit_file(project, "README.md", "fernleaf\n");
    let worktree = g.task_worktree_path(f.backend, f.api);
    git(
        project,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            &branches::task_branch(f.backend, f.api),
            worktree.to_str().unwrap(),
        ],
    );
    let base = git(&worktree, &["rev-parse", "HEAD"]).trim().to_owned();
    commit_file(&worktree, "src/api.rs", "pub fn api() {}\n");
    let unrelated = "// a line of somebody else's change\n".repeat(8_000);
    commit_file(project, "src/unrelated.rs", &unrelated);
    // The delegator's branch has main's change too, as a refresh from main gives it.
    git(project, &["branch", &branches::branch(f.tech)]);
    git(&worktree, &["merge", "-q", "--no-edit", "main"]);
    store
        .log
        .append(
            Actor::Daemon,
            ProjectEvent::BranchRefreshed {
                agent: f.backend,
                from: Party::Agent(f.tech),
                commit: CommitId(base),
            },
        )
        .unwrap();

    let split = build_split(&store, Some(&g), f.backend, &million(&f, Some(f.api)));
    let full = split.full();
    assert!(!full.contains("unrelated"), "{}", split.initial);
    assert!(full.len() < 100_000, "{}", full.len());
    let into = branches::branch(f.tech);
    let line = format!(
        "Your work on it merges into `{into}` when accepted. In your working directory, \
         `git diff --stat {into}...HEAD` lists what you changed and \
         `git diff {into}...HEAD -- <path>` shows one file."
    );
    assert!(split.initial.contains(&line), "{}", split.initial);
    let named = git(&worktree, &["diff", "--stat", &format!("{into}...HEAD")]);
    assert!(named.contains("src/api.rs"), "{named}");
    assert!(!named.contains("unrelated"), "{named}");
}

/// A task the builder gave merges into the project's checkout, which the chief works in: no line.
#[test]
fn a_task_that_merges_into_main_names_no_branch() {
    let f = fernleaf();
    let (_store_dir, store) = store_of(&f);
    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "-q", "-b", "main"]);
    commit_file(repo.path(), "README.md", "fernleaf\n");
    let split = build_split(
        &store,
        Some(&Git::new(repo.path())),
        f.ceo,
        &million(&f, Some(f.brief)),
    );
    assert!(split.initial.contains(&format!("Task: {}", f.brief)));
    assert!(!split.initial.contains("merges into"), "{}", split.initial);
}

/// Two thousand entries of 500 characters each are a million characters, which the budget of a
/// million-token window would take whole. The tail keeps its cap, ends with the newest entry and
/// says how to read on back.
#[test]
fn the_transcript_tail_stays_within_its_cap_on_a_million_token_window() {
    let f = fernleaf();
    let (_store_dir, store) = store_of(&f);
    for i in 0..2_000 {
        let text = format!("tail entry {i:04} {}", "z".repeat(480));
        store.transcripts.append(f.backend, said(&f, text)).unwrap();
    }
    let split = build_split(&store, None, f.backend, &million(&f, None));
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
    // Entry `i` is at position `i + 1`.
    assert_eq!(
        last,
        format!(
            "[earlier entries: read them with `read_transcript`, before = {}]",
            oldest + 1
        )
    );
    assert!(tail.contains("tail entry 1999 "));
}

/// Half of a million-token window is two million characters. Whatever the task's note and the
/// transcript hold, the whole pack takes at most its cap, and a head over it is cut with a note.
#[test]
fn a_million_token_models_pack_is_at_most_its_cap() {
    let f = fernleaf();
    let (_store_dir, store) = store_of(&f);
    for i in 0..2_000 {
        let text = format!("tail entry {i:04} {}", "z".repeat(480));
        store.transcripts.append(f.backend, said(&f, text)).unwrap();
    }
    let split = build_split(&store, None, f.backend, &million(&f, Some(f.api)));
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
    let split = build_split(&store, None, f.backend, &million(&f, Some(f.api)));
    let sent = split.system.len() + split.initial.len();
    assert!(sent <= PACK_CHARS, "{sent}");
    assert!(
        split
            .initial
            .ends_with("\n[cut: this start pack is over its budget]\n")
    );
    assert!(!split.initial.contains("NOTE-END"));
}

/// A system prompt over the budget is cut with the same note, so nothing passes the cap.
#[test]
fn a_system_prompt_over_the_budget_is_cut_too() {
    let split = assemble("S".repeat(5_000), "h".repeat(100), &[], 1_000, |_| {
        String::new()
    });
    assert!(split.system.len() + split.initial.len() <= 1_000);
    assert!(
        split
            .system
            .ends_with("[cut: this start pack is over its budget]\n")
    );
}

/// A new driver's transcript holds the start pack it was given, which the tail never shows: no
/// section and no pointer to entries that are not there.
#[test]
fn a_transcript_of_a_start_pack_alone_has_no_tail() {
    let f = fernleaf();
    let (_store_dir, store) = store_of(&f);
    let pack = Entry {
        item: Item::StartPack {
            text: "the pack".into(),
        },
        ..said(&f, String::new())
    };
    store.transcripts.append(f.backend, pack).unwrap();
    let split = build_split(&store, None, f.backend, &million(&f, None));
    assert!(
        !split.initial.contains("YOUR TRANSCRIPT"),
        "{}",
        split.initial
    );
    assert_eq!(
        read_transcript(&store, f.backend, None, READ_ENTRIES).unwrap(),
        "[this is the start of your transcript]"
    );
}

/// Each other open task is one line, its note cut to 160 characters, and the section says which
/// tool reads one in full.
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
    // The backend worker holds the API task, and a second task reaches it after.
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
                raised_by: Party::Agent(f.tech),
                attachments: vec![],
                parent: None,
                serves: None,
                also_serves: vec![],
                spec_ids: vec![],
                codebases: vec![],
            },
            opening: x100_core::task::Opening::Delegated(x100_core::task::Assignment::new(
                Party::Agent(f.tech),
                f.backend,
                x100_core::effort::Effort::Low,
            )),
        },
    );
    let (busy, other) = (f.backend, f.api);
    let mut for_ = million(&f, None);
    for_.window_tokens = 200_000;
    let (_, init) = head_split(&state, busy, &for_, None, &history::History::default());
    const HEADING: &str = "\nYOUR OTHER OPEN TASKS (`read_task` gives one in full):\n";
    let at = init.find(HEADING).expect("the section, with read_task");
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

/// A quarter of a million-token window is a million characters; a turn gets no more than its cap
/// on any window, and less when a model refused a prompt as too long.
#[test]
fn a_turns_input_has_an_absolute_cap() {
    assert_eq!(turn_budget(1_000_000, None), 60_000);
    assert_eq!(turn_budget(200_000, None), 60_000);
    assert_eq!(turn_budget(50_000, None), 50_000);
    assert_eq!(turn_budget(1_000_000, Some(30_000)), 30_000);
}

/// `read_transcript` reads the caller's own transcript alone, pages back by position, and says
/// where the next page starts until it reaches the first entry.
#[test]
fn read_transcript_reads_only_the_callers_entries_and_pages_back() {
    let f = fernleaf();
    let (_store_dir, store) = store_of(&f);
    for i in 0..120 {
        store
            .transcripts
            .append(f.backend, said(&f, format!("backend entry {i:03}")))
            .unwrap();
        if i % 10 == 0 {
            let theirs = Entry {
                driver: f.takeover_driver,
                ..said(&f, format!("frontend entry {i:03}"))
            };
            store.transcripts.append(f.frontend, theirs).unwrap();
        }
    }
    let read = |before: Option<u64>, limit: usize| {
        let plan = crate::tools::MemoryPlan::ReadTranscript { before, limit };
        crate::recall::run(
            &store,
            Path::new("/nonexistent"),
            f.backend,
            &plan,
            f.log.last().unwrap().at,
        )
        .expect("it reads")
        .reply
    };

    let latest = read(None, 50);
    assert!(!latest.contains("frontend"), "{latest}");
    let lines: Vec<&str> = latest.lines().collect();
    assert_eq!(lines.len(), 51, "{latest}");
    // Entry `i` is at position `i + 1`: the latest page is positions 71 to 120.
    assert_eq!(lines[0], "#71 backend entry 070");
    assert_eq!(lines[49], "#120 backend entry 119");
    assert_eq!(
        lines[50],
        "[earlier entries: read them with `read_transcript`, before = 71]"
    );

    let back = read(Some(71), 50);
    assert_eq!(back.lines().next(), Some("#21 backend entry 020"));
    assert!(back.contains("#70 backend entry 069\n"));
    assert!(!back.contains("entry 070"), "{back}");
    assert!(back.ends_with("before = 21]"), "{back}");

    let first = read(Some(21), 50);
    assert_eq!(first.lines().next(), Some("#1 backend entry 000"));
    assert_eq!(first.lines().count(), 21);
    assert!(first.ends_with("[this is the start of your transcript]"));
    assert_eq!(
        read(Some(1), 50),
        "Nothing in your transcript comes before its first entry."
    );
}

/// A page of long entries stops at its character bound, keeping the newest, and names where the
/// next one starts.
#[test]
fn a_transcript_page_stays_within_its_bound() {
    let f = fernleaf();
    let (_store_dir, store) = store_of(&f);
    for i in 0..200 {
        let text = format!("long entry {i:03} {}", "w".repeat(1_000));
        store.transcripts.append(f.backend, said(&f, text)).unwrap();
    }
    let page = read_transcript(&store, f.backend, None, READ_ENTRIES_MAX).unwrap();
    assert!(page.len() <= TAIL_CHARS, "{}", page.len());
    assert!(page.contains("#200 long entry 199 "));
    let first: u64 = page
        .lines()
        .next()
        .and_then(|l| l.strip_prefix('#'))
        .and_then(|l| l.split(' ').next())
        .and_then(|n| n.parse().ok())
        .unwrap();
    assert!(first > 150, "{first}");
    assert!(page.ends_with(&format!("before = {first}]")), "{page}");
}
