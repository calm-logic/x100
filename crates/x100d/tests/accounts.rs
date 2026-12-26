mod common;

use common::*;
use x100_client::Client;
use x100_core::fold::DaemonState;
use x100_core::harness::{HarnessAuth, HarnessKind, HarnessProvider};
use x100_core::id::HarnessId;
use x100_proto::{ConnectAuth, ErrorCode, Secret};

const KEY: &str = "x100-dummy-provider-key-7c1d";
const TOKEN: &str = "x100-dummy-setup-token-5b2e";

async fn connect(client: &Client, label: &str, auth: ConnectAuth) -> HarnessId {
    client
        .connect_harness(HarnessProvider::ClaudeCode, Some(label.into()), auth)
        .await
        .unwrap()
}

fn a_claude_login_is_not_possible_on_macos_where_it_is_in_the_keychain(
    d: &DaemonState,
    login: HarnessId,
) {
    if !cfg!(target_os = "macos") {
        assert_eq!(d.harness(login).unwrap().credential, None);
        return;
    }
    let why: Vec<_> = d
        .machines()
        .flat_map(|m| &m.passed_over)
        .filter(|p| p.kind == HarnessKind::ClaudeCodeTerminal)
        .map(|p| p.why.as_str())
        .collect();
    if why.is_empty() {
        return available::missing("claude", "the daemon found no Claude Code to pass over");
    }
    assert!(d.harness(login).is_none(), "{why:?}");
    assert!(
        why.iter().any(|w| w.contains("Keychain")),
        "a sandbox cannot read the Keychain, which holds Claude Code's login on macOS: {why:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn accounts_of_every_kind_read_the_same_after_a_restart() {
    let env = Env::new();
    let mut daemon = env.spawn();
    let client = env.client().await;
    any_host::on_any_host(&client).await;
    let login = env.dir.path().join("claude-work");
    std::fs::create_dir(&login).unwrap();
    let dir = login.display().to_string();
    let on_login = connect(&client, "Login", ConnectAuth::Login { dir }).await;
    let key = Secret::new(KEY);
    let on_key = connect(&client, "Key", ConnectAuth::ApiKey { key }).await;
    let token = Secret::new(format!("{}\n  {}\n", &TOKEN[..9], &TOKEN[9..]));
    let on_token = connect(&client, "Token", ConnectAuth::Token { token }).await;

    let other = client
        .connect_harness(
            HarnessProvider::Codex,
            None,
            ConnectAuth::Token {
                token: Secret::new(TOKEN),
            },
        )
        .await;
    assert!(
        matches!(&other, Err(x100_client::ClientError::Rpc(e)) if e.code == ErrorCode::Rejected),
        "{other:?}"
    );

    let before = client
        .wait_for(WAIT, |s| {
            s.daemon.harness(on_token).map(|_| s.daemon.clone())
        })
        .await
        .unwrap();
    let kinds: Vec<_> = before
        .settings()
        .accounts
        .iter()
        .map(|a| (a.id, a.auth.clone()))
        .collect();
    let bound = |id| before.harness(id).unwrap().credential;
    let (key, token) = (bound(on_key).unwrap(), bound(on_token).unwrap());
    a_claude_login_is_not_possible_on_macos_where_it_is_in_the_keychain(&before, on_login);
    assert_eq!(
        kinds[1..],
        [
            (on_key, HarnessAuth::ApiKey(key)),
            (on_token, HarnessAuth::Token(token)),
        ]
    );
    assert!(matches!(&kinds[0], (id, HarnessAuth::Login(_)) if *id == on_login));
    let harness = before.harness(on_token).unwrap();
    assert!(harness.is_on_token() && harness.login.is_none());
    let kept = before
        .credentials()
        .find(|c| c.credential.reference == token)
        .unwrap();
    assert_eq!(
        kept.credential.scope.hosts,
        ["api.anthropic.com".to_owned()].into()
    );
    assert!(kept.credential.scope.commands.is_empty());
    let shown = format!("{before:?}");
    assert!(!shown.contains(KEY) && !shown.contains(TOKEN));

    drop(client);
    daemon.terminate();
    let _daemon = env.spawn();
    let client = env.client().await;
    let after = client.state().daemon;
    assert_eq!(after.settings().accounts, before.settings().accounts);
    assert_eq!(after.harness(on_token), before.harness(on_token));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_token_leaves_the_vault_with_its_account() {
    let env = Env::new();
    let _daemon = env.spawn();
    let client = env.client().await;
    any_host::on_any_host(&client).await;
    let token = Secret::new(TOKEN);
    let account = connect(&client, "Token", ConnectAuth::Token { token }).await;
    let kept = client.with_state(|s| s.daemon.credentials().count());
    assert_eq!(kept, 1);

    client.disconnect_harness(account).await.unwrap();
    client
        .wait_for(WAIT, |s| {
            let left = s.daemon.credentials().count() + s.daemon.settings().accounts.len();
            (left == 0).then_some(())
        })
        .await
        .expect("neither the account nor its token is kept");
}
