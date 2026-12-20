use std::path::PathBuf;

use serde_json::Value;
use x100_core::id::RunId;
use x100_core::money::Usage;
use x100_core::run::Lease;

use super::protocol::{ClaudeTerminal, Setup};
use crate::harness::LoginPlace;
use crate::output::ConnectionOutput;
use crate::protocol::{Effects, HookCall, Input, Protocol};
use crate::terminal::Size;
use crate::terminal::pty::Screen;

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/claude-2.1.353-code-mode"
);
const SESSION: &str = "a11df4fe-9345-4c4a-b71f-e3ae8413ca42";
const LINK: &str = "/home/x100/.claude";
const SCRIPT_CALL: &str = "toolu_01H24yoHqaCeAiaMThtKNgfK";
const SECOND_SCRIPT_CALL: &str = "toolu_01XpU8ixoMPJg6v2157WPaRy";
const FIRST_TURN_HOOKS: usize = 10;

struct Replay {
    claude: ClaudeTerminal,
    login: tempfile::TempDir,
    hooks: Vec<(String, Value)>,
    out: Vec<ConnectionOutput>,
}

fn rows() -> Vec<String> {
    std::fs::read_to_string(format!(
        "{FIXTURE}/home/.claude/projects/-work/{SESSION}.jsonl"
    ))
    .unwrap()
    .lines()
    .map(str::to_owned)
    .collect()
}

fn after(rows: &[String], needle: &str) -> usize {
    rows.iter().position(|l| l.contains(needle)).unwrap() + 1
}

fn hooks() -> Vec<(String, Value)> {
    std::fs::read_to_string(format!("{FIXTURE}/hooks.jsonl"))
        .unwrap()
        .lines()
        .map(|l| {
            let v: Value = serde_json::from_str(l).unwrap();
            (v["event"].as_str().unwrap().to_owned(), v["body"].clone())
        })
        .collect()
}

impl Replay {
    fn new(turn: &str) -> Self {
        let login = tempfile::tempdir().unwrap();
        let setup = Setup {
            lease: Lease::first(RunId::from_u128(11)),
            version: "2.1.353".into(),
            warnings: Vec::new(),
            session: SESSION.into(),
            initial_context: String::new(),
            price: crate::claude::models()[3].levels[0].1,
            window: 1_000_000,
            status: login.path().join("status.json"),
            login: (LoginPlace::same(login.path()), PathBuf::from(LINK)),
        };
        let mut claude = ClaudeTerminal::new(setup, Screen::blank(Size::default()));
        let mut fx = Effects::default();
        claude.input(Input::Turn(turn.into()), &mut fx).unwrap();
        Self {
            claude,
            login,
            hooks: hooks(),
            out: Vec::new(),
        }
    }

    fn file(&self) -> PathBuf {
        self.login
            .path()
            .join(format!("projects/-work/{SESSION}.jsonl"))
    }

    fn write(&self, rows: &[String]) {
        std::fs::create_dir_all(self.file().parent().unwrap()).unwrap();
        std::fs::write(self.file(), format!("{}\n", rows.join("\n"))).unwrap();
    }

    fn append(&self, rows: &[String]) {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(self.file())
            .unwrap();
        writeln!(file, "{}", rows.join("\n")).unwrap();
    }

    fn play(&mut self, hooks: std::ops::Range<usize>) {
        for (event, body) in self.hooks[hooks].iter().cloned() {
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
    }

    fn shown(&self) -> Vec<String> {
        self.out
            .iter()
            .filter_map(|o| match unplaced(o) {
                ConnectionOutput::ToolCall { id, name, .. } => Some(format!("call {name} {id}")),
                ConnectionOutput::ToolResult { id, is_error, .. } => {
                    Some(format!("result {id} error={is_error}"))
                }
                ConnectionOutput::TurnEnded(_) => Some("end".to_owned()),
                _ => None,
            })
            .collect()
    }

    fn result_of(&self, call: &str) -> String {
        self.out
            .iter()
            .find_map(|o| match unplaced(o) {
                ConnectionOutput::ToolResult { id, output, .. } if id == call => {
                    Some(output.clone())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("no result of {call}"))
    }

    fn charges(&self) -> Vec<(String, Usage)> {
        self.out
            .iter()
            .filter_map(|o| match o {
                ConnectionOutput::Placed {
                    source: Some(source),
                    output,
                    ..
                } => match &**output {
                    ConnectionOutput::Spent(spent) => Some((source.clone(), spent.usage)),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    fn other_outputs(&self) -> Vec<&ConnectionOutput> {
        self.out
            .iter()
            .filter(|o| {
                matches!(
                    unplaced(o),
                    ConnectionOutput::Warning(_)
                        | ConnectionOutput::CaptureGap(_)
                        | ConnectionOutput::Failed(_)
                )
            })
            .collect()
    }
}

fn unplaced(out: &ConnectionOutput) -> &ConnectionOutput {
    match out {
        ConnectionOutput::Placed { output, .. } => output,
        other => other,
    }
}

fn real_requests(rows: &[String]) -> Vec<(String, u64)> {
    rows.iter()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|r| r["type"] == "assistant" && r["message"]["model"] != "<synthetic>")
        .map(|r| {
            let usage = &r["message"]["usage"];
            let n = |k: &str| usage[k].as_u64().unwrap();
            (
                r["message"]["id"].as_str().unwrap().to_owned(),
                n("input_tokens")
                    + n("output_tokens")
                    + n("cache_read_input_tokens")
                    + n("cache_creation_input_tokens"),
            )
        })
        .collect()
}

fn total(usage: &Usage) -> u64 {
    usage.input + usage.output + usage.cache_read + usage.cache_write_short + usage.cache_write_long
}

fn first_turn(split: bool) -> Replay {
    let all = rows();
    let end = after(&all, "The script returned three results");
    let mut r = Replay::new("Run the script.");
    if split {
        let head = after(&all, "(dispatched #1)");
        r.write(&all[..head]);
        r.play(0..FIRST_TURN_HOOKS - 2);
        r.append(&all[head..end]);
        r.play(FIRST_TURN_HOOKS - 2..FIRST_TURN_HOOKS);
    } else {
        r.write(&all[..end]);
        r.play(0..FIRST_TURN_HOOKS);
    }
    r
}

fn first_turn_shape() -> Vec<String> {
    vec![
        format!("call REPL {SCRIPT_CALL}"),
        format!(
            "call mcp__x100__ping {}",
            "repl_2ad82684-0892-4b07-8674-a78e950c143b"
        ),
        format!("call Read {}", "repl_87ac2265-3039-4f3c-b8e7-d0a07d735f54"),
        format!("call Bash {}", "repl_2721a0df-b9dd-4824-88eb-bf68035e82c5"),
        "result repl_2ad82684-0892-4b07-8674-a78e950c143b error=false".into(),
        "result repl_87ac2265-3039-4f3c-b8e7-d0a07d735f54 error=false".into(),
        "result repl_2721a0df-b9dd-4824-88eb-bf68035e82c5 error=false".into(),
        format!("result {SCRIPT_CALL} error=false"),
        "end".into(),
    ]
}

#[test]
fn a_code_mode_turn_shows_the_script_and_every_call_it_made_as_ordinary_rows() {
    let r = first_turn(false);
    assert_eq!(r.shown(), first_turn_shape(), "{:#?}", r.out);
    assert_eq!(
        r.result_of("repl_2ad82684-0892-4b07-8674-a78e950c143b"),
        "pong"
    );
    assert_eq!(
        r.result_of("repl_2721a0df-b9dd-4824-88eb-bf68035e82c5"),
        "alpha"
    );
    assert!(
        r.result_of("repl_87ac2265-3039-4f3c-b8e7-d0a07d735f54")
            .contains("beta")
    );
    assert!(r.other_outputs().is_empty(), "{:#?}", r.other_outputs());
}

#[test]
fn the_script_row_holds_what_the_script_returned_and_neither_its_code_nor_the_dispatch_note() {
    let r = first_turn(false);
    let result = r.result_of(SCRIPT_CALL);
    assert!(result.starts_with("{\n  cat: 'alpha'"), "{result}");
    assert!(result.contains("ping: 'pong'"));
    assert!(!result.contains("dispatched"));
    assert!(
        !result.contains("Promise.all"),
        "the code is the call's, not the result's"
    );
    let code = r
        .out
        .iter()
        .find_map(|o| match unplaced(o) {
            ConnectionOutput::ToolCall { name, input, .. } if name == "REPL" => {
                input["code"].as_str().map(str::to_owned)
            }
            _ => None,
        })
        .unwrap();
    assert!(code.contains("Promise.all"));
}

#[test]
fn usage_is_charged_once_for_each_real_request_and_never_for_a_synthetic_row() {
    let r = first_turn(false);
    let all = rows();
    let want = real_requests(&all[..after(&all, "The script returned three results")]);
    assert_eq!(want.len(), 2);
    let charged = r.charges();
    assert_eq!(charged.len(), want.len(), "{charged:#?}");
    for ((id, tokens), (source, usage)) in want.iter().zip(&charged) {
        assert!(source.ends_with(&format!(":usage:{id}")), "{source}");
        assert_eq!(total(usage), *tokens);
    }
    assert!(charged.iter().all(|(_, usage)| total(usage) > 0));
}

#[test]
fn rows_the_session_file_shows_only_after_the_scripts_result_change_nothing_shown_or_charged() {
    let together = first_turn(false);
    let late = first_turn(true);
    assert_eq!(late.shown(), together.shown());
    assert_eq!(late.charges(), together.charges());
    assert_eq!(late.result_of(SCRIPT_CALL), together.result_of(SCRIPT_CALL));
    assert!(late.other_outputs().is_empty());
}

#[test]
fn a_resumed_code_mode_session_shows_its_next_script_and_charges_only_its_real_requests() {
    let all = rows();
    let first = first_turn(false);
    let mut second = Replay::new("Again.");
    second.write(&all);
    second.play(FIRST_TURN_HOOKS..FIRST_TURN_HOOKS + 6);
    assert_eq!(
        second.shown(),
        [
            format!("call REPL {SECOND_SCRIPT_CALL}"),
            "call Bash repl_7c2eff4b-f394-4b2f-8245-94e4a6d47269".to_owned(),
            "result repl_7c2eff4b-f394-4b2f-8245-94e4a6d47269 error=false".to_owned(),
            format!("result {SECOND_SCRIPT_CALL} error=false"),
            "end".to_owned(),
        ],
        "{:#?}",
        second.out
    );
    assert!(second.result_of(SECOND_SCRIPT_CALL).starts_with("again"));
    let charged = second.charges();
    let want = real_requests(&all);
    assert_eq!(want.len(), 4);
    assert_eq!(charged.len(), 4, "{charged:#?}");
    for charge in first.charges() {
        assert!(
            charged.contains(&charge),
            "{charge:?} is told again under its own id"
        );
    }
    let ids: std::collections::BTreeSet<_> = charged.iter().map(|(id, _)| id).collect();
    assert_eq!(ids.len(), 4);
    assert!(second.other_outputs().is_empty());
}
