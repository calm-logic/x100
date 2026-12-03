//! A scripted daemon on a socket for the terminal interface's thread tests: Fernleaf's state, the
//! threads and rows a test gives it, what it does with each subscription to a thread (refuse it,
//! cut the connection after some rows, or serve it), and rows pushed to a thread as it is followed.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::{broadcast, mpsc};
use x100_client::{Client, Options};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::id::{AgentId, DriverId};
use x100_core::testing::{FERNLEAF, START, daemon_log, fernleaf};
use x100_core::thread::{
    Capture, Cursor, Origin, Row, RowItem, ThreadInfo, ThreadKey, ThreadState,
};
use x100_core::time::Timestamp;
use x100_core::transcript::{Item, Pos};
use x100_proto::{
    Call, ErrorCode, Id, Message, Notice, Response, RpcError, Snapshot, SubscriptionId, ThreadList,
    ThreadNotice, ThreadSubscribed,
};

/// What the daemon does with one subscription to a thread.
#[derive(Debug, Clone, Copy)]
pub enum Plan {
    /// Refuses it, as for a thread that is not there.
    Refuse,
    /// Serves the first `n` rows, then drops the connection.
    Cut(usize),
    /// Serves every row after the cursor, and rows pushed later.
    Serve,
    /// Serves the first `n` rows, and a while later the rest, as a long thread comes in.
    Trickle(usize),
}

pub struct World {
    pub snapshot: Snapshot,
    pub agent: AgentId,
    pub infos: Vec<ThreadInfo>,
    pub rows: HashMap<ThreadKey, Vec<Row>>,
    pub plans: Mutex<HashMap<ThreadKey, VecDeque<Plan>>>,
    pub push: broadcast::Sender<(ThreadKey, Row)>,
}

pub fn row(pos: u64, item: Item) -> Row {
    Row {
        at: Timestamp::from_millis(START.as_millis() + pos),
        origin: Origin::Transcript { pos: Pos(pos) },
        after: None,
        turn: Some(1),
        item: RowItem::Entry { item },
    }
}

pub fn text(pos: u64, text: impl Into<String>) -> Row {
    row(pos, Item::Text { text: text.into() })
}

/// Fernleaf's Research agent, with `runs` going runs of its own that a test gives rows to.
pub fn world(runs: usize) -> (World, Vec<ThreadKey>) {
    let f = fernleaf();
    let project = ProjectState::fold(&f.log).expect("the log folds");
    let daemon = DaemonState::fold(&daemon_log(START)).expect("the daemon's log folds");
    let keys: Vec<ThreadKey> = (0..runs)
        .map(|i| ThreadKey::driver(f.research, DriverId::from_u128(0x9000 + i as u128)))
        .collect();
    let infos = keys
        .iter()
        .enumerate()
        .map(|(i, key)| ThreadInfo {
            key: key.clone(),
            task: None,
            harness: None,
            model: Some("fake-brief".into()),
            effort: None,
            started: Some(Timestamp::from_millis(START.as_millis() + i as u64)),
            ended: None,
            state: ThreadState::Running,
            how: None,
            entries: 1,
            capture: Capture::Whole,
            kind: None,
            description: None,
            historical: false,
            terminal: false,
        })
        .collect();
    let (push, _) = broadcast::channel(64);
    (
        World {
            snapshot: Snapshot {
                daemon,
                projects: BTreeMap::from([(FERNLEAF, project)]),
            },
            agent: f.research,
            infos,
            rows: HashMap::new(),
            plans: Mutex::new(HashMap::new()),
            push,
        },
        keys,
    )
}

fn ok(id: Id, result: serde_json::Value) -> String {
    Message::Response(Response {
        id: Some(id),
        outcome: Ok(result),
    })
    .to_line()
}

fn rows_notice(subscription: SubscriptionId, rows: Vec<Row>) -> String {
    let last = rows
        .iter()
        .filter_map(|r| match r.origin {
            Origin::Transcript { pos } => Some(pos),
            Origin::Event { .. } => None,
        })
        .max();
    Message::Notice(Notice::ThreadRows(ThreadNotice {
        subscription,
        rows,
        cursor: Cursor {
            transcript: last,
            events: None,
        },
    }))
    .to_line()
}

async fn serve(listener: UnixListener, w: Arc<World>) {
    let next = std::sync::atomic::AtomicU64::new(10);
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            return;
        };
        let (read, mut write) = stream.into_split();
        let (out, mut lines_out) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(line) = lines_out.recv().await {
                if write.write_all(line.as_bytes()).await.is_err()
                    || write.write_all(b"\n").await.is_err()
                {
                    return;
                }
            }
        });
        let mut lines = BufReader::new(read).lines();
        let mut pushed = w.push.subscribe();
        let mut subscribed: HashMap<ThreadKey, SubscriptionId> = HashMap::new();
        'connection: loop {
            let line = tokio::select! {
                line = lines.next_line() => match line {
                    Ok(Some(line)) => line,
                    _ => break 'connection,
                },
                Ok((key, row)) = pushed.recv() => {
                    if let Some(sub) = subscribed.get(&key) {
                        let _ = out.send(rows_notice(*sub, vec![row]));
                    }
                    continue;
                }
            };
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
                Call::SubscribeThread(s) => {
                    let plan = w
                        .plans
                        .lock()
                        .unwrap()
                        .get_mut(&s.thread)
                        .and_then(VecDeque::pop_front)
                        .unwrap_or(Plan::Serve);
                    let info = w.infos.iter().find(|i| i.key == s.thread).cloned();
                    let (Some(info), false) = (info, matches!(plan, Plan::Refuse)) else {
                        send(
                            Message::Response(Response::err(
                                Some(id),
                                RpcError::new(ErrorCode::NotFound, "no such thread"),
                            ))
                            .to_line(),
                        );
                        continue;
                    };
                    let subscription =
                        SubscriptionId(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
                    send(ok(
                        id,
                        serde_json::to_value(ThreadSubscribed { subscription, info }).unwrap(),
                    ));
                    let after = s.after.transcript.map_or(0, |p| p.0);
                    let mut rows: Vec<Row> = w
                        .rows
                        .get(&s.thread)
                        .into_iter()
                        .flatten()
                        .filter(|r| matches!(r.origin, Origin::Transcript { pos } if pos.0 > after))
                        .cloned()
                        .collect();
                    if let Plan::Cut(n) = plan {
                        rows.truncate(n);
                    }
                    if let Plan::Trickle(n) = plan {
                        let rest = rows.split_off(n.min(rows.len()));
                        send(rows_notice(subscription, rows));
                        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
                        send(rows_notice(subscription, rest));
                        subscribed.insert(s.thread, subscription);
                        continue;
                    }
                    send(rows_notice(subscription, rows));
                    if matches!(plan, Plan::Cut(_)) {
                        // The connection goes with the notice still to be written.
                        tokio::task::yield_now().await;
                        break 'connection;
                    }
                    subscribed.insert(s.thread, subscription);
                }
                Call::Unsubscribe(_) => send(ok(id, serde_json::json!({}))),
                _ => send(
                    Message::Response(Response::err(
                        Some(id),
                        RpcError::new(ErrorCode::NotFound, "not scripted"),
                    ))
                    .to_line(),
                ),
            }
        }
    }
}

/// A daemon serving `world` on a socket in `dir`, and a client of it.
pub fn start(rt: &tokio::runtime::Runtime, dir: &tempfile::TempDir, world: &Arc<World>) -> Client {
    let socket = dir.path().join("x100d.sock");
    rt.block_on(async {
        let listener = UnixListener::bind(&socket).unwrap();
        tokio::spawn(serve(listener, Arc::clone(world)));
        Client::connect(Options::new(&socket, "test"))
            .await
            .unwrap()
    })
}
