use std::num::NonZeroU16;

use x100_client::{Client, words};
use x100_core::action::Risk;
use x100_core::environment::{Environment, EnvironmentPurpose};
use x100_core::harness::Machine;
use x100_core::id::ProjectId;
use x100_core::machine::{HostKey, Reach, SshHost, SshUser};

use crate::cli::{Stop, field, out};

#[derive(Debug, PartialEq, Eq)]
pub enum MachinesCmd {
    List,
    Scan(Address),
    Add {
        name: String,
        address: Address,
        fingerprint: Option<String>,
        floor: Risk,
    },
    Confirm {
        name: String,
        fingerprint: Option<String>,
    },
    Probe {
        name: String,
    },
    Floor {
        name: String,
        floor: Risk,
    },
    Remove {
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    pub host: SshHost,
    pub user: Option<SshUser>,
    pub port: Option<NonZeroU16>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum EnvironmentsCmd {
    List,
    Add {
        name: String,
        machine: String,
        workdir: Option<String>,
        purpose: EnvironmentPurpose,
    },
    Remove {
        name: String,
    },
}

fn named(client: &Client, name: &str) -> Result<Machine, Stop> {
    client
        .with_state(|s| s.daemon.machine_named(name).cloned())
        .ok_or_else(|| Stop::Failed(format!("no machine is called {name}; see x100 machines")))
}

fn row(m: &Machine) -> String {
    let fingerprint = match &m.reach {
        Reach::Here => "-".to_owned(),
        Reach::Ssh { host_key, .. } => host_key.fingerprint(),
    };
    [
        field(&m.name),
        words::reach(&m.reach),
        field(&words::machine_health(m)),
        words::risk(m.risk_floor).to_owned(),
        fingerprint,
        m.id.to_string(),
    ]
    .join("\t")
}

async fn offered(client: &Client, address: &Address) -> Result<Vec<HostKey>, Stop> {
    let scan = x100_proto::ScanMachine {
        host: address.host.clone(),
        user: address.user.clone(),
        port: address.port,
    };
    Ok(client.request(scan).await?.keys)
}

async fn compared(
    client: &Client,
    address: &Address,
    fingerprint: Option<String>,
) -> Result<HostKey, Stop> {
    let keys = offered(client, address).await?;
    let listed: Vec<String> = keys.iter().map(key_row).collect();
    let listed = listed.join("\n");
    let Some(fingerprint) = fingerprint else {
        return Err(Stop::Failed(format!(
            "{} offers these host keys:\n{listed}\nNothing is trusted yet. On the machine itself, run \
             ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub and compare. If one is the same, run this \
             again with --fingerprint and that fingerprint.",
            address.host
        )));
    };
    let chosen = keys.into_iter().find(|k| k.fingerprint() == fingerprint);
    chosen.ok_or_else(|| {
        Stop::Failed(format!(
            "{} does not offer {fingerprint}. It offers:\n{listed}",
            address.host
        ))
    })
}

fn key_row(key: &HostKey) -> String {
    format!("{}\t{}", field(&key.algorithm), key.fingerprint())
}

pub async fn machines(client: &Client, what: MachinesCmd) -> Result<(), Stop> {
    match what {
        MachinesCmd::List => {
            let listed = client.request(x100_proto::ListMachines {}).await?;
            listed.machines.iter().try_for_each(|m| out(&row(m)))
        }
        MachinesCmd::Scan(address) => {
            let keys = offered(client, &address).await?;
            keys.iter().try_for_each(|k| out(&key_row(k)))
        }
        MachinesCmd::Add {
            name,
            address,
            fingerprint,
            floor,
        } => {
            let host_key = compared(client, &address, fingerprint).await?;
            let added = client
                .request(x100_proto::AddMachine {
                    name,
                    host: address.host,
                    user: address.user,
                    port: address.port,
                    host_key,
                    risk_floor: floor,
                })
                .await?;
            out(&added.machine.to_string())
        }
        MachinesCmd::Confirm { name, fingerprint } => {
            let m = named(client, &name)?;
            let Reach::Ssh {
                host, user, port, ..
            } = m.reach
            else {
                return Err(Stop::Failed(format!("{name} is the machine x100 runs on")));
            };
            let address = Address { host, user, port };
            let host_key = compared(client, &address, fingerprint).await?;
            let confirm = x100_proto::ConfirmMachine {
                machine: m.id,
                host_key,
            };
            client.request(confirm).await?;
            out(&format!("{}\tconfirmed", field(&m.name)))
        }
        MachinesCmd::Probe { name } => {
            let m = named(client, &name)?;
            let found = client
                .request(x100_proto::ProbeMachine { machine: m.id })
                .await?;
            let seen = Machine {
                health: Some(found.health),
                ..m
            };
            out(&row(&seen))
        }
        MachinesCmd::Floor { name, floor } => {
            let m = named(client, &name)?;
            let set = x100_proto::SetMachineRiskFloor {
                machine: m.id,
                floor,
            };
            client.request(set).await?;
            out(&format!("{}\t{}", field(&m.name), words::risk(floor)))
        }
        MachinesCmd::Remove { name } => {
            let m = named(client, &name)?;
            client
                .request(x100_proto::RemoveMachine { machine: m.id })
                .await?;
            out(&format!("{}\tremoved", field(&m.name)))
        }
    }
}

fn environment_row(client: &Client, e: &Environment) -> String {
    let place = match e.machine() {
        Some((machine, workdir)) => {
            let name = client.with_state(|s| words::machine(&s.daemon, machine));
            format!("{name}:{workdir}")
        }
        None => "-".to_owned(),
    };
    [
        field(&e.name),
        words::purpose(e.purpose).to_owned(),
        field(&place),
        e.id.to_string(),
    ]
    .join("\t")
}

pub async fn environments(
    client: &Client,
    project: ProjectId,
    what: EnvironmentsCmd,
) -> Result<(), Stop> {
    let known = client.project(project).map_or_else(Vec::new, |p| {
        p.environments().cloned().collect::<Vec<Environment>>()
    });
    match what {
        EnvironmentsCmd::List => known
            .iter()
            .try_for_each(|e| out(&environment_row(client, e))),
        EnvironmentsCmd::Add {
            name,
            machine,
            workdir,
            purpose,
        } => {
            let machine = named(client, &machine)?.id;
            let granted = client
                .request(x100_proto::GrantMachine {
                    project,
                    name,
                    machine,
                    workdir,
                    purpose,
                })
                .await?;
            out(&granted.environment.to_string())
        }
        EnvironmentsCmd::Remove { name } => {
            let on_a_machine =
                |e: &&Environment| e.machine().is_some() && e.name.eq_ignore_ascii_case(&name);
            let Some(env) = known.iter().find(on_a_machine) else {
                let why = format!("no environment on a machine is called {name}");
                return Err(Stop::Failed(why));
            };
            let withdraw = x100_proto::WithdrawMachine {
                project,
                environment: env.id,
            };
            client.request(withdraw).await?;
            out(&format!("{}\tremoved", field(&env.name)))
        }
    }
}
