use std::path::{Path, PathBuf};

use serde_json::Value;
use x100_core::run::Lease;
use x100_core::thread::{Partial, SubEnd, SubEvent};

use super::protocol::{ClaudeTerminal, Setup};
use crate::harness::LoginPlace;
use crate::output::ConnectionOutput;
use crate::protocol::{Effects, HookCall, Input, Protocol};
use crate::terminal::Size;
use crate::terminal::pty::Screen;

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/claude-2.1.333-subagents"
);
const LINK: &str = "/home/x100/.claude";

const A: &str = "a246ed270c6b17e2b";
const B: &str = "a4d30a16eccd14c28";
const CALL_A: &str = "toolu_1_3";
const CALL_B: &str = "toolu_1_4";

struct Replay {
    clock: std::sync::Arc<std::sync::atomic::AtomicU64>,
    claude: ClaudeTerminal,
    login: tempfile::TempDir,
    hooks: Vec<(String, Value)>,
    out: Vec<ConnectionOutput>,
}

fn setup(login: &Path) -> Setup {
    Setup {
        lease: Lease::first(x100_core::id::RunId::from_u128(10)),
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
        let clock = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1_000));
        let shared = std::sync::Arc::clone(&clock);
        claude.set_clock(Box::new(move || {
            std::time::Duration::from_millis(shared.load(std::sync::atomic::Ordering::SeqCst))
        }));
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
            clock,
            claude,
            login,
            hooks,
            out: Vec::new(),
        }
    }

    fn session_dir(&self) -> PathBuf {
        self.login.path().join("projects/-work")
    }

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

    fn pass(&self, ms: u64) {
        self.clock
            .fetch_add(ms, std::sync::atomic::Ordering::SeqCst);
    }

    fn polls(&mut self, n: u32) {
        for _ in 0..n {
            let mut fx = Effects::default();
            self.claude.wake(&mut fx);
            self.out.extend(fx.emit);
        }
    }

    fn under(&self, key: &str) -> Vec<&ConnectionOutput> {
        self.out
            .iter()
            .filter_map(|o| match o {
                ConnectionOutput::Placed {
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
                ConnectionOutput::Placed {
                    parent: None,
                    output,
                    ..
                } => match &**output {
                    ConnectionOutput::Subagent { call, event } if call == key => Some(event),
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
                ConnectionOutput::Text(t) => Some(t.clone()),
                _ => None,
            })
            .collect()
    }

    fn turn_ends(&self) -> usize {
        self.out
            .iter()
            .filter(|o| matches!(o, ConnectionOutput::TurnEnded(_)))
            .count()
    }

    fn failures(&self) -> usize {
        self.out
            .iter()
            .filter(|o| matches!(o, ConnectionOutput::Failed(_)))
            .count()
    }
}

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

fn spawn(r: &mut Replay) {
    let dir = r.session_dir();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{}.jsonl", r.session())), parent_rows().0).unwrap();
    r.hook("PreToolUse", CALL_A);
    r.hook("PreToolUse", CALL_B);
}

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
    r.put_whole(&r.child_file(A, "jsonl"));
    r.put_whole(&r.child_file(A, "meta.json"));
    r.hook("SubagentStart", A);
    r.hook("PostToolUse", CALL_A);
    r.hook("SubagentStart", B);
    r.hook("PostToolUse", CALL_B);
    r.polls(2);
    r.pass(2_500);
    r.polls(1);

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

    r.stop();
    assert_eq!((r.turn_ends(), r.failures()), (1, 0), "{:#?}", r.out);
    after_the_turn(&r);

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
    assert!(
        !r.out
            .iter()
            .any(|o| matches!(o, ConnectionOutput::ToolCall { name, .. } if name == "Bash")),
        "a subagent's call is not the connection's"
    );
    assert!(
        r.under(CALL_A)
            .iter()
            .any(|o| matches!(o, ConnectionOutput::ToolCall { name, .. } if name == "Bash"))
    );
}

#[test]
fn a_subagent_whose_meta_file_comes_late_is_held_and_then_placed_by_the_file() {
    let mut r = Replay::new();
    spawn(&mut r);
    r.put_whole(&r.child_file(A, "jsonl"));
    r.polls(3);
    assert!(
        r.out.iter().all(
            |o| !matches!(o, ConnectionOutput::Placed { .. } if format!("{o:?}").contains("ANSWER-A"))
        ),
        "held, not placed under a guess: {:#?}",
        r.out
    );
    r.put_whole(&r.child_file(A, "meta.json"));
    r.polls(1);
    assert!(r.texts(CALL_A).is_empty());
    r.pass(2_500);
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
    r.put_whole(&r.child_file(A, "jsonl"));
    r.polls(3);
    assert!(
        r.texts(&format!("agent:{A}")).is_empty(),
        "not yet: it may still be named"
    );
    r.pass(11_000);
    r.polls(1);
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
fn a_subagents_own_hooks_and_failure_never_touch_the_connections_turn() {
    let mut r = Replay::new();
    spawn(&mut r);
    r.put_whole(&r.child_file(A, "jsonl"));
    r.put(&r.child_file(A, "meta.json"), |t| {
        assert!(t.contains(",\"finished\":true"));
        t.replace(",\"finished\":true", "")
    });
    r.hook("PostToolUse", CALL_A);
    r.polls(1);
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
    assert_eq!(r.turn_ends(), 0, "the turn is still the connection's");
    assert!(
        r.lifecycle(CALL_A).iter().any(|e| matches!(e,
            SubEvent::Ended { how: SubEnd::Failed { detail } } if detail.contains("CHILD-ONLY-DETAIL"))),
        "its failure is its own, in its thread: {:#?}",
        r.out
    );
    r.stop();
    assert_eq!((r.turn_ends(), r.failures()), (1, 0));
}

fn sources(r: &Replay) -> Vec<String> {
    r.out
        .iter()
        .filter_map(|o| match o {
            ConnectionOutput::Placed {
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
fn every_block_has_an_id_of_its_own_and_a_second_connection_reading_the_session_makes_the_same_ids()
{
    let first = whole_run();
    let ids = sources(&first);
    let distinct: std::collections::BTreeSet<_> = ids.iter().collect();
    assert_eq!(
        distinct.len(),
        ids.len(),
        "two blocks share an id: {ids:#?}"
    );
    for want in [
        "claude:596d9f87-99f9-48ce-9795-183830d75f3f:",
        &format!("claude:596d9f87-99f9-48ce-9795-183830d75f3f:{A}:"),
        &format!("claude:596d9f87-99f9-48ce-9795-183830d75f3f:{B}:started"),
        &format!("claude:596d9f87-99f9-48ce-9795-183830d75f3f:{A}:ended"),
    ] {
        assert!(ids.iter().any(|i| i.starts_with(want)), "{want}: {ids:#?}");
    }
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
    r.put(&r.child_file(A, "meta.json"), |t| {
        t.replace(",\"finished\":true", "")
    });
    let all = std::fs::read_to_string(format!(
        "{FIXTURE}/home/.claude/projects/-work/{}",
        r.child_file(A, "jsonl")
    ))
    .unwrap();
    let cut = all.rfind("child A says").unwrap();
    std::fs::write(&file, &all[..cut]).unwrap();
    r.polls(2);
    assert!(r.texts(CALL_A).is_empty(), "{:#?}", r.out);
    assert!(
        r.under(CALL_A)
            .iter()
            .any(|o| matches!(o, ConnectionOutput::ToolResult { .. })),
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

fn charges(r: &Replay) -> Vec<(String, u64)> {
    r.out
        .iter()
        .filter_map(|o| match o {
            ConnectionOutput::Placed {
                source: Some(source),
                output,
                ..
            } => match &**output {
                ConnectionOutput::Spent(s) => Some((source.clone(), s.usage.output)),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn a_connection_that_resumes_a_session_reads_its_old_requests_under_the_ids_they_were_charged_by() {
    let mut first = Replay::new();
    spawn(&mut first);
    first.stop();
    let before = charges(&first);
    assert!(!before.is_empty(), "{:#?}", first.out);
    assert!(before.iter().all(|(id, _)| id.contains(":usage:")));
    let mut second = Replay::new();
    spawn(&mut second);
    after_the_turn(&second);
    second
        .hooks
        .iter_mut()
        .find(|(e, _)| e == "Stop")
        .unwrap()
        .1["last_assistant_message"] = "Noted the second.".into();
    second.stop();
    let now = charges(&second);
    for charged in &before {
        assert!(
            now.contains(charged),
            "{charged:?} is not told again: {now:?}"
        );
    }
    let new: Vec<_> = now.iter().filter(|c| !before.contains(c)).collect();
    assert!(!new.is_empty(), "a request the first never saw: {now:?}");
    let ids: std::collections::BTreeSet<_> = now.iter().map(|(id, _)| id).collect();
    assert_eq!(ids.len(), now.len(), "one charge for each request");
}

fn deliver(r: &mut Replay, event: &str, body: Value) {
    let mut fx = Effects::default();
    r.claude.hook(
        HookCall {
            event: event.into(),
            body,
            reply: None,
        },
        &mut fx,
    );
    r.out.extend(fx.emit);
}

fn the_hook_of_b_names_a(r: &mut Replay) {
    r.hooks
        .iter_mut()
        .find(|(e, b)| e == "PostToolUse" && b["tool_use_id"] == CALL_B)
        .unwrap()
        .1["tool_response"]["agentId"] = A.into();
}

fn is_apart(r: &Replay) {
    let key = format!("agent:{A}");
    assert_eq!(r.texts(&key), ["child A says ANSWER-A"], "{:#?}", r.out);
    assert!(
        r.under(CALL_A).is_empty() && r.under(CALL_B).is_empty(),
        "nothing is recorded under a call it may not have: {:#?}",
        r.out
    );
    assert!(
        r.lifecycle(&key).iter().any(|e| matches!(
            e,
            SubEvent::Partial {
                why: Partial::Gap { .. }
            }
        )),
        "{:#?}",
        r.lifecycle(&key)
    );
    assert!(r.lifecycle(CALL_A).is_empty() && r.lifecycle(CALL_B).is_empty());
}

#[test]
fn a_meta_file_that_names_one_call_and_a_hook_that_names_another_are_a_gap_whichever_came_first() {
    let mut r = Replay::new();
    spawn(&mut r);
    r.put_whole(&r.child_file(A, "jsonl"));
    r.put_whole(&r.child_file(A, "meta.json"));
    r.polls(1);
    assert!(r.under(CALL_A).is_empty(), "held, not placed on one word");
    the_hook_of_b_names_a(&mut r);
    r.hook("PostToolUse", CALL_B);
    r.polls(1);
    is_apart(&r);

    let mut r = Replay::new();
    spawn(&mut r);
    the_hook_of_b_names_a(&mut r);
    r.hook("PostToolUse", CALL_B);
    r.polls(1);
    r.put_whole(&r.child_file(A, "jsonl"));
    r.put_whole(&r.child_file(A, "meta.json"));
    r.polls(1);
    is_apart(&r);
}

#[test]
fn a_disagreement_heard_after_the_confirming_wait_is_said_though_the_rows_are_recorded() {
    let mut r = Replay::new();
    spawn(&mut r);
    r.put_whole(&r.child_file(A, "jsonl"));
    r.put(&r.child_file(A, "meta.json"), |t| {
        t.replace(",\"finished\":true", "")
    });
    r.polls(1);
    r.pass(2_500);
    r.polls(1);
    assert_eq!(r.texts(CALL_A), ["child A says ANSWER-A"]);
    the_hook_of_b_names_a(&mut r);
    r.hook("PostToolUse", CALL_B);
    r.polls(1);
    assert!(
        r.lifecycle(CALL_A).iter().any(|e| matches!(e,
            SubEvent::Partial { why: Partial::Gap { detail } } if detail.contains(CALL_B))),
        "{:#?}",
        r.lifecycle(CALL_A)
    );
    let said = |r: &Replay| {
        r.lifecycle(CALL_A)
            .iter()
            .filter(|e| matches!(e, SubEvent::Partial { .. }))
            .count()
    };
    r.polls(3);
    assert_eq!(said(&r), 1, "said once");
}

fn running(r: &mut Replay) {
    r.put(&r.child_file(A, "meta.json"), |t| {
        t.replace(",\"finished\":true", "")
    });
    r.hook("PostToolUse", CALL_A);
    r.polls(1);
}

fn ended(r: &Replay) -> usize {
    r.lifecycle(CALL_A)
        .iter()
        .filter(|e| matches!(e, SubEvent::Ended { .. }))
        .count()
}

fn gaps(r: &Replay) -> usize {
    r.lifecycle(CALL_A)
        .iter()
        .filter(|e| {
            matches!(
                e,
                SubEvent::Partial {
                    why: Partial::Gap { .. }
                }
            )
        })
        .count()
}

#[test]
fn a_stop_heard_before_the_subagents_file_is_visible_waits_for_it_and_ends_whole() {
    let mut r = Replay::new();
    spawn(&mut r);
    running(&mut r);
    r.hook("SubagentStop", A);
    r.polls(2);
    assert_eq!(ended(&r), 0, "nothing is read yet, so nothing has ended");
    r.put_whole(&r.child_file(A, "jsonl"));
    r.polls(1);
    r.polls(1);
    assert_eq!(r.texts(CALL_A), ["child A says ANSWER-A"], "{:#?}", r.out);
    assert_eq!(ended(&r), 1);
    assert_eq!(gaps(&r), 0, "its capture is whole");
}

#[test]
fn a_last_row_finished_after_the_stop_hook_is_read_before_the_subagent_ends() {
    let mut r = Replay::new();
    spawn(&mut r);
    running(&mut r);
    let rel = r.child_file(A, "jsonl");
    let all =
        std::fs::read_to_string(format!("{FIXTURE}/home/.claude/projects/-work/{rel}")).unwrap();
    let cut = all.rfind("child A says").unwrap();
    let file = r.session_dir().join(&rel);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, &all[..cut]).unwrap();
    r.hook("SubagentStop", A);
    r.polls(3);
    assert_eq!(ended(&r), 0, "a row is half written");
    use std::io::Write;
    std::fs::OpenOptions::new()
        .append(true)
        .open(&file)
        .unwrap()
        .write_all(&all.as_bytes()[cut..])
        .unwrap();
    r.polls(3);
    assert_eq!(r.texts(CALL_A), ["child A says ANSWER-A"], "{:#?}", r.out);
    assert_eq!(ended(&r), 1);
    assert_eq!(gaps(&r), 0);
}

#[test]
fn a_subagent_whose_file_never_comes_after_it_stopped_is_a_gap_and_ends_when_the_wait_is_over() {
    let mut r = Replay::new();
    spawn(&mut r);
    running(&mut r);
    r.hook("SubagentStop", A);
    r.polls(2);
    r.pass(3_500);
    r.polls(1);
    assert_eq!(gaps(&r), 1, "{:#?}", r.out);
    assert_eq!(ended(&r), 1);
}

#[test]
fn a_burst_of_a_siblings_hooks_does_not_use_up_a_new_subagents_time_to_be_named() {
    let mut r = Replay::new();
    spawn(&mut r);
    r.put_whole(&r.child_file(A, "jsonl"));
    r.put_whole(&r.child_file(A, "meta.json"));
    r.hook("PostToolUse", CALL_A);
    r.put_whole(&r.child_file(B, "jsonl"));
    r.polls(1);
    let burst = r
        .hooks
        .iter()
        .find(|(e, b)| e == "PreToolUse" && b["agent_id"] == A)
        .unwrap()
        .1
        .clone();
    for _ in 0..80 {
        deliver(&mut r, "PreToolUse", burst.clone());
    }
    assert!(r.texts(&format!("agent:{B}")).is_empty());
    assert!(
        r.lifecycle(&format!("agent:{B}")).is_empty(),
        "it is still waiting to be named: {:#?}",
        r.out
    );
    r.put_whole(&r.child_file(B, "meta.json"));
    r.hook("PostToolUse", CALL_B);
    r.polls(1);
    assert_eq!(r.texts(CALL_B), ["child B says ANSWER-B"], "{:#?}", r.out);
    let mut r = Replay::new();
    spawn(&mut r);
    r.put_whole(&r.child_file(B, "jsonl"));
    r.polls(1);
    r.pass(11_000);
    r.polls(1);
    assert!(
        r.lifecycle(&format!("agent:{B}"))
            .contains(&&SubEvent::Partial {
                why: Partial::Unattributed
            })
    );
}
