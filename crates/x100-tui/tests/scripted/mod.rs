use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::{broadcast, mpsc};
use x100_client::{Client, Options};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::id::RunId;
use x100_core::testing::{FERNLEAF, START, daemon_log, fernleaf};
use x100_core::thread::{
    Capture, ItemBody as Item, Pos, ThreadInfo, ThreadItem as Row, ThreadKey, ThreadKind,
    ThreadState, Visibility,
};
use x100_core::time::Timestamp;
use x100_proto::{
    Call, ErrorCode, Id, Message, Notice, Response, RpcError, Snapshot, SubscriptionId, ThreadList,
    ThreadNotice, ThreadSubscribed,
};

#[derive(Debug, Clone, Copy)]
pub enum Plan {
    Refuse,
    Cut(usize),
    Serve,
    Trickle(usize),
}

pub struct World {
    pub snapshot: Snapshot,
    pub infos: Vec<ThreadInfo>,
    pub rows: HashMap<ThreadKey, Vec<Row>>,
    pub plans: Mutex<HashMap<ThreadKey, VecDeque<Plan>>>,
    pub push: broadcast::Sender<(ThreadKey, Row)>,
}

pub fn row(pos: u64, body: Item) -> Row {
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
        at: Timestamp::from_millis(START.as_millis() + pos),
        visibility: Visibility::RunPrivate,
        item_id: format!("row-{pos}"),
        streaming: false,
        read_state: None,
        after: x100_core::event::Seq(pos),
        body,
    }
}

pub fn text(pos: u64, text: impl Into<String>) -> Row {
    row(pos, Item::Text { text: text.into() })
}

pub fn world(runs: usize) -> (World, Vec<ThreadKey>) {
    let f = fernleaf();
    let project = ProjectState::fold(&f.log).expect("the log folds");
    let daemon = DaemonState::fold(&daemon_log(START)).expect("the daemon's log folds");
    let keys: Vec<ThreadKey> = (0..runs)
        .map(|i| ThreadKey::run(f.research, RunId::from_u128(0x9000 + i as u128)))
        .collect();
    let infos = keys
        .iter()
        .enumerate()
        .map(|(i, key)| ThreadInfo {
            key: key.clone(),
            run: None,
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
    let last = rows.iter().map(|r| r.position).max();
    Message::Notice(Notice::ThreadRows(ThreadNotice {
        subscription,
        rows,
        cursor: last,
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
                    let Some(key) = s.thread.run_key().cloned() else {
                        let subscription =
                            SubscriptionId(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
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
                        .get_mut(&key)
                        .and_then(VecDeque::pop_front)
                        .unwrap_or(Plan::Serve);
                    let info = w.infos.iter().find(|i| i.key == key).cloned();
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
                        .get(&key)
                        .into_iter()
                        .flatten()
                        .filter(|r| r.position.0 > after)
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
                        subscribed.insert(key, subscription);
                        continue;
                    }
                    send(rows_notice(subscription, rows));
                    if matches!(plan, Plan::Cut(_)) {
                        tokio::task::yield_now().await;
                        break 'connection;
                    }
                    subscribed.insert(key, subscription);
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
