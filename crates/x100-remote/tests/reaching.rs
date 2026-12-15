mod common;

use std::fs;
use std::num::NonZeroU16;
use std::time::{Duration, Instant};

use common::*;
use x100_core::machine::HostKey;
use x100_remote::standin::{Behaviour, Standin};
use x100_remote::{Address, KeyError, NotRun, RunError, Ssh, Target, Unreachable, Unusable};

struct Desk {
    folder: tempfile::TempDir,
    standin: Standin,
    ssh: Ssh,
}

impl Desk {
    fn new() -> Desk {
        Desk::with_data_in("data")
    }

    fn with_data_in(name: &str) -> Desk {
        let folder = tempfile::tempdir().unwrap();
        let standin = Standin::in_folder(&folder.path().join("mac"));
        let ssh = Ssh::open(&folder.path().join(name))
            .unwrap()
            .with_programs(standin.programs());
        Desk {
            folder,
            standin,
            ssh,
        }
    }

    fn known_hosts(&self) -> String {
        fs::read_to_string(self.folder.path().join("data/ssh/known_hosts")).unwrap_or_default()
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            assert_eq!(self.standin.wrong_calls(), Vec::<String>::new());
        }
    }
}

fn mini() -> Address {
    Address {
        host: "Mini.local".parse().unwrap(),
        user: None,
        port: None,
    }
}

fn another_key() -> HostKey {
    HostKey {
        algorithm: "ssh-ed25519".into(),
        sha256: "A".repeat(43),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_scan_trusts_nothing_and_a_confirmation_only_the_key_it_names() {
    let desk = Desk::new();
    let offered = desk.ssh.scan(&mini()).await.unwrap();
    assert_eq!(offered.len(), 1);
    assert_eq!(desk.known_hosts(), "");

    let unconfirmed = Target {
        address: mini(),
        host_key: offered[0].clone(),
    };
    assert_eq!(
        desk.ssh.probe(&unconfirmed).await,
        Err(Unreachable::HostKeyUnknown)
    );

    let refused = desk.ssh.confirm(&mini(), &another_key()).await;
    assert_eq!(
        refused,
        Err(KeyError::NotOffered {
            offered: offered.clone()
        })
    );
    assert_eq!(desk.known_hosts(), "");

    desk.ssh.confirm(&mini(), &offered[0]).await.unwrap();
    assert_eq!(desk.known_hosts().lines().count(), 1);
    assert!(desk.known_hosts().starts_with("mini.local ssh-ed25519 "));
    desk.ssh.probe(&unconfirmed).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_changed_key_is_reported_as_changed_until_the_new_one_is_confirmed() {
    let desk = Desk::new();
    let old = confirmed(&desk.ssh, mini()).await;
    desk.ssh.probe(&old).await.unwrap();
    desk.standin.change_host_key();
    assert_eq!(desk.ssh.probe(&old).await, Err(Unreachable::HostKeyChanged));
    let refused = run(&desk.ssh, &old, &command("touch ran")).await;
    assert_eq!(
        refused,
        Err(RunError::NotRun(NotRun::Unreachable(
            Unreachable::HostKeyChanged
        )))
    );
    assert!(!desk.standin.home().join("ran").exists());

    let new = confirmed(&desk.ssh, mini()).await;
    assert_ne!(new.host_key, old.host_key);
    desk.ssh.probe(&new).await.unwrap();
    assert_eq!(desk.ssh.probe(&old).await, Err(Unreachable::HostKeyUnknown));
    assert_eq!(desk.known_hosts().lines().count(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn forgetting_a_key_leaves_the_others_and_closes_its_connections() {
    let desk = Desk::new();
    let first = confirmed(&desk.ssh, mini()).await;
    let on_a_port = Address {
        port: NonZeroU16::new(2222),
        ..mini()
    };
    let second = confirmed(&desk.ssh, on_a_port).await;
    assert!(desk.known_hosts().contains("\n[mini.local]:2222 "));
    desk.ssh.forget(&first.address).await.unwrap();
    desk.ssh.forget(&first.address).await.unwrap();
    assert_eq!(
        desk.ssh.probe(&first).await,
        Err(Unreachable::HostKeyUnknown)
    );
    desk.ssh.probe(&second).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_probe_tells_the_system_and_the_home() {
    let desk = Desk::new();
    let target = confirmed(&desk.ssh, mini()).await;
    let facts = desk.ssh.probe(&target).await.unwrap();
    let uname = |flag| {
        let said = std::process::Command::new("uname")
            .arg(flag)
            .output()
            .unwrap();
        text_of(&said.stdout).trim().to_owned()
    };
    assert_eq!(facts.system, uname("-s"));
    assert_eq!(facts.architecture, uname("-m"));
    let home = fs::canonicalize(desk.standin.home()).unwrap();
    assert_eq!(fs::canonicalize(facts.home).unwrap(), home);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_failure_has_its_own_reason_and_starts_nothing() {
    let desk = Desk::new();
    let target = confirmed(&desk.ssh, mini()).await;
    let reasons = [
        (Behaviour::Refuses, Unreachable::Refused),
        (Behaviour::NoRoute, Unreachable::NoRoute),
        (Behaviour::TimesOut, Unreachable::TimedOut),
        (Behaviour::NoKeyAccepted, Unreachable::NoKeyAccepted),
        (Behaviour::BrokenShell, Unreachable::ShellBroken),
    ];
    let mut words = Vec::new();
    for (behaviour, reason) in reasons {
        desk.standin.behave(behaviour);
        assert_eq!(desk.ssh.probe(&target).await, Err(reason.clone()));
        let refused = run(&desk.ssh, &target, &command("touch ran")).await;
        assert_eq!(
            refused,
            Err(RunError::NotRun(NotRun::Unreachable(reason.clone())))
        );
        words.push(reason.to_string());
    }
    assert!(!desk.standin.home().join("ran").exists());
    words.sort();
    words.dedup();
    assert_eq!(words.len(), 5);
    assert!(words.iter().any(|w| w.contains("ssh-copy-id")));
    assert!(words.iter().any(|w| w.contains("Remote Login")));

    for (behaviour, reason) in [
        (Behaviour::Refuses, Unreachable::Refused),
        (Behaviour::NoRoute, Unreachable::NoRoute),
    ] {
        desk.standin.behave(behaviour);
        assert_eq!(desk.ssh.scan(&mini()).await, Err(reason.into()));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_probe_of_a_machine_that_hangs_ends_in_seconds() {
    let desk = Desk::new();
    let target = confirmed(&desk.ssh, mini()).await;
    desk.standin.behave(Behaviour::Hangs);
    let started = Instant::now();
    assert_eq!(desk.ssh.probe(&target).await, Err(Unreachable::TimedOut));
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_missing_ssh_program_is_named() {
    let desk = Desk::new();
    let target = confirmed(&desk.ssh, mini()).await;
    let nowhere = desk.folder.path().join("nowhere");
    let ssh = Ssh::open(&desk.folder.path().join("data"))
        .unwrap()
        .with_programs(x100_remote::Programs::in_folder(&nowhere));
    let Err(RunError::NotRun(NotRun::Unreachable(Unreachable::Ssh { said }))) =
        run(&ssh, &target, &command("true")).await
    else {
        panic!("a missing program starts nothing");
    };
    assert!(said.contains("nowhere/ssh"), "{said}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn control_sockets_have_short_paths_whatever_the_data_folder() {
    let long = format!("Application Support 100%/{}", "x".repeat(120));
    let desk = Desk::with_data_in(&long);
    let target = confirmed(&desk.ssh, mini()).await;
    assert_eq!(stdout_of(&desk.ssh, &target, "echo hi").await, "hi\n");
    let sockets = desk.ssh.sockets().to_owned();
    assert!(sockets.starts_with("/tmp"), "{}", sockets.display());

    use std::os::unix::fs::PermissionsExt;
    let open_to_all = fs::Permissions::from_mode(0o777);
    fs::set_permissions(&sockets, open_to_all).unwrap();
    let refused = desk.ssh.probe(&target).await;
    fs::remove_dir_all(&sockets).unwrap();
    assert!(
        matches!(&refused, Err(Unreachable::Ssh { said }) if said.contains("open to others")),
        "{refused:?}"
    );
    desk.ssh.probe(&target).await.unwrap();
    fs::remove_dir_all(&sockets).unwrap();
}

#[test]
fn a_data_folder_ssh_would_misread_is_refused() {
    for name in ["a\"b", "a\\b", "a$b", "a\nb"] {
        let folder = tempfile::tempdir().unwrap();
        let refused = Ssh::open(&folder.path().join(name));
        assert!(matches!(refused, Err(Unusable::Path(_))), "{name:?}");
    }
}
