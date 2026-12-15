use std::sync::Arc;

use x100_core::action::Risk;
use x100_core::environment::{Environment, EnvironmentKind, EnvironmentPurpose, EnvironmentStatus};
use x100_core::event::{DaemonEvent, ProjectEvent};
use x100_core::fold::Corrupt;
use x100_core::harness::Machine;
use x100_core::id::{EnvironmentId, MachineId, ProjectId};
use x100_core::machine::{HostKey, MachineHealth, Reach};
use x100_core::party::Actor;
use x100_remote::{Address, Directory, Facts, KeyError, Ssh, Target, TextError, Unreachable};

use crate::ctx::ProjectCtx;
use crate::remote::Runs;
use crate::store::blocking;
use crate::{Orchestrator, Refused, Shared, new_id};

pub struct Machines {
    ssh: Result<Ssh, String>,
    pub(crate) changing: tokio::sync::Mutex<()>,
    pub(crate) runs: Runs,
}

impl Machines {
    pub fn new(ssh: Result<Ssh, String>) -> Self {
        Self {
            ssh,
            changing: tokio::sync::Mutex::new(()),
            runs: Runs::default(),
        }
    }

    pub(crate) fn ssh(&self) -> Result<&Ssh, Refused> {
        self.ssh.as_ref().map_err(|why| {
            Refused::WrongState(format!("x100 cannot reach other machines from here: {why}"))
        })
    }
}

pub(crate) fn health_after(tried: &Result<Facts, Unreachable>) -> MachineHealth {
    match tried {
        Ok(facts) => MachineHealth::Reachable {
            system: facts.system.clone(),
            architecture: facts.architecture.clone(),
            user: facts.user.clone(),
        },
        Err(Unreachable::HostKeyChanged) => MachineHealth::HostKeyChanged,
        Err(Unreachable::NoKeyAccepted) => MachineHealth::NoKeyAccepted,
        Err(why) => MachineHealth::Unreachable {
            why: why.to_string(),
        },
    }
}

pub(crate) fn directory(text: &str) -> Result<Directory, String> {
    let from_home = match text {
        "~" | "~/" => ".",
        other => other.strip_prefix("~/").unwrap_or(other),
    };
    from_home.parse().map_err(|e: TextError| e.to_string())
}

impl Shared {
    fn key_refused(&self, e: KeyError) -> Refused {
        let said = |text: String| self.redactor.redact_str(&text);
        match e {
            KeyError::NotOffered { offered } => {
                let now: Vec<String> = offered.iter().map(HostKey::fingerprint).collect();
                Refused::Rejected(format!(
                    "the machine does not offer a key with this fingerprint now: it offers {}",
                    said(now.join(", "))
                ))
            }
            other => Refused::WrongState(said(other.to_string())),
        }
    }

    pub(crate) fn remote(&self, id: MachineId) -> Result<(Machine, Target), Refused> {
        let machine = self
            .daemon
            .with_state(|d| d.machine(id).cloned())
            .ok_or_else(|| Refused::NotFound(format!("no machine {id}")))?;
        let target = Target::of(&machine.reach)
            .ok_or_else(|| Refused::WrongState(Corrupt::MachineIsHere.to_string()))?;
        Ok((machine, target))
    }

    async fn record_machine(
        self: &Arc<Self>,
        by: Actor,
        event: DaemonEvent,
    ) -> Result<(), Refused> {
        let shared = Arc::clone(self);
        blocking(move || shared.daemon.append(by, event).map(drop)).await?;
        Ok(())
    }

    pub(crate) async fn machine_seen(
        self: &Arc<Self>,
        id: MachineId,
        tried_at: &Reach,
        health: MachineHealth,
    ) -> Result<MachineHealth, Refused> {
        let health = crate::redact::value(&self.redactor, &health)
            .ok_or_else(|| Refused::WrongState("the machine's answer could not be kept".into()))?;
        let _changing = self.machines.changing.lock().await;
        let known = self.daemon.with_state(|d| {
            let tried = d.machine(id).filter(|m| m.reach == *tried_at);
            tried.map(|m| m.health.clone())
        });
        match known {
            Some(Some(MachineHealth::HostKeyChanged)) => return Ok(MachineHealth::HostKeyChanged),
            Some(known) if known.as_ref() != Some(&health) => {}
            _ => return Ok(health),
        }
        let event = DaemonEvent::MachineSeen {
            machine: id,
            health: health.clone(),
        };
        self.record_machine(Actor::Daemon, event).await?;
        Ok(health)
    }
}

impl Orchestrator {
    pub async fn scan_machine(&self, address: &Address) -> Result<Vec<HostKey>, Refused> {
        let ssh = self.shared.machines.ssh()?;
        ssh.scan(address)
            .await
            .map_err(|e| self.shared.key_refused(e))
    }

    pub async fn add_machine(
        &self,
        name: String,
        address: Address,
        host_key: HostKey,
        risk_floor: Risk,
    ) -> Result<MachineId, Refused> {
        let ssh = self.shared.machines.ssh()?;
        let _changing = self.shared.machines.changing.lock().await;
        let machine = Machine {
            id: new_id(&*self.shared.clock, MachineId::new),
            name,
            harnesses: Vec::new(),
            cap: 0,
            passed_over: Vec::new(),
            reach: Reach::Ssh {
                host: address.host.clone(),
                user: address.user.clone(),
                port: address.port,
                host_key: host_key.clone(),
            },
            risk_floor,
            health: None,
        };
        self.shared
            .daemon
            .with_state(|d| d.may_add(&machine))
            .map_err(|why| Refused::Rejected(why.to_string()))?;
        ssh.confirm(&address, &host_key)
            .await
            .map_err(|e| self.shared.key_refused(e))?;
        let id = machine.id;
        let event = DaemonEvent::MachineAdded(machine);
        self.shared.record_machine(Actor::Builder, event).await?;
        Ok(id)
    }

    pub async fn confirm_machine(&self, id: MachineId, host_key: HostKey) -> Result<(), Refused> {
        let ssh = self.shared.machines.ssh()?;
        let _changing = self.shared.machines.changing.lock().await;
        let (machine, target) = self.shared.remote(id)?;
        let same =
            matches!(&machine.reach, Reach::Ssh { host_key: known, .. } if *known == host_key);
        if !same && self.shared.machines.runs.in_touch_with(id) {
            return Err(Refused::WrongState(
                "a command runs on this machine now, so end it before you confirm another key"
                    .into(),
            ));
        }
        ssh.confirm(&target.address, &host_key)
            .await
            .map_err(|e| self.shared.key_refused(e))?;
        let event = DaemonEvent::MachineHostKeyConfirmed {
            machine: id,
            host_key,
        };
        self.shared.record_machine(Actor::Builder, event).await?;
        self.drop_stale_holds().await
    }

    pub async fn probe_machine(&self, id: MachineId) -> Result<MachineHealth, Refused> {
        let ssh = self.shared.machines.ssh()?;
        let (machine, target) = self.shared.remote(id)?;
        let health = health_after(&ssh.probe(&target).await);
        self.shared.machine_seen(id, &machine.reach, health).await
    }

    pub async fn set_machine_risk_floor(&self, id: MachineId, floor: Risk) -> Result<(), Refused> {
        let _changing = self.shared.machines.changing.lock().await;
        self.shared.remote(id)?;
        let event = DaemonEvent::MachineRiskFloorSet { machine: id, floor };
        self.shared.record_machine(Actor::Builder, event).await?;
        self.drop_stale_holds().await
    }

    pub async fn remove_machine(&self, id: MachineId) -> Result<(), Refused> {
        let ssh = self.shared.machines.ssh()?;
        let _changing = self.shared.machines.changing.lock().await;
        let (_, target) = self.shared.remote(id)?;
        self.nothing_uses(id)?;
        let event = DaemonEvent::MachineRemoved { machine: id };
        self.shared.record_machine(Actor::Builder, event).await?;
        ssh.forget(&target.address)
            .await
            .map_err(|e| self.shared.key_refused(e))
    }

    fn open_projects(&self) -> Vec<Arc<ProjectCtx>> {
        let open = self.projects.lock().expect("projects lock");
        open.values().map(|p| Arc::clone(&p.ctx)).collect()
    }

    async fn drop_stale_holds(&self) -> Result<(), Refused> {
        for ctx in self.open_projects() {
            let shared = Arc::clone(&self.shared);
            blocking(move || crate::desk::remote::drop_stale(&shared, &ctx)).await?;
        }
        Ok(())
    }

    fn nothing_uses(&self, machine: MachineId) -> Result<(), Refused> {
        let projects = self.open_projects();
        let using: Vec<String> = projects
            .iter()
            .filter_map(|ctx| {
                ctx.store.log.with_state(|s| {
                    let on_it = s
                        .environments()
                        .find(|e| e.machine().is_some_and(|(m, _)| m == machine))?;
                    let project = s.project().map_or("a project", |p| &p.identity.name);
                    Some(format!("{project} ({})", on_it.name))
                })
            })
            .collect();
        let running = projects.iter().any(|ctx| {
            ctx.store
                .log
                .with_state(|s| s.open_remote_runs().any(|(_, op)| op.machine == machine))
        });
        if running {
            return Err(Refused::WrongState(
                "a command on this machine has not ended yet, so try again when it has".into(),
            ));
        }
        if using.is_empty() {
            return Ok(());
        }
        Err(Refused::WrongState(format!(
            "projects still have environments on this machine, so remove those first: {}",
            using.join(", ")
        )))
    }

    pub async fn grant_machine(
        &self,
        project: ProjectId,
        name: String,
        machine: MachineId,
        workdir: Option<String>,
        purpose: EnvironmentPurpose,
    ) -> Result<EnvironmentId, Refused> {
        let ctx = self.ctx(project)?;
        let _changing = self.shared.machines.changing.lock().await;
        self.shared.remote(machine)?;
        let workdir = workdir
            .map_or(Ok(Directory::home()), |text| directory(&text))
            .map_err(Refused::Rejected)?;
        let id = new_id(&*self.shared.clock, EnvironmentId::new);
        let event = ProjectEvent::EnvironmentAdded(Environment {
            id,
            name,
            kind: EnvironmentKind::Machine {
                machine,
                workdir: workdir.as_str().to_owned(),
            },
            purpose,
            url: None,
            status: EnvironmentStatus::Active,
            http: None,
        });
        blocking(move || ctx.writer().append(vec![(Actor::Builder, event)]).map(drop)).await?;
        Ok(id)
    }

    pub async fn withdraw_machine(
        &self,
        project: ProjectId,
        environment: EnvironmentId,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        let shared = Arc::clone(&self.shared);
        blocking(move || {
            let w = ctx.writer();
            let granted = w.read(|s| {
                s.environment(environment)
                    .and_then(Environment::machine)
                    .is_some()
            });
            if !granted {
                let why = format!("no machine environment {environment}");
                return Err(Refused::NotFound(why));
            }
            let event = ProjectEvent::EnvironmentRemoved { environment };
            w.append(vec![(Actor::Builder, event)])?;
            drop(w);
            crate::desk::remote::drop_stale(&shared, &ctx)?;
            Ok(())
        })
        .await
    }
}
