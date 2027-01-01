use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::records::JobRecord;
use super::{Changes, Corrupt, Fail, FoldError, Record, expected_after, on, unknown};
use crate::bytes::Bytes;
use crate::capacity::{Account, Backoff, UsageWindow};
use crate::credential::Credential;
use crate::environment::remote::RemoteOperation;
use crate::event::{DaemonEvent, Envelope, Revocation, Seq};
use crate::harness::{Blocked, CoolOff, Harness, HarnessModel, Machine};
use crate::id::{ComputerId, CredentialRef, DeviceId, HarnessId, JobId, MachineId, ProjectId};
use crate::job::{self, DaemonJob, JobEvent};
use crate::machine::{MachineHealth, Reach, is_machine_name};
use crate::money::Percent;
use crate::party::Actor;
use crate::settings::DaemonSettings;
use crate::time::Timestamp;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DaemonPart {
    Machines,
    Harnesses,
    Credentials,
    Projects,
    Settings,
    Jobs,
    Usage,
    Devices,
    Computers,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowRecord {
    pub window: UsageWindow,
    pub heard: Timestamp,
    pub limit: Option<String>,
}

impl WindowRecord {
    pub fn clears_at(&self, fallback: std::time::Duration) -> Timestamp {
        self.window.resets_at.unwrap_or(self.heard + fallback)
    }

    pub fn used_at(&self, now: Timestamp, fallback: std::time::Duration) -> Percent {
        if self.clears_at(fallback) <= now {
            Percent::ZERO
        } else {
            self.window.used
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Allowance {
    pub account: Account,
    pub windows: Vec<WindowRecord>,
    pub backoff: Option<Backoff>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoolOffRecord {
    pub cool_off: CoolOff,
    pub ends: JobId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockedRecord {
    pub why: Blocked,
    pub since: Timestamp,
    pub told: bool,
    pub occurrence: Seq,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialRecord {
    pub credential: Credential,
    pub added: Timestamp,
    pub replaced: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectEntry {
    pub added: Timestamp,
    #[serde(default)]
    pub archived: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceRecord {
    pub name: String,
    pub key: Bytes,
    pub paired: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<ComputerId>,
}

impl DeviceRecord {
    fn since(&self, id: DeviceId) -> Timestamp {
        match self.from {
            None => self.paired,
            Some(_) => id.made(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerRecord {
    pub name: String,
    pub key: Bytes,
    pub gateway: String,
    pub fingerprint: String,
    pub linked: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DaemonState {
    seq: Option<Seq>,
    machines: BTreeMap<MachineId, Machine>,
    harnesses: BTreeMap<HarnessId, Harness>,
    cool_offs: Vec<CoolOffRecord>,
    blocked: BTreeMap<HarnessId, BlockedRecord>,
    allowances: Vec<Allowance>,
    credentials: BTreeMap<CredentialRef, CredentialRecord>,
    projects: BTreeMap<ProjectId, ProjectEntry>,
    settings: DaemonSettings,
    jobs: BTreeMap<JobId, JobRecord<DaemonJob>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    devices: BTreeMap<DeviceId, DeviceRecord>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    revoked: BTreeSet<DeviceId>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    revocations: BTreeMap<DeviceId, Revocation>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    computers: BTreeMap<ComputerId, ComputerRecord>,
}

type Ch = Changes<DaemonPart>;

impl DaemonState {
    pub fn fold<'a>(
        log: impl IntoIterator<Item = &'a Envelope<DaemonEvent>>,
    ) -> Result<Self, FoldError> {
        let mut state = Self::default();
        for e in log {
            state.apply(e)?;
        }
        Ok(state)
    }

    pub fn projects_only(&self) -> Self {
        Self {
            seq: self.seq,
            projects: self.projects.clone(),
            ..Self::default()
        }
    }

    pub fn apply(&mut self, e: &Envelope<DaemonEvent>) -> Result<Changes<DaemonPart>, FoldError> {
        let expected = expected_after(self.seq);
        if e.seq != expected {
            return Err(FoldError {
                seq: e.seq,
                record: None,
                cause: Box::new(Corrupt::OutOfOrder { expected }),
            });
        }
        let mut ch = Changes::new();
        self.event(e, &mut ch)
            .map_err(|(record, cause)| FoldError {
                seq: e.seq,
                record,
                cause: Box::new(cause),
            })?;
        self.seq = Some(e.seq);
        Ok(ch)
    }

    fn event(&mut self, e: &Envelope<DaemonEvent>, ch: &mut Ch) -> Result<(), Fail> {
        use DaemonEvent as D;
        let at = e.at;
        match &e.event {
            D::MachineAdded(m) => {
                self.machine_may_join(e.by, m)?;
                insert_new(&mut self.machines, m.id, m.clone(), Record::Machine(m.id))?;
                ch.part(DaemonPart::Machines).record(Record::Machine(m.id));
            }
            D::MachineCapSet { machine, cap } => {
                let record = Record::Machine(*machine);
                self.machine_here(*machine)?.cap = *cap;
                ch.part(DaemonPart::Machines).record(record);
            }
            D::MachineHarnessesSet {
                machine,
                harnesses,
                passed_over,
            } => {
                if let Some(h) = harnesses.iter().find(|h| !self.harnesses.contains_key(h)) {
                    return Err(unknown(Record::Harness(*h)));
                }
                let record = Record::Machine(*machine);
                let m = self.machine_here(*machine)?;
                m.harnesses = harnesses.clone();
                m.passed_over = passed_over.clone();
                ch.part(DaemonPart::Machines).record(record);
                self.unblock(|_, _| true, ch);
            }
            D::MachineHostKeyConfirmed { machine, host_key } => {
                let record = Record::Machine(*machine);
                if e.by != Actor::Builder {
                    return Err((Some(record), Corrupt::BuildersOnly));
                }
                let m = self.machine_mut(*machine)?;
                let Reach::Ssh { host_key: held, .. } = &mut m.reach else {
                    return Err((Some(record), Corrupt::MachineIsHere));
                };
                *held = host_key.clone();
                m.health = None;
                ch.part(DaemonPart::Machines).record(record);
            }
            D::MachineRiskFloorSet { machine, floor } => {
                let record = Record::Machine(*machine);
                if e.by != Actor::Builder {
                    return Err((Some(record), Corrupt::BuildersOnly));
                }
                self.remote_machine(*machine)?.risk_floor = *floor;
                ch.part(DaemonPart::Machines).record(record);
            }
            D::MachineSeen { machine, health } => {
                let record = Record::Machine(*machine);
                let m = self.remote_machine(*machine)?;
                if m.health.as_ref() == Some(health) {
                    return Err((Some(record), Corrupt::NoChange));
                }
                if m.health == Some(MachineHealth::HostKeyChanged) {
                    return Err((Some(record), Corrupt::HostKeyUnconfirmed));
                }
                m.health = Some(health.clone());
                ch.part(DaemonPart::Machines).record(record);
            }
            D::MachineRemoved { machine } => {
                let record = Record::Machine(*machine);
                if e.by != Actor::Builder {
                    return Err((Some(record), Corrupt::BuildersOnly));
                }
                self.remote_machine(*machine)?;
                self.machines.remove(machine);
                ch.part(DaemonPart::Machines).record(record);
            }
            D::HarnessAdded(h) => {
                insert_new(&mut self.harnesses, h.id, h.clone(), Record::Harness(h.id))?;
                ch.part(DaemonPart::Harnesses).record(Record::Harness(h.id));
            }
            D::HarnessUpdated(h) => {
                let record = Record::Harness(h.id);
                *self.harnesses.get_mut(&h.id).ok_or(unknown(record))? = h.clone();
                ch.part(DaemonPart::Harnesses).record(record);
                self.unblock(|id, _| id == h.id, ch);
            }
            D::HarnessBlocked { harness, why } => {
                let record = Record::Harness(*harness);
                let connection = self.harnesses.get(harness).ok_or(unknown(record))?;
                let login = connection.login.as_ref().filter(|_| why.holds_the_login());
                let shared = |id: &HarnessId, block: &BlockedRecord| {
                    login.is_some_and(|login| self.harnesses[id].login.as_ref() == Some(login))
                        && block.why.holds_the_login()
                };
                let existing = self.blocked.get(harness);
                let occurrence = self
                    .blocked
                    .iter()
                    .find(|(id, block)| shared(id, block))
                    .map(|(_, block)| block)
                    .or(existing)
                    .filter(|block| block.why == *why)
                    .map_or(e.seq, |block| block.occurrence);
                let mut block = BlockedRecord {
                    why: *why,
                    since: existing.map_or(at, |block| block.since),
                    told: false,
                    occurrence,
                };
                for (id, other) in &mut self.blocked {
                    if id != harness && !shared(id, other) {
                        continue;
                    }
                    if other.occurrence == occurrence {
                        block.told |= other.told;
                    } else {
                        *other = BlockedRecord {
                            since: other.since,
                            ..block
                        };
                        ch.record(Record::Harness(*id));
                    }
                }
                self.blocked.insert(*harness, block);
                ch.part(DaemonPart::Harnesses).record(record);
            }
            D::HarnessUnblocked { harness } => {
                let record = Record::Harness(*harness);
                self.blocked.remove(harness).ok_or(unknown(record))?;
                ch.part(DaemonPart::Harnesses).record(record);
            }
            D::HarnessStillBlocked { harness } => {
                let record = Record::Harness(*harness);
                self.blocked.get_mut(harness).ok_or(unknown(record))?.told = true;
                ch.part(DaemonPart::Harnesses).record(record);
            }
            D::CoolOffStarted { cool_off, ends } => {
                let record = Record::Harness(cool_off.of.harness);
                if !self.harnesses.contains_key(&cool_off.of.harness) {
                    return Err(unknown(record));
                }
                let new = CoolOffRecord {
                    cool_off: cool_off.clone(),
                    ends: *ends,
                };
                match self.cool_off_at(&cool_off.of) {
                    Ok(i) => self.cool_offs[i] = new,
                    Err(i) => self.cool_offs.insert(i, new),
                }
                ch.part(DaemonPart::Harnesses).record(record);
            }
            D::CoolOffEnded(of) => {
                let record = Record::Harness(of.harness);
                let i = self.cool_off_at(of).map_err(|_| unknown(record))?;
                self.cool_offs.remove(i);
                ch.part(DaemonPart::Harnesses).record(record);
            }
            D::UsageReported {
                account,
                windows,
                limit,
                backoff,
            } => {
                let i = match self.allowance_at(account) {
                    Ok(i) => i,
                    Err(i) => {
                        let new = Allowance {
                            account: account.clone(),
                            windows: Vec::new(),
                            backoff: None,
                        };
                        self.allowances.insert(i, new);
                        i
                    }
                };
                if backoff.is_some() {
                    self.allowances[i].backoff = *backoff;
                }
                let known = &mut self.allowances[i].windows;
                for w in windows {
                    let record = WindowRecord {
                        window: w.clone(),
                        heard: at,
                        limit: limit.clone(),
                    };
                    match known.binary_search_by(|k| k.window.name.cmp(&w.name)) {
                        Ok(j) => known[j] = record,
                        Err(j) => known.insert(j, record),
                    }
                }
                ch.part(DaemonPart::Usage);
            }
            D::BackoffReset { account } => {
                let i = self
                    .allowance_at(account)
                    .map_err(|_| (None, Corrupt::Unknown))?;
                self.allowances[i].backoff = None;
                ch.part(DaemonPart::Usage);
            }
            D::WindowReset { account, window } => {
                let Ok(i) = self.allowance_at(account) else {
                    return Err((None, Corrupt::Unknown));
                };
                let known = &mut self.allowances[i].windows;
                let Ok(j) = known.binary_search_by(|k| k.window.name.cmp(window)) else {
                    return Err((None, Corrupt::Unknown));
                };
                let w = &mut known[j];
                w.window.used = Percent::ZERO;
                w.window.resets_at = None;
                w.limit = None;
                ch.part(DaemonPart::Usage);
            }
            D::CredentialAdded(c) => {
                let record = Record::Credential(c.reference);
                let new = CredentialRecord {
                    credential: c.clone(),
                    added: at,
                    replaced: None,
                };
                insert_new(&mut self.credentials, c.reference, new, record)?;
                ch.part(DaemonPart::Credentials).record(record);
                self.unblock(|_, why| why.mended_by_a_key(), ch);
            }
            D::CredentialReplaced { credential } => {
                self.credential(*credential, ch)?.replaced = Some(at);
                self.unblock(|_, why| why.mended_by_a_key(), ch);
            }
            D::CredentialScopeSet { credential, scope } => {
                self.credential(*credential, ch)?.credential.scope = scope.clone();
                self.unblock(|_, why| why.mended_by_a_key(), ch);
            }
            D::CredentialRemoved { credential } => {
                let record = Record::Credential(*credential);
                self.credentials.remove(credential).ok_or(unknown(record))?;
                ch.part(DaemonPart::Credentials).record(record);
            }
            D::ProjectAdded { project } => {
                let record = Record::Project(*project);
                let entry = ProjectEntry {
                    added: at,
                    archived: false,
                };
                insert_new(&mut self.projects, *project, entry, record)?;
                ch.part(DaemonPart::Projects).record(record);
            }
            D::ProjectArchived { project } => {
                let record = Record::Project(*project);
                self.projects
                    .get_mut(project)
                    .ok_or(unknown(record))?
                    .archived = true;
                ch.part(DaemonPart::Projects).record(record);
            }
            D::ProjectUnarchived { project } => {
                let record = Record::Project(*project);
                self.projects
                    .get_mut(project)
                    .ok_or(unknown(record))?
                    .archived = false;
                ch.part(DaemonPart::Projects).record(record);
            }
            D::ProjectDeleted { project } => {
                let record = Record::Project(*project);
                self.projects.remove(project).ok_or(unknown(record))?;
                ch.part(DaemonPart::Projects).record(record);
            }
            D::SettingChanged(change) => {
                self.settings.set(change.clone());
                ch.part(DaemonPart::Settings);
            }
            D::JobScheduled(j) => {
                let record = Record::Job(j.id);
                insert_new(&mut self.jobs, j.id, JobRecord::new(j.clone(), at), record)?;
                ch.part(DaemonPart::Jobs).record(record);
            }
            D::Job { job, event } => {
                let record = Record::Job(*job);
                let rec = self.jobs.get_mut(job).ok_or(unknown(record))?;
                rec.state = job::next(&rec.state, event).map_err(on(record))?;
                match event {
                    JobEvent::Fired { at } => {
                        rec.fired += 1;
                        rec.last_fired = Some(*at);
                    }
                    JobEvent::Cancelled { by } => rec.cancelled_by = Some(*by),
                }
                ch.part(DaemonPart::Jobs).record(record);
            }
            D::Upgrade(_) => {}
            D::DevicePaired {
                device,
                name,
                key,
                from,
            } => {
                let record = Record::Device(*device);
                if e.by != Actor::Builder {
                    return Err((Some(record), Corrupt::BuildersOnly));
                }
                let known = self.device_with_key(key);
                let paired_again = known == Some(*device) && from.is_none();
                if known.is_some() && !paired_again {
                    return Err((Some(record), Corrupt::Duplicate));
                }
                if let Some(from) = from {
                    self.computer_mut(*from)?;
                }
                let new = DeviceRecord {
                    name: name.clone(),
                    key: key.clone(),
                    paired: at,
                    from: *from,
                };
                if paired_again {
                    self.devices.insert(*device, new);
                } else {
                    insert_new(&mut self.devices, *device, new, record)?;
                }
                ch.part(DaemonPart::Devices).record(record);
            }
            D::DeviceRevoked { device, learned } => {
                let record = Record::Device(*device);
                if e.by != Actor::Builder {
                    return Err((Some(record), Corrupt::BuildersOnly));
                }
                let held = self.devices.remove(device);
                let revocation = learned
                    .clone()
                    .or_else(|| held.map(|d| Revocation { key: d.key, at }))
                    .ok_or(unknown(record))?;
                self.devices
                    .retain(|id, d| d.key != revocation.key || d.since(*id) > revocation.at);
                self.revoked.insert(*device);
                self.revocations.insert(*device, revocation);
                ch.part(DaemonPart::Devices).record(record);
            }
            D::ComputerLinked {
                computer,
                name,
                key,
                gateway,
                fingerprint,
            } => {
                let record = Record::Computer(*computer);
                if e.by != Actor::Builder {
                    return Err((Some(record), Corrupt::BuildersOnly));
                }
                if self.computer_with_key(key).is_some() {
                    return Err((Some(record), Corrupt::Duplicate));
                }
                let new = ComputerRecord {
                    name: name.clone(),
                    key: key.clone(),
                    gateway: gateway.clone(),
                    fingerprint: fingerprint.clone(),
                    linked: at,
                };
                insert_new(&mut self.computers, *computer, new, record)?;
                ch.part(DaemonPart::Computers).record(record);
            }
            D::ComputerMoved { computer, gateway } => {
                self.computer_mut(*computer)?.gateway = gateway.clone();
                ch.part(DaemonPart::Computers)
                    .record(Record::Computer(*computer));
            }
            D::ComputerUnlinked { computer } => {
                let record = Record::Computer(*computer);
                self.computers.remove(computer).ok_or(unknown(record))?;
                self.devices.retain(|_, d| d.from != Some(*computer));
                ch.part(DaemonPart::Computers)
                    .part(DaemonPart::Devices)
                    .record(record);
            }
        }
        Ok(())
    }

    fn machine_may_join(&self, by: Actor, m: &Machine) -> Result<(), Fail> {
        let refused = |why| Err((Some(Record::Machine(m.id)), why));
        if !is_machine_name(&m.name) {
            return refused(Corrupt::MachineName(m.name.clone()));
        }
        if !m.reach.is_here() {
            if by != Actor::Builder {
                return refused(Corrupt::BuildersOnly);
            }
            if !m.harnesses.is_empty() || m.cap != 0 {
                return refused(Corrupt::MachineIsRemote);
            }
        }
        for known in self.machines.values() {
            if known.name.eq_ignore_ascii_case(&m.name) {
                return refused(Corrupt::MachineNameTaken(known.name.clone()));
            }
            if known.reach.shares_address_with(&m.reach) {
                return refused(Corrupt::MachineAddressTaken(known.name.clone()));
            }
        }
        Ok(())
    }

    fn computer_mut(&mut self, id: ComputerId) -> Result<&mut ComputerRecord, Fail> {
        self.computers
            .get_mut(&id)
            .ok_or(unknown(Record::Computer(id)))
    }

    fn machine_mut(&mut self, id: MachineId) -> Result<&mut Machine, Fail> {
        self.machines
            .get_mut(&id)
            .ok_or(unknown(Record::Machine(id)))
    }

    fn machine_here(&mut self, id: MachineId) -> Result<&mut Machine, Fail> {
        let m = self.machine_mut(id)?;
        if !m.reach.is_here() {
            return Err((Some(Record::Machine(id)), Corrupt::MachineIsRemote));
        }
        Ok(m)
    }

    fn remote_machine(&mut self, id: MachineId) -> Result<&mut Machine, Fail> {
        let m = self.machine_mut(id)?;
        if m.reach.is_here() {
            return Err((Some(Record::Machine(id)), Corrupt::MachineIsHere));
        }
        Ok(m)
    }

    fn unblock(&mut self, which: impl Fn(HarnessId, Blocked) -> bool, ch: &mut Ch) {
        let before = self.blocked.len();
        self.blocked.retain(|h, b| !which(*h, b.why));
        if self.blocked.len() != before {
            ch.part(DaemonPart::Harnesses);
        }
    }

    fn allowance_at(&self, account: &Account) -> Result<usize, usize> {
        self.allowances.binary_search_by(|a| a.account.cmp(account))
    }

    fn cool_off_at(&self, of: &HarnessModel) -> Result<usize, usize> {
        self.cool_offs.binary_search_by(|c| c.cool_off.of.cmp(of))
    }

    fn credential(
        &mut self,
        id: CredentialRef,
        ch: &mut Ch,
    ) -> Result<&mut CredentialRecord, Fail> {
        let record = Record::Credential(id);
        ch.part(DaemonPart::Credentials).record(record);
        self.credentials.get_mut(&id).ok_or(unknown(record))
    }

    pub fn seq(&self) -> Option<Seq> {
        self.seq
    }

    pub fn may_run_remotely(&self, op: &RemoteOperation) -> Result<(), &'static str> {
        let machine = self.machine(op.machine).ok_or("the machine was removed")?;
        if machine.reach != op.reach {
            return Err("the machine's address or host key is not the one this was asked for");
        }
        if machine.name != op.machine_name || machine.risk_floor != op.risk_floor {
            return Err("the machine's name or risk floor changed");
        }
        if machine.health == Some(MachineHealth::HostKeyChanged) {
            return Err("the machine's host key changed, and the builder has not confirmed it");
        }
        Ok(())
    }

    pub fn may_add(&self, machine: &Machine) -> Result<(), Corrupt> {
        self.machine_may_join(Actor::Builder, machine)
            .map_err(|(_, why)| why)
    }

    pub fn machines(&self) -> impl Iterator<Item = &Machine> {
        self.machines.values()
    }

    pub fn machine(&self, id: MachineId) -> Option<&Machine> {
        self.machines.get(&id)
    }

    pub fn here(&self) -> Option<&Machine> {
        self.machines.values().find(|m| m.reach.is_here())
    }

    pub fn machine_named(&self, name: &str) -> Option<&Machine> {
        self.machines
            .values()
            .find(|m| m.name.eq_ignore_ascii_case(name))
    }

    pub fn harnesses(&self) -> impl Iterator<Item = &Harness> {
        self.harnesses.values()
    }

    pub fn harness(&self, id: HarnessId) -> Option<&Harness> {
        self.harnesses.get(&id)
    }

    pub fn model_tier(
        &self,
        harness: HarnessId,
        model: &crate::harness::ModelName,
    ) -> Option<crate::harness::Tier> {
        self.harness(harness)?
            .models
            .iter()
            .find(|offer| offer.model == *model)
            .map(|offer| offer.tier)
    }

    pub fn cool_offs(&self) -> &[CoolOffRecord] {
        &self.cool_offs
    }

    pub fn cooling_off(&self, of: &HarnessModel) -> Option<&CoolOffRecord> {
        self.cool_off_at(of).ok().map(|i| &self.cool_offs[i])
    }

    pub fn blocked(&self) -> impl Iterator<Item = (HarnessId, &BlockedRecord)> {
        self.blocked.iter().map(|(h, b)| (*h, b))
    }

    pub fn is_blocked(&self, harness: HarnessId) -> Option<&BlockedRecord> {
        self.blocked.get(&harness)
    }

    pub fn allowances(&self) -> &[Allowance] {
        &self.allowances
    }

    pub fn backoff(&self, account: &Account) -> Option<Backoff> {
        self.allowance_at(account)
            .ok()
            .and_then(|i| self.allowances[i].backoff)
    }

    pub fn windows(&self, account: &Account) -> &[WindowRecord] {
        self.allowance_at(account)
            .map_or(&[], |i| &self.allowances[i].windows)
    }

    pub fn credentials(&self) -> impl Iterator<Item = &CredentialRecord> {
        self.credentials.values()
    }

    pub fn projects(&self) -> impl Iterator<Item = (ProjectId, &ProjectEntry)> {
        self.projects.iter().map(|(id, p)| (*id, p))
    }

    pub fn project(&self, id: ProjectId) -> Option<&ProjectEntry> {
        self.projects.get(&id)
    }

    pub fn settings(&self) -> &DaemonSettings {
        &self.settings
    }

    pub fn devices(&self) -> impl Iterator<Item = (DeviceId, &DeviceRecord)> {
        self.devices.iter().map(|(id, d)| (*id, d))
    }

    pub fn device(&self, id: DeviceId) -> Option<&DeviceRecord> {
        self.devices.get(&id)
    }

    pub fn device_with_key(&self, key: &Bytes) -> Option<DeviceId> {
        self.devices()
            .find(|(_, d)| d.key == *key)
            .map(|(id, _)| id)
    }

    pub fn revoked_devices(&self) -> &BTreeSet<DeviceId> {
        &self.revoked
    }

    pub fn revocations(&self) -> impl Iterator<Item = (DeviceId, &Revocation)> {
        self.revocations.iter().map(|(id, r)| (*id, r))
    }

    pub fn is_revoked(&self, device: DeviceId, key: &Bytes) -> bool {
        let before = |r: &Revocation| r.key == *key && device.made() <= r.at;
        self.revoked.contains(&device) || self.revocations.values().any(before)
    }

    pub fn computers(&self) -> impl Iterator<Item = (ComputerId, &ComputerRecord)> {
        self.computers.iter().map(|(id, c)| (*id, c))
    }

    pub fn computer(&self, id: ComputerId) -> Option<&ComputerRecord> {
        self.computers.get(&id)
    }

    pub fn computer_with_key(&self, key: &Bytes) -> Option<ComputerId> {
        self.computers()
            .find(|(_, c)| c.key == *key)
            .map(|(id, _)| id)
    }

    pub fn jobs(&self) -> impl Iterator<Item = &JobRecord<DaemonJob>> {
        self.jobs.values()
    }
}

fn insert_new<K: Ord, V>(
    map: &mut BTreeMap<K, V>,
    key: K,
    value: V,
    record: Record,
) -> Result<(), Fail> {
    if map.contains_key(&key) {
        return Err((Some(record), Corrupt::Duplicate));
    }
    map.insert(key, value);
    Ok(())
}
