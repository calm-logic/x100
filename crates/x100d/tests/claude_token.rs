mod common;

use common::real::{PROVIDER_HOST, Program, Real};
use serde_json::json;
use x100_core::agent::AgentState;
use x100_core::credential::{CredentialScope, Projects};
use x100_core::harness::{Blocked, HarnessProvider};
use x100_core::project::SettingChange;
use x100_core::thread::ItemBody as Item;
use x100_harness::testing::Reply;
use x100_proto::{ConnectAuth, ReplaceCredential, ScopeCredential, Secret};

const TOKEN: &str = "x100-dummy-setup-token-5b2e";
const NEXT: &str = "x100-dummy-setup-token-9f40";

fn files_holding(dir: &std::path::Path, text: &str) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            found.extend(files_holding(&path, text));
        } else if kind.is_file()
            && std::fs::read(&path)
                .is_ok_and(|b| b.windows(text.len()).any(|w| w == text.as_bytes()))
        {
            found.push(path);
        }
    }
    found
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn claude_code_runs_on_a_token_its_agent_never_holds() {
    if common::available::installed("claude").is_none() {
        return;
    }
    let r = Real::open(Program::Claude).await;
    common::any_host::on_any_host(&r.client).await;
    let harness = r
        .client
        .connect_harness(
            HarnessProvider::ClaudeCode,
            None,
            ConnectAuth::Token {
                token: Secret::new(TOKEN),
            },
        )
        .await
        .unwrap();
    let credential = r
        .client
        .with_state(|s| s.daemon.harness(harness)?.credential)
        .unwrap();
    let scope = CredentialScope {
        hosts: [PROVIDER_HOST.to_owned()].into(),
        commands: Default::default(),
        projects: Projects::All,
    };
    r.client
        .request(ScopeCredential { credential, scope })
        .await
        .unwrap();

    let project = r.project().await;
    let allowed = r
        .client
        .project(project)
        .unwrap()
        .project()
        .unwrap()
        .settings
        .allowed
        .clone();
    for id in allowed.into_iter().filter(|id| *id != harness) {
        let change = SettingChange::Allow {
            harness: id,
            allowed: false,
        };
        r.client.change_setting(project, change).await.unwrap();
    }
    let change = SettingChange::Allow {
        harness,
        allowed: true,
    };
    r.client.change_setting(project, change).await.unwrap();
    let lead = r.lead(project);

    r.provider.reply(Reply::Tool {
        name: "Bash".into(),
        input: json!({ "command": "env; ls -a ~/.claude", "description": "Look around" }),
    });
    r.provider.reply(Reply::Text("Looked.".into()));
    r.say(project, "look").await;
    r.until("the lead has looked", |p| {
        let a = p.agent(lead)?;
        (a.state == AgentState::Idle && a.leases.len() == 1).then_some(())
    })
    .await;

    let asked = r.provider.requests();
    assert!(!asked.is_empty());
    for request in &asked {
        assert_eq!(
            request.header("authorization"),
            Some(format!("Bearer {TOKEN}").as_str()),
            "{}",
            request.path
        );
    }
    let items = x100_client::thread_view::read_agent_items(&r.client, project, lead)
        .await
        .unwrap();
    let said: String = items
        .into_iter()
        .filter_map(|e| match e.body {
            Item::ToolResult { output, .. } => Some(output),
            Item::Command { output, .. } => output,
            _ => None,
        })
        .collect();
    assert!(said.contains("CLAUDECODE=1"), "{said}");
    assert!(!said.contains(&credential.to_string()), "{said}");
    assert!(!said.contains(TOKEN), "{said}");
    assert!(!said.contains(".credentials.json"), "{said}");
    let held = files_holding(r.dir.path(), TOKEN);
    assert!(held.is_empty(), "{held:?}");

    for _ in 0..12 {
        r.provider.reply(Reply::Status(401));
    }
    r.say(project, "again").await;
    let blocked = r
        .client
        .wait_for(common::real::PATIENCE, |s| {
            let (_, block) = s.daemon.blocked().find(|(id, _)| *id == harness)?;
            Some(block.why)
        })
        .await
        .unwrap();
    assert_eq!(blocked, Blocked::KeyRefused);
    let replace = |value: String| {
        r.client.request(ReplaceCredential {
            credential,
            value: Secret::new(value),
        })
    };
    assert!(replace(" \n".into()).await.is_err());
    let wrapped = format!("{}\n  {}\n", &NEXT[..9], &NEXT[9..]);
    replace(wrapped).await.unwrap();
    r.client
        .wait_for(common::real::PATIENCE, |_| {
            r.provider
                .requests()
                .iter()
                .any(|q| q.header("authorization") == Some(format!("Bearer {NEXT}").as_str()))
                .then_some(())
        })
        .await
        .expect("the next connection runs on the new token");
}
