mod common;

use common::{DaemonProc, Env, WAIT, create_project};
use x100_client::{Client, ClientError};
use x100_core::action::Risk;
use x100_core::environment::{EnvironmentKind, EnvironmentPurpose};
use x100_core::harness::Machine;
use x100_core::id::MachineId;
use x100_core::machine::{HostKey, MachineHealth};
use x100_proto::{
    AddMachine, ConfirmMachine, ErrorCode, GrantMachine, ListMachines, ProbeMachine, RemoveMachine,
    RescanHarnesses, ScanMachine, SetMachineCap, SetMachineRiskFloor, WithdrawMachine,
};
use x100_remote::standin::{Behaviour, Standin};

fn spawn(env: &Env, standin: &Standin) -> DaemonProc {
    let args = env.daemon_args(std::path::Path::new(env!(
        "CARGO_BIN_EXE_x100d-fake-harness"
    )));
    let programs = standin.programs_folder().display().to_string();
    DaemonProc::spawn_adding(args, &[(x100d::SSH_PROGRAMS_ENV, programs)])
}

fn standin(env: &Env) -> Standin {
    Standin::in_folder(&env.dir.path().join("mac"))
}

async fn scan(client: &Client) -> Vec<HostKey> {
    let scan = ScanMachine {
        host: "mac-mini".parse().unwrap(),
        user: None,
        port: None,
    };
    client.request(scan).await.unwrap().keys
}

fn mac(name: &str, host: &str, host_key: HostKey) -> AddMachine {
    AddMachine {
        name: name.into(),
        host: host.parse().unwrap(),
        user: None,
        port: None,
        host_key,
        risk_floor: Risk::Medium,
    }
}

async fn listed(client: &Client) -> Vec<Machine> {
    client.request(ListMachines {}).await.unwrap().machines
}

async fn probe(client: &Client, machine: MachineId) -> MachineHealth {
    client
        .request(ProbeMachine { machine })
        .await
        .unwrap()
        .health
}

fn refusal<T: std::fmt::Debug>(answer: Result<T, ClientError>) -> (ErrorCode, String) {
    match answer {
        Err(ClientError::Rpc(e)) => (e.code, e.message),
        other => panic!("not refused: {other:?}"),
    }
}

async fn events(client: &Client) -> u64 {
    let state = client.request(x100_proto::GetDaemon {}).await.unwrap();
    state.seq().unwrap().0
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_machine_is_trusted_only_by_the_key_the_builder_confirmed() {
    let env = Env::new();
    let there = standin(&env);
    let mut daemon = spawn(&env, &there);
    let client = daemon.client(&env).await;

    let offered = scan(&client).await.remove(0);
    assert_eq!(listed(&client).await.len(), 1);
    let known_hosts = env.data.join("ssh/known_hosts");
    let pinned = || std::fs::read_to_string(&known_hosts).unwrap_or_default();
    assert_eq!(pinned(), "");

    let wrong = HostKey {
        sha256: "another".into(),
        ..offered.clone()
    };
    let (code, why) = refusal(client.request(mac("mac", "mac-mini", wrong)).await);
    assert_eq!(code, ErrorCode::Rejected);
    assert!(why.contains(&offered.fingerprint()), "{why}");
    assert_eq!((listed(&client).await.len(), pinned()), (1, String::new()));

    let machine = client
        .request(mac("mac", "mac-mini", offered.clone()))
        .await
        .unwrap()
        .machine;
    let user = std::env::var("USER").unwrap_or_default();
    let health = probe(&client, machine).await;
    assert!(
        matches!(&health, MachineHealth::Reachable { user: u, .. } if !u.is_empty() && (user.is_empty() || *u == user)),
        "{health:?}"
    );
    let before = events(&client).await;
    assert_eq!(probe(&client, machine).await, health);
    assert_eq!(events(&client).await, before);

    for (name, host) in [("MAC", "elsewhere"), ("second", "MAC-mini")] {
        let again = client.request(mac(name, host, offered.clone())).await;
        assert_eq!(refusal(again).0, ErrorCode::Rejected, "{name} {host}");
    }

    there.change_host_key();
    assert_eq!(probe(&client, machine).await, MachineHealth::HostKeyChanged);
    let stale = ConfirmMachine {
        machine,
        host_key: offered,
    };
    assert_eq!(refusal(client.request(stale).await).0, ErrorCode::Rejected);
    assert_eq!(probe(&client, machine).await, MachineHealth::HostKeyChanged);
    let host_key = scan(&client).await.remove(0);
    client
        .request(ConfirmMachine { machine, host_key })
        .await
        .unwrap();
    assert_eq!(probe(&client, machine).await, health);

    there.behave(Behaviour::NoKeyAccepted);
    assert_eq!(probe(&client, machine).await, MachineHealth::NoKeyAccepted);
    there.behave(Behaviour::Refuses);
    assert!(matches!(
        probe(&client, machine).await,
        MachineHealth::Unreachable { .. }
    ));
    there.behave(Behaviour::Reachable);

    client.request(RemoveMachine { machine }).await.unwrap();
    assert_eq!(listed(&client).await.len(), 1);
    assert!(!pinned().contains("mac-mini"));
    assert_eq!(
        refusal(client.request(ProbeMachine { machine }).await).0,
        ErrorCode::NotFound
    );
    assert_eq!(there.wrong_calls(), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_daemon_runs_agents_only_on_the_machine_it_is_on() {
    let env = Env::new();
    let there = standin(&env);
    let mut daemon = spawn(&env, &there);
    let client = daemon.client(&env).await;
    let here = listed(&client).await.remove(0);
    let host_key = scan(&client).await.remove(0);
    let machine = client
        .request(mac("mac", "mac-mini", host_key))
        .await
        .unwrap()
        .machine;

    client.request(RescanHarnesses {}).await.unwrap();
    let cap = SetMachineCap { machine, cap: 4 };
    assert_eq!(refusal(client.request(cap).await).0, ErrorCode::Rejected);
    let floor = SetMachineRiskFloor {
        machine: here.id,
        floor: Risk::High,
    };
    assert_eq!(
        refusal(client.request(floor).await).0,
        ErrorCode::WrongState
    );
    let gone = RemoveMachine { machine: here.id };
    assert_eq!(refusal(client.request(gone).await).0, ErrorCode::WrongState);
    drop(client);
    daemon.terminate();
    let mut daemon = spawn(&env, &there);
    let client = daemon.client(&env).await;

    let after = listed(&client).await;
    let find = |id| after.iter().find(|m| m.id == id).unwrap();
    assert_eq!(after.len(), 2);
    assert_eq!(find(here.id).harnesses, here.harnesses);
    assert!(find(machine).harnesses.is_empty());
    let room = client.request(x100_proto::GetRoom {}).await.unwrap();
    assert_eq!(room.machine, here.id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_project_uses_a_machine_only_through_an_environment_the_builder_gave_it() {
    let env = Env::new();
    let there = standin(&env);
    let mut daemon = spawn(&env, &there);
    let client = daemon.client(&env).await;
    let project = create_project(&client, &env, "fernleaf").await;
    let grant = |machine, name: &str, workdir: Option<&str>| GrantMachine {
        project,
        name: name.into(),
        machine,
        workdir: workdir.map(str::to_owned),
        purpose: EnvironmentPurpose::Development,
    };
    let here = listed(&client).await[0].id;
    let (code, _) = refusal(client.request(grant(here, "mac", None)).await);
    assert_eq!(code, ErrorCode::WrongState);
    let nowhere = grant(MachineId::from_u128(404), "mac", None);
    assert_eq!(
        refusal(client.request(nowhere).await).0,
        ErrorCode::NotFound
    );

    let host_key = scan(&client).await.remove(0);
    let machine = client
        .request(mac("mac", "mac-mini", host_key))
        .await
        .unwrap()
        .machine;
    let environment = client
        .request(grant(machine, "mac", Some("~/work")))
        .await
        .unwrap()
        .environment;
    let kind = client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            p.environment(environment).map(|e| e.kind.clone())
        })
        .await
        .unwrap();
    assert_eq!(
        kind,
        EnvironmentKind::Machine {
            machine,
            workdir: "work".into()
        }
    );
    let taken = client.request(grant(machine, "Mac", None)).await;
    assert_eq!(refusal(taken).0, ErrorCode::Rejected);
    let (code, why) = refusal(client.request(RemoveMachine { machine }).await);
    assert_eq!(code, ErrorCode::WrongState);
    assert!(why.contains("(mac)"), "{why}");
    let withdraw = WithdrawMachine {
        project,
        environment,
    };
    client.request(withdraw).await.unwrap();
    assert_eq!(
        refusal(client.request(withdraw).await).0,
        ErrorCode::NotFound
    );
    client.request(RemoveMachine { machine }).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_credential_in_what_a_machine_says_is_neither_answered_nor_kept() {
    const VALUE: &str = "machine-probe-value-58213+xyz/";
    let env = Env::new();
    let there = standin(&env);
    let mut daemon = spawn(&env, &there);
    let client = daemon.client(&env).await;
    let host_key = scan(&client).await.remove(0);
    let machine = client
        .request(mac("mac", "mac-mini", host_key))
        .await
        .unwrap()
        .machine;
    client
        .request(x100_proto::AddCredential {
            name: "isolated".into(),
            value: x100_proto::Secret::new(VALUE),
            scope: x100_core::credential::CredentialScope {
                hosts: std::collections::BTreeSet::from(["example.test".to_owned()]),
                commands: std::collections::BTreeSet::new(),
                projects: x100_core::credential::Projects::All,
            },
            vault: x100_core::credential::VaultScope::Global,
        })
        .await
        .unwrap();
    there.replace_tool("id", &format!("echo '{VALUE}'"));

    let answered = probe(&client, machine).await;
    assert!(
        matches!(&answered, MachineHealth::Reachable { user, .. } if !user.contains(VALUE)),
        "the answer held the value"
    );
    let kept = listed(&client).await;
    let kept = kept.iter().find(|m| m.id == machine).unwrap();
    assert_eq!(kept.health.as_ref(), Some(&answered));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_grant_that_waits_behind_a_removal_is_refused() {
    let env = Env::new();
    let there = standin(&env);
    let mut daemon = spawn(&env, &there);
    let client = daemon.client(&env).await;
    let (remover, granter) = (daemon.client(&env).await, daemon.client(&env).await);
    let project = create_project(&client, &env, "fernleaf").await;
    let host_key = scan(&client).await.remove(0);
    let add = mac("mac", "mac-mini", host_key.clone());
    let machine = client.request(add).await.unwrap().machine;
    there.behave(Behaviour::ScansSlowly);
    let remove = async {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        remover.request(RemoveMachine { machine }).await
    };
    let grant = async {
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        let grant = GrantMachine {
            project,
            name: "mac".into(),
            machine,
            workdir: None,
            purpose: EnvironmentPurpose::Development,
        };
        granter.request(grant).await
    };
    let confirm = client.request(ConfirmMachine { machine, host_key });
    let (confirmed, removed, granted) = tokio::join!(confirm, remove, grant);
    confirmed.unwrap();
    removed.unwrap();
    assert_eq!(refusal(granted).0, ErrorCode::NotFound);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_changed_key_stays_a_warning_until_the_builder_confirms_a_key() {
    let env = Env::new();
    let there = standin(&env);
    let mut daemon = spawn(&env, &there);
    let client = daemon.client(&env).await;
    let host_key = scan(&client).await.remove(0);
    let add = mac("mac", "mac-mini", host_key.clone());
    let machine = client.request(add).await.unwrap().machine;
    let stored = env.dir.path().join("mac/host_key");
    let first = std::fs::read(&stored).unwrap();
    there.change_host_key();
    assert_eq!(probe(&client, machine).await, MachineHealth::HostKeyChanged);
    std::fs::write(&stored, first).unwrap();
    for behaviour in [
        Behaviour::Reachable,
        Behaviour::Refuses,
        Behaviour::Reachable,
    ] {
        there.behave(behaviour);
        assert_eq!(probe(&client, machine).await, MachineHealth::HostKeyChanged);
        let known = listed(&client).await;
        let known = known.iter().find(|m| m.id == machine).unwrap();
        assert_eq!(known.health, Some(MachineHealth::HostKeyChanged));
    }
    let confirm = ConfirmMachine { machine, host_key };
    client.request(confirm).await.unwrap();
    assert!(matches!(
        probe(&client, machine).await,
        MachineHealth::Reachable { .. }
    ));
}
