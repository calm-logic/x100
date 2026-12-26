use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::{
    UnixListener,
    unix::{OwnedReadHalf, OwnedWriteHalf},
};
use x100_client::{Client, Options};
use x100_core::event::{DaemonEvent, Envelope, Seq};
use x100_core::fold::{Waiting, WaitingKind};
use x100_core::id::ProjectId;
use x100_core::need::{How, Need, Settled};
use x100_core::party::Actor;
use x100_core::settings::DaemonSetting;
use x100_core::testing::START;
use x100_core::thread::{ItemBody, NewThreadItem, Pos, ThreadAddress, ThreadItem};
use x100_proto::{
    Call, ClosedBecause, Cursor, EventNotice, Hello, Id, Message, Method, Notice, Request,
    Response, Snapshot, Subscribe, SubscribeThread, Subscribed, SubscriptionClosed, SubscriptionId,
    ThreadNotice, ThreadSubscribed,
};

async fn send(write: &mut OwnedWriteHalf, message: Message) {
    write
        .write_all(format!("{}\n", message.to_line()).as_bytes())
        .await
        .unwrap();
}

fn paused() -> Need {
    Need::open(Waiting {
        kind: WaitingKind::Paused,
        since: START,
    })
}

async fn serve(listener: UnixListener, project: ProjectId, mut pause: Need) {
    let (stream, _) = listener.accept().await.unwrap();
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    let mut follows = 0;
    while let Some(line) = lines.next_line().await.unwrap() {
        let Message::Request(request) = Message::parse(&line).unwrap() else {
            panic!("expected a request");
        };
        let (answer, rows) = match request.call {
            Call::Hello(_) => (
                serde_json::to_value(x100_proto::handshake::welcome()).unwrap(),
                vec![],
            ),
            Call::Subscribe(_) => (
                serde_json::json!({"subscription": 1, "snapshot": Snapshot::default()}),
                vec![],
            ),
            Call::SubscribeThread(s) => {
                follows += 1;
                assert_eq!(s.project, project);
                assert_eq!(s.thread, ThreadAddress::lead());
                let (after, refresh): (Option<Pos>, &[_]) = match follows {
                    1 => (None, &[]),
                    2 => (Some(Pos(2)), &[Pos(1)]),
                    3 => (Some(Pos(3)), &[Pos(1)]),
                    4 => (Some(Pos(4)), &[]),
                    _ => panic!("expected four consecutive pieces of the same backlog"),
                };
                assert_eq!(s.after, after);
                assert_eq!(s.refresh, refresh);
                if follows == 3 {
                    pause.settled = Some(Settled {
                        at: START,
                        by: Actor::Builder,
                        how: How::Resumed,
                    });
                }
                let card = || pause.item("need:0".into()).into_stored(Pos(1), Seq(1));
                let position = Pos(follows + 1);
                let post = NewThreadItem::for_lead(
                    format!("post:{follows}"),
                    None,
                    None,
                    "builder",
                    START,
                    ItemBody::Text {
                        text: "post".into(),
                    },
                )
                .into_stored(position, Seq(position.0));
                let mut rows = vec![post];
                if follows == 1 {
                    rows.insert(0, card());
                }
                let reply = ThreadSubscribed {
                    subscription: SubscriptionId(follows + 1),
                    info: None,
                    refreshed: refresh.iter().map(|_| card()).collect(),
                };
                (serde_json::to_value(reply).unwrap(), rows)
            }
            Call::Unsubscribe(_) if follows == 4 => return,
            other => panic!("unexpected {other:?}"),
        };
        send(
            &mut write,
            Message::Response(Response {
                id: Some(request.id),
                outcome: Ok(answer),
            }),
        )
        .await;
        if let Some(last) = rows.last() {
            let subscription = SubscriptionId(follows + 1);
            send(
                &mut write,
                Message::Notice(Notice::ThreadRows(ThreadNotice {
                    subscription,
                    cursor: Some(last.position),
                    rows,
                })),
            )
            .await;
            if follows < 4 {
                send(
                    &mut write,
                    Message::Notice(Notice::Closed(SubscriptionClosed {
                        subscription,
                        because: ClosedBecause::Lagged,
                    })),
                )
                .await;
            }
        }
    }
}

#[tokio::test]
async fn a_lead_follow_makes_progress_through_repeated_lag_and_recovers_an_in_place_settlement() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("x100d.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let project = ProjectId::from_u128(1);
    let pause = paused();
    let server = tokio::spawn(serve(listener, project, pause));
    tokio::time::timeout(Duration::from_secs(5), async {
        let client = Client::connect(Options::new(&socket, "lag-test"))
            .await
            .unwrap();
        let mut stream = client
            .follow_thread(project, ThreadAddress::lead(), None)
            .await
            .unwrap();
        let mut received = Vec::new();
        while let Some((cursor, row)) = stream.next().await {
            let ThreadItem {
                position,
                streaming,
                ..
            } = row;
            received.push((cursor.unwrap().0, position.0, streaming));
            if position == Pos(5) {
                break;
            }
        }
        assert_eq!(
            received,
            [
                (1, 1, true),
                (2, 2, false),
                (2, 1, true),
                (3, 3, false),
                (3, 1, false),
                (4, 4, false),
                (5, 5, false),
            ],
        );
        drop(stream);
        server.await.unwrap();
    })
    .await
    .unwrap();
}

struct Peer {
    lines: Lines<BufReader<OwnedReadHalf>>,
    write: OwnedWriteHalf,
}

impl Peer {
    async fn accept(listener: &UnixListener) -> Self {
        let (stream, _) = listener.accept().await.unwrap();
        let (read, write) = stream.into_split();
        Self {
            lines: BufReader::new(read).lines(),
            write,
        }
    }

    async fn request(&mut self) -> Request {
        let line = self.lines.next_line().await.unwrap().expect("a request");
        let Message::Request(request) = Message::parse(&line).unwrap() else {
            panic!("expected a request");
        };
        request
    }

    async fn answer<M: Method>(&mut self, id: Id, result: M::Result) {
        send(
            &mut self.write,
            Message::Response(Response::ok::<M>(id, &result)),
        )
        .await;
    }

    async fn hello(&mut self) {
        let request = self.request().await;
        assert!(matches!(request.call, Call::Hello(_)));
        self.answer::<Hello>(request.id, x100_proto::handshake::welcome())
            .await;
    }

    async fn events(&mut self, subscription: u64, resume: Option<Cursor>) {
        let request = self.request().await;
        self.events_reply(request, subscription, resume).await;
    }

    async fn events_reply(&mut self, request: Request, subscription: u64, resume: Option<Cursor>) {
        let snapshot = resume.is_none().then(Snapshot::default);
        assert_eq!(
            request.call,
            Call::Subscribe(Subscribe { resume, only: None })
        );
        self.answer::<Subscribe>(
            request.id,
            Subscribed {
                subscription: SubscriptionId(subscription),
                snapshot,
                added: Default::default(),
            },
        )
        .await;
    }

    async fn thread(&mut self, project: ProjectId, after: Option<Pos>, refresh: Vec<Pos>) -> Id {
        let request = self.request().await;
        assert_eq!(
            request.call,
            Call::SubscribeThread(SubscribeThread {
                project,
                thread: ThreadAddress::lead(),
                after,
                refresh,
            })
        );
        request.id
    }

    async fn followed(&mut self, id: Id, subscription: u64, refreshed: Vec<ThreadItem>) {
        self.answer::<SubscribeThread>(
            id,
            ThreadSubscribed {
                subscription: SubscriptionId(subscription),
                info: None,
                refreshed,
            },
        )
        .await;
    }

    async fn closed(&mut self, subscription: u64, because: ClosedBecause) {
        send(
            &mut self.write,
            Message::Notice(Notice::Closed(SubscriptionClosed {
                subscription: SubscriptionId(subscription),
                because,
            })),
        )
        .await;
    }

    async fn event(&mut self, subscription: u64, seq: u64) {
        send(
            &mut self.write,
            Message::Notice(Notice::Event(EventNotice::Daemon {
                subscription: SubscriptionId(subscription),
                envelope: Envelope {
                    seq: Seq(seq),
                    at: START,
                    by: Actor::Builder,
                    event: DaemonEvent::SettingChanged(DaemonSetting::DesktopNotifications(false)),
                },
            })),
        )
        .await;
    }
}

#[tokio::test]
async fn lag_during_resubscribe_recovers_all_follows_without_a_wake_up_notice() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("x100d.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let project = ProjectId::from_u128(1);
    let server = tokio::spawn(async move {
        let mut peer = Peer::accept(&listener).await;
        peer.hello().await;
        peer.events(1, None).await;
        let mut pause = paused();
        let id = peer.thread(project, None, vec![]).await;
        peer.followed(id, 2, vec![]).await;
        send(
            &mut peer.write,
            Message::Notice(Notice::ThreadRows(ThreadNotice {
                subscription: SubscriptionId(2),
                rows: vec![pause.item("need:0".into()).into_stored(Pos(1), Seq(1))],
                cursor: Some(Pos(1)),
            })),
        )
        .await;
        let id = peer.thread(project, None, vec![]).await;
        peer.followed(id, 3, vec![]).await;

        peer.closed(2, ClosedBecause::Lagged).await;
        let id = peer.thread(project, Some(Pos(1)), vec![Pos(1)]).await;
        peer.closed(1, ClosedBecause::Lagged).await;
        pause.settled = Some(Settled {
            at: START,
            by: Actor::Builder,
            how: How::Resumed,
        });
        peer.followed(
            id,
            4,
            vec![pause.item("need:0".into()).into_stored(Pos(1), Seq(1))],
        )
        .await;

        let events = peer.request().await;
        peer.closed(3, ClosedBecause::Lagged).await;
        peer.events_reply(events, 5, Some(Cursor::default())).await;
        let id = peer.thread(project, None, vec![]).await;
        peer.closed(5, ClosedBecause::Lagged).await;
        peer.followed(id, 6, vec![]).await;
        peer.events(7, Some(Cursor::default())).await;
        peer.event(7, 1).await;
    });
    let wait = Duration::from_secs(5);
    tokio::time::timeout(wait, async {
        let client = Client::connect(Options::new(&socket, "overlapping-lag"))
            .await
            .unwrap();
        let mut lead = client
            .follow_thread(project, ThreadAddress::lead(), None)
            .await
            .unwrap();
        let _other = client
            .follow_thread(project, ThreadAddress::lead(), None)
            .await
            .unwrap();
        assert!(lead.next().await.unwrap().1.streaming);
        let (cursor, settled) = lead.next().await.unwrap();
        assert_eq!(cursor, Some(Pos(1)));
        assert_eq!(settled.position, Pos(1));
        assert!(!settled.streaming);
        client
            .wait_for(wait, |s| s.daemon.seq().filter(|seq| *seq == Seq(1)))
            .await
            .unwrap();
        server.await.unwrap();
    })
    .await
    .unwrap();
}

async fn reconnect_during_follow(snapshot_needed: bool, initial: bool) {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("x100d.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let project = ProjectId::from_u128(1);
    let server = tokio::spawn(async move {
        let mut peer = Peer::accept(&listener).await;
        peer.hello().await;
        peer.events(1, None).await;
        let id = peer.thread(project, None, vec![]).await;
        if !initial {
            peer.followed(id, 2, vec![]).await;
            peer.closed(2, ClosedBecause::Lagged).await;
            let _ = peer.thread(project, None, vec![]).await;
        }
        if snapshot_needed {
            peer.event(1, 2).await;
        } else {
            peer.closed(1, ClosedBecause::Shutdown).await;
        }

        let mut next = Peer::accept(&listener).await;
        next.hello().await;
        next.events(1, (!snapshot_needed).then(Cursor::default))
            .await;
        let id = next.thread(project, None, vec![]).await;
        next.followed(id, 2, vec![]).await;
        send(
            &mut next.write,
            Message::Notice(Notice::ThreadRows(ThreadNotice {
                subscription: SubscriptionId(2),
                rows: vec![paused().item("need:0".into()).into_stored(Pos(1), Seq(1))],
                cursor: Some(Pos(1)),
            })),
        )
        .await;
        next.event(1, 1).await;
    });
    let wait = Duration::from_secs(5);
    tokio::time::timeout(wait, async {
        let client = Client::connect(Options::new(&socket, "interrupted-resubscribe"))
            .await
            .unwrap();
        let mut lead = client
            .follow_thread(project, ThreadAddress::lead(), None)
            .await
            .unwrap();
        let (cursor, row) = lead.next().await.unwrap();
        assert_eq!(cursor, Some(Pos(1)));
        assert_eq!(row.position, Pos(1));
        assert!(row.streaming);
        client
            .wait_for(wait, |s| s.daemon.seq().filter(|seq| *seq == Seq(1)))
            .await
            .unwrap();
        server.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn shutdown_during_resubscribe_reconnects_without_waiting_for_the_reply() {
    reconnect_during_follow(false, false).await;
}

#[tokio::test]
async fn out_of_order_event_during_resubscribe_reconnects_for_a_fresh_snapshot() {
    reconnect_during_follow(true, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_initial_follow_is_retained_when_a_bad_event_interrupts_its_reply() {
    reconnect_during_follow(true, true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_initial_follow_is_retained_when_shutdown_interrupts_its_reply() {
    reconnect_during_follow(false, true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_can_finish_while_two_threads_repeatedly_lag() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("x100d.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let project = ProjectId::from_u128(1);
    let (started, ready) = tokio::sync::oneshot::channel();
    let (finish, mut done) = tokio::sync::oneshot::channel();
    let mut started = Some(started);
    let server = tokio::spawn(async move {
        let mut peer = Peer::accept(&listener).await;
        peer.hello().await;
        peer.events(1, None).await;
        for sub in [2, 3] {
            let id = peer.thread(project, None, vec![]).await;
            peer.followed(id, sub, vec![]).await;
        }
        peer.closed(2, ClosedBecause::Lagged).await;
        for sub in 4.. {
            let id = peer.thread(project, None, vec![]).await;
            if done.try_recv().is_ok() {
                peer.followed(id, sub, vec![]).await;
                peer.event(1, 1).await;
                break;
            }
            peer.closed(sub - 1, ClosedBecause::Lagged).await;
            peer.followed(id, sub, vec![]).await;
            if sub == 7 {
                started.take().unwrap().send(()).unwrap();
            }
        }
    });
    let wait = Duration::from_secs(5);
    tokio::time::timeout(wait, async {
        let client = Client::connect(Options::new(&socket, "continuous-lag"))
            .await
            .unwrap();
        let _lead = client
            .follow_thread(project, ThreadAddress::lead(), None)
            .await
            .unwrap();
        let _other = client
            .follow_thread(project, ThreadAddress::lead(), None)
            .await
            .unwrap();
        ready.await.unwrap();
        assert!(client.recheck().await.is_none());
        finish.send(()).unwrap();
        client
            .wait_for(wait, |s| s.daemon.seq().filter(|seq| *seq == Seq(1)))
            .await
            .unwrap();
        server.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_client_on_demand_gives_up_on_a_project_the_daemon_never_sends() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("x100d.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let project = ProjectId::from_u128(1);
    let server = tokio::spawn(async move {
        let mut peer = Peer::accept(&listener).await;
        peer.hello().await;
        let first = peer.request().await;
        let light = Subscribe {
            resume: None,
            only: Some([].into()),
        };
        assert_eq!(first.call, Call::Subscribe(light));
        let subscribed = Subscribed {
            subscription: SubscriptionId(1),
            snapshot: Some(Snapshot::default()),
            added: Default::default(),
        };
        peer.answer::<Subscribe>(first.id, subscribed).await;
        assert!(matches!(peer.request().await.call, Call::Unsubscribe(_)));
        let Call::Subscribe(asked) = peer.request().await.call else {
            panic!("expected a subscription");
        };
        assert_eq!(asked.only, Some([project].into()));
        peer
    });
    let mut options = Options::new(&socket, "hold-test").on_demand();
    options.startup_timeout = Duration::from_millis(500);
    let client = Client::connect(options).await.unwrap();
    let held = tokio::time::timeout(Duration::from_secs(20), client.hold(project)).await;
    assert!(
        matches!(held, Ok(Err(x100_client::ClientError::Timeout))),
        "{held:?}"
    );
    server.await.unwrap();
}
