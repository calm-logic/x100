use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, unix::OwnedWriteHalf};
use x100_client::{Client, Options};
use x100_core::fold::{Waiting, WaitingKind};
use x100_core::id::ProjectId;
use x100_core::need::{How, Need, Settled};
use x100_core::party::Actor;
use x100_core::testing::START;
use x100_core::thread::{ItemBody, NewThreadItem, Pos, ThreadAddress, ThreadItem};
use x100_proto::{
    Call, ClosedBecause, Message, Notice, Response, Snapshot, SubscriptionClosed, SubscriptionId,
    ThreadNotice, ThreadSubscribed,
};

async fn send(write: &mut OwnedWriteHalf, message: Message) {
    write
        .write_all(format!("{}\n", message.to_line()).as_bytes())
        .await
        .unwrap();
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
                let card = || pause.item("need:0".into()).into_stored(Pos(1));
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
                .into_stored(position);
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
    let pause = Need::open(Waiting {
        kind: WaitingKind::Paused,
        since: START,
    });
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
