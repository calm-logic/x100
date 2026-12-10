#[path = "../../x100d/tests/common/runtime.rs"]
mod test_runtime;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::Processor;
use gpui::{Bounds, Entity, Pixels, TestAppContext, VisualTestContext, prelude::*};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::mpsc;
use x100_app::session::Session;
use x100_app::team::{RawState, ThreadPane};
use x100_app::term::{FONT, SETTLE, Size, screen_text};
use x100_client::{Client, Options};
use x100_core::event::{DaemonEvent, ProjectEvent};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::harness::HarnessKind;
use x100_core::id::{AgentId, RunId};
use x100_core::party::{Actor, Party};
use x100_core::run::{Lease, LeaseEvent, RunPurpose, StopReason, View};
use x100_core::terminal::{Chunk, ChunkKind, TermPos};
use x100_core::testing::{FERNLEAF, Fernleaf, LogBuilder, START, daemon_log, fernleaf};
use x100_core::thread::{
    Capture, InputKind, ItemBody as Item, Pos, SubEnd, ThreadInfo, ThreadItem as Row, ThreadKey,
    ThreadKind, ThreadState, Visibility,
};
use x100_core::time::Timestamp;
use x100_proto::{
    Bytes, Call, ErrorCode, Id, Message, Notice, Response, RpcError, Snapshot, SubscriptionId,
    TerminalNotice, ThreadList, ThreadNotice, ThreadSubscribed,
};

const CLAUDE: &[u8] = include_bytes!("data/claude.raw");
const CLAUDE_TIMING: &str = include_str!("data/claude.timing");
const WAIT: Duration = Duration::from_secs(20);

struct World {
    snapshot: Snapshot,
    research: AgentId,
    leases: [Lease; 2],
    live: (AgentId, Lease),
    recording: Vec<Chunk>,
    infos: Vec<ThreadInfo>,
    rows: HashMap<ThreadKey, Vec<Row>>,
    plans: Mutex<HashMap<ThreadKey, VecDeque<Plan>>>,
}

#[derive(Clone, Copy)]
enum Plan {
    Refuse,
    Cut(usize),
}

fn bounds(vcx: &mut VisualTestContext, selector: &'static str) -> Option<Bounds<Pixels>> {
    vcx.debug_bounds(selector)
}

fn click(vcx: &mut VisualTestContext, selector: &'static str) {
    let at = bounds(vcx, selector)
        .unwrap_or_else(|| panic!("{selector} is not drawn"))
        .center();
    vcx.simulate_click(at, gpui::Modifiers::none());
    vcx.run_until_parked();
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn at(ms: u64) -> Timestamp {
    Timestamp::from_millis(START.as_millis() + ms)
}

fn row(pos: u64, ms: u64, body: Item) -> Row {
    Row {
        thread: "run:test".into(),
        position: Pos(pos),
        thread_kind: ThreadKind::Run,
        run_id: None,
        task_id: None,
        agent_id: None,
        lease: None,
        parent_call: None,
        turn: Some(1),
        author: "agent".into(),
        at: at(ms),
        visibility: Visibility::RunPrivate,
        item_id: format!("row-{pos}-{ms}"),
        streaming: false,
        read_state: None,
        body,
    }
}

fn info(
    key: ThreadKey,
    ms: u64,
    state: ThreadState,
    terminal: bool,
    w: &ProjectState,
) -> ThreadInfo {
    let record = w
        .run(key.run)
        .and_then(|r| r.latest())
        .and_then(|l| w.lease(l));
    ThreadInfo {
        run: Some(key.run),
        task: None,
        harness: record.map(|d| d.grant.harness),
        model: Some("fake-brief".into()),
        effort: None,
        started: Some(at(ms)),
        ended: (state == ThreadState::Ended).then(|| at(ms + 500)),
        state,
        how: None,
        entries: 4,
        capture: Capture::Whole,
        kind: None,
        description: None,
        terminal,
        key,
    }
}

fn second_run(call: &str) -> Vec<Row> {
    vec![
        row(
            1,
            10,
            Item::Text {
                text: "Two of three price per seat.".into(),
            },
        ),
        row(
            2,
            20,
            Item::ToolCall {
                call: call.into(),
                name: "Agent".into(),
                input: serde_json::json!({"description": "look around"}),
            },
        ),
        row(
            3,
            21,
            Item::SubagentStart {
                call: call.into(),
                child_run: None,
                kind: Some("Explore".into()),
                description: Some("look around".into()),
                model: Some("fake-brief".into()),
                agent: Some("a1".into()),
            },
        ),
        row(
            4,
            30,
            Item::SubagentEnd {
                call: call.into(),
                how: SubEnd::Completed {
                    summary: Some("Found it.".into()),
                },
            },
        ),
        row(
            5,
            40,
            Item::Text {
                text: "Back with the prices.".into(),
            },
        ),
    ]
}

fn second_research_run(f: &mut Fernleaf, first: Lease) -> Lease {
    let mut b = LogBuilder::after(std::mem::take(&mut f.log));
    let mut grant = b.state().lease(first).unwrap().grant.clone();
    grant.view = View::Terminal;
    let task = b.open_delegated(
        Party::Agent(f.product),
        f.research,
        "Compare shop prices",
        "Find what the shops charge.",
        grant.effort,
    );
    let lease = b.grant_on(f.research, Some(task), RunPurpose::Work, grant);
    b.push(
        Actor::Daemon,
        ProjectEvent::Lease {
            lease,
            event: LeaseEvent::Stopped(StopReason::StoppedByBuilder),
        },
    );
    f.log = b.finish();
    lease
}

fn world() -> World {
    let mut f = fernleaf();
    let folded = ProjectState::fold(&f.log).expect("the log folds");
    let live = folded
        .live_leases()
        .find(|d| matches!(d.run.purpose, RunPurpose::Work | RunPurpose::Lead))
        .map(|d| (d.run.agent, d.lease))
        .expect("a live connection at the end of the run");
    let research = x100_core::testing::runs_of(&f.log, f.research);
    for (lease, grant) in x100_core::testing::grants_mut(&mut f.log) {
        if research.contains(&lease.run) || lease == live.1 {
            grant.view = View::Terminal;
        }
    }
    let had = ProjectState::fold(&f.log)
        .expect("the log folds")
        .agent(f.research)
        .unwrap()
        .leases
        .clone();
    assert!(had.len() >= 2, "{had:?}");
    assert!(had.iter().all(|l| l.run == had[0].run), "{had:?}");
    let second = second_research_run(&mut f, had[0]);
    let project = ProjectState::fold(&f.log).expect("the log folds");
    let daemon = DaemonState::fold(&daemon_log(START)).expect("the daemon's log folds");
    assert!(
        had.iter()
            .chain([&second])
            .all(|d| !project.lease(*d).unwrap().state.is_live())
    );
    let leases = [*had.last().unwrap(), second];
    let hour = 3_600_000;
    let (run1, run2) = (
        ThreadKey::run(f.research, leases[0].run),
        ThreadKey::run(f.research, leases[1].run),
    );
    let child = run2.child("toolu_a");
    let child_b = run1.child("toolu_b");
    let mut infos = vec![
        info(run1.clone(), 0, ThreadState::Ended, true, &project),
        info(run2.clone(), hour, ThreadState::Ended, true, &project),
        info(
            child.clone(),
            hour + 21,
            ThreadState::Ended,
            false,
            &project,
        ),
        info(child_b.clone(), 3, ThreadState::Running, false, &project),
        info(
            ThreadKey::run(live.0, live.1.run),
            0,
            ThreadState::Running,
            true,
            &project,
        ),
    ];
    infos[2].kind = Some("Explore".into());
    infos[2].description = Some("look around".into());
    infos[3].kind = Some("Plan".into());
    infos[3].description = Some("list the shops".into());
    let rows = HashMap::from([
        (
            run1,
            vec![
                row(
                    1,
                    0,
                    Item::Input {
                        kind: InputKind::Delivery,
                        text: "Research the shops".into(),
                        inbox: vec![],
                    },
                ),
                row(
                    2,
                    1,
                    Item::Text {
                        text: "Shown in the thread, not on the screen.".into(),
                    },
                ),
                row(
                    3,
                    2,
                    Item::ToolCall {
                        call: "toolu_b".into(),
                        name: "Agent".into(),
                        input: serde_json::json!({"description": "list the shops"}),
                    },
                ),
                row(
                    4,
                    3,
                    Item::SubagentStart {
                        call: "toolu_b".into(),
                        child_run: None,
                        kind: Some("Plan".into()),
                        description: Some("list the shops".into()),
                        model: None,
                        agent: Some("a2".into()),
                    },
                ),
            ],
        ),
        (run2, second_run("toolu_a")),
        (
            child,
            vec![
                row(
                    1,
                    22,
                    Item::Text {
                        text: "The prices are in prices.csv.".into(),
                    },
                ),
                row(
                    2,
                    23,
                    Item::ToolCall {
                        call: "c1".into(),
                        name: "Bash".into(),
                        input: serde_json::json!({"command": "cat prices.csv"}),
                    },
                ),
                row(
                    3,
                    24,
                    Item::ToolResult {
                        call: "c1".into(),
                        output: "shop,price".into(),
                        is_error: false,
                    },
                ),
            ],
        ),
        (
            child_b,
            vec![row(
                1,
                4,
                Item::Text {
                    text: "Three shops are listed.".into(),
                },
            )],
        ),
        (
            ThreadKey::run(live.0, live.1.run),
            vec![row(
                1,
                0,
                Item::Text {
                    text: "Working on the live screen.".into(),
                },
            )],
        ),
    ]);
    World {
        snapshot: Snapshot {
            daemon,
            projects: BTreeMap::from([(FERNLEAF, project)]),
        },
        research: f.research,
        leases,
        live,
        recording: chunks(),
        infos,
        rows,
        plans: Mutex::new(HashMap::new()),
    }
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

fn chunks() -> Vec<Chunk> {
    let mut out = vec![Chunk {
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
        out.push(Chunk {
            at: START,
            what: ChunkKind::Output {
                bytes: Bytes(CLAUDE[at..at + n].to_vec()),
            },
        });
        at += n;
    }
    out
}

#[derive(Clone, Default)]
struct Asked {
    methods: Arc<Mutex<Vec<String>>>,
    resized: Arc<Mutex<Vec<(RunId, u16, u16)>>>,
}

impl Asked {
    fn methods(&self) -> Vec<String> {
        self.methods.lock().unwrap().clone()
    }

    fn resized(&self) -> Vec<(RunId, u16, u16)> {
        self.resized.lock().unwrap().clone()
    }
}

async fn serve(listener: UnixListener, w: Arc<World>, asked: Asked) {
    let next = AtomicU64::new(10);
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
            asked
                .methods
                .lock()
                .unwrap()
                .push(request.call.method().to_owned());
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
                Call::ListThreads(l) => {
                    let threads: Vec<ThreadInfo> = w
                        .infos
                        .iter()
                        .filter(|i| l.agent.is_none_or(|a| i.key.agent == a))
                        .cloned()
                        .collect();
                    send(ok(
                        id,
                        serde_json::to_value(ThreadList { threads }).unwrap(),
                    ));
                }
                Call::ReadThread(r) => {
                    let Some(key) = r.thread.run_key() else {
                        send(err(id, ErrorCode::NotFound, "no such thread"));
                        continue;
                    };
                    let Some(info) = w.infos.iter().find(|i| i.key == *key).cloned() else {
                        send(err(id, ErrorCode::NotFound, "no such thread"));
                        continue;
                    };
                    let mut rows: Vec<_> = w
                        .rows
                        .get(key)
                        .into_iter()
                        .flatten()
                        .filter(|row| Some(row.position) > r.after)
                        .cloned()
                        .collect();
                    let more = rows.len() > r.limit as usize;
                    rows.truncate(r.limit as usize);
                    let cursor = rows.last().map(|row| row.position).or(r.after);
                    let slice = x100_core::thread::Slice { rows, cursor, more };
                    send(ok(
                        id,
                        serde_json::to_value(x100_proto::ThreadPage {
                            info: Some(info),
                            slice,
                        })
                        .unwrap(),
                    ));
                }
                Call::SubscribeThread(s) => {
                    let Some(key) = s.thread.run_key() else {
                        let subscription = SubscriptionId(next.fetch_add(1, Ordering::Relaxed));
                        send(ok(
                            id,
                            serde_json::to_value(ThreadSubscribed {
                                subscription,
                                info: None,
                            })
                            .unwrap(),
                        ));
                        continue;
                    };
                    let plan = w
                        .plans
                        .lock()
                        .unwrap()
                        .get_mut(key)
                        .and_then(VecDeque::pop_front);
                    let info = w.infos.iter().find(|i| i.key == *key).cloned();
                    let (Some(info), false) = (info, matches!(plan, Some(Plan::Refuse))) else {
                        send(err(id, ErrorCode::NotFound, "no such thread"));
                        continue;
                    };
                    let subscription = SubscriptionId(next.fetch_add(1, Ordering::Relaxed));
                    send(ok(
                        id,
                        serde_json::to_value(ThreadSubscribed {
                            subscription,
                            info: Some(info),
                        })
                        .unwrap(),
                    ));
                    let after = s.after.map_or(0, |p| p.0);
                    let mut rows: Vec<Row> = w
                        .rows
                        .get(key)
                        .into_iter()
                        .flatten()
                        .filter(|r| r.position.0 > after)
                        .cloned()
                        .collect();
                    if let Some(Plan::Cut(n)) = plan {
                        rows.truncate(n);
                    }
                    let last = rows.iter().map(|r| r.position).max();
                    send(
                        Message::Notice(Notice::ThreadRows(ThreadNotice {
                            subscription,
                            rows,
                            cursor: last,
                        }))
                        .to_line(),
                    );
                    if matches!(plan, Some(Plan::Cut(_))) {
                        break;
                    }
                }
                Call::ResizeTerminal(r) => {
                    asked.resized.lock().unwrap().push((r.run, r.cols, r.rows));
                    send(ok(id, serde_json::json!({})));
                }
                Call::SubscribeTerminal(s)
                    if followed(&s) == w.leases[0] || followed(&s) == w.live.1 =>
                {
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
                Call::SubscribeTerminal(s) => send(err(
                    id,
                    ErrorCode::NotFound,
                    &format!("lease {} runs headless and has no terminal", followed(&s)),
                )),
                Call::Unsubscribe(_) => send(ok(id, serde_json::json!({}))),
                _ => send(err(id, ErrorCode::NotFound, "not scripted")),
            }
        }
    }
}

fn connect(
    rt: &tokio::runtime::Runtime,
    dir: &tempfile::TempDir,
    w: &Arc<World>,
    asked: &Asked,
) -> Client {
    let socket = dir.path().join("x100d.sock");
    rt.block_on(async {
        let listener = UnixListener::bind(&socket).unwrap();
        tokio::spawn(serve(listener, Arc::clone(w), asked.clone()));
        Client::connect(Options::new(&socket, "test"))
            .await
            .unwrap()
    })
}

struct Pane {
    pane: Entity<ThreadPane>,
    vcx: VisualTestContext,
    asked: Asked,
    _rt: tokio::runtime::Runtime,
    _dir: tempfile::TempDir,
}

fn open(cx: &mut TestAppContext, w: &Arc<World>, agent: AgentId) -> Pane {
    let rt = test_runtime::runtime();
    let asked = Asked::default();
    let dir = tempfile::tempdir().unwrap();
    let client = connect(&rt, &dir, w, &asked);
    let (pane, vcx) = cx.add_window_view(move |_, cx| {
        let session =
            cx.new(|cx| Session::with_notifier(client, std::sync::Arc::new(|_, _| {}), cx));
        ThreadPane::new(session, FERNLEAF, agent, cx)
    });
    let vcx = vcx.clone();
    vcx.simulate_resize(gpui::size(gpui::px(900.), gpui::px(700.)));
    Pane {
        pane,
        vcx,
        asked,
        _rt: rt,
        _dir: dir,
    }
}

impl Pane {
    fn until(&mut self, what: &str, mut done: impl FnMut(&mut Pane) -> bool) {
        let until = Instant::now() + WAIT;
        loop {
            self.vcx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
            if done(self) {
                return;
            }
            assert!(Instant::now() < until, "{what}: {:#?}", self.texts());
        }
    }

    fn texts(&self) -> Vec<(String, String)> {
        let pane = self.pane.clone();
        self.vcx.read(|cx| {
            pane.read(cx)
                .items_shown(cx)
                .into_iter()
                .map(|i| (i.kind.to_owned(), i.text))
                .collect()
        })
    }
}

fn live_on(kind: &HarnessKind, program: &str) -> World {
    let mut w = world();
    let harness = w.snapshot.projects[&FERNLEAF]
        .lease(w.live.1)
        .unwrap()
        .grant
        .harness;
    let mut log = daemon_log(START);
    for e in &mut log {
        if let DaemonEvent::HarnessAdded(h) = &mut e.event
            && h.id == harness
        {
            h.kind = kind.clone();
        }
    }
    w.snapshot.daemon = DaemonState::fold(&log).expect("the daemon's log folds");
    let path = format!(
        "{}/../x100-client/tests/data/screens/{program}-ended-70x20.jsonl",
        env!("CARGO_MANIFEST_DIR")
    );
    w.recording = std::fs::read_to_string(path)
        .expect("a recorded terminal")
        .lines()
        .map(|l| serde_json::from_str(l).expect("a chunk"))
        .collect();
    w
}

fn key(w: &World, lease: usize) -> ThreadKey {
    ThreadKey::run(w.research, w.leases[lease].run)
}

impl Pane {
    fn pinned(&self) -> Option<ThreadKey> {
        let pane = self.pane.clone();
        self.vcx.read(|cx| pane.read(cx).pinned_run())
    }

    fn shown_key(&self) -> Option<ThreadKey> {
        let pane = self.pane.clone();
        self.vcx.read(|cx| pane.read(cx).shown_key(cx))
    }

    fn trail(&self) -> Vec<ThreadKey> {
        let pane = self.pane.clone();
        self.vcx.read(|cx| pane.read(cx).trail(cx))
    }

    fn has(&self, kind: &str, text: &str) -> bool {
        self.texts()
            .iter()
            .any(|(k, t)| k == kind && t.contains(text))
    }

    fn place(&self, kind: &str, text: &str) -> usize {
        self.texts()
            .iter()
            .position(|(k, t)| k == kind && t.contains(text))
            .unwrap_or_else(|| panic!("no {kind} says {text:?}: {:#?}", self.texts()))
    }

    fn raw(&self) -> Option<x100_app::team::RawShown> {
        let pane = self.pane.clone();
        self.vcx.read(|cx| pane.read(cx).raw_shown(cx))
    }

    fn set_raw(&mut self, on: bool) {
        self.pane.update(&mut self.vcx, |t, cx| t.set_raw(on, cx));
    }

    fn pick_earlier(&mut self, n: usize) {
        let key = self
            .pane
            .read_with(&self.vcx, |pane, cx| pane.run_keys(cx)[n].0.clone());
        self.pane
            .update(&mut self.vcx, |pane, cx| pane.pick_run(key, cx));
    }

    fn open_card(&mut self, text: &str) {
        let i = self.place("subagent", text);
        self.until("the card is drawn", |p| {
            bounds(&mut p.vcx, leak(format!("subagent-{i}"))).is_some()
        });
        click(&mut self.vcx, leak(format!("subagent-{i}")));
    }
}

#[test]
fn three_runs_are_drawn_in_order_in_one_agent_thread() {
    let mut cx = TestAppContext::single();
    let mut w = world();
    let middle = ThreadKey::run(w.research, w.live.1.run);
    let project = &w.snapshot.projects[&FERNLEAF];
    w.infos.push(info(
        middle.clone(),
        1000,
        ThreadState::Ended,
        false,
        project,
    ));
    w.rows.insert(
        middle,
        vec![row(
            1,
            1000,
            Item::Text {
                text: "Middle run report".into(),
            },
        )],
    );
    let w = Arc::new(w);
    let mut p = open(&mut cx, &w, w.research);
    p.until("three runs have arrived", |p| {
        p.texts()
            .iter()
            .filter(|(kind, _)| kind == "divider")
            .count()
            == 3
    });
    let first = p.place("message", "Shown in the thread");
    let middle = p.place("message", "Middle run report");
    let last = p.place("message", "Two of three price per seat.");
    assert!(first < middle && middle < last);
}

#[test]
fn a_runs_raw_terminal_replays_and_one_the_daemon_will_not_show_says_so() {
    let mut cx = TestAppContext::single();
    let w = Arc::new(world());
    let mut p = open(&mut cx, &w, w.research);

    let mut want = Term::new(
        Config::default(),
        &Size {
            cols: 120,
            rows: 40,
        },
        VoidListener,
    );
    let mut parser: Processor = Processor::new();
    parser.advance(&mut want, CLAUDE);
    let want = screen_text(&want);

    p.until("run 2's thread is shown", |p| {
        p.has("message", "Two of three price per seat.")
    });
    assert_eq!(p.shown_key(), Some(key(&w, 1)));
    assert!(p.raw().is_none());
    assert!(!p.asked.methods().contains(&"terminal.subscribe".to_owned()));

    p.pick_earlier(1);
    p.until("run 1's thread is shown", |p| {
        p.has("message", "Shown in the thread, not on the screen.")
    });
    p.set_raw(true);
    p.until("run 1's screen is replayed", |p| {
        p.raw().is_some_and(|r| r.screen == want)
    });
    let raw = p.raw().unwrap();
    assert_eq!(raw.lease, w.leases[0]);
    assert!(!raw.text.contains("Shown in the thread"));

    p.pick_earlier(0);
    p.until("run 2's refusal is shown", |p| {
        p.raw().is_some_and(
            |r| matches!(&r.state, RawState::Refused(why) if why.contains("no terminal")),
        )
    });

    p.vcx.executor().advance_clock(SETTLE * 4);
    p.vcx.run_until_parked();
    std::thread::sleep(Duration::from_millis(50));
    p.vcx.run_until_parked();
    assert_eq!(p.asked.resized(), []);
    let asked = p.asked.methods();
    for method in &asked {
        assert!(
            [
                "hello",
                "events.subscribe",
                "threads.list",
                "threads.read",
                "threads.subscribe",
                "terminal.subscribe",
                "unsubscribe",
            ]
            .contains(&method.as_str()),
            "{asked:?}"
        );
    }
    assert_eq!(
        asked.iter().filter(|m| *m == "terminal.subscribe").count(),
        2
    );
}

#[test]
fn a_subagents_thread_opens_from_its_card_and_the_way_back_is_the_run_it_came_from() {
    let mut cx = TestAppContext::single();
    let w = Arc::new(world());
    let mut p = open(&mut cx, &w, w.research);
    let (run1, run2) = (key(&w, 0), key(&w, 1));

    p.until("run 2's card is shown", |p| {
        p.has("subagent", "look around · Done")
    });
    assert_eq!(p.trail(), std::slice::from_ref(&run2));
    assert!(
        p.texts().iter().all(|(k, _)| k != "work"),
        "{:#?}",
        p.texts()
    );

    p.open_card("look around");
    p.until("the subagent's thread is shown", |p| {
        p.has("message", "The prices are in prices.csv.")
    });
    assert_eq!(p.trail(), [run2.clone(), run2.child("toolu_a")]);
    assert!(bounds(&mut p.vcx, "thread-back").is_some());
    assert!(!p.has("message", "Two of three price per seat."));
    assert!(p.has("work", "Ran 1 command"), "{:#?}", p.texts());
    click(&mut p.vcx, "thread-back");
    p.until("run 2's thread is back", |p| {
        p.has("message", "Back with the prices.")
    });
    assert_eq!(p.trail(), std::slice::from_ref(&run2));
    assert!(!p.has("message", "The prices are in prices.csv."));

    p.pick_earlier(1);
    p.until("run 1's thread is shown", |p| {
        p.has("message", "Shown in the thread, not on the screen.")
    });
    assert!(
        p.has("subagent", "list the shops · Unfinished"),
        "{:#?}",
        p.texts()
    );
    p.open_card("list the shops");
    p.until("run 1's subagent is shown", |p| {
        p.has("message", "Three shops are listed.")
    });
    assert_eq!(p.trail(), [run1.clone(), run1.child("toolu_b")]);
    click(&mut p.vcx, "thread-back");
    p.until("run 1 and run 2 are back", |p| {
        p.has("message", "Shown in the thread, not on the screen.")
            && p.has("message", "Back with the prices.")
    });
    assert_eq!(p.shown_key(), Some(run2.clone()));
    assert_eq!(p.pinned(), None, "nothing holds the pane on run 1");

    p.open_card("list the shops");
    p.until("the subagent is open again", |p| {
        bounds(&mut p.vcx, "thread-crumb-0").is_some()
    });
    click(&mut p.vcx, "thread-crumb-0");
    assert_eq!(p.trail(), [run2]);
    assert_eq!(p.pinned(), None);
}

#[test]
fn an_agent_in_two_runs_at_once_switches_between_them() {
    let mut cx = TestAppContext::single();
    let mut w = world();
    for i in &mut w.infos {
        if i.key.agent == w.research && !i.key.is_child() {
            i.state = ThreadState::Running;
            i.ended = None;
        }
    }
    let w = Arc::new(w);
    let mut p = open(&mut cx, &w, w.research);
    let (run1, run2) = (key(&w, 0), key(&w, 1));

    p.until("both runs appear in the same list", |p| {
        p.has("message", "Two of three price per seat.")
            && p.has("message", "Shown in the thread, not on the screen.")
    });
    assert!(p.place("message", "Shown in the thread") < p.place("message", "Two of three"));
    assert_eq!(
        p.pane.read_with(&p.vcx, |t, cx| t.run_keys(cx)),
        [(run1, true), (run2, true)]
    );
    assert!(bounds(&mut p.vcx, "run-0").is_none());
}

#[test]
fn a_prompt_only_the_terminal_shows_is_reached_through_the_raw_terminal() {
    let mut cx = TestAppContext::single();
    let w = Arc::new(world());
    let mut p = open(&mut cx, &w, w.research);
    p.until("the runs are known", |p| {
        bounds(&mut p.vcx, "raw-terminal").is_some() && p.shown_key().is_some()
    });
    p.pick_earlier(1);
    p.until("run 1's thread is shown", |p| {
        p.has("message", "Shown in the thread, not on the screen.")
    });

    let prompt = "Resume this session with:";
    for (kind, text) in p.texts() {
        assert!(!text.contains(prompt), "{kind}: {text}");
    }

    click(&mut p.vcx, "raw-terminal");
    p.until("the screen shows the prompt", |p| {
        p.raw()
            .is_some_and(|r| r.screen.iter().any(|l| l.contains(prompt)))
    });
    assert!(bounds(&mut p.vcx, "raw-screen").is_some());
    assert!(bounds(&mut p.vcx, "thread-list").is_none());
    click(&mut p.vcx, "raw-terminal");
    assert!(bounds(&mut p.vcx, "thread-list").is_some());
    assert!(bounds(&mut p.vcx, "raw-screen").is_none());
}

impl Pane {
    fn until_ticking(&mut self, what: &str, mut done: impl FnMut(&mut Pane) -> bool) {
        self.until(what, |p| {
            p.vcx.executor().advance_clock(Duration::from_secs(1));
            done(p)
        });
    }

    fn notice(&self) -> Option<String> {
        self.pane.read_with(&self.vcx, |t, _| t.follow_notice())
    }

    fn plan(w: &mut World, key: &ThreadKey, plans: &[Plan]) {
        w.plans
            .get_mut()
            .unwrap()
            .insert(key.clone(), VecDeque::from(plans.to_vec()));
    }
}

#[test]
fn a_thread_the_daemon_refuses_is_said_to_be_so_and_opened_again() {
    let mut cx = TestAppContext::single();
    let mut w = world();
    let run2 = key(&w, 1);
    Pane::plan(&mut w, &run2, &[Plan::Refuse]);
    let w = Arc::new(w);
    let mut p = open(&mut cx, &w, w.research);
    p.until("the refusal is said", |p| {
        p.notice().is_some() && bounds(&mut p.vcx, "thread-retry").is_some()
    });
    assert!(!p.has("message", "Two of three price per seat."));
    p.until_ticking("the thread is read", |p| {
        p.has("message", "Two of three price per seat.")
    });
    p.until("the notice is gone", |p| {
        p.notice().is_none() && bounds(&mut p.vcx, "thread-retry").is_none()
    });
}

#[test]
fn a_thread_whose_stream_ends_while_it_is_read_goes_on_from_where_it_reached() {
    let mut cx = TestAppContext::single();
    let mut w = world();
    let run2 = key(&w, 1);
    Pane::plan(&mut w, &run2, &[Plan::Cut(2), Plan::Refuse]);
    let w = Arc::new(w);
    let mut p = open(&mut cx, &w, w.research);
    p.until("the first rows are read", |p| {
        p.has("message", "Two of three price per seat.")
    });
    p.until_ticking("the rest is read", |p| {
        p.has("message", "Back with the prices.")
    });
    let said: Vec<_> = p
        .texts()
        .into_iter()
        .filter(|(k, t)| k == "message" && t.contains("Two of three"))
        .collect();
    assert_eq!(said.len(), 1, "{:#?}", p.texts());
    p.until("the notice is gone", |p| p.notice().is_none());
}

#[test]
fn another_runs_message_at_the_same_place_is_drawn_from_its_own_text() {
    let mut cx = TestAppContext::single();
    let mut w = world();
    let (run1, run2) = (key(&w, 0), key(&w, 1));
    let (a, b) = ("Alpha alpha alpha alpha.", "Bravo bravo bravo bravo.");
    w.rows
        .insert(run1, vec![row(1, 5, Item::Text { text: a.into() })]);
    w.rows
        .insert(run2, vec![row(1, 5, Item::Text { text: b.into() })]);
    let w = Arc::new(w);
    let mut p = open(&mut cx, &w, w.research);
    p.until(
        "both equal-position messages have independent parses",
        |p| {
            p.pane.read_with(&p.vcx, |t, _| {
                let parsed: Vec<_> = t
                    .item_keys()
                    .iter()
                    .filter_map(|k| t.markdown_of(k))
                    .collect();
                [a, b]
                    .iter()
                    .all(|text| parsed.contains(&x100_app::markdown::Markdown::parse(text)))
            })
        },
    );
}

#[test]
fn what_is_open_in_one_thread_is_not_open_in_another_and_is_kept_for_its_own() {
    let mut cx = TestAppContext::single();
    let mut w = world();
    let (run1, run2) = (key(&w, 0), key(&w, 1));
    w.rows.get_mut(&run1).unwrap().push(row(
        9,
        9,
        Item::Thinking {
            text: "Weighing A".into(),
        },
    ));
    w.rows.get_mut(&run2).unwrap().push(row(
        9,
        9,
        Item::Thinking {
            text: "Weighing B".into(),
        },
    ));
    let w = Arc::new(w);
    let mut p = open(&mut cx, &w, w.research);
    let thought = |p: &Pane| {
        p.texts()
            .iter()
            .enumerate()
            .filter(|(_, (k, t))| k == "work" && t == "Thought once")
            .map(|(at, _)| at)
            .collect::<Vec<_>>()
    };
    p.until("both runs have their thinking group", |p| {
        thought(p).len() == 2
    });
    let [a, b] = thought(&p)[..] else {
        unreachable!()
    };
    let key = p.pane.read_with(&p.vcx, |t, _| t.item_keys()[b].clone());
    p.pane.update(&mut p.vcx, |t, cx| t.toggle(&key, cx));
    let shown = p.pane.read_with(&p.vcx, |t, cx| t.items_shown(cx));
    assert_eq!(shown[b].open, ["thinking: Weighing B"]);
    assert!(shown[a].open.is_empty());
}

#[test]
fn a_live_connections_terminal_is_asked_to_take_the_panes_size_once_and_again_when_it_changes() {
    let mut cx = TestAppContext::single();
    let w = Arc::new(world());
    let (agent, lease) = w.live;
    let mut p = open(&mut cx, &w, agent);
    p.until("the live run's thread is shown", |p| {
        p.has("message", "Working on the live screen.")
    });
    p.set_raw(true);

    p.until("the screen is drawn", |p| {
        p.raw()
            .is_some_and(|r| r.screen.iter().any(|l| !l.trim().is_empty()))
    });
    let screen = p.pane.read_with(&p.vcx, |t, _| t.raw_terminal()).unwrap();
    assert_eq!(p.vcx.read(|cx| screen.read(cx).font_size()), Some(FONT));
    assert_eq!(p.asked.resized(), []);

    let resized = |p: &mut Pane, n: usize| {
        let until = Instant::now() + WAIT;
        loop {
            p.vcx.executor().advance_clock(SETTLE);
            p.vcx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
            let got = p.asked.resized();
            if got.len() >= n {
                return got;
            }
            assert!(Instant::now() < until, "asked {got:?}");
        }
    };
    let first = resized(&mut p, 1);
    let pane = p.vcx.read(|cx| screen.read(cx).pane()).unwrap();
    assert_eq!(first, [(lease.run, pane.cols, pane.rows)]);
    for _ in 0..3 {
        p.vcx.update(|window, _| window.refresh());
        p.vcx.executor().advance_clock(SETTLE * 2);
        p.vcx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(p.asked.resized().len(), 1);

    p.vcx
        .simulate_resize(gpui::size(gpui::px(700.), gpui::px(500.)));
    let second = resized(&mut p, 2);
    let smaller = p.vcx.read(|cx| screen.read(cx).pane()).unwrap();
    assert_eq!(second[1], (lease.run, smaller.cols, smaller.rows));
    assert!(smaller.cols < pane.cols && smaller.rows < pane.rows);
    p.vcx.executor().advance_clock(SETTLE * 4);
    p.vcx.run_until_parked();
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(p.asked.resized().len(), 2);
}

#[test]
fn a_terminal_connections_pane_leaves_out_its_programs_input_box() {
    let unknown = HarnessKind::Custom {
        name: "my-harness".into(),
    };
    for (kind, program, hint, hidden) in [
        (
            HarnessKind::ClaudeCodeTerminal,
            "claude",
            "paste again to expand",
            5,
        ),
        (HarnessKind::CodexTerminal, "codex", "for shortcuts", 5),
        (unknown, "claude", "paste again to expand", 0),
    ] {
        let mut cx = TestAppContext::single();
        let w = Arc::new(live_on(&kind, program));
        let (agent, lease) = w.live;
        let mut p = open(&mut cx, &w, agent);
        p.until("the live run's thread is shown", |p| {
            p.has("message", "Working on the live screen.")
        });
        p.set_raw(true);
        p.until("the screen is drawn", |p| {
            p.raw()
                .is_some_and(|r| r.screen.iter().any(|row| row.contains(hint)))
        });
        let shown = p.raw().unwrap();
        assert_eq!(shown.screen.len(), 20, "{kind:?}");
        assert_eq!(
            shown.painted,
            shown.screen[..20 - hidden],
            "{kind:?}: the pane draws the screen down to the program's box"
        );
        let painted_hint = shown.painted.iter().any(|r| r.contains(hint));
        assert_eq!(painted_hint, hidden == 0, "{kind:?}");

        let view = p.pane.read_with(&p.vcx, |t, _| t.raw_terminal()).unwrap();
        let until = Instant::now() + WAIT;
        let resized = loop {
            p.vcx.executor().advance_clock(SETTLE);
            p.vcx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
            if let Some(r) = p.asked.resized().first().copied() {
                break r;
            }
            assert!(Instant::now() < until, "{kind:?}: never asked");
        };
        let pane = p.vcx.read(|cx| view.read(cx).pane()).unwrap();
        assert_eq!(resized, (lease.run, pane.cols, pane.rows), "{kind:?}");
        assert_eq!(
            p.vcx.read(|cx| view.read(cx).chrome_rows()),
            hidden,
            "{kind:?}"
        );
    }
}

fn followed(s: &x100_proto::SubscribeTerminal) -> Lease {
    Lease {
        run: s.run,
        generation: s.generation.expect("the app follows one generation"),
    }
}
