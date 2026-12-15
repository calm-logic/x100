use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{Bounds, Entity, Pixels, TestAppContext, VisualTestContext, prelude::*};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::mpsc;
use x100_app::agents::{Host, ThreadPane};
use x100_app::session::Session;
use x100_client::{Client, Options};
use x100_core::event::{DaemonEvent, Envelope, ProjectEvent};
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
    Bytes, Call, ErrorCode, EventNotice, Id, Message, Notice, Response, RpcError, Snapshot,
    SubscriptionId, TerminalNotice, ThreadList, ThreadNotice, ThreadSubscribed,
};

pub(crate) const CLAUDE: &[u8] = include_bytes!("../data/claude.raw");
pub(crate) const CLAUDE_TIMING: &str = include_str!("../data/claude.timing");
pub(crate) const WAIT: Duration = Duration::from_secs(20);

pub(crate) struct World {
    pub(crate) snapshot: Snapshot,
    pub(crate) research: AgentId,
    pub(crate) leases: [Lease; 2],
    pub(crate) live: (AgentId, Lease),
    pub(crate) recording: Vec<Chunk>,
    pub(crate) infos: Vec<ThreadInfo>,
    pub(crate) rows: HashMap<ThreadKey, Vec<Row>>,
    pub(crate) plans: Mutex<HashMap<ThreadKey, VecDeque<Plan>>>,
    pub(crate) subscribed: Mutex<Vec<mpsc::WeakUnboundedSender<String>>>,
}

impl World {
    pub(crate) fn push(&self, envelope: Envelope<ProjectEvent>) {
        let line = Message::Notice(Notice::Event(EventNotice::Project {
            subscription: SubscriptionId(1),
            project: FERNLEAF,
            envelope,
        }))
        .to_line();
        for out in self.subscribed.lock().unwrap().iter() {
            if let Some(out) = out.upgrade() {
                out.send(line.clone()).unwrap();
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Plan {
    Refuse,
    Cut(usize),
}

pub(crate) fn bounds(
    vcx: &mut VisualTestContext,
    selector: &'static str,
) -> Option<Bounds<Pixels>> {
    vcx.debug_bounds(selector)
}

pub(crate) fn click(vcx: &mut VisualTestContext, selector: &'static str) {
    let at = bounds(vcx, selector)
        .unwrap_or_else(|| panic!("{selector} is not drawn"))
        .center();
    vcx.simulate_click(at, gpui::Modifiers::none());
    vcx.run_until_parked();
}

pub(crate) fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

pub(crate) fn at(ms: u64) -> Timestamp {
    Timestamp::from_millis(START.as_millis() + ms)
}

pub(crate) fn row(pos: u64, ms: u64, body: Item) -> Row {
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
        after: x100_core::event::Seq(pos),
        body,
    }
}

pub(crate) fn info(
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

pub(crate) fn second_run(call: &str) -> Vec<Row> {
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

pub(crate) fn second_research_run(f: &mut Fernleaf, first: Lease) -> Lease {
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

pub(crate) fn world() -> World {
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
        subscribed: Mutex::new(Vec::new()),
    }
}

pub(crate) fn ok(id: Id, result: serde_json::Value) -> String {
    Message::Response(Response {
        id: Some(id),
        outcome: Ok(result),
    })
    .to_line()
}

pub(crate) fn err(id: Id, code: ErrorCode, message: &str) -> String {
    Message::Response(Response::err(Some(id), RpcError::new(code, message))).to_line()
}

pub(crate) fn chunks() -> Vec<Chunk> {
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
pub(crate) struct Asked {
    pub(crate) methods: Arc<Mutex<Vec<String>>>,
    pub(crate) resized: Arc<Mutex<Vec<(RunId, u16, u16)>>>,
}

impl Asked {
    pub(crate) fn methods(&self) -> Vec<String> {
        self.methods.lock().unwrap().clone()
    }

    pub(crate) fn resized(&self) -> Vec<(RunId, u16, u16)> {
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
                Call::Subscribe(_) => {
                    send(ok(
                        id,
                        serde_json::json!({"subscription": 1, "snapshot": w.snapshot}),
                    ));
                    w.subscribed.lock().unwrap().push(out.downgrade());
                }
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
                                refreshed: vec![],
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
                            refreshed: vec![],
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

pub(crate) fn connect(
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

pub(crate) struct Pane {
    pub(crate) pane: Entity<ThreadPane>,
    pub(crate) vcx: VisualTestContext,
    pub(crate) asked: Asked,
    pub(crate) _rt: tokio::runtime::Runtime,
    pub(crate) _dir: tempfile::TempDir,
}

pub(crate) fn open(cx: &mut TestAppContext, w: &Arc<World>, key: ThreadKey) -> Pane {
    let rt = super::test_runtime::runtime();
    let asked = Asked::default();
    let dir = tempfile::tempdir().unwrap();
    let client = connect(&rt, &dir, w, &asked);
    let (pane, vcx) = cx.add_window_view(move |_, cx| {
        let session =
            cx.new(|cx| Session::with_notifier(client, std::sync::Arc::new(|_, _| {}), cx));
        ThreadPane::run(session, FERNLEAF, key, Host::Agents, cx)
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
    pub(crate) fn until(&mut self, what: &str, mut done: impl FnMut(&mut Pane) -> bool) {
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

    pub(crate) fn open_folds(&mut self) {
        for _ in 0..50 {
            let closed = self.pane.read_with(&self.vcx, |t, cx| {
                t.items_shown(cx)
                    .into_iter()
                    .zip(t.item_keys())
                    .find(|(s, _)| s.kind == "fold" && s.open.is_empty())
                    .map(|(_, key)| key)
            });
            let Some(key) = closed else { return };
            self.pane.update(&mut self.vcx, |t, cx| t.toggle(&key, cx));
            self.vcx.run_until_parked();
        }
        panic!("the folds did not open: {:#?}", self.texts());
    }

    pub(crate) fn texts(&self) -> Vec<(String, String)> {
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

pub(crate) fn live_on(kind: &HarnessKind, program: &str) -> World {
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

pub(crate) fn key(w: &World, lease: usize) -> ThreadKey {
    ThreadKey::run(w.research, w.leases[lease].run)
}

impl Pane {
    pub(crate) fn opens(&mut self) -> Rc<RefCell<Vec<x100_app::tabs::Open>>> {
        let opened = Rc::new(RefCell::new(Vec::new()));
        let heard = opened.clone();
        let pane = self.pane.clone();
        self.vcx.update(|_, cx| {
            cx.subscribe(&pane, move |_, open: &x100_app::tabs::Open, _| {
                heard.borrow_mut().push(open.clone());
            })
            .detach();
        });
        opened
    }

    pub(crate) fn pinned(&self) -> Option<ThreadKey> {
        let pane = self.pane.clone();
        self.vcx.read(|cx| pane.read(cx).pinned_run())
    }

    pub(crate) fn shown_key(&self) -> Option<ThreadKey> {
        let pane = self.pane.clone();
        self.vcx.read(|cx| pane.read(cx).shown_key(cx))
    }

    pub(crate) fn trail(&self) -> Vec<ThreadKey> {
        let pane = self.pane.clone();
        self.vcx.read(|cx| pane.read(cx).trail(cx))
    }

    pub(crate) fn has(&self, kind: &str, text: &str) -> bool {
        self.texts()
            .iter()
            .any(|(k, t)| k == kind && t.contains(text))
    }

    pub(crate) fn place(&self, kind: &str, text: &str) -> usize {
        self.texts()
            .iter()
            .position(|(k, t)| k == kind && t.contains(text))
            .unwrap_or_else(|| panic!("no {kind} says {text:?}: {:#?}", self.texts()))
    }

    pub(crate) fn raw(&self) -> Option<x100_app::agents::RawShown> {
        let pane = self.pane.clone();
        self.vcx.read(|cx| pane.read(cx).raw_shown(cx))
    }

    pub(crate) fn set_raw(&mut self, on: bool) {
        self.pane.update(&mut self.vcx, |t, cx| t.set_raw(on, cx));
    }

    pub(crate) fn open_card(&mut self, text: &str) {
        let i = self.place("subagent", text);
        self.until("the card is drawn", |p| {
            bounds(&mut p.vcx, leak(format!("subagent-{i}"))).is_some()
        });
        click(&mut self.vcx, leak(format!("subagent-{i}")));
    }
}

pub(crate) fn middle_run() -> (World, ThreadKey) {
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
        middle.clone(),
        vec![row(
            1,
            1000,
            Item::Text {
                text: "Middle run report".into(),
            },
        )],
    );
    (w, middle)
}

pub(crate) fn followed(s: &x100_proto::SubscribeTerminal) -> Lease {
    Lease {
        run: s.run,
        generation: s.generation.expect("the app follows one generation"),
    }
}
