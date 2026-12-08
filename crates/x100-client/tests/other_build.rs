use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::Notify;
use x100_client::link::Stale;
use x100_client::{Client, Options};
use x100_proto::{Call, Message, Response, Snapshot};

const WAIT: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Daemon {
    right: AtomicBool,
    refused: AtomicUsize,
    hang_up: Notify,
}

async fn serve(listener: UnixListener, daemon: Arc<Daemon>) {
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            return;
        };
        let daemon = Arc::clone(&daemon);
        tokio::spawn(async move {
            let (read, mut write) = stream.into_split();
            let mut lines = BufReader::new(read).lines();
            loop {
                let line = tokio::select! {
                    () = daemon.hang_up.notified() => return,
                    line = lines.next_line() => match line {
                        Ok(Some(line)) => line,
                        _ => return,
                    },
                };
                let Ok(Message::Request(request)) = Message::parse(&line) else {
                    panic!("not a request: {line}");
                };
                let result = match request.call {
                    Call::Hello(_) if daemon.right.load(Ordering::SeqCst) => {
                        serde_json::to_value(x100_proto::handshake::welcome()).unwrap()
                    }
                    Call::Hello(_) => {
                        daemon.refused.fetch_add(1, Ordering::SeqCst);
                        serde_json::json!({"daemon": "0.0.0", "protocol": 1})
                    }
                    Call::Subscribe(s) => serde_json::json!({
                        "subscription": 1,
                        "snapshot": s.resume.is_none().then(Snapshot::default),
                    }),
                    other => panic!("unexpected {}", other.method()),
                };
                let answer = Message::Response(Response {
                    id: Some(request.id),
                    outcome: Ok(result),
                })
                .to_line();
                write.write_all(answer.as_bytes()).await.unwrap();
                write.write_all(b"\n").await.unwrap();
            }
        });
    }
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting until {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn refused_long(daemon: &Arc<Daemon>) -> (tempfile::TempDir, Client) {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("x100d.sock");
    daemon.right.store(true, Ordering::SeqCst);
    tokio::spawn(serve(
        UnixListener::bind(&socket).unwrap(),
        Arc::clone(daemon),
    ));
    let client = Client::connect(Options::new(&socket, "test"))
        .await
        .expect("the right build answers first");
    daemon.right.store(false, Ordering::SeqCst);
    daemon.hang_up.notify_waiters();
    until(
        "the client has been refused long enough to back off",
        || daemon.refused.load(Ordering::SeqCst) >= 7,
    )
    .await;
    assert!(
        matches!(client.stale(), Some(Stale::OtherBuild(_))),
        "{:?}",
        client.stale()
    );
    (dir, client)
}

#[tokio::test]
async fn a_recheck_clears_the_other_build_as_soon_as_the_right_daemon_answers() {
    let daemon = Arc::new(Daemon::default());
    let (_dir, client) = refused_long(&daemon).await;
    daemon.right.store(true, Ordering::SeqCst);
    let asked = Instant::now();
    let stale = tokio::time::timeout(WAIT, client.recheck())
        .await
        .expect("the recheck settles");
    assert_eq!(stale, None);
    assert!(
        asked.elapsed() < Duration::from_millis(1_500),
        "the recheck waited out the back-off: {:?}",
        asked.elapsed()
    );
    assert!(client.stale().is_none());
}

#[tokio::test]
async fn a_recheck_with_nothing_at_the_socket_says_lost_not_another_build() {
    let daemon = Arc::new(Daemon::default());
    let (dir, client) = refused_long(&daemon).await;
    std::fs::remove_file(dir.path().join("x100d.sock")).unwrap();
    let stale = tokio::time::timeout(WAIT, client.recheck())
        .await
        .expect("the recheck settles");
    assert_eq!(stale, Some(Stale::Lost));
}
