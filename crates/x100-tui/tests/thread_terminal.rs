//! A prompt only a terminal shows, in the terminal interface, against a scripted daemon on a
//! socket. The state is core's Fernleaf with Research's first driver made a terminal driver, whose
//! recording is a real `claude` terminal: it ends by leaving its full-screen mode and saying how to
//! resume, which no row of the session holds. The thread cannot show it, and the raw terminal
//! (`R`) does.
//!
//! **Decided by the owner, 2026-12-03:** an agent's work is read as a thread, and the raw terminal
//! stays reachable for what a thread leaves out.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use common::*;
use ratatui::crossterm::event::KeyCode;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::mpsc;
use x100_client::{Client, Options};
use x100_core::driver::View;
use x100_core::event::ProjectEvent;
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::id::DriverId;
use x100_core::terminal::{Chunk, ChunkKind, TermPos};
use x100_core::testing::{FERNLEAF, START, daemon_log, fernleaf};
use x100_core::thread::{
    Capture, Cursor, Origin, Row, RowItem, ThreadInfo, ThreadKey, ThreadState,
};
use x100_core::time::Timestamp;
use x100_core::transcript::{Item, Pos};
use x100_proto::{
    Bytes, Call, ErrorCode, Id, Message, Notice, Response, RpcError, Snapshot, SubscriptionId,
    TerminalNotice, ThreadList, ThreadNotice, ThreadSubscribed,
};
use x100_tui::app::{AgentMode, Tab};
use x100_tui::remember::Remember;

const CLAUDE: &[u8] = include_bytes!("../../x100-app/tests/data/claude.raw");
const CLAUDE_TIMING: &str = include_str!("../../x100-app/tests/data/claude.timing");

struct World {
    snapshot: Snapshot,
    info: ThreadInfo,
    rows: Vec<Row>,
    recording: Vec<Chunk>,
}

fn ok(id: Id, result: serde_json::Value) -> String {
    Message::Response(Response {
        id: Some(id),
        outcome: Ok(result),
    })
    .to_line()
}

fn err(id: Id, code: ErrorCode, message: &str) -> String {
    Message::Response(Response::err(Some(id), RpcError::new(code, message))).to_line()
}

fn world() -> (World, x100_core::id::AgentId, DriverId) {
    let mut f = fernleaf();
    for e in &mut f.log {
        if let ProjectEvent::DriverStarted(d) = &mut e.event
            && d.agent == f.research
        {
            d.view = View::Terminal;
        }
    }
    let project = ProjectState::fold(&f.log).expect("the log folds");
    let daemon = DaemonState::fold(&daemon_log(START)).expect("the daemon's log folds");
    let driver = project.agent(f.research).unwrap().drivers[0];
    let key = ThreadKey::driver(f.research, driver);
    let info = ThreadInfo {
        key,
        task: None,
        harness: project.driver(driver).map(|d| d.driver.harness),
        model: Some("fake-brief".into()),
        effort: None,
        started: Some(START),
        ended: Some(Timestamp::from_millis(START.as_millis() + 500)),
        state: ThreadState::Ended,
        how: None,
        entries: 2,
        capture: Capture::Whole,
        kind: None,
        description: None,
        historical: false,
        terminal: true,
    };
    let row = |pos: u64, item: Item| Row {
        at: Timestamp::from_millis(START.as_millis() + pos),
        origin: Origin::Transcript { pos: Pos(pos) },
        after: None,
        turn: Some(1),
        item: RowItem::Entry { item },
    };
    let rows = vec![
        row(1, Item::TurnStarted),
        row(
            2,
            Item::Text {
                text: "Shown in the thread, not on the screen.".into(),
            },
        ),
    ];
    let mut recording = vec![Chunk {
        at: START,
        what: ChunkKind::Resize {
            cols: 120,
            rows: 40,
        },
    }];
    let mut at = 0;
    for n in CLAUDE_TIMING
        .lines()
        .filter_map(|l| l.split_whitespace().nth(1)?.parse::<usize>().ok())
    {
        recording.push(Chunk {
            at: START,
            what: ChunkKind::Output {
                bytes: Bytes(CLAUDE[at..at + n].to_vec()),
            },
        });
        at += n;
    }
    (
        World {
            snapshot: Snapshot {
                daemon,
                projects: BTreeMap::from([(FERNLEAF, project)]),
            },
            info,
            rows,
            recording,
        },
        f.research,
        driver,
    )
}

async fn serve(listener: UnixListener, w: Arc<World>) {
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            return;
        };
        let (read, mut write) = stream.into_split();
        let (out, mut lines_out) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(line) = lines_out.recv().await {
                write.write_all(line.as_bytes()).await.unwrap();
                write.write_all(b"\n").await.unwrap();
            }
        });
        let mut lines = BufReader::new(read).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(Message::Request(request)) = Message::parse(&line) else {
                panic!("not a request: {line}");
            };
            let id = request.id.clone();
            let send = |line: String| out.send(line).unwrap();
            match request.call {
                Call::Hello(_) => send(ok(
                    id,
                    serde_json::to_value(x100_proto::handshake::welcome()).unwrap(),
                )),
                Call::Subscribe(_) => send(ok(
                    id,
                    serde_json::json!({"subscription": 1, "snapshot": w.snapshot}),
                )),
                Call::ListThreads(_) => send(ok(
                    id,
                    serde_json::to_value(ThreadList {
                        threads: vec![w.info.clone()],
                    })
                    .unwrap(),
                )),
                Call::SubscribeThread(s) if s.thread == w.info.key => {
                    let subscription = SubscriptionId(10);
                    send(ok(
                        id,
                        serde_json::to_value(ThreadSubscribed {
                            subscription,
                            info: w.info.clone(),
                        })
                        .unwrap(),
                    ));
                    send(
                        Message::Notice(Notice::ThreadRows(ThreadNotice {
                            subscription,
                            rows: w.rows.clone(),
                            cursor: Cursor {
                                transcript: Some(Pos(w.rows.len() as u64)),
                                events: None,
                            },
                        }))
                        .to_line(),
                    );
                }
                Call::SubscribeTerminal(s) if s.driver == w.info.key.driver => {
                    send(ok(id, serde_json::json!({"subscription": 7})));
                    for (i, chunk) in w.recording.iter().cloned().enumerate() {
                        send(
                            Message::Notice(Notice::TerminalChunk(TerminalNotice {
                                subscription: SubscriptionId(7),
                                position: TermPos(i as u64 + 1),
                                chunk,
                            }))
                            .to_line(),
                        );
                    }
                }
                Call::Unsubscribe(_) => send(ok(id, serde_json::json!({}))),
                _ => send(err(id, ErrorCode::NotFound, "not scripted")),
            }
        }
    }
}

#[test]
fn a_prompt_only_the_terminal_shows_is_reached_with_r() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (w, research, _) = world();
    let w = Arc::new(w);
    let socket = dir.path().join("x100d.sock");
    let client: Client = rt.block_on(async {
        let listener = UnixListener::bind(&socket).unwrap();
        tokio::spawn(serve(listener, Arc::clone(&w)));
        Client::connect(Options::new(&socket, "test"))
            .await
            .unwrap()
    });
    let mut screen = screen_on(&client, rt.handle(), Remember::none(), 160, 50);
    screen.tui.app.open_project(FERNLEAF);
    screen.tui.app.set_tab(Tab::Team);
    screen.tui.app.open_agent(research);
    assert_eq!(
        screen
            .tui
            .app
            .project_ui()
            .unwrap()
            .agent
            .as_ref()
            .unwrap()
            .mode,
        AgentMode::Thread
    );

    // The thread: what its rows hold, and not what the program drew last.
    let prompt = "Resume this session with:";
    let thread = screen.wait_for("the thread is shown", |s| {
        s.contains("Shown in the thread, not on the screen.")
    });
    capture("thread-terminal-run", &thread);
    assert!(!thread.contains(prompt), "{thread}");
    assert!(thread.contains("R shows the raw terminal"), "{thread}");

    // R is the raw terminal, replayed from the daemon's record, and the way back is R again.
    screen.press(KeyCode::Char('R'));
    let raw = screen.wait_for("the screen shows the prompt", |s| s.contains(prompt));
    capture("thread-raw-terminal", &raw);
    assert!(raw.contains("Raw terminal"), "{raw}");
    assert!(raw.contains("claude --resume "), "{raw}");
    assert!(!raw.contains("Shown in the thread"), "{raw}");
    screen.press(KeyCode::Char('R'));
    let back = screen.text();
    assert!(
        back.contains("Shown in the thread, not on the screen."),
        "{back}"
    );
    assert!(!back.contains(prompt), "{back}");
}
