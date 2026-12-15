mod common;

use common::*;
use x100_core::action::{Action, ActionKind, AskMeAbout, Request, Risk};
use x100_core::environment::EnvironmentPurpose;
use x100_core::environment::remote::RemoteOperation;
use x100_core::id::{AgentId, EnvironmentId, MachineId, ProjectId};
use x100_core::machine::{HostKey, Reach};
use x100_gate::{Asked, Shown, judge};

fn remote(agent: AgentId, purpose: EnvironmentPurpose, floor: Risk, command: &str) -> Action {
    let operation = RemoteOperation {
        project: ProjectId::from_u128(1),
        actor: agent,
        task: fern(AskMeAbout::Nothing).1.api,
        lease: lease(),
        environment: EnvironmentId::from_u128(90),
        environment_name: "mac".into(),
        purpose,
        workdir: "work".into(),
        machine: MachineId::from_u128(70),
        machine_name: "mac".into(),
        reach: Reach::Ssh {
            host: "mac.test".parse().unwrap(),
            user: None,
            port: None,
            host_key: HostKey {
                algorithm: "ssh-ed25519".into(),
                sha256: "abc".into(),
            },
        },
        risk_floor: floor,
        directory: "work".into(),
        command: command.into(),
        limit: 600,
        name: None,
    };
    action(agent, Request::Remote(Box::new(operation)))
}

#[test]
fn the_highest_of_the_command_the_purpose_and_the_machine_wins() {
    use EnvironmentPurpose::*;
    let (state, f) = fern(AskMeAbout::HighRiskOnly);
    for (purpose, floor, command, risk, kind) in [
        (
            Development,
            Risk::Low,
            "make test",
            Risk::Medium,
            ActionKind::Other,
        ),
        (Compute, Risk::Low, "ls", Risk::Medium, ActionKind::Other),
        (Preview, Risk::High, "ls", Risk::High, ActionKind::Other),
        (Staging, Risk::Low, "ls", Risk::High, ActionKind::Other),
        (
            Development,
            Risk::Low,
            "sudo reboot",
            Risk::High,
            ActionKind::Other,
        ),
        (
            Development,
            Risk::Low,
            "git push --force origin main",
            Risk::High,
            ActionKind::ForcePush,
        ),
        (
            Production,
            Risk::Low,
            "ls",
            Risk::High,
            ActionKind::DeployToProduction,
        ),
    ] {
        let ruled = ruling(&state, &remote(f.backend, purpose, floor, command));
        let rated = ruled.classification();
        assert_eq!(
            (rated.risk, rated.kind),
            (risk, kind),
            "{purpose:?} {command}"
        );
        assert_eq!(ruled.is_held(), risk == Risk::High, "{purpose:?} {command}");
    }
}

#[test]
fn a_delete_inside_the_directory_is_rated_as_one_outside_a_sandbox() {
    let (state, f) = fern(AskMeAbout::HighRiskOnly);
    let delete = "rm -rf /work/ws/build";
    assert!(!ruling(&state, &command(f.backend, delete)).is_held());
    let there = remote(
        f.backend,
        EnvironmentPurpose::Development,
        Risk::Low,
        delete,
    );
    let ruled = ruling(&state, &there);
    assert!(ruled.is_held());
    assert_eq!(ruled.classification().kind, ActionKind::DeleteData);
}

#[test]
fn production_waits_for_the_builder_at_every_level() {
    for level in LEVELS {
        let (state, f) = fern(level);
        for command in ["ls", "aws s3 ls", "sudo reboot"] {
            let there = remote(
                f.backend,
                EnvironmentPurpose::Production,
                Risk::Low,
                command,
            );
            assert!(ruling(&state, &there).is_held(), "{level:?} {command}");
        }
        let here = remote(f.backend, EnvironmentPurpose::Development, Risk::Low, "ls");
        let held = ruling(&state, &here).is_held();
        assert_eq!(held, level.holds(Risk::Medium), "{level:?}");
    }
}

#[test]
fn the_decision_model_never_rates_a_command_under_the_machines_floor() {
    let (state, f) = fern(AskMeAbout::HighRiskOnly);
    let unknown = "aws s3 ls s3://client-data";
    let there = remote(
        f.backend,
        EnvironmentPurpose::Development,
        Risk::Low,
        unknown,
    );
    let low = Says(answered(ActionKind::Other, Risk::Low, 0.99));
    let ruled = judge(&state, &there, None, &low, threshold());
    assert_eq!(ruled.classification().risk, Risk::Medium);
    for silent in [Asked::NotConnected, no_answer()] {
        assert!(judge(&state, &there, None, &Says(silent), threshold()).is_held());
    }
    let strict = remote(
        f.backend,
        EnvironmentPurpose::Development,
        Risk::High,
        unknown,
    );
    assert!(ruling(&state, &strict).is_held());
    let (state, f) = fern(AskMeAbout::Nothing);
    let there = remote(
        f.backend,
        EnvironmentPurpose::Development,
        Risk::Low,
        unknown,
    );
    let ruled = ruling(&state, &there);
    assert!(!ruled.is_held());
    assert_eq!(ruled.classification().risk, Risk::Medium);
}

#[test]
fn what_the_builder_is_shown_names_the_machine_the_place_and_the_whole_command() {
    let (mut state, f) = fern(AskMeAbout::HighRiskOnly);
    let command = format!("echo {}", "long ".repeat(200));
    let asked = remote(
        f.backend,
        EnvironmentPurpose::Production,
        Risk::Low,
        &command,
    );
    let ruled = ruling(&state, &asked);
    for event in [
        x100_core::event::ProjectEvent::ActionProposed(asked.clone()),
        x100_core::event::ProjectEvent::Action {
            action: asked.id,
            event: x100_core::action::ActionEvent::Classified(ruled.classification().clone()),
        },
    ] {
        push(&mut state, x100_core::party::Actor::Daemon, event);
    }
    let shown = Shown::of(&state, state.action(asked.id).unwrap()).unwrap();
    assert!(shown.always_held);
    assert!(shown.what.contains("mac (Production)"), "{}", shown.what);
    assert!(shown.what.contains("mac:~/work"), "{}", shown.what);
    assert!(shown.what.ends_with(&command), "{}", shown.what);
}
