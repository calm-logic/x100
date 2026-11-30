//! The fold of the daemon's log: what belongs to no project.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::records::JobRecord;
use super::{Changes, Corrupt, Fail, FoldError, Record, expected_after, on, unknown};
use crate::capacity::{Account, Backoff, UsageWindow};
use crate::credential::Credential;
use crate::event::{DaemonEvent, Envelope, Seq};
use crate::harness::{Blocked, CoolOff, Harness, HarnessModel, Machine};
use crate::id::{CredentialRef, HarnessId, JobId, MachineId, ProjectId};
use crate::job::{self, DaemonJob, JobEvent};
use crate::money::Percent;
use crate::settings::DaemonSettings;
use crate::time::Timestamp;

/// The parts of the interface the daemon's events change. Credentials are the Credentials part of
/// Settings, and projects are the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DaemonPart {
    Machines,
    Harnesses,
    Credentials,
    Projects,
    Settings,
    Jobs,
    /// The accounts' usage windows.
    Usage,
}

/// What is known of one usage window of an account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowRecord {
    pub window: UsageWindow,
    /// The scheduled reset cleared the hold since the last provider observation.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reset: bool,
    /// The limit had no provider reset time, so this hold ends after a local backoff.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub backoff: bool,
    /// When the harness last reported it, or the time of the limit message.
    pub heard: Timestamp,
    /// What the harness said when a turn stopped on it, until it resets.
    pub limit: Option<String>,
}

impl WindowRecord {
    /// When the window stops holding work back: its reset, or for a window whose harness gave no
    /// reset time, `fallback` after it was last heard, since nothing else would ever clear it.
    pub fn clears_at(&self, fallback: std::time::Duration) -> Timestamp {
        self.window.resets_at.unwrap_or(self.heard + fallback)
    }

    /// How full it is at `now`: empty once it has cleared, whether or not the job that records
    /// that has fired yet.
    pub fn used_at(&self, now: Timestamp, fallback: std::time::Duration) -> Percent {
        if self.clears_at(fallback) <= now {
            Percent::ZERO
        } else {
            self.window.used
        }
    }
}

/// An account's usage windows, ordered by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Allowance {
    pub account: Account,
    pub windows: Vec<WindowRecord>,
    /// The last limit with no reset given, until a turn completes on the account.
    pub backoff: Option<Backoff>,
}

/// A harness and model cooling off after a failure that looked like the provider's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoolOffRecord {
    pub cool_off: CoolOff,
    /// The job that ends it.
    pub ends: JobId,
}

/// A harness kept out of every project until the builder acts, and since when.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockedRecord {
    pub why: Blocked,
    pub since: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialRecord {
    /// The reference, the name and the scope. Never the value.
    pub credential: Credential,
    pub added: Timestamp,
    pub replaced: Option<Timestamp>,
}

/// A project on the daemon's list. Its own log holds the rest, the sidebar's live state included.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectEntry {
    pub added: Timestamp,
    /// Hidden from the sidebar's active list until unarchived.
    #[serde(default)]
    pub archived: bool,
}

/// Everything the daemon holds outside any project, folded from its log.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DaemonState {
    seq: Option<Seq>,
    machines: BTreeMap<MachineId, Machine>,
    harnesses: BTreeMap<HarnessId, Harness>,
    /// At most one per harness and model, ordered by it.
    cool_offs: Vec<CoolOffRecord>,
    blocked: BTreeMap<HarnessId, BlockedRecord>,
    /// One per account a harness has reported windows for, ordered by account.
    allowances: Vec<Allowance>,
    credentials: BTreeMap<CredentialRef, CredentialRecord>,
    projects: BTreeMap<ProjectId, ProjectEntry>,
    settings: DaemonSettings,
    jobs: BTreeMap<JobId, JobRecord<DaemonJob>>,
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

    /// Applies the next event of the daemon's log and says what it changed.
    pub fn apply(&mut self, e: &Envelope<DaemonEvent>) -> Result<Changes<DaemonPart>, FoldError> {
        let expected = expected_after(self.seq);
        if e.seq != expected {
            return Err(FoldError {
                seq: e.seq,
                record: None,
                cause: Corrupt::OutOfOrder { expected },
            });
        }
        let mut ch = Changes::new();
        self.event(e.at, &e.event, &mut ch)
            .map_err(|(record, cause)| FoldError {
                seq: e.seq,
                record,
                cause,
            })?;
        self.seq = Some(e.seq);
        Ok(ch)
    }

    fn event(&mut self, at: Timestamp, event: &DaemonEvent, ch: &mut Ch) -> Result<(), Fail> {
        use DaemonEvent as D;
        match event {
            D::MachineAdded(m) => {
                insert_new(&mut self.machines, m.id, m.clone(), Record::Machine(m.id))?;
                ch.part(DaemonPart::Machines).record(Record::Machine(m.id));
            }
            D::MachineCapSet { machine, cap } => {
                let record = Record::Machine(*machine);
                self.machines.get_mut(machine).ok_or(unknown(record))?.cap = *cap;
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
                let m = self.machines.get_mut(machine).ok_or(unknown(record))?;
                let previous = std::mem::replace(&mut m.harnesses, harnesses.clone());
                m.passed_over = passed_over.clone();
                ch.part(DaemonPart::Machines).record(record);
                // A different account appearing cannot repair this login or program.
                self.unblock(
                    |id, why| {
                        harnesses.contains(&id)
                            && !previous.contains(&id)
                            && why != Blocked::KeyRefused
                    },
                    ch,
                );
            }
            D::HarnessAdded(h) => {
                insert_new(&mut self.harnesses, h.id, h.clone(), Record::Harness(h.id))?;
                ch.part(DaemonPart::Harnesses).record(Record::Harness(h.id));
            }
            D::HarnessUpdated(h) => {
                let record = Record::Harness(h.id);
                let old = self.harnesses.get_mut(&h.id).ok_or(unknown(record))?;
                let auth_changed = old.credential != h.credential || old.login != h.login;
                *old = h.clone();
                ch.part(DaemonPart::Harnesses).record(record);
                if auth_changed {
                    self.unblock(|id, why| id == h.id && why != Blocked::ProgramMissing, ch);
                }
            }
            D::HarnessBlocked { harness, why } => {
                let record = Record::Harness(*harness);
                if !self.harnesses.contains_key(harness) {
                    return Err(unknown(record));
                }
                let since = self.blocked.get(harness).map_or(at, |b| b.since);
                self.blocked
                    .insert(*harness, BlockedRecord { why: *why, since });
                ch.part(DaemonPart::Harnesses).record(record);
            }
            D::HarnessUnblocked { harness } => {
                let record = Record::Harness(*harness);
                self.blocked.remove(harness).ok_or(unknown(record))?;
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
                // A later failure while cooling off restarts the cool-off.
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
                        reset: false,
                        backoff: backoff.is_some(),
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
                w.reset = true;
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
                self.credential_changed(c.reference, ch);
            }
            D::CredentialReplaced { credential } => {
                self.credential(*credential, ch)?.replaced = Some(at);
                self.credential_changed(*credential, ch);
            }
            D::CredentialScopeSet { credential, scope } => {
                self.credential(*credential, ch)?.credential.scope = scope.clone();
                self.credential_changed(*credential, ch);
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
        }
        Ok(())
    }

    fn credential_changed(&mut self, reference: CredentialRef, ch: &mut Ch) {
        let credential = &self.credentials[&reference].credential;
        let harnesses = &self.harnesses;
        let before = self.blocked.len();
        self.blocked.retain(|id, block| {
            let harness = &harnesses[id];
            let uses = match harness.credential {
                Some(bound) => bound == reference,
                None => {
                    harness.login.is_none()
                        && harness.kind.provider().is_some_and(|provider| {
                            credential
                                .scope
                                .hosts
                                .iter()
                                .any(|host| host.eq_ignore_ascii_case(provider.api_host()))
                        })
                }
            };
            !(uses && block.why == Blocked::KeyRefused)
        });
        if self.blocked.len() != before {
            ch.part(DaemonPart::Harnesses);
        }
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

    /// The last event applied, from which a client follows the log.
    pub fn seq(&self) -> Option<Seq> {
        self.seq
    }

    pub fn machines(&self) -> impl Iterator<Item = &Machine> {
        self.machines.values()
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

    /// The cool-offs in force.
    pub fn cool_offs(&self) -> &[CoolOffRecord] {
        &self.cool_offs
    }

    pub fn cooling_off(&self, of: &HarnessModel) -> Option<&CoolOffRecord> {
        self.cool_off_at(of).ok().map(|i| &self.cool_offs[i])
    }

    /// Harnesses kept out until the builder acts, and why.
    pub fn blocked(&self) -> impl Iterator<Item = (HarnessId, &BlockedRecord)> {
        self.blocked.iter().map(|(h, b)| (*h, b))
    }

    pub fn is_blocked(&self, harness: HarnessId) -> Option<&BlockedRecord> {
        self.blocked.get(&harness)
    }

    /// Every account's usage windows, as last reported.
    pub fn allowances(&self) -> &[Allowance] {
        &self.allowances
    }

    /// The backoff of `account`'s last limit with no reset given, until a turn completed on it.
    pub fn backoff(&self, account: &Account) -> Option<Backoff> {
        self.allowance_at(account)
            .ok()
            .and_then(|i| self.allowances[i].backoff)
    }

    /// The usage windows of `account`, none if its harness never reported any.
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
