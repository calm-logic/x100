use x100_core::action::{
    Action, ActionEvent, ActionKind, ActionState, Classification, ClassifiedBy, Request, Risk,
};
use x100_core::environment::remote::{
    RemoteOperation, RemoteOutcome, RemoteOutput, RemoteResult, RemoteStream,
};
use x100_core::environment::{Environment, EnvironmentKind, EnvironmentPurpose, EnvironmentStatus};
use x100_core::event::{DaemonEvent, Envelope, ProjectEvent, Seq};
use x100_core::fold::{Corrupt, DaemonState, ProjectState};
use x100_core::harness::Machine;
use x100_core::id::{ActionId, EnvironmentId, MachineId, ProjectId};
use x100_core::machine::{HostKey, MachineHealth, Reach};
use x100_core::party::Actor;
use x100_core::run::{LeaseEvent, StopReason};
use x100_core::task::TaskEvent;
use x100_core::testing::{Fernleaf, fernleaf};

const MAC: MachineId = MachineId::from_u128(70);
const GRANT: EnvironmentId = EnvironmentId::from_u128(90);
const ASKED: ActionId = ActionId::from_u128(900);

fn key(sha256: &str) -> HostKey {
    HostKey {
        algorithm: "ssh-ed25519".into(),
        sha256: sha256.into(),
    }
}

fn reach(host_key: HostKey) -> Reach {
    Reach::Ssh {
        host: "mac.test".parse().unwrap(),
        user: None,
        port: None,
        host_key,
    }
}

struct Project {
    state: ProjectState,
    fern: Fernleaf,
}

impl Project {
    fn new() -> Self {
        let fern = fernleaf();
        let started = fern.log.iter().position(|e| {
            matches!(&e.event, ProjectEvent::Task { task, event: TaskEvent::ProgressNoted(_) } if *task == fern.api)
        });
        let state = ProjectState::fold(&fern.log[..=started.unwrap()]).unwrap();
        let mut p = Self { state, fern };
        p.take(Actor::Builder, ProjectEvent::EnvironmentAdded(p.grant()))
            .unwrap();
        p
    }

    fn grant(&self) -> Environment {
        Environment {
            id: GRANT,
            name: "mac".into(),
            kind: EnvironmentKind::Machine {
                machine: MAC,
                workdir: "work".into(),
            },
            purpose: EnvironmentPurpose::Development,
            url: None,
            status: EnvironmentStatus::Active,
            http: None,
        }
    }

    fn operation(&self) -> RemoteOperation {
        let agent = self.fern.backend;
        let task = self.fern.api;
        RemoteOperation {
            project: ProjectId::from_u128(1),
            actor: agent,
            task,
            lease: self.state.acting_lease_for(agent, Some(task)).unwrap(),
            environment: GRANT,
            environment_name: "mac".into(),
            purpose: EnvironmentPurpose::Development,
            workdir: "work".into(),
            machine: MAC,
            machine_name: "mac".into(),
            reach: reach(key("abc")),
            risk_floor: Risk::Low,
            directory: "work".into(),
            command: "make test".into(),
            limit: 600,
            name: None,
        }
    }

    fn take(&mut self, by: Actor, event: ProjectEvent) -> Result<(), Corrupt> {
        let e = Envelope {
            seq: Seq(self.state.seq().unwrap().0 + 1),
            at: self.fern.log.last().unwrap().at,
            by,
            event,
        };
        self.state.apply(&e).map(drop).map_err(|e| *e.cause)
    }

    fn act(&mut self, event: ActionEvent) -> Result<(), Corrupt> {
        let action = ASKED;
        self.take(Actor::Daemon, ProjectEvent::Action { action, event })
    }

    fn ask(&mut self, operation: RemoteOperation) {
        let agent = operation.actor;
        let action = Action {
            id: ASKED,
            agent,
            request: Request::Remote(Box::new(operation)),
        };
        self.take(Actor::Agent(agent), ProjectEvent::ActionProposed(action))
            .unwrap();
        let rated = Classification {
            kind: ActionKind::Other,
            risk: Risk::Medium,
            by: ClassifiedBy::Rules,
            why: "test".into(),
        };
        self.act(ActionEvent::Classified(rated)).unwrap();
    }

    fn ended(&mut self, by: Actor, result: RemoteResult) -> Result<(), Corrupt> {
        let action = ASKED;
        self.take(by, ProjectEvent::RemoteRunEnded { action, result })
    }
}

fn result(code: u8, survivors: Option<u32>) -> RemoteResult {
    let stream = RemoteStream {
        bytes: 0,
        sha256: String::new(),
    };
    RemoteResult {
        outcome: RemoteOutcome::Exited { code },
        survivors,
        output: Some(RemoteOutput {
            stdout: stream.clone(),
            stderr: stream,
        }),
    }
}

fn is_refused(outcome: Result<(), Corrupt>) -> bool {
    matches!(outcome, Err(Corrupt::RemoteRun(_)))
}

#[test]
fn an_approval_after_the_grant_changed_is_refused_by_the_log() {
    let changes: [fn(&mut Project); 5] = [
        |p| {
            let gone = ProjectEvent::EnvironmentRemoved { environment: GRANT };
            p.take(Actor::Builder, gone).unwrap();
        },
        |p| {
            let mut env = p.grant();
            env.purpose = EnvironmentPurpose::Production;
            p.take(Actor::Builder, ProjectEvent::EnvironmentUpdated(env))
                .unwrap();
        },
        |p| {
            let mut env = p.grant();
            env.kind = EnvironmentKind::Machine {
                machine: MAC,
                workdir: "elsewhere".into(),
            };
            p.take(Actor::Builder, ProjectEvent::EnvironmentUpdated(env))
                .unwrap();
        },
        |p| {
            let mut env = p.grant();
            env.name = "other".into();
            p.take(Actor::Builder, ProjectEvent::EnvironmentUpdated(env))
                .unwrap();
        },
        |p| p.take(Actor::Builder, ProjectEvent::Paused).unwrap(),
    ];
    for (n, change) in changes.into_iter().enumerate() {
        let mut p = Project::new();
        p.ask(p.operation());
        p.act(ActionEvent::Held).unwrap();
        change(&mut p);
        assert!(is_refused(p.act(ActionEvent::Approved)), "change {n}");
        assert_eq!(p.state.action(ASKED).unwrap().state, ActionState::Held);
    }
    let mut p = Project::new();
    p.ask(p.operation());
    p.act(ActionEvent::Held).unwrap();
    p.act(ActionEvent::Approved).unwrap();
    assert!(
        p.act(ActionEvent::Approved).is_err(),
        "one approval, one run"
    );
}

#[test]
fn a_foreground_run_ends_with_its_connection_and_a_background_one_does_not() {
    let mut p = Project::new();
    let foreground = p.operation();
    let background = RemoteOperation {
        name: Some(x100_core::process::ProcessName("server".into())),
        ..foreground.clone()
    };
    assert_eq!(p.state.may_start_remotely(&foreground), Ok(()));
    let ended = ProjectEvent::Lease {
        lease: foreground.lease,
        event: LeaseEvent::Stopped(StopReason::DaemonRestarted),
    };
    p.take(Actor::Daemon, ended).unwrap();
    assert!(p.state.may_go_on_remotely(&foreground).is_err());
    assert_eq!(p.state.may_go_on_remotely(&background), Ok(()));
    assert!(p.state.may_start_remotely(&background).is_err());
}

#[test]
fn a_pause_or_a_stop_ends_a_run_even_when_it_is_already_over() {
    let p = Project::new();
    let op = p.operation();
    let stop = |agents, tasks| {
        let target = x100_core::control::StopTarget::Task(op.task);
        ProjectEvent::Stopped(x100_core::control::Stop {
            target,
            agents,
            tasks,
        })
    };
    for ending in [
        ProjectEvent::Paused,
        stop(vec![op.actor], vec![]),
        stop(vec![], vec![op.task]),
    ] {
        assert!(p.state.may_go_on_after(&ending, &op).is_err(), "{ending:?}");
    }
    for other in [ProjectEvent::Resumed, stop(vec![], vec![])] {
        assert_eq!(p.state.may_go_on_after(&other, &op), Ok(()), "{other:?}");
    }
}

#[test]
fn a_run_is_carried_out_only_on_a_recorded_clean_end() {
    let mut p = Project::new();
    p.ask(p.operation());
    assert!(is_refused(p.ended(Actor::Daemon, result(0, Some(0)))));
    p.act(ActionEvent::Allowed).unwrap();
    assert!(is_refused(p.act(ActionEvent::CarriedOut)));
    let failed = ActionEvent::Failed { error: "?".into() };
    assert!(is_refused(p.act(failed.clone())));
    let agent = Actor::Agent(p.fern.backend);
    assert!(is_refused(p.ended(agent, result(0, Some(0)))));

    p.ended(Actor::Daemon, result(0, None)).unwrap();
    assert!(is_refused(p.ended(Actor::Daemon, result(0, Some(0)))));
    assert!(is_refused(p.act(ActionEvent::CarriedOut)));
    p.act(failed).unwrap();

    let mut p = Project::new();
    p.ask(p.operation());
    p.act(ActionEvent::Allowed).unwrap();
    p.ended(Actor::Daemon, result(3, Some(0))).unwrap();
    p.act(ActionEvent::CarriedOut).unwrap();
    assert_eq!(p.state.remote_result(ASKED).unwrap().exit_code(), Some(3));
    assert_eq!(p.state.open_remote_runs().count(), 0);
}

#[test]
fn a_machine_runs_only_what_was_sealed_for_the_key_and_floor_it_has_now() {
    let operation = Project::new().operation();
    let here = Machine {
        id: MAC,
        name: "mac".into(),
        harnesses: vec![],
        cap: 0,
        passed_over: vec![],
        reach: reach(key("abc")),
        risk_floor: Risk::Low,
        health: None,
    };
    let mut seq = 0;
    let mut daemon = DaemonState::default();
    let mut take = |daemon: &mut DaemonState, event| {
        seq += 1;
        let e = Envelope {
            seq: Seq(seq),
            at: fernleaf().log[0].at,
            by: Actor::Builder,
            event,
        };
        daemon.apply(&e).map(drop).unwrap();
    };
    assert!(daemon.may_run_remotely(&operation).is_err());
    take(&mut daemon, DaemonEvent::MachineAdded(here));
    assert_eq!(daemon.may_run_remotely(&operation), Ok(()));
    let changed = DaemonEvent::MachineSeen {
        machine: MAC,
        health: MachineHealth::HostKeyChanged,
    };
    take(&mut daemon, changed);
    assert!(daemon.may_run_remotely(&operation).is_err());
    for health in [
        MachineHealth::NoKeyAccepted,
        MachineHealth::Reachable {
            system: "Darwin".into(),
            architecture: "arm64".into(),
            user: "owner".into(),
        },
    ] {
        let e = Envelope {
            seq: Seq(daemon.seq().unwrap().0 + 1),
            at: fernleaf().log[0].at,
            by: Actor::Daemon,
            event: DaemonEvent::MachineSeen {
                machine: MAC,
                health,
            },
        };
        let refused = daemon.apply(&e).map(drop).map_err(|e| *e.cause);
        assert_eq!(refused, Err(Corrupt::HostKeyUnconfirmed));
    }
    let confirmed = DaemonEvent::MachineHostKeyConfirmed {
        machine: MAC,
        host_key: key("def"),
    };
    take(&mut daemon, confirmed);
    assert!(daemon.may_run_remotely(&operation).is_err());
    let again = RemoteOperation {
        reach: reach(key("def")),
        ..operation
    };
    assert_eq!(daemon.may_run_remotely(&again), Ok(()));
    let floor = Risk::High;
    take(
        &mut daemon,
        DaemonEvent::MachineRiskFloorSet {
            machine: MAC,
            floor,
        },
    );
    assert!(daemon.may_run_remotely(&again).is_err());
}
