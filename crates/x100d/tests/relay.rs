//! `x100d relay`, which a Windows client runs through `wsl.exe` to reach the daemon inside WSL.
//! Here it is the client's subprocess directly: `wsl.exe` adds only the hop into WSL.

mod common;

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::Instant;

use common::*;
use x100_client::{Change, Client, Launch, Options, Transport};
use x100_core::id::ProjectId;
use x100_core::message::Route;
use x100_proto::{
    BUILD, ErrorCode, Hello, Id, Message, PROTOCOL_VERSION, Request, Response, SendChat,
};

/// The relay as the client starts it, with the test's environment given through `env`, which the
/// daemon it starts inherits.
fn relay(env: &Env) -> Launch {
    let mut args: Vec<OsString> = vec![format!("{}=1", x100d::NO_KEYCHAIN_ENV).into()];
    args.extend(no_integrations().map(|(k, v)| format!("{k}={v}").into()));
    args.extend([env!("CARGO_BIN_EXE_x100d").into(), "relay".into()]);
    args.extend(env.daemon_args(path(env!("CARGO_BIN_EXE_x100d-fake-harness"))));
    Launch {
        program: "env".into(),
        args,
    }
}

async fn answered(client: &Client, project: ProjectId, body: &str) {
    let sent = client
        .request(SendChat {
            project,
            body: body.into(),
            attachments: vec![],
            in_reply_to: None,
            model: None,
            effort: None,
        })
        .await
        .expect("the message is taken");
    let reply = client
        .wait_for(WAIT, |s| {
            s.projects[&project]
                .messages()
                .find(|m| {
                    m.message.route == Route::CeoToBuilder
                        && m.message.in_reply_to == Some(sent.message)
                })
                .cloned()
        })
        .await
        .expect("the reply arrives");
    assert!(
        reply.message.body.ends_with(&format!("\n{body}")),
        "{}",
        reply.message.body
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_reaches_the_daemon_through_the_relay_which_starts_it() {
    let env = Env::new();
    let mut options = Options::with_transport(Transport::Relay(relay(&env)), "test");
    options.startup_timeout = WAIT;
    let client = Client::connect(options)
        .await
        .expect("the relay started a daemon");
    uncontained_if_no_sandbox(&client).await;
    let project = create_project(&client, &env, "relayed").await;
    answered(&client, project, "hello").await;

    // A lost connection starts a new relay, and the client resumes where it was.
    let mut changes = client.changes();
    client.reconnect();
    let back = async {
        loop {
            if let Ok(Change::Connection { connected: true }) = changes.recv().await {
                return;
            }
        }
    };
    tokio::time::timeout(WAIT, back)
        .await
        .expect("the client connects again");
    answered(&client, project, "again").await;

    // The daemon outlives the relay and the client.
    drop(client);
    let direct = env.client().await;
    assert!(direct.state().projects.contains_key(&project));
    let pid: i32 = std::fs::read_to_string(env.data.join("x100d.pid"))
        .unwrap()
        .parse()
        .unwrap();
    nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(pid),
        nix::sys::signal::Signal::SIGTERM,
    )
    .unwrap();
    gone(&[pid as u32]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_relay_carries_lines_both_ways_and_ends_when_its_input_does() {
    let env = Env::new();
    let mut daemon = env.spawn();
    // Waits for the daemon to be up.
    drop(env.client().await);
    let mut relay = Command::new(env!("CARGO_BIN_EXE_x100d"))
        .arg("relay")
        .args(env.daemon_args(path(env!("CARGO_BIN_EXE_x100d-fake-harness"))))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("the relay starts");
    let hello = Message::Request(Request {
        id: Id::Number(7),
        call: Hello {
            client: "raw".into(),
            protocol: PROTOCOL_VERSION,
            build: BUILD.into(),
            replace_if_idle: false,
        }
        .into(),
    });
    let mut input = relay.stdin.take().unwrap();
    writeln!(input, "{}", hello.to_line()).unwrap();
    let mut line = String::new();
    BufReader::new(relay.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let Ok(Message::Response(Response {
        id: Some(Id::Number(7)),
        outcome: Ok(welcome),
    })) = Message::parse(line.trim_end())
    else {
        panic!("not a welcome: {line}");
    };
    assert_eq!(welcome["protocol"], PROTOCOL_VERSION);

    drop(input);
    let until = Instant::now() + WAIT;
    let status = loop {
        if let Some(status) = relay.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < until, "the relay is still running");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    assert!(status.success(), "the relay exited with {status}");
    daemon.terminate();
}

/// The relay carries a refusal of another build like any other line, and ends with the
/// connection the daemon closes.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_of_another_build_is_refused_through_the_relay() {
    let env = Env::new();
    let mut daemon = env.spawn();
    drop(env.client().await);
    let mut relay = Command::new(env!("CARGO_BIN_EXE_x100d"))
        .arg("relay")
        .args(env.daemon_args(path(env!("CARGO_BIN_EXE_x100d-fake-harness"))))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("the relay starts");
    let mut input = relay.stdin.take().unwrap();
    // The hello of the build the owner's daemon ran on 2026-11-14.
    writeln!(
        input,
        r#"{{"jsonrpc":"2.0","id":7,"method":"hello","params":{{"client":"x100-app","protocol":1}}}}"#
    )
    .unwrap();
    let mut output = BufReader::new(relay.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    let Ok(Message::Response(Response {
        id: Some(Id::Number(7)),
        outcome: Err(refused),
    })) = Message::parse(line.trim_end())
    else {
        panic!("not a refusal: {line}");
    };
    assert_eq!(refused.code, ErrorCode::UnsupportedProtocol);
    assert_eq!(refused.data.unwrap()["build"], BUILD);
    assert!(
        refused
            .message
            .contains("the client is a build of protocol 1"),
        "{}",
        refused.message
    );
    line.clear();
    assert_eq!(
        output.read_line(&mut line).unwrap(),
        0,
        "the daemon ended it"
    );

    let until = Instant::now() + WAIT;
    let status = loop {
        if let Some(status) = relay.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < until, "the relay is still running");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    assert!(status.success(), "the relay exited with {status}");
    drop(input);
    daemon.terminate();
}
