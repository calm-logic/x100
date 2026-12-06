//! A client and a daemon of different builds: the client library ends the connection and names
//! both builds, at the start and when a daemon of another build takes the socket later, and
//! connects again once the daemon is its own build. The other build is the daemon the owner ran
//! on 2026-11-14, whose answer to a hello is played here.

#[path = "../../x100-proto/tests/common/old_daemon.rs"]
mod old_daemon;

mod common;

use common::*;
use old_daemon::old_daemon;
use x100_client::{Change, Client, ClientError, Options};
use x100_proto::{BUILD, PROTOCOL_VERSION};

fn options(env: &Env) -> Options {
    let mut options = Options::new(env.socket(), "test");
    options.startup_timeout = STARTUP;
    options
}

#[tokio::test(flavor = "multi_thread")]
async fn a_daemon_of_another_build_is_named_at_the_start_and_nothing_is_shown_from_it() {
    let env = Env::new();
    std::fs::create_dir_all(&env.data).unwrap();
    old_daemon(&env.socket());
    let refused = Client::connect(options(&env)).await.err().expect("refused");
    let ClientError::Mismatch(m) = &refused else {
        panic!("{refused:?}");
    };
    assert_eq!(
        (m.client.protocol, m.daemon.protocol),
        (PROTOCOL_VERSION, 1)
    );
    assert_eq!(
        refused.to_string(),
        format!(
            "this x100 is build {BUILD} and the daemon is a build of protocol 1, from before \
             builds were compared, and they must be the same build: stop the daemon (x100d) and \
             start x100 again, which starts the daemon built with it"
        )
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_daemon_of_another_build_that_takes_the_socket_later_is_named_until_its_own_is_back() {
    let env = Env::new();
    let mut daemon = env.spawn();
    let client = env.client().await;
    assert_eq!(client.mismatch(), None, "the same build connects as before");
    let mut changes = client.changes();

    daemon.terminate();
    old_daemon(&env.socket());
    let m = client
        .wait_for(WAIT, |_| client.mismatch())
        .await
        .expect("the client says the daemon is another build");
    assert_eq!(m.daemon.build, None);
    let mut down = false;
    while let Ok(change) = changes.try_recv() {
        down |= change == Change::Connection { connected: false };
    }
    assert!(down, "the connection is down");

    std::fs::remove_file(env.socket()).unwrap();
    let mut daemon = env.spawn();
    client
        .wait_for(WAIT, |_| client.mismatch().is_none().then_some(()))
        .await
        .expect("its own build is back");
    client
        .request(x100_proto::GetDaemon {})
        .await
        .expect("and is used as before");
    daemon.terminate();
}

/// Sends a single `hello` line to `socket` and reads back the response JSON.
async fn raw_hello(socket: &std::path::Path, params: serde_json::Value) -> serde_json::Value {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let stream = tokio::net::UnixStream::connect(socket)
        .await
        .expect("socket connects");
    let (read, mut write) = stream.into_split();
    let req = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "hello", "params": params});
    write
        .write_all(format!("{req}\n").as_bytes())
        .await
        .unwrap();
    let mut line = String::new();
    BufReader::new(read).read_line(&mut line).await.unwrap();
    serde_json::from_str(line.trim_end()).expect("valid json response")
}

#[tokio::test(flavor = "multi_thread")]
async fn an_idle_daemon_stops_on_replace_if_idle_and_a_busy_daemon_stays_up() {
    let env = Env::new();
    let mut daemon = env.spawn();

    // While another client is connected, an outdated client with `replace_if_idle: true` must not
    // stop the daemon, and the refusal names why.
    let other_client = env.client().await;
    let busy_reply = raw_hello(
        &env.socket(),
        serde_json::json!({
            "client": "x100-app",
            "protocol": PROTOCOL_VERSION,
            "build": "000000000000",
            "replace_if_idle": true,
        }),
    )
    .await;
    let data = &busy_reply["error"]["data"];
    assert_eq!(data["replacing"], false, "{busy_reply}");
    assert_eq!(data["busy"], "1 other client connected", "{busy_reply}");
    // The existing client still works untouched.
    other_client
        .request(x100_proto::GetDaemon {})
        .await
        .expect("busy daemon stayed alive");

    // Once no other client is connected, `replace_if_idle: true` shuts the daemon down cleanly.
    drop(other_client);
    let until = std::time::Instant::now() + WAIT;
    loop {
        let reply = raw_hello(
            &env.socket(),
            serde_json::json!({
                "client": "x100-app",
                "protocol": PROTOCOL_VERSION,
                "build": "000000000000",
                "replace_if_idle": true,
            }),
        )
        .await;
        if reply["error"]["data"]["replacing"] == true {
            break;
        }
        assert!(
            std::time::Instant::now() < until,
            "daemon never became idle: {reply}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }

    // The daemon exits cleanly on its own.
    let until = std::time::Instant::now() + WAIT;
    loop {
        if let Some(status) = daemon.try_wait() {
            assert!(status.success(), "exited with {status}");
            break;
        }
        assert!(std::time::Instant::now() < until, "daemon did not exit");
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn client_connect_replaces_an_idle_mismatched_daemon_and_starts_the_new_one() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;

    let env = Env::new();
    std::fs::create_dir_all(&env.data).unwrap();
    let sock = env.socket();
    let listener = UnixListener::bind(&sock).unwrap();

    // A fake older daemon that honors `replace_if_idle: true`, replies with `replacing: true`,
    // and removes its socket as it exits.
    let sock_for_old = sock.clone();
    let old_thread = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let req: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(req["params"]["replace_if_idle"], true, "{req}");
        let reply = serde_json::json!({
            "jsonrpc": "2.0",
            "id": req["id"],
            "error": {
                "code": x100_proto::ErrorCode::UnsupportedProtocol.number(),
                "message": "different build",
                "data": {
                    "protocol": PROTOCOL_VERSION,
                    "build": "000000000000",
                    "pid": 999999,
                    "replacing": true,
                }
            }
        });
        let mut writer = stream;
        writeln!(writer, "{reply}").unwrap();
        let _ = writer.flush();
        drop(listener);
        let _ = std::fs::remove_file(&sock_for_old);
    });

    let mut args: Vec<std::ffi::OsString> = vec![format!("{}=1", x100d::NO_KEYCHAIN_ENV).into()];
    args.extend(no_integrations().map(|(k, v)| format!("{k}={v}").into()));
    args.push(env!("CARGO_BIN_EXE_x100d").into());
    args.extend(env.daemon_args(std::path::Path::new(env!(
        "CARGO_BIN_EXE_x100d-fake-harness"
    ))));
    let launch = x100_client::Launch {
        program: "env".into(),
        args,
    };
    let mut opts = Options::with_transport(
        x100_client::Transport::Socket {
            path: sock,
            launch: Some(launch),
        },
        "x100-app",
    );
    opts.startup_timeout = STARTUP;

    let client = Client::connect(opts)
        .await
        .expect("client auto-replaces the idle old daemon and connects to the new one");
    old_thread.join().unwrap();
    client
        .request(x100_proto::GetDaemon {})
        .await
        .expect("new daemon answers");

    // Stop the spawned daemon cleanly via its pid file and wait for it to exit.
    let pid: i32 = std::fs::read_to_string(env.data.join("x100d.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(pid),
        nix::sys::signal::Signal::SIGTERM,
    )
    .unwrap();
    gone(&[pid as u32]).await;
}
