mod common;

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use common::*;
use serde_json::json;
use x100_core::effort::Effort;
use x100_core::time::{FakeClock, Timestamp};
use x100_harness::codex::{Codex, CodexConfig};
use x100_harness::testing::{Block, FakeProvider, Reply};
use x100_harness::{CommandLine, CommandWrapper, Harness};

const KEY: &str = "sk-x100-fake-openai-key";
const MODEL: &str = "gpt-6-luna";

fn command(cmd: &str) -> Block {
    Block::Tool {
        name: "exec_command".into(),
        input: json!({ "cmd": cmd }),
    }
}

#[tokio::test]
#[ignore = "writes the recording named by X100_RECORD_TO"]
async fn record_codex_tool_usage() {
    let Some(program) = installed("codex") else {
        return;
    };
    let to = PathBuf::from(std::env::var("X100_RECORD_TO").expect("X100_RECORD_TO"));
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    let home = dir.path().join("home");
    for d in [&work, &home] {
        std::fs::create_dir(d).unwrap();
    }
    std::fs::write(work.join("notes.md"), "alpha\nbeta\ngamma\n").unwrap();
    let provider = FakeProvider::start().await.unwrap();
    let mut config = CodexConfig::new();
    config.program = program;
    config.base_url = format!("{}/v1", provider.url());
    config.inherit_env = vec!["PATH".into()];
    let harness = Codex::new(config, Arc::new(FakeClock::new(Timestamp::from_millis(1))));

    provider.reply(Reply::Blocks(vec![command("cat notes.md")]));
    provider.reply(Reply::Blocks(vec![
        command("echo one && echo two"),
        command("echo \"naïve café\" | head -n 1"),
    ]));
    provider.reply(Reply::Text("Read them.".into()));
    provider.reply(Reply::Text(
        "Summary: read notes and ran two commands.".into(),
    ));
    provider.reply(Reply::Blocks(vec![command("echo after")]));
    provider.reply(Reply::Text("Finished.".into()));

    let mut spec = spec(1, &work, MODEL, Effort::Low);
    spec.env = vec![
        ("HOME".into(), home.display().to_string()),
        ("OPENAI_API_KEY".into(), KEY.into()),
        ("HTTPS_PROXY".into(), provider.url()),
        ("HTTP_PROXY".into(), provider.url()),
        ("NO_PROXY".into(), "127.0.0.1,localhost".into()),
    ];
    let log = to.display().to_string();
    spec.wrap = CommandWrapper::new(move |line: CommandLine| {
        let mut args: Vec<OsString> = vec![
            "-c".into(),
            format!("\"$@\" | tee -a '{log}'").into(),
            "sh".into(),
            line.program.into(),
        ];
        args.extend(line.args);
        CommandLine {
            program: "/bin/sh".into(),
            args,
        }
    });
    let mut handle = harness.start(spec).await.unwrap();
    handle.turn("Read the notes.").await.unwrap();
    until_end(&mut handle).await;
    handle.control().compact().await.unwrap();
    until_end(&mut handle).await;
    handle.turn("Once more.").await.unwrap();
    until_end(&mut handle).await;
    handle.stop().await;
}
