//! The terminal protocol against what the real program wrote and sent when it started two
//! subagents with one description (`tests/fixtures/claude-2.1.333-subagents`), replayed in orders
//! the real run did not happen to have: a subagent's file late, its meta file late, its hooks
//! never heard, and two ids that disagree. No program runs, so these need nothing installed.

use std::path::{Path, PathBuf};

use serde_json::Value;
use x100_core::transcript::{Partial, SubEnd, SubEvent};

use super::protocol::{ClaudeTerminal, Setup};
use crate::harness::LoginPlace;
use crate::output::DriverOutput;
use crate::protocol::{Effects, HookCall, Input, Protocol};
use crate::terminal::Size;
use crate::terminal::pty::Screen;

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/claude-2.1.333-subagents"
);
/// Where the recording's program saw its login, which the driver reads under the temp directory.
const LINK: &str = "/home/x100/.claude";

const A: &str = "a246ed270c6b17e2b";
const B: &str = "a4d30a16eccd14c28";
const CALL_A: &str = "toolu_1_3";
const CALL_B: &str = "toolu_1_4";

struct Replay {
    claude: ClaudeTerminal,
    login: tempfile::TempDir,
    hooks: Vec<(String, Value)>,
    out: Vec<DriverOutput>,
}

fn setup(login: &Path) -> Setup {
    Setup {
        version: "2.1.333".into(),
        warnings: Vec::new(),
        session: "596d9f87-99f9-48ce-9795-183830d75f3f".into(),
        initial_context: String::new(),
        price: crate::claude::models()[3].levels[0].1,
        window: 1_000_000,
        status: login.join("status.json"),
        login: (LoginPlace::same(login), PathBuf::from(LINK)),
    }
}

impl Replay {
    fn new() -> Self {
        let login = tempfile::tempdir().unwrap();
        let mut claude = ClaudeTerminal::new(setup(login.path()), Screen::blank(Size::default()));
        let mut fx = Effects::default();
        claude
            .input(Input::Turn("Spawn two helpers.".into()), &mut fx)
            .unwrap();
        let hooks = std::fs::read_to_string(format!("{FIXTURE}/hooks.jsonl"))
            .unwrap()
            .lines()
            .map(|l| {
                let v: Value = serde_json::from_str(l).unwrap();
                (v["event"].as_str().unwrap().to_owned(), v["body"].clone())
            })
            .collect();
        Self {
            claude,
            login,
            hooks,
            out: Vec::new(),
        }
    }

    fn session_dir(&self) -> PathBuf {
        self.login.path().join("projects/-work")
    }

    /// Copies a recorded file in, as Claude Code writes it, unless `edit` changes its text.
    fn put(&self, rel: &str, edit: impl FnOnce(String) -> String) {
        let from = Path::new(FIXTURE)
            .join("home/.claude/projects/-work")
            .join(rel);
        let to = self.session_dir().join(rel);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(to, edit(std::fs::read_to_string(from).unwrap())).unwrap();
    }

    fn put_whole(&self, rel: &str) {
        self.put(rel, |t| t);
    }

    fn session(&self) -> String {
        "596d9f87-99f9-48ce-9795-183830d75f3f".into()
    }

    fn child_file(&self, id: &str, ext: &str) -> String {
        format!("{}/subagents/agent-{id}.{ext}", self.session())
    }

    /// Delivers the first recorded hook that is `event` of `who`, a tool call id or an agent id.
    fn hook(&mut self, event: &str, who: &str) {
        let at = self
            .hooks
            .iter()
            .position(|(e, b)| e == event && (b["tool_use_id"] == who || b["agent_id"] == who))
            .unwrap_or_else(|| panic!("no recorded {event} of {who}"));
        let (event, body) = self.hooks.remove(at);
        let mut fx = Effects::default();
        self.claude.hook(
            HookCall {
                event,
                body,
                reply: None,
            },
            &mut fx,
        );
        self.out.extend(fx.emit);
    }

    /// The program's own `Stop` of the turn.
    fn stop(&mut self) {
        let at = self.hooks.iter().position(|(e, _)| e == "Stop").unwrap();
        let (event, body) = self.hooks.remove(at);
        let mut fx = Effects::default();
        self.claude.hook(
            HookCall {
                event,
                body,
                reply: None,
            },
            &mut fx,
        );
        self.out.extend(fx.emit);
    }

    /// Time passes: the subagents' files are read this many times.
    fn polls(&mut self, n: u32) {
        for _ in 0..n {
            let mut fx = Effects::default();
            self.claude.wake(&mut fx);
            self.out.extend(fx.emit);
        }
    }

    /// What was said under one spawning call, whatever its parent key.
    fn under(&self, key: &str) -> Vec<&DriverOutput> {
        self.out
            .iter()
            .filter_map(|o| match o {
                DriverOutput::Placed {
                    parent: Some(p),
                    output,
                    ..
                } if p == key => Some(&**output),
                _ => None,
            })
            .collect()
    }

    fn lifecycle(&self, key: &str) -> Vec<&SubEvent> {
        self.out
            .iter()
            .filter_map(|o| match o {
                DriverOutput::Placed {
                    parent: None,
                    output,
                    ..
                } => match &**output {
                    DriverOutput::Subagent { call, event } if call == key => Some(event),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    fn texts(&self, key: &str) -> Vec<String> {
        self.under(key)
            .into_iter()
            .filter_map(|o| match o {
                DriverOutput::Text(t) => Some(t.clone()),
                _ => None,
            })
            .collect()
    }

    fn turn_ends(&self) -> usize {
        self.out
            .iter()
            .filter(|o| matches!(o, DriverOutput::TurnEnded(_)))
            .count()
    }

    fn failures(&self) -> usize {
        self.out
            .iter()
            .filter(|o| matches!(o, DriverOutput::Failed(_)))
            .count()
    }
}

/// The rows of the driver's own file up to the message its turn ends with, and the rest, which
/// Claude Code wrote later, when each subagent reported back.
fn parent_rows() -> (String, String) {
    let text = std::fs::read_to_string(format!(
        "{FIXTURE}/home/.claude/projects/-work/596d9f87-99f9-48ce-9795-183830d75f3f.jsonl"
    ))
    .unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let end = lines
        .iter()
        .position(|l| l.contains("\"text\":\"Both done.\""))
        .unwrap()
        + 1;
    (
        format!("{}\n", lines[..end].join("\n")),
        format!("{}\n", lines[end..].join("\n")),
    )
}

/// The spawn: both calls are made, and the driver's own file holds what it had written by the end
/// of the turn.
fn spawn(r: &mut Replay) {
    let dir = r.session_dir();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{}.jsonl", r.session())), parent_rows().0).unwrap();
    r.hook("PreToolUse", CALL_A);
    r.hook("PreToolUse", CALL_B);
}

/// What Claude Code wrote to the driver's file after the turn ended.
fn after_the_turn(r: &Replay) {
    use std::io::Write;
    let path = r.session_dir().join(format!("{}.jsonl", r.session()));
    std::fs::OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(parent_rows().1.as_bytes())
        .unwrap();
}

#[test]
fn two_subagents_with_one_description_are_joined_each_to_its_own_call_even_when_one_file_is_late() {
    let mut r = Replay::new();
    spawn(&mut r);
    // The first subagent's files are there as the hooks come; the second's are not.
    r.put_whole(&r.child_file(A, "jsonl"));
    r.put_whole(&r.child_file(A, "meta.json"));
    r.hook("SubagentStart", A);
    r.hook("PostToolUse", CALL_A);
    r.hook("SubagentStart", B);
    r.hook("PostToolUse", CALL_B);
    r.polls(2);

    // The first is attributed and complete; the second is known by its call alone, with nothing
    // yet to show, and is neither guessed to be the first nor given its words.
    assert_eq!(r.texts(CALL_A), ["child A says ANSWER-A"], "{:#?}", r.out);
    assert!(r.under(CALL_B).is_empty());
    let started = r.lifecycle(CALL_A);
    assert!(
        matches!(started[0], SubEvent::Started { kind: Some(k), description: Some(d), agent: Some(a), .. }
            if k == "general-purpose" && d == "look around" && a == A),
        "{started:#?}"
    );
    assert!(matches!(started.last(), Some(SubEvent::Ended { .. })));
    assert!(matches!(
        r.lifecycle(CALL_B)[0],
        SubEvent::Started { description: Some(d), agent: Some(a), .. } if d == "look around" && a == B
    ));
    assert_eq!(r.lifecycle(CALL_B).len(), 1, "it has not ended");

    // The parent's turn ends while the second is still unwritten, and nothing of a subagent
    // ended it or failed it.
    r.stop();
    assert_eq!((r.turn_ends(), r.failures()), (1, 0), "{:#?}", r.out);
    after_the_turn(&r);

    // Its file arrives late, after the turn: its words go under its own call.
    r.put_whole(&r.child_file(B, "jsonl"));
    r.put_whole(&r.child_file(B, "meta.json"));
    r.polls(2);
    assert_eq!(r.texts(CALL_B), ["child B says ANSWER-B"], "{:#?}", r.out);
    assert_eq!(
        r.texts(CALL_A),
        ["child A says ANSWER-A"],
        "not heard twice"
    );
    assert!(matches!(
        r.lifecycle(CALL_B).last(),
        Some(SubEvent::Ended {
            how: SubEnd::Completed { summary: Some(s) }
        }) if s == "child B says ANSWER-B"
    ));
    assert_eq!((r.turn_ends(), r.failures()), (1, 0));
    // Nothing is said of a subagent as if it were the driver's own.
    assert!(
        !r.out
            .iter()
            .any(|o| matches!(o, DriverOutput::ToolCall { name, .. } if name == "Bash")),
        "a subagent's call is not the driver's"
    );
    assert!(
        r.under(CALL_A)
            .iter()
            .any(|o| matches!(o, DriverOutput::ToolCall { name, .. } if name == "Bash"))
    );
}

#[test]
fn a_subagent_whose_meta_file_comes_late_is_held_and_then_placed_by_the_file() {
    // No hook names it: only its files, the meta last.
    let mut r = Replay::new();
    spawn(&mut r);
    r.put_whole(&r.child_file(A, "jsonl"));
    r.polls(3);
    assert!(
        r.out.iter().all(
            |o| !matches!(o, DriverOutput::Placed { .. } if format!("{o:?}").contains("ANSWER-A"))
        ),
        "held, not placed under a guess: {:#?}",
        r.out
    );
    r.put_whole(&r.child_file(A, "meta.json"));
    r.polls(1);
    assert_eq!(r.texts(CALL_A), ["child A says ANSWER-A"], "{:#?}", r.out);
    assert!(
        r.lifecycle(CALL_A)
            .iter()
            .all(|e| !matches!(e, SubEvent::Partial { .. }))
    );
}

#[test]
fn a_subagent_nothing_names_is_kept_apart_as_unattributed_and_never_guessed_at() {
    let mut r = Replay::new();
    spawn(&mut r);
    // Its file, with no meta file and no hook that names it, though two calls were made with the
    // same description and could each be the one.
    r.put_whole(&r.child_file(A, "jsonl"));
    r.polls(45);
    let key = format!("agent:{A}");
    assert_eq!(r.texts(&key), ["child A says ANSWER-A"], "{:#?}", r.out);
    assert!(r.under(CALL_A).is_empty() && r.under(CALL_B).is_empty());
    let events = r.lifecycle(&key);
    assert!(events.contains(&&SubEvent::Partial {
        why: Partial::Unattributed
    }));
}

#[test]
fn two_ids_that_disagree_are_a_gap_and_the_subagent_is_kept_apart() {
    let mut r = Replay::new();
    spawn(&mut r);
    // The meta file says this subagent was started by the first call; the hook of the second
    // call says it started it.
    r.put_whole(&r.child_file(A, "jsonl"));
    r.put_whole(&r.child_file(A, "meta.json"));
    r.hooks
        .iter_mut()
        .find(|(e, b)| e == "PostToolUse" && b["tool_use_id"] == CALL_B)
        .unwrap()
        .1["tool_response"]["agentId"] = A.into();
    r.hook("PostToolUse", CALL_B);
    r.polls(2);
    let key = format!("agent:{A}");
    assert_eq!(r.texts(&key), ["child A says ANSWER-A"], "{:#?}", r.out);
    assert!(r.under(CALL_A).is_empty() && r.under(CALL_B).is_empty());
    let events = r.lifecycle(&key);
    assert!(
        events.iter().any(|e| matches!(
            e,
            SubEvent::Partial {
                why: Partial::Gap { .. }
            }
        )),
        "{events:#?}"
    );
}

#[test]
fn a_subagents_own_hooks_and_failure_never_touch_the_drivers_turn() {
    let mut r = Replay::new();
    spawn(&mut r);
    r.put_whole(&r.child_file(A, "jsonl"));
    // Its meta file, as it is while the subagent is running.
    r.put(&r.child_file(A, "meta.json"), |t| {
        assert!(t.contains(",\"finished\":true"));
        t.replace(",\"finished\":true", "")
    });
    r.hook("PostToolUse", CALL_A);
    r.polls(1);
    // The subagent's own tool call, as its hook says it, and a failure of its request.
    r.hook("PreToolUse", "toolu_2_1");
    let mut fx = Effects::default();
    r.claude.hook(
        HookCall {
            event: "StopFailure".into(),
            body: serde_json::json!({
                "agent_id": A, "agent_type": "general-purpose",
                "error": "unknown", "last_assistant_message": "API Error: 400 CHILD-ONLY-DETAIL",
            }),
            reply: None,
        },
        &mut fx,
    );
    r.out.extend(fx.emit);
    r.polls(2);
    assert_eq!(r.failures(), 0, "{:#?}", r.out);
    assert_eq!(r.turn_ends(), 0, "the turn is still the driver's");
    assert!(
        r.lifecycle(CALL_A).iter().any(|e| matches!(e,
            SubEvent::Ended { how: SubEnd::Failed { detail } } if detail.contains("CHILD-ONLY-DETAIL"))),
        "its failure is its own, in its thread: {:#?}",
        r.out
    );
    // The driver's own turn goes on to end by its own Stop.
    r.stop();
    assert_eq!((r.turn_ends(), r.failures()), (1, 0));
}

/// The ids of everything the replay made, in order.
fn sources(r: &Replay) -> Vec<String> {
    r.out
        .iter()
        .filter_map(|o| match o {
            DriverOutput::Placed {
                source: Some(s), ..
            } => Some(s.clone()),
            _ => None,
        })
        .collect()
}

fn whole_run() -> Replay {
    let mut r = Replay::new();
    spawn(&mut r);
    r.put_whole(&r.child_file(A, "jsonl"));
    r.put_whole(&r.child_file(A, "meta.json"));
    r.put_whole(&r.child_file(B, "jsonl"));
    r.put_whole(&r.child_file(B, "meta.json"));
    r.hook("PostToolUse", CALL_A);
    r.hook("PostToolUse", CALL_B);
    r.stop();
    after_the_turn(&r);
    r.polls(3);
    r
}

#[test]
fn every_block_has_an_id_of_its_own_and_a_second_driver_reading_the_session_makes_the_same_ids() {
    let first = whole_run();
    let ids = sources(&first);
    let distinct: std::collections::BTreeSet<_> = ids.iter().collect();
    assert_eq!(
        distinct.len(),
        ids.len(),
        "two blocks share an id: {ids:#?}"
    );
    // The driver's rows, each subagent's rows, and its start and end.
    for want in [
        "claude:596d9f87-99f9-48ce-9795-183830d75f3f:",
        &format!("claude:596d9f87-99f9-48ce-9795-183830d75f3f:{A}:"),
        &format!("claude:596d9f87-99f9-48ce-9795-183830d75f3f:{B}:started"),
        &format!("claude:596d9f87-99f9-48ce-9795-183830d75f3f:{A}:ended"),
    ] {
        assert!(ids.iter().any(|i| i.starts_with(want)), "{want}: {ids:#?}");
    }
    // A driver that resumes the session, or the same file read again, makes the ids it made, so
    // what is stored once is not stored again.
    let again = whole_run();
    let mut a = ids;
    let mut b = sources(&again);
    a.sort();
    b.sort();
    assert_eq!(a, b);
}

#[test]
fn a_subagents_file_is_read_as_it_is_written_row_by_row_even_when_a_row_is_half_written() {
    let mut r = Replay::new();
    spawn(&mut r);
    r.hook("PostToolUse", CALL_A);
    let file = r.session_dir().join(r.child_file(A, "jsonl"));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    // The meta file says `finished` only once every row is written, so it is not yet.
    r.put(&r.child_file(A, "meta.json"), |t| {
        t.replace(",\"finished\":true", "")
    });
    let all = std::fs::read_to_string(format!(
        "{FIXTURE}/home/.claude/projects/-work/{}",
        r.child_file(A, "jsonl")
    ))
    .unwrap();
    // The first rows, and half of the last: the half row waits for the rest of it.
    let cut = all.rfind("child A says").unwrap();
    std::fs::write(&file, &all[..cut]).unwrap();
    r.polls(2);
    assert!(r.texts(CALL_A).is_empty(), "{:#?}", r.out);
    assert!(
        r.under(CALL_A)
            .iter()
            .any(|o| matches!(o, DriverOutput::ToolResult { .. })),
        "the rows before it are read"
    );
    use std::io::Write;
    std::fs::OpenOptions::new()
        .append(true)
        .open(&file)
        .unwrap()
        .write_all(&all.as_bytes()[cut..])
        .unwrap();
    r.polls(2);
    assert_eq!(r.texts(CALL_A), ["child A says ANSWER-A"], "once, whole");
    assert_eq!(r.lifecycle(CALL_A).len(), 1, "it has not ended");
    r.put_whole(&r.child_file(A, "meta.json"));
    r.polls(2);
    assert_eq!(r.lifecycle(CALL_A).len(), 2, "now it has");
}

#[test]
fn a_subagent_that_is_sent_another_message_and_goes_on_ends_again_with_an_end_of_its_own() {
    let mut r = Replay::new();
    spawn(&mut r);
    r.put_whole(&r.child_file(A, "jsonl"));
    r.put_whole(&r.child_file(A, "meta.json"));
    r.hook("PostToolUse", CALL_A);
    r.polls(2);
    let first = r.lifecycle(CALL_A).len();
    assert!(matches!(
        r.lifecycle(CALL_A).last(),
        Some(SubEvent::Ended { .. })
    ));
    // It starts again, its meta file says it is not finished, it writes a row, and finishes.
    r.put(&r.child_file(A, "meta.json"), |t| {
        t.replace(",\"finished\":true", "")
    });
    r.hook("SubagentStart", A);
    use std::io::Write;
    let file = r.session_dir().join(r.child_file(A, "jsonl"));
    std::fs::OpenOptions::new()
        .append(true)
        .open(&file)
        .unwrap()
        .write_all(
            br#"{"type":"assistant","uuid":"later-1","isSidechain":true,"agentId":"a246ed270c6b17e2b","message":{"id":"m9","content":[{"type":"text","text":"a second answer"}]}}
"#,
        )
        .unwrap();
    r.polls(2);
    assert!(
        r.texts(CALL_A).contains(&"a second answer".to_owned()),
        "{:#?}",
        r.out
    );
    r.put_whole(&r.child_file(A, "meta.json"));
    r.polls(2);
    let ends = r
        .lifecycle(CALL_A)
        .iter()
        .filter(|e| matches!(e, SubEvent::Ended { .. }))
        .count();
    assert_eq!(ends, 2, "an end for each run");
    assert!(r.lifecycle(CALL_A).len() > first);
}

#[test]
fn a_subagents_file_that_is_a_link_is_never_followed_and_nor_is_a_directory_that_is() {
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(
        outside.path().join("secret.jsonl"),
        format!(
            "{{\"type\":\"assistant\",\"uuid\":\"u9\",\"isSidechain\":true,\"agentId\":\"{A}\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"OUTSIDE-THE-LOGIN\"}}]}}}}\n"
        ),
    )
    .unwrap();
    // A link in place of the file.
    let mut r = Replay::new();
    spawn(&mut r);
    r.hook("PostToolUse", CALL_A);
    let dir = r.session_dir().join(r.session()).join("subagents");
    std::fs::create_dir_all(&dir).unwrap();
    std::os::unix::fs::symlink(
        outside.path().join("secret.jsonl"),
        dir.join(format!("agent-{A}.jsonl")),
    )
    .unwrap();
    r.polls(3);
    assert!(!format!("{:?}", r.out).contains("OUTSIDE-THE-LOGIN"));
    // A link in place of the directory.
    let mut r = Replay::new();
    spawn(&mut r);
    r.hook("PostToolUse", CALL_A);
    std::fs::rename(
        outside.path().join("secret.jsonl"),
        outside.path().join(format!("agent-{A}.jsonl")),
    )
    .unwrap();
    std::fs::create_dir_all(r.session_dir().join(r.session())).unwrap();
    std::os::unix::fs::symlink(
        outside.path(),
        r.session_dir().join(r.session()).join("subagents"),
    )
    .unwrap();
    r.polls(3);
    assert!(!format!("{:?}", r.out).contains("OUTSIDE-THE-LOGIN"));
}
