pub(crate) mod dial;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::task::JoinHandle;
use x100_core::bytes::Bytes;
use x100_core::event::{DaemonEvent, Revocation};
use x100_core::fold::DaemonState;
use x100_core::id::{ComputerId, DeviceId};
use x100_core::outside::{ComputerAgents, OutsideMessage, ProjectAgents};
use x100_core::party::Actor;
use x100_orch::{Answered, Computers as Reach};
use x100_proto::{ComputerView, Method, ReadComputer, RevokedPhone};

use crate::gateway::identity::Identity;
use crate::gateway::pairing::Pairing;
use crate::gateway::{self, Guest, auth, pairing};
use crate::hub::Hub;
use crate::methods::blocking;
use dial::{Dialed, Failed};

const REFUSED_FOR_GOOD: u32 = 3;

const LONGEST_WAIT: Duration = Duration::from_secs(60);

const LIST_WITHIN: Duration = Duration::from_secs(5);

const DELIVER_WITHIN: Duration = Duration::from_secs(15);

#[derive(Default)]
pub(crate) struct Computers {
    pub(crate) changing: tokio::sync::Mutex<()>,
    linking: Mutex<Pairing>,
    kept: Mutex<HashMap<ComputerId, Kept>>,
}

struct Kept {
    line: Arc<Line>,
    task: JoinHandle<()>,
}

impl Drop for Kept {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Default)]
struct Line {
    dialed: tokio::sync::Mutex<Option<Dialed>>,
    seen: Mutex<Seen>,
    heard: Notify,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Seen {
    pub(crate) reachable: bool,
    pub(crate) problem: Option<String>,
    projects: Vec<ProjectAgents>,
}

impl Line {
    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().expect("seen lock")
    }

    async fn call<M: Method + Clone>(
        &self,
        hub: &Hub,
        id: ComputerId,
        params: M,
    ) -> Result<M::Result, Failed> {
        let mut dialed = self.dialed.lock().await;
        if let Some(open) = dialed.as_mut() {
            match open.call(params.clone()).await {
                Err(Failed::Unreachable(_)) => *dialed = None,
                answered => return answered,
            }
        }
        let mut open = sign_in(hub, id).await?;
        let answered = open.call(params).await;
        if !matches!(answered, Err(Failed::Unreachable(_))) {
            *dialed = Some(open);
        }
        answered
    }

    async fn look(&self, hub: &Hub, id: ComputerId) -> Result<(), Failed> {
        let looked = self.read(hub, id).await;
        let mut seen = self.seen();
        seen.reachable = looked.is_ok();
        match looked {
            Ok(projects) => {
                seen.problem = None;
                seen.projects = projects;
                Ok(())
            }
            Err(failed) => {
                seen.problem = Some(failed.words());
                Err(failed)
            }
        }
    }

    async fn read(&self, hub: &Hub, id: ComputerId) -> Result<Vec<ProjectAgents>, Failed> {
        let gateway = gateway::reached_at(hub).ok_or_else(off)?.0;
        let view = self
            .call(
                hub,
                id,
                ReadComputer {
                    gateway,
                    revoked: Vec::new(),
                },
            )
            .await?;
        merge_phones(hub, id, &view)
            .await
            .map_err(Failed::Unreachable)?;
        Ok(view.projects)
    }
}

fn off() -> Failed {
    Failed::Unreachable("this computer's gateway is off".into())
}

async fn sign_in(hub: &Hub, id: ComputerId) -> Result<Dialed, Failed> {
    let identity = hub.gateway.identity().ok_or_else(off)?;
    let (gateway, fingerprint) = hub
        .log
        .with_state(|s| {
            s.computer(id)
                .map(|c| (c.gateway.clone(), c.fingerprint.clone()))
        })
        .ok_or_else(|| Failed::Unreachable("it is not linked any more".into()))?;
    let mut dialed = Dialed::open(&gateway, &fingerprint).await?;
    dialed.sign_in(&identity).await?;
    Ok(dialed)
}

async fn append(hub: &Hub, events: Vec<DaemonEvent>) -> Result<(), String> {
    let log = hub.log.clone();
    let events = events.into_iter().map(|e| (Actor::Builder, e)).collect();
    blocking(move || log.append_all(events))
        .await
        .map(drop)
        .map_err(|e| e.to_string())
}

async fn merge_phones(hub: &Hub, from: ComputerId, view: &ComputerView) -> Result<(), String> {
    let _one_at_a_time = hub.gateway.changing.lock().await;
    for device in view.revoked.iter().copied() {
        let phone = view.revoked_phones.iter().find(|p| p.device == device);
        drop_phone(hub, device, phone).await?;
    }
    let new = hub.log.with_state(|s| {
        view.phones
            .iter()
            .filter(|p| !view.revoked.contains(&p.device) && !s.is_revoked(p.device, &p.key))
            .filter(|p| s.device(p.device).is_none() && s.device_with_key(&p.key).is_none())
            .filter(|p| auth::point(&p.key.0).is_some() && pairing::device_name(&p.name).is_some())
            .cloned()
            .map(|p| DaemonEvent::DevicePaired {
                device: p.device,
                name: p.name,
                key: p.key,
                from: Some(from),
            })
            .collect()
    });
    append(hub, new).await
}

async fn drop_phone(
    hub: &Hub,
    device: DeviceId,
    phone: Option<&RevokedPhone>,
) -> Result<(), String> {
    let held = |s: &DaemonState| s.devices().map(|(id, _)| id).collect::<Vec<_>>();
    let before = hub.log.with_state(|s| {
        let concerns = phone.is_some() || s.device(device).is_some();
        (concerns && !s.revoked_devices().contains(&device)).then(|| held(s))
    });
    let Some(before) = before else {
        return Ok(());
    };
    let learned = phone.map(|p| Revocation {
        key: p.key.clone(),
        at: p.at,
    });
    append(hub, vec![DaemonEvent::DeviceRevoked { device, learned }]).await?;
    let left = hub.log.with_state(held);
    for gone in before.into_iter().filter(|d| !left.contains(d)) {
        hub.gateway.end_sessions(Guest::Phone(gone));
    }
    Ok(())
}

pub(crate) async fn unpair(hub: &Hub, revoked: &[RevokedPhone]) -> Result<(), String> {
    if revoked.is_empty() {
        return Ok(());
    }
    let _one_at_a_time = hub.gateway.changing.lock().await;
    for phone in revoked {
        drop_phone(hub, phone.device, Some(phone)).await?;
    }
    Ok(())
}

pub(crate) fn revoked_phones(state: &DaemonState) -> Vec<RevokedPhone> {
    let phones = state.revocations().map(|(device, r)| RevokedPhone {
        device,
        key: r.key.clone(),
        at: r.at,
    });
    phones.collect()
}

pub(crate) async fn still_accept(hub: &Hub, device: DeviceId) -> Vec<String> {
    let (linked, phone) = hub.log.with_state(|s| {
        let linked: Vec<_> = s.computers().map(|(id, c)| (id, c.name.clone())).collect();
        let phones = revoked_phones(s).into_iter();
        (
            linked,
            phones.filter(|p| p.device == device).collect::<Vec<_>>(),
        )
    });
    let phone = &phone;
    let asked = linked.into_iter().map(|(id, name)| async move {
        let refused = tokio::time::timeout(LIST_WITHIN, refuses(hub, id, phone)).await;
        (refused != Ok(true)).then_some(name)
    });
    let answered = futures_util::future::join_all(asked).await;
    answered.into_iter().flatten().collect()
}

async fn refuses(hub: &Hub, id: ComputerId, revoked: &[RevokedPhone]) -> bool {
    let Some((gateway, _)) = gateway::reached_at(hub) else {
        return false;
    };
    let told = ReadComputer {
        gateway,
        revoked: revoked.to_vec(),
    };
    let view = tell(hub, id, told).await;
    view.is_ok_and(|v| revoked.iter().all(|p| v.refuses.contains(&p.device)))
}

impl Computers {
    pub(crate) fn linking(&self) -> MutexGuard<'_, Pairing> {
        self.linking.lock().expect("linking lock")
    }

    fn kept(&self) -> MutexGuard<'_, HashMap<ComputerId, Kept>> {
        self.kept.lock().expect("kept lock")
    }

    fn line(&self, id: ComputerId) -> Option<Arc<Line>> {
        self.kept().get(&id).map(|k| Arc::clone(&k.line))
    }

    pub(crate) fn seen(&self, id: ComputerId) -> Seen {
        self.line(id).map_or_else(
            || Seen {
                problem: Some(off().words()),
                ..Seen::default()
            },
            |line| line.seen().clone(),
        )
    }

    pub(crate) fn heard_from(&self, id: ComputerId) {
        if let Some(line) = self.line(id)
            && !line.seen().reachable
        {
            line.heard.notify_one();
        }
    }

    pub(crate) fn stop(&self) {
        self.linking().clear();
        self.kept().clear();
    }
}

pub(crate) fn apply(hub: &Arc<Hub>) {
    if hub.gateway.identity().is_none() {
        hub.computers.stop();
        return;
    }
    let linked: Vec<ComputerId> = hub
        .log
        .with_state(|s| s.computers().map(|(id, _)| id).collect());
    let mut kept = hub.computers.kept();
    kept.retain(|id, _| linked.contains(id));
    for id in linked {
        kept.entry(id).or_insert_with(|| {
            let line = Arc::new(Line::default());
            let task = tokio::spawn(keep(Arc::downgrade(hub), id, Arc::clone(&line)));
            Kept { line, task }
        });
    }
}

async fn keep(hub: Weak<Hub>, id: ComputerId, line: Arc<Line>) {
    let mut refused = 0;
    let mut failures: u32 = 0;
    loop {
        let Some(hub) = hub.upgrade() else {
            return;
        };
        let every = hub.config.computer_look_every;
        let wait = match line.look(&hub, id).await {
            Ok(()) => {
                (refused, failures) = (0, 0);
                every
            }
            Err(failed) => {
                refused = if failed == Failed::Refused {
                    refused + 1
                } else {
                    0
                };
                failures += 1;
                (every * 2u32.pow(failures.min(8) - 1)).min(LONGEST_WAIT.max(every))
            }
        };
        if refused >= REFUSED_FOR_GOOD {
            eprintln!("x100d: {id} ended its link with this computer");
            tokio::spawn(async move {
                if let Err(why) = forget(&hub, id).await {
                    eprintln!("x100d: the link with {id} could not be ended: {why}");
                }
            });
            return;
        }
        drop(hub);
        let _ = tokio::time::timeout(wait, line.heard.notified()).await;
    }
}

pub(crate) async fn forget(hub: &Arc<Hub>, id: ComputerId) -> Result<(), String> {
    let _one_at_a_time = hub.computers.changing.lock().await;
    let phones = hub.log.with_state(|s| {
        s.computer(id).map(|_| {
            s.devices()
                .filter(|(_, d)| d.from == Some(id))
                .map(|(d, _)| d)
                .collect::<Vec<_>>()
        })
    });
    let Some(phones) = phones else {
        return Ok(());
    };
    append(hub, vec![DaemonEvent::ComputerUnlinked { computer: id }]).await?;
    hub.gateway.end_sessions(Guest::Computer(id));
    for phone in phones {
        hub.gateway.end_sessions(Guest::Phone(phone));
    }
    apply(hub);
    Ok(())
}

pub(crate) async fn tell<M: Method + Clone>(
    hub: &Hub,
    id: ComputerId,
    params: M,
) -> Result<M::Result, Failed> {
    let line = hub.computers.line(id).ok_or_else(off)?;
    line.call(hub, id, params).await
}

pub(crate) fn public_key(identity: &Identity) -> Bytes {
    use rcgen::PublicKeyData;
    Bytes(identity.key.subject_public_key_info())
}

pub(crate) struct Reaching(pub(crate) Weak<Hub>);

impl Reaching {
    async fn look_again(hub: &Arc<Hub>) {
        let lines: Vec<_> = hub
            .computers
            .kept()
            .iter()
            .map(|(id, k)| (*id, Arc::clone(&k.line)))
            .collect();
        let looks = lines
            .iter()
            .map(|(id, line)| tokio::time::timeout(LIST_WITHIN, line.look(hub, *id)));
        futures_util::future::join_all(looks).await;
    }
}

impl Reach for Reaching {
    fn agents(&self) -> Answered<'_, Vec<ComputerAgents>> {
        Box::pin(async move {
            let Some(hub) = self.0.upgrade() else {
                return Vec::new();
            };
            Self::look_again(&hub).await;
            let linked: Vec<_> = hub
                .log
                .with_state(|s| s.computers().map(|(id, c)| (id, c.name.clone())).collect());
            linked
                .into_iter()
                .map(|(computer, name)| {
                    let seen = hub.computers.seen(computer);
                    ComputerAgents {
                        computer,
                        name,
                        reachable: seen.reachable,
                        projects: seen.projects,
                    }
                })
                .collect()
        })
    }

    fn deliver(
        &self,
        computer: ComputerId,
        message: OutsideMessage,
    ) -> Answered<'_, Result<(), String>> {
        Box::pin(async move {
            let hub = self.0.upgrade().ok_or("x100 is stopping")?;
            let told = tokio::time::timeout(DELIVER_WITHIN, tell(&hub, computer, message)).await;
            let why = match told {
                Ok(Ok(_)) => return Ok(()),
                Ok(Err(Failed::Answered(error))) => return Err(error.message),
                Ok(Err(failed)) => failed.words(),
                Err(_) => "it does not answer".to_owned(),
            };
            Err(format!(
                "that computer cannot be reached now ({why}), so the message may not have \
                 arrived. Try again later"
            ))
        })
    }
}
