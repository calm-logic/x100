use x100_core::environment::http::HttpCapability;
use x100_core::environment::{Environment, EnvironmentKind, EnvironmentPurpose, EnvironmentStatus};
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{Corrupt, ProjectState};
use x100_core::id::{EnvironmentId, MachineId};
use x100_core::party::Actor;
use x100_core::testing::fernleaf;

const MAC: MachineId = MachineId::from_u128(70);

fn on_mac(id: u128, name: &str) -> Environment {
    Environment {
        id: EnvironmentId::from_u128(id),
        name: name.into(),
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

struct Project(ProjectState);

impl Project {
    fn new() -> Self {
        Self(ProjectState::fold(&fernleaf().log).unwrap())
    }

    fn take(&mut self, by: Actor, event: ProjectEvent) -> Result<(), Corrupt> {
        let e = Envelope {
            seq: Seq(self.0.seq().unwrap().0 + 1),
            at: fernleaf().log.last().unwrap().at,
            by,
            event,
        };
        self.0.apply(&e).map(|_| ()).map_err(|e| *e.cause)
    }
}

#[test]
fn only_the_builder_grants_changes_and_removes_a_machine_environment() {
    let lead = Actor::Agent(fernleaf().lead);
    let mut p = Project::new();
    let env = on_mac(90, "mac");
    let turned_local = Environment {
        kind: EnvironmentKind::Local {
            machine: None,
            workdir: None,
        },
        ..env.clone()
    };
    let added = ProjectEvent::EnvironmentAdded(env.clone());
    let removed = ProjectEvent::EnvironmentRemoved {
        environment: env.id,
    };
    for by in [lead, Actor::Daemon] {
        assert_eq!(p.take(by, added.clone()), Err(Corrupt::MachineGrant));
    }
    let local = ProjectEvent::EnvironmentUpdated(Environment {
        id: EnvironmentId::from_u128(91),
        ..turned_local.clone()
    });
    p.take(lead, local).unwrap();
    let raised = ProjectEvent::EnvironmentUpdated(on_mac(91, "mac"));
    assert_eq!(p.take(lead, raised), Err(Corrupt::MachineGrant));

    p.take(Actor::Builder, added).unwrap();
    assert_eq!(
        p.take(lead, ProjectEvent::EnvironmentUpdated(turned_local)),
        Err(Corrupt::MachineGrant)
    );
    assert_eq!(p.take(lead, removed.clone()), Err(Corrupt::MachineGrant));
    assert_eq!(p.0.environment(env.id), Some(&env));
    p.take(Actor::Builder, removed).unwrap();
    assert!(p.0.environment(env.id).is_none());
}

#[test]
fn agents_name_one_machine_environment_and_it_has_no_http() {
    let mut p = Project::new();
    p.take(
        Actor::Builder,
        ProjectEvent::EnvironmentAdded(on_mac(90, "mac")),
    )
    .unwrap();
    assert_eq!(
        p.take(
            Actor::Builder,
            ProjectEvent::EnvironmentAdded(on_mac(91, "Mac"))
        ),
        Err(Corrupt::EnvironmentNameTaken("mac".into()))
    );
    assert_eq!(
        p.take(
            Actor::Builder,
            ProjectEvent::EnvironmentAdded(on_mac(91, "two words"))
        ),
        Err(Corrupt::MachineName("two words".into()))
    );
    let http = ProjectEvent::EnvironmentHttpConfigured {
        environment: EnvironmentId::from_u128(90),
        capability: Some(Box::new(HttpCapability {
            base_url: "https://example.test".into(),
            ..Default::default()
        })),
    };
    assert_eq!(p.take(Actor::Builder, http), Err(Corrupt::NoRemoteHttp));
    let env = p.0.environment(EnvironmentId::from_u128(90)).unwrap();
    assert!(!env.http_available_on(MAC));
}
