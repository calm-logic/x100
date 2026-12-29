use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use x100_client::stack::{self, Item};
use x100_client::waiting::{inbox, open, question_answered};
use x100_client::{Client, Options};
use x100_core::event::{DaemonEvent, Envelope, ProjectEvent, Seq};
use x100_core::fold::{DaemonState, Key, ProjectState, Waiting};
use x100_core::harness::Blocked;
use x100_core::id::{MessageId, ProjectId};
use x100_core::message::{Message as Said, Route};
use x100_core::party::Actor;
use x100_core::testing::{CLAUDE, LogBuilder, daemon_log, fernleaf};
use x100_core::time::Timestamp;
use x100_proto::{Call, Message, NeedList, Response, Snapshot};

const SHIPPING: MessageId = MessageId::from_u128(900);
const CARRIER: MessageId = MessageId::from_u128(800);
const ASKED: [Key; 2] = [Key::Question(SHIPPING), Key::Question(CARRIER)];
const MINUTE: Duration = Duration::from_secs(60);
const CLOCK_WENT_BACK: [Duration; 2] = [Duration::ZERO, Duration::from_secs(5)];

struct Asked {
    first: Vec<Envelope<ProjectEvent>>,
    both: Vec<Envelope<ProjectEvent>>,
    at: Timestamp,
}

fn asked(back: Duration) -> Asked {
    asked_after(MINUTE, back)
}

fn asked_after(wait: Duration, back: Duration) -> Asked {
    let f = fernleaf();
    let mut b = LogBuilder::after(f.log);
    let earlier: Vec<_> = b.state().open_questions().map(|m| m.message.id).collect();
    for question in earlier {
        b.builder_says("Yes.", Some(question));
    }
    b.advance(wait);
    for (id, body) in [(SHIPPING, "Which day?"), (CARRIER, "Which carrier?")] {
        b.push(
            Actor::Agent(f.lead),
            ProjectEvent::MessageSent(Said {
                id,
                route: Route::LeadToBuilder,
                body: body.into(),
                attachments: vec![],
                in_reply_to: None,
                question: Some(x100_core::testing::a_question(["Yes", "No"])),
                thread: None,
                written: None,
                outside: None,
            }),
        );
    }
    let mut both = b.finish();
    let carrier = both.len() - 1;
    let at = both[carrier - 1].at;
    both[carrier].at = at - back;
    Asked {
        first: both[..carrier].to_vec(),
        both,
        at,
    }
}

fn fold(log: &[Envelope<ProjectEvent>]) -> ProjectState {
    ProjectState::fold(log).expect("the log folds")
}

fn blocked_since(at: Timestamp) -> DaemonState {
    let mut log = daemon_log(x100_core::testing::START);
    log.push(Envelope {
        seq: Seq(log.last().expect("events").seq.0 + 1),
        at,
        by: Actor::Daemon,
        event: DaemonEvent::HarnessBlocked {
            harness: CLAUDE,
            why: Blocked::LoginNeeded,
        },
    });
    DaemonState::fold(&log).expect("the daemon's log folds")
}

fn keys(items: &[Item]) -> Vec<Key> {
    items.iter().map(|i| i.key).collect()
}

fn no_id(p: &ProjectState) -> Option<MessageId> {
    question_answered(p, None).map(|m| m.message.id)
}

#[test]
fn the_stack_and_an_answer_with_no_id_take_the_question_asked_first() {
    let daemon = DaemonState::default();
    for back in CLOCK_WENT_BACK {
        let log = asked(back).both;
        let p = fold(&log);
        let items = stack::items(&p, &daemon);
        assert_eq!(keys(&items), ASKED, "{back:?}");
        let shown = stack::settle(&items, None, &[]);
        assert_eq!(stack::reply_target(&items, shown), Some(SHIPPING));
        assert_eq!(no_id(&p), Some(SHIPPING));

        let mut b = LogBuilder::after(log);
        b.builder_says("Monday", no_id(&p));
        let left = stack::items(b.state(), &daemon);
        let next = stack::settle(&left, shown, &keys(&items));
        assert_eq!(stack::reply_target(&left, next), Some(CARRIER));
        assert_eq!(no_id(b.state()), Some(CARRIER));
    }
}

#[test]
fn a_question_that_arrives_never_takes_the_place_of_the_one_on_screen() {
    let daemon = DaemonState::default();
    for back in CLOCK_WENT_BACK {
        let asked = asked(back);
        let before = stack::items(&fold(&asked.first), &daemon);
        let shown = stack::settle(&before, None, &[]);
        assert_eq!(shown, Some(ASKED[0]));
        let after = stack::items(&fold(&asked.both), &daemon);
        for selected in ASKED {
            assert_eq!(
                stack::settle(&after, Some(selected), &keys(&before)),
                Some(selected)
            );
        }
        assert_eq!(stack::position(&after, shown), Some(0), "{back:?}");
    }
}

#[test]
fn a_blocked_harness_takes_its_place_by_time_and_leaves_the_questions_in_order() {
    let second = Duration::from_secs(1);
    let harness = Key::Harness(CLAUDE);
    for back in CLOCK_WENT_BACK {
        let asked = asked(back);
        let p = fold(&asked.both);
        for (since, expected) in [
            (asked.at - second, [harness, ASKED[0], ASKED[1]]),
            (asked.at + second, [ASKED[0], ASKED[1], harness]),
        ] {
            let mut order: Vec<Key> = open(&p, &blocked_since(since))
                .iter()
                .map(Waiting::key)
                .collect();
            order.retain(|k| expected.contains(k));
            assert_eq!(order, expected, "{back:?}");
        }
    }
}

async fn serve(listener: UnixListener, snapshot: Snapshot) {
    loop {
        let (stream, _) = listener.accept().await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut lines = BufReader::new(read).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(Message::Request(request)) = Message::parse(&line) else {
                panic!("not a request: {line}");
            };
            let result = match request.call {
                Call::Hello(_) => serde_json::to_value(x100_proto::handshake::welcome()),
                Call::Subscribe(_) => Ok(serde_json::json!({
                    "subscription": 1,
                    "snapshot": snapshot,
                })),
                Call::OpenNeeds(_) => serde_json::to_value(NeedList { needs: vec![] }),
                other => panic!("unexpected {}", other.method()),
            };
            let answer = Message::Response(Response {
                id: Some(request.id),
                outcome: Ok(result.unwrap()),
            });
            let line = answer.to_line() + "\n";
            write.write_all(line.as_bytes()).await.unwrap();
        }
    }
}

async fn questions_in_inbox(projects: [(ProjectId, ProjectState); 2]) -> Vec<(ProjectId, Key)> {
    let snapshot = Snapshot {
        projects: projects.into(),
        ..Snapshot::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("x100d.sock");
    let daemon = tokio::spawn(serve(UnixListener::bind(&socket).unwrap(), snapshot));
    let client = Client::connect(Options::new(&socket, "test"))
        .await
        .expect("the fake daemon answers");
    let mut order: Vec<_> = inbox(&client)
        .await
        .expect("the inbox is read")
        .into_iter()
        .map(|(p, w)| (p, w.key()))
        .collect();
    order.retain(|(_, k)| ASKED.contains(k));
    daemon.abort();
    order
}

#[tokio::test]
async fn the_inbox_keeps_each_projects_questions_in_the_order_asked() {
    let projects = [1, 2].map(ProjectId::from_u128);
    for back in CLOCK_WENT_BACK {
        let state = fold(&asked(back).both);
        let order = questions_in_inbox(projects.map(|id| (id, state.clone()))).await;
        let expected = projects.map(|p| ASKED.map(|k| (p, k))).concat();
        assert_eq!(order, expected, "{back:?}");
    }
}

#[tokio::test]
async fn a_later_question_in_one_project_never_moves_an_earlier_one_in_another() {
    let [later, earlier] = [1, 2].map(ProjectId::from_u128);
    for back in CLOCK_WENT_BACK {
        let order = questions_in_inbox([
            (later, fold(&asked_after(10 * MINUTE, back).both)),
            (earlier, fold(&asked_after(MINUTE, back).both)),
        ])
        .await;
        let expected = [earlier, later].map(|p| ASKED.map(|k| (p, k))).concat();
        assert_eq!(order, expected, "{back:?}");
    }
}
