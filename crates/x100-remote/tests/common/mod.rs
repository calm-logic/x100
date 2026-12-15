#![allow(dead_code)]

use std::future::pending;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use x100_remote::{
    Address, Chunk, Directory, Found, OperationId, Outcome, Output, Run, RunError, Ssh, Stream,
    Target,
};

pub fn operation() -> OperationId {
    static N: AtomicU32 = AtomicU32::new(0);
    format!(
        "t{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )
    .parse()
    .unwrap()
}

pub fn command(text: &str) -> Run {
    Run {
        operation: operation(),
        command: text.parse().unwrap(),
        directory: Directory::home(),
        limit: Duration::from_secs(60),
        keep: 64 * 1024,
    }
}

pub async fn confirmed(ssh: &Ssh, address: Address) -> Target {
    let host_key = ssh.scan(&address).await.unwrap().remove(0);
    ssh.confirm(&address, &host_key).await.unwrap();
    Target { address, host_key }
}

pub async fn run(ssh: &Ssh, target: &Target, run: &Run) -> Result<(Outcome, Output), RunError> {
    ssh.run(target, run, &mut |_| {}, pending()).await
}

pub async fn stdout_of(ssh: &Ssh, target: &Target, text: &str) -> String {
    let (outcome, output) = run(ssh, target, &command(text)).await.unwrap();
    assert_eq!(
        outcome,
        Outcome::Exited(0),
        "{text}: {}",
        text_of(&output.stderr.bytes)
    );
    text_of(&output.stdout.bytes)
}

pub async fn over(ssh: &Ssh, target: &Target, operation: &OperationId) -> Found {
    for _ in 0..60 {
        let found = ssh.find(target, operation).await.unwrap();
        if found != Found::Running {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("{operation} still runs after 15 s");
}

pub async fn run_until_heard(
    ssh: &Ssh,
    target: &Target,
    run: &Run,
    word: &str,
) -> Result<(Outcome, Output), RunError> {
    let heard = tokio::sync::Notify::new();
    let mut seen = Vec::new();
    let mut sink = |chunk: Chunk<'_>| {
        if chunk.stream == Stream::Stdout {
            seen.extend_from_slice(chunk.bytes);
        }
        if text_of(&seen).contains(word) {
            heard.notify_one();
        }
    };
    ssh.run(target, run, &mut sink, heard.notified()).await
}

pub async fn drop_once_heard(ssh: &Ssh, target: &Target, run: &Run, word: &str) {
    let heard = tokio::sync::Notify::new();
    let mut sink = |chunk: Chunk<'_>| {
        if text_of(chunk.bytes).contains(word) {
            heard.notify_one();
        }
    };
    tokio::select! {
        ended = ssh.run(target, run, &mut sink, pending()) => panic!("it ended: {ended:?}"),
        () = heard.notified() => {}
    }
}

pub fn text_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}
