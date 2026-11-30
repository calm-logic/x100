//! Control when the project notice arrives, independently of the reply that names its sequence.

use std::future::{Future, poll_fn};
use std::task::Poll;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::UnixListener;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use x100_client::{Change, Client, ClientError, Options};
use x100_core::event::{DaemonEvent, Envelope, ProjectEvent, Seq};
use x100_core::fold::ProjectState;
use x100_core::id::ProjectId;
use x100_core::party::Actor;
use x100_core::testing::fernleaf;
use x100_core::time::Timestamp;
use x100_proto::{
    Call, Cursor, EventNotice, GetCursor, Hello, Message, Method, Notice, Request, Response,
    Snapshot, Subscribe, Subscribed, SubscriptionId, Welcome,
};

const WAIT: Duration = Duration::from_secs(10);
const PROJECT: ProjectId = ProjectId::from_u128(1);
const SUB: SubscriptionId = SubscriptionId(1);

struct Wire {
    read: Lines<BufReader<OwnedReadHalf>>,
    write: OwnedWriteHalf,
}

impl Wire {
    async fn accept(listener: &UnixListener, welcome: Welcome) -> Self {
        let (socket, _) = listener.accept().await.unwrap();
        let (read, write) = socket.into_split();
        let mut wire = Self {
            read: BufReader::new(read).lines(),
            write,
        };
        let hello = wire.request().await;
        assert!(matches!(hello.call, Call::Hello(_)));
        wire.reply::<Hello>(hello, welcome).await;
        wire
    }

    async fn request(&mut self) -> Request {
        let line = self.read.next_line().await.unwrap().unwrap();
        let Message::Request(request) = Message::parse(&line).unwrap() else {
            panic!("expected a request: {line}");
        };
        request
    }

    async fn send(&mut self, message: Message) {
        self.write
            .write_all(format!("{}\n", message.to_line()).as_bytes())
            .await
            .unwrap();
    }

    async fn reply<M: Method>(&mut self, request: Request, result: M::Result) {
        assert_eq!(request.call.method(), M::NAME);
        self.send(Message::Response(Response::ok::<M>(request.id, &result)))
            .await;
    }

    async fn subscribe(&mut self, snapshot: Option<Snapshot>) {
        let request = self.request().await;
        self.reply::<Subscribe>(
            request,
            Subscribed {
                subscription: SUB,
                snapshot,
            },
        )
        .await;
    }
}

fn event<E>(seq: Seq, event: E) -> Envelope<E> {
    Envelope {
        seq,
        at: Timestamp::from_millis(1_000 + seq.0),
        by: Actor::Builder,
        event,
    }
}

#[tokio::test]
async fn catch_up_waits_for_a_held_notice_and_refuses_a_lost_connection() {
    tokio::time::timeout(WAIT, async {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("x100d.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let (client, ready) = Client::start(Options::new(socket, "test"));
        let mut changes = client.changes();

        let mut project = ProjectState::fold(&fernleaf().log[..1]).unwrap();
        let paused = Seq(project.seq().unwrap().0 + 1);
        project.apply(&event(paused, ProjectEvent::Paused)).unwrap();
        let resumed = Seq(paused.0 + 1);
        let mut snapshot = Snapshot::default();
        snapshot
            .daemon
            .apply(&event(
                Seq(1),
                DaemonEvent::ProjectAdded { project: PROJECT },
            ))
            .unwrap();
        snapshot.projects.insert(PROJECT, project);
        let mut wire = Wire::accept(&listener, x100_proto::handshake::welcome()).await;
        wire.subscribe(Some(snapshot)).await;
        ready.await.unwrap().unwrap();

        for daemon_seq in [Seq(2), Seq(3)] {
            let read = client.catch_up(WAIT);
            tokio::pin!(read);
            assert!(
                poll_fn(|cx| Poll::Ready(read.as_mut().poll(cx)))
                    .await
                    .is_pending()
            );
            let request = wire.request().await;
            wire.reply::<GetCursor>(
                request,
                Cursor {
                    daemon: Some(daemon_seq),
                    projects: [(PROJECT, resumed)].into(),
                },
            )
            .await;
            // Wait for the client to process a notice sent after the cursor response. The
            // project's resume notice is still held, so the cursor response alone cannot suffice.
            wire.send(Message::Notice(Notice::Event(EventNotice::Daemon {
                subscription: SUB,
                envelope: event(
                    daemon_seq,
                    DaemonEvent::ProjectAdded {
                        project: ProjectId::from_u128(u128::from(daemon_seq.0)),
                    },
                ),
            })))
            .await;
            client
                .wait_for(WAIT, |s| (s.daemon.seq() == Some(daemon_seq)).then_some(()))
                .await
                .unwrap();
            assert_eq!(client.project(PROJECT).unwrap().seq(), Some(paused));
            assert!(
                poll_fn(|cx| Poll::Ready(read.as_mut().poll(cx)))
                    .await
                    .is_pending()
            );

            if daemon_seq == Seq(2) {
                drop(wire);
                assert!(matches!(read.await, Err(ClientError::Disconnected)));
                let mut wrong = x100_proto::handshake::welcome();
                wrong.build = "000000000000".into();
                let _wrong_wire = Wire::accept(&listener, wrong).await;
                while client.mismatch().is_none() {
                    changes.recv().await.unwrap();
                }
                assert!(matches!(
                    client.catch_up(WAIT).await,
                    Err(ClientError::Disconnected)
                ));
                wire = Wire::accept(&listener, x100_proto::handshake::welcome()).await;
                wire.subscribe(None).await;
                while client.stale().is_some() {
                    changes.recv().await.unwrap();
                }
            } else {
                wire.send(Message::Notice(Notice::Event(EventNotice::Project {
                    subscription: SUB,
                    project: PROJECT,
                    envelope: event(resumed, ProjectEvent::Resumed),
                })))
                .await;
                read.await.expect("caught up on the same build");
                assert_eq!(client.project(PROJECT).unwrap().seq(), Some(resumed));
            }
        }
    })
    .await
    .expect("scripted handshake, notices and reads complete");
}
