mod common;

use common::*;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use x100_core::run::Lease;

async fn post(url: &str, path: &str, token: &str, body: Value) -> std::io::Result<String> {
    let authority = url.strip_prefix("http://").expect("an http address");
    let mut stream = TcpStream::connect(authority).await?;
    let body = body.to_string();
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {authority}\r\nContent-Type: application/json\r\n\
         Accept: application/json, text/event-stream\r\nAuthorization: Bearer {token}\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await?;
    Ok(answer)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_daemon_serves_its_tools_on_loopback_and_refuses_strangers() {
    let env = Env::new();
    let config = env.config();
    let daemon = x100d::Daemon::start(config)
        .await
        .expect("the daemon starts");
    let url = daemon.tools_url().to_owned();
    assert!(url.starts_with("http://127.0.0.1:"), "{url}");
    let stop = daemon.stop_handle();
    let task = tokio::spawn(daemon.run());

    let stranger = Lease::first(x100_core::id::RunId::from_u128(42));
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} });
    let answer = post(
        &url,
        &format!("/runs/{}/{}/mcp", stranger.run, stranger.generation),
        "made-up",
        list.clone(),
    )
    .await
    .expect("the tools server answers");
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(answer.contains("was not given to"), "{answer}");
    let nowhere = post(&url, "/elsewhere", "made-up", list.clone())
        .await
        .unwrap();
    assert!(nowhere.starts_with("HTTP/1.1 404"), "{nowhere}");

    stop.now();
    task.await.unwrap();
    assert!(
        post(
            &url,
            &format!("/runs/{}/{}/mcp", stranger.run, stranger.generation),
            "made-up",
            list
        )
        .await
        .is_err(),
        "the port is closed once the daemon has stopped"
    );
}
