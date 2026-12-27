mod access;
mod after_merge;
mod control;
mod conversations;
mod entities;
mod gate;
mod lineage;
pub(super) mod news;
mod remote;
mod review;
mod signals;
mod team;
mod tree;
mod waiting;
mod work;

pub use access::{Denial, GrantRecord, requested};
pub use control::StopRecord;
pub use news::{LeadWait, LeadWaitCame};
pub use review::{MergeStage, MergeView};
pub use tree::Rollup;
pub use waiting::{Act, Key, Stuck, Waiting, WaitingKind};

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use self::gate::GateIndex;
use self::lineage::LineageIndex;
use super::records::{
    ActionRecord, AgentRecord, ChatEntry, EvidenceEntry, FileRecord, JobRecord, LeaseRecord,
    MessageRecord, ReflectionRecord, RunRecord, SkillRecord, Spent, TaskRecord,
};
use super::{Changes, Corrupt, Fail, FoldError, Record, expected_after, on, unknown};
use crate::after_merge::AfterMergeRecord;
use crate::agent::AgentState;
use crate::codebase::{Branch, Codebase, CommitRecord};
use crate::environment::Environment;
use crate::event::{Envelope, ProjectEvent, Seq};
use crate::id::{
    ActionId, AgentId, BranchId, CodebaseId, EnvironmentId, EvidenceId, FileId, JobId, MessageId,
    RunId, TaskId,
};
use crate::job::ProjectJob;
use crate::money::{Money, Usage};
use crate::party::Actor;
use crate::project::{Identity, SettingChange, Settings};
use crate::review::MergeKey;
use crate::run::{Lease, RunEvent};
use crate::time::Timestamp;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectPart {
    Team,
    Specs,
    Tasks,
    Files,
    Budget,
    Log,
    Preview,
    Settings,
    Chat,
    HeldActions,
    Sidebar,
    Looks,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub identity: Identity,
    pub code_dir: Option<PathBuf>,
    pub lead: AgentId,
    pub created: Timestamp,
    pub settings: Settings,
    pub preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_command: Option<crate::process::PreviewCommand>,
    pub homebox: Option<crate::integration::HomeboxLink>,
    pub repository: Option<String>,
    #[serde(default)]
    pub paused: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumed: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_pick: Option<crate::message::ChatPick>,
    #[serde(default, skip_serializing_if = "AfterMergeRecord::is_default")]
    pub after_merge: AfterMergeRecord,
}

impl Project {
    pub fn name(&self) -> &str {
        &self.identity.name
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct ProjectState {
    pub(super) seq: Option<Seq>,
    pub(super) project: Option<Project>,
    pub(super) agents: BTreeMap<AgentId, AgentRecord>,
    pub(super) runs: BTreeMap<RunId, RunRecord>,
    pub(super) leases: BTreeMap<Lease, LeaseRecord>,
    pub(super) tasks: BTreeMap<TaskId, TaskRecord>,
    pub(super) messages: BTreeMap<MessageId, MessageRecord>,
    pub(super) chat: Vec<ChatEntry>,
    #[serde(default, skip_serializing_if = "conversations::Conversations::empty")]
    conversations: conversations::Conversations,
    pub(super) jobs: BTreeMap<JobId, JobRecord<ProjectJob>>,
    pub(super) actions: BTreeMap<ActionId, ActionRecord>,
    pub(super) files: BTreeMap<FileId, FileRecord>,
    pub(super) skills: Vec<SkillRecord>,
    pub(super) spent: Money,
    pub(super) usage: Usage,
    #[serde(default)]
    pub(super) signals: Vec<crate::signal::Signal>,
    #[serde(default)]
    pub(super) reflections: Vec<ReflectionRecord>,
    #[serde(default, with = "pairs")]
    pub(super) stops: BTreeMap<crate::control::StopTarget, StopRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) budget_spent: Option<Timestamp>,
    #[serde(default)]
    pub(super) room_wait_since: BTreeMap<AgentId, Timestamp>,
    #[serde(default)]
    pub(super) lead_turn: news::LeadTurn,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    narration: BTreeMap<Seq, bool>,
    #[serde(default)]
    pub(super) reminded: std::collections::BTreeSet<MessageId>,
    #[serde(default)]
    pub(super) room_wait_overdue: BTreeMap<AgentId, Timestamp>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) stuck_told: BTreeMap<AgentId, crate::stuck::StuckTold>,
    #[serde(default)]
    pub(super) failures_in_row: BTreeMap<AgentId, waiting::FailureRun>,
    #[serde(default)]
    pub(super) access: access::AccessIndex,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) codebases: BTreeMap<CodebaseId, Codebase>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) branches: BTreeMap<BranchId, Branch>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) commits: Vec<CommitRecord>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) environments: BTreeMap<EnvironmentId, Environment>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub(super) reconciled_http: BTreeSet<ActionId>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) remote_results: BTreeMap<ActionId, crate::environment::remote::RemoteResult>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) evidences: BTreeMap<EvidenceId, EvidenceEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) long_pauses: Vec<Timestamp>,
    #[serde(skip)]
    pub(super) gate: GateIndex,
    #[serde(skip)]
    pub(super) lineage: LineageIndex,
}

impl Serialize for ProjectState {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ProjectState::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for ProjectState {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut state = ProjectState::deserialize(deserializer)?;
        state.gate = GateIndex::of(&state.actions, &state.tasks);
        state.lineage = LineageIndex::of(&state.runs);
        Ok(state)
    }
}

type Ch = Changes<ProjectPart>;

mod pairs {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<K: Serialize, V: Serialize, S: Serializer>(
        map: &BTreeMap<K, V>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        s.collect_seq(map.iter())
    }

    pub fn deserialize<'de, K, V, D>(d: D) -> Result<BTreeMap<K, V>, D::Error>
    where
        K: Deserialize<'de> + Ord,
        V: Deserialize<'de>,
        D: Deserializer<'de>,
    {
        Ok(Vec::<(K, V)>::deserialize(d)?.into_iter().collect())
    }
}

#[derive(Clone, Copy)]
pub(super) struct Stamp {
    pub(super) seq: Seq,
    pub(super) at: Timestamp,
    pub(super) by: Actor,
}

impl AgentRecord {
    fn new(id: AgentId, name: &str, joined: Timestamp) -> Self {
        Self {
            id,
            name: name.to_owned(),
            joined,
            state: AgentState::INITIAL,
            pick: None,
            inbox: Default::default(),
            items: BTreeMap::new(),
            waits: BTreeMap::new(),
            open_tasks: Vec::new(),
            leases: Vec::new(),
            skills: Vec::new(),
            processes: BTreeMap::new(),
            build_output: None,
            spent: Spent::default(),
        }
    }
}

impl ProjectState {
    pub fn fold<'a>(
        log: impl IntoIterator<Item = &'a Envelope<ProjectEvent>>,
    ) -> Result<Self, FoldError> {
        let mut state = Self::default();
        for e in log {
            state.apply(e)?;
        }
        Ok(state)
    }

    fn admit(&self, e: &Envelope<ProjectEvent>) -> Result<(), FoldError> {
        let refuse = |cause| {
            Err(FoldError {
                seq: e.seq,
                record: None,
                cause: Box::new(cause),
            })
        };
        let Some(project) = &self.project else {
            return Ok(());
        };
        if let ProjectEvent::Action { action, event } = &e.event
            && let Err(why) = self.admit_remote(*action, event)
        {
            return refuse(Corrupt::RemoteRun(why));
        }
        match &e.event {
            ProjectEvent::Action {
                action,
                event: crate::action::ActionEvent::Allowed | crate::action::ActionEvent::Approved,
            } => {
                if let Some(record) = self.action(*action)
                    && let crate::action::Request::EnvironmentHttp(op) = &record.action.request
                    && let Err(why) = self.check_environment_http(op, e.at)
                {
                    return refuse(Corrupt::EnvironmentHttpAuthority(why));
                }
            }
            ProjectEvent::Run {
                run,
                event: RunEvent::LeaseGranted { generation, grant },
            } => {
                let range = project.settings.effort;
                if let Some(agent) = self.runs.get(run).map(|r| r.run.agent) {
                    let picked = project.chat_pick.as_ref().is_some_and(|c| {
                        let project_lead = project.lead == agent;
                        let held = match grant.chosen {
                            crate::run::Chosen::Pick => project_lead,
                            crate::run::Chosen::Fixed => c.fix_subagents,
                            _ => false,
                        };
                        (project_lead && c.effort == Some(grant.effort))
                            || (held && c.model.as_ref() == Some(&grant.model))
                    });
                    if !range.contains(grant.effort) && !picked {
                        return Err(FoldError {
                            seq: e.seq,
                            record: Some(Record::Lease(Lease {
                                run: *run,
                                generation: *generation,
                            })),
                            cause: Box::new(Corrupt::OutOfRange {
                                effort: grant.effort,
                                range,
                            }),
                        });
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn apply(&mut self, e: &Envelope<ProjectEvent>) -> Result<Changes<ProjectPart>, FoldError> {
        let expected = expected_after(self.seq);
        if e.seq != expected {
            return Err(FoldError {
                seq: e.seq,
                record: None,
                cause: Box::new(Corrupt::OutOfOrder { expected }),
            });
        }
        self.admit(e)?;
        let mut ch = Changes::new();
        ch.part(ProjectPart::Log);
        let stamp = Stamp {
            seq: e.seq,
            at: e.at,
            by: e.by,
        };
        self.event(stamp, &e.event, &mut ch)
            .map_err(|(record, cause)| FoldError {
                seq: e.seq,
                record,
                cause: Box::new(cause),
            })?;
        if matches!(
            e.event,
            ProjectEvent::Task { .. } | ProjectEvent::Agent { .. }
        ) {
            self.close_runs(e.at, &mut ch);
        }
        self.signals_of(stamp, &e.event, &mut ch);
        self.seq = Some(e.seq);
        Ok(ch)
    }

    fn event(&mut self, s: Stamp, event: &ProjectEvent, ch: &mut Ch) -> Result<(), Fail> {
        use ProjectEvent as P;
        if self.project.is_none() && !matches!(event, P::Created { .. }) {
            return Err((None, Corrupt::NotCreated));
        }
        match event {
            P::Created {
                name,
                lead,
                settings,
            } => self.create(s.at, name, *lead, settings, ch),
            P::CodeDirSet { dir } => self.code_dir_set(dir, ch),
            P::Opened(_) => Ok(()),
            P::ConversationEdited { root, edit } => {
                self.conversations.edit(*root, edit);
                ch.part(ProjectPart::Chat);
                Ok(())
            }
            P::Renamed(identity) => self.identify(identity, ch),
            P::SettingChanged(
                SettingChange::Effort(_)
                | SettingChange::MergeReview(_)
                | SettingChange::AgentsReview(_)
                | SettingChange::Check(_)
                | SettingChange::Sandbox(_)
                | SettingChange::AfterMerge(_)
                | SettingChange::Pipeline(_)
                | SettingChange::Specs(_)
                | SettingChange::SpecDir(_)
                | SettingChange::MaxDelegationDepth(_)
                | SettingChange::MaxOpenChildren(_)
                | SettingChange::CodeMode(_),
            ) if s.by != Actor::Builder => Err((None, Corrupt::BuildersOnly)),
            P::AfterMergeStarted(_) | P::AfterMergeFinished { .. } if s.by != Actor::Daemon => {
                Err((None, Corrupt::DaemonsOnly))
            }
            P::AfterMergeStarted(start) => self.after_merge_started(s.at, start, ch),
            P::AfterMergeFinished {
                commit, outcome, ..
            } => self.after_merge_finished(s.at, commit, outcome, ch),
            P::SettingChanged(change) => self.setting(change, ch),
            P::PreviewSet { url } => {
                self.project_mut()?.preview = Some(url.clone());
                self.sync_local_preview(url);
                ch.part(ProjectPart::Preview);
                Ok(())
            }
            P::AgentAdded(a) => self.agent_added(s, a, ch),
            P::Agent { agent, event: e } => self.agent_event(s, *agent, e, ch),
            P::RunOpened(r) => self.run_opened(s, r, ch),
            P::Run { run, event } => self.run_event(s, *run, event, ch),
            P::Lease { lease, event } => self.lease_event(s, *lease, event, ch),
            P::ProcessStarted(p) => self.process_started(s, p, ch),
            P::PortExposed {
                agent,
                name,
                exposed,
            } => self.port_exposed(*agent, name, *exposed, ch),
            P::ProcessStopped { agent, name, .. } => self.process_stopped(agent, name, ch),
            P::BranchRefreshed { agent, .. } => self.agent_mut(*agent).map(|_| ()),
            P::BuildOutputMeasured { agent, output } => {
                self.agent_mut(*agent)?.build_output = Some(output.clone());
                ch.part(ProjectPart::Team).record(Record::Agent(*agent));
                Ok(())
            }
            P::BuildOutputRemoved { agent, path, .. } => {
                let a = self.agent_mut(*agent)?;
                if let Some(output) = &mut a.build_output {
                    output.dirs.retain(|d| &d.path != path);
                }
                ch.part(ProjectPart::Team).record(Record::Agent(*agent));
                Ok(())
            }
            P::BuildOutputKept { agent, .. } => self.agent_mut(*agent).map(|_| ()),
            P::OneOffCalled(_) | P::CredentialUsed(_) => Ok(()),
            P::Charged(c) => self.charged(c, ch),
            P::BudgetSpent => {
                ch.part(ProjectPart::Budget);
                Ok(())
            }
            P::BuilderNotice { agent, item, what } => {
                let record = Record::Agent(*agent);
                if s.by != Actor::Builder {
                    return Err((
                        Some(record),
                        Corrupt::InvalidBuilderEdit(
                            "only the builder may post edit notices".into(),
                        ),
                    ));
                }
                let rec = self.agent_mut(*agent)?;
                rec.inbox.notify(*item, s.seq).map_err(on(record))?;
                rec.items.insert(*item, what.clone());
                ch.part(ProjectPart::Team).record(record);
                Ok(())
            }
            P::BuilderTaskEdited {
                task,
                request_id,
                fields,
            } => {
                let record = Record::Task(*task);
                let invalid = |why: &str| (Some(record), Corrupt::InvalidBuilderEdit(why.into()));
                if s.by != Actor::Builder {
                    return Err(invalid("only the builder edits issue fields"));
                }
                let old = self.tasks.get(task).ok_or(unknown(record))?;
                if fields.assignee.is_some()
                    && (old.state.assignment().is_some() && !old.state.is_finished()
                        || matches!(old.state, crate::task::TaskState::PersonDone { .. })
                            && fields.assignee
                                == Some(crate::builder_edit::PersonAssignment::Unassigned))
                {
                    return Err(invalid(
                        "cannot change assignment while held by an agent or remove it from completed person work",
                    ));
                }
                if request_id.is_some()
                    && (old.builder_request_id.is_some()
                        || self
                            .tasks
                            .values()
                            .any(|r| r.builder_request_id.as_ref() == request_id.as_ref()))
                {
                    return Err(invalid("duplicate builder request id"));
                }
                if let Some(parent) = fields.parent {
                    let mut ancestor = parent;
                    while let Some(id) = ancestor {
                        if id == *task {
                            return Err(invalid("the parent would create a cycle"));
                        }
                        ancestor = self
                            .tasks
                            .get(&id)
                            .ok_or(unknown(Record::Task(id)))?
                            .task
                            .parent;
                    }
                    if old.task.parent != parent {
                        if let Some(previous) = old.task.parent {
                            self.tasks
                                .get_mut(&previous)
                                .ok_or(unknown(Record::Task(previous)))?
                                .children
                                .retain(|id| id != task);
                            ch.record(Record::Task(previous));
                        }
                        if let Some(parent) = parent {
                            self.tasks
                                .get_mut(&parent)
                                .ok_or(unknown(Record::Task(parent)))?
                                .children
                                .push(*task);
                            ch.record(Record::Task(parent));
                        }
                    }
                }
                let rec = self.tasks.get_mut(task).ok_or(unknown(record))?;
                if let Some(id) = request_id {
                    rec.builder_request_id = Some(id.clone());
                }
                if let Some(title) = &fields.title {
                    rec.task.title.clone_from(title);
                }
                if let Some(ask) = &fields.ask {
                    rec.task.ask.clone_from(ask);
                }
                if let Some(parent) = fields.parent {
                    rec.task.parent = parent;
                }
                if let Some(milestone) = &fields.milestone {
                    rec.milestone.clone_from(milestone);
                }
                if let Some(person) = fields.assignee {
                    rec.assigned_to_builder =
                        person == crate::builder_edit::PersonAssignment::Builder;
                }
                rec.revision = s.seq.0;
                ch.part(ProjectPart::Tasks).record(record);
                Ok(())
            }
            P::TaskOpened { task, opening } => self.task_opened(s, task, opening, ch),
            P::Task { task, event } => {
                self.task_event(s, *task, event, ch)?;
                if let crate::task::TaskEvent::Merged { commit } = event {
                    self.merged(s.at, *task, commit);
                }
                Ok(())
            }
            P::Commented(c) => self.commented(s, c, ch),
            P::MergePrepared { run, task, commit } => self.merge_prepared(
                s,
                MergeKey {
                    run: *run,
                    task: *task,
                },
                commit,
                ch,
            ),
            P::Checked(run) => self.checked(s, run, ch),
            P::MergeApproved {
                run,
                task,
                approval,
            } => self.merge_approved(
                MergeKey {
                    run: *run,
                    task: *task,
                },
                approval,
                ch,
            ),
            P::MergeRemade(r) => self.merge_remade(s, r, ch),
            P::MessageSent(m) => self.message_sent(s, m, ch),
            P::ChatPickSet(_) | P::AgentPickSet { .. } if s.by != Actor::Builder => {
                Err((None, Corrupt::BuildersOnly))
            }
            P::AgentPickSet { agent, pick } => {
                let record = Record::Agent(*agent);
                if self.is_lead(*agent) || pick.as_ref().is_some_and(|p| p.fix_subagents) {
                    return Err((
                        Some(record),
                        Corrupt::InvalidBuilderEdit(
                            "Only the project chat can change the lead's pick or fix subagents."
                                .into(),
                        ),
                    ));
                }
                self.live_agent(*agent)?;
                self.agent_mut(*agent)?.pick = pick.clone().and_then(|p| p.normalized());
                ch.part(ProjectPart::Team).record(record);
                Ok(())
            }
            P::ChatPickSet(pick) => {
                self.project_mut()?.chat_pick = pick.clone().and_then(|p| p.normalized());
                ch.part(ProjectPart::Settings);
                ch.part(ProjectPart::Chat);
                Ok(())
            }
            P::JobScheduled(j) => self.job_scheduled(s, j, ch),
            P::Job { job, event } => self.job_event(job, event, ch),
            P::ActionProposed(a) => self.action_proposed(s, a, ch),
            P::Action { action, event } => self.action_event(s.at, *action, event, ch),
            P::RoutineEgress(r) => self.routine_egress(s, r, ch),
            P::FileAdded(f) => self.file_added(s, f, ch),
            P::FileRemoved { file } => self.file_removed(file, ch),
            P::SkillLoaded {
                agent,
                skill,
                origin,
                version,
                revision,
            } => self.skill_loaded(agent, skill, *origin, *version, revision.as_ref(), ch),
            P::SkillCommitted {
                scope,
                skill,
                version,
                commit,
            } => self.skill_committed(*scope, skill, *version, commit, ch),
            P::ReflectionStarted(r) => self.reflection_started(s, r, ch),
            P::Paused => self.paused(s, ch),
            P::Resumed => self.resumed(s, ch),
            P::Stopped(stop) => self.stopped(s, stop, ch),
            P::StartedAgain { target } => self.started_again(*target, ch),
            P::AccessGranted(grant) => self.access_granted(s, grant, ch),
            P::AccessRevoked { path } => self.access_revoked(s, path, ch),
            P::CodebaseAdded(c) => self.codebase_added(c, ch),
            P::CodebaseRemoved { codebase } => self.codebase_removed(*codebase, ch),
            P::BranchCreated(b) => self.branch_created(b, ch),
            P::BranchUpdated {
                branch,
                head,
                status,
            } => self.branch_updated(*branch, head, *status, ch),
            P::CommitRecorded(c) => self.commit_recorded(c, ch),
            P::EnvironmentAdded(env) => self.environment_added(s, env, ch),
            P::EnvironmentUpdated(env) => self.environment_updated(s, env, ch),
            P::EnvironmentRemoved { environment } => self.environment_removed(s, *environment, ch),
            P::EnvironmentHttpConfigured {
                environment,
                capability,
            } => self.configure_http(s, *environment, capability.as_deref(), ch),
            P::EnvironmentHttpReconciled { operation } => self.reconcile_http(s, *operation, ch),
            P::RemoteRunEnded { action, result } => self.remote_ended(s, *action, result, ch),
            P::EvidenceRecorded(item) => self.evidence_item_recorded(s, item, ch),
            P::EvidenceRemoved { evidence } => self.evidence_item_removed(*evidence, ch),
        }?;
        match event {
            P::Action { action, event } => self.access_decided(s, *action, event),
            P::MessageSent(m) => self.access_named(m),
            _ => {}
        }
        if matches!(
            event,
            P::Charged(_)
                | P::BudgetSpent
                | P::SettingChanged(_)
                | P::AgentAdded(_)
                | P::Agent { .. }
        ) {
            self.note_waiting(s.at, ch);
        }
        self.waiting_after(s.at, event);
        if let P::Agent {
            event:
                crate::agent::AgentEvent::Delivered {
                    what: crate::inbox::InboxItem::Unanswered { messages, .. },
                    ..
                },
            ..
        } = event
        {
            self.reminded.extend(messages.iter().copied());
        }
        Ok(())
    }

    fn create(
        &mut self,
        at: Timestamp,
        name: &str,
        lead: AgentId,
        settings: &Settings,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        if self.project.is_some() {
            return Err((None, Corrupt::AlreadyCreated));
        }
        self.project = Some(Project {
            identity: Identity {
                name: name.to_owned(),
                intent: String::new(),
            },
            code_dir: None,
            lead,
            created: at,
            settings: settings.clone(),
            preview: None,
            preview_command: None,
            homebox: None,
            repository: None,
            paused: None,
            resumed: None,
            chat_pick: None,
            after_merge: AfterMergeRecord::default(),
        });
        self.agents
            .insert(lead, AgentRecord::new(lead, crate::agent::LEAD_NAME, at));
        self.ensure_local_environment();
        for part in [
            ProjectPart::Team,
            ProjectPart::Budget,
            ProjectPart::Settings,
            ProjectPart::Chat,
            ProjectPart::Sidebar,
        ] {
            ch.part(part);
        }
        ch.record(Record::Agent(lead));
        Ok(())
    }

    fn code_dir_set(&mut self, dir: &Path, ch: &mut Ch) -> Result<(), Fail> {
        let project = self.project_mut()?;
        if project.code_dir.is_some() {
            return Err((None, Corrupt::CodeDirAlreadySet));
        }
        project.code_dir = Some(dir.to_owned());
        self.sync_primary_codebase(dir);
        ch.part(ProjectPart::Settings).part(ProjectPart::Files);
        Ok(())
    }

    fn identify(&mut self, identity: &Identity, ch: &mut Ch) -> Result<(), Fail> {
        let project = self.project_mut()?;
        project.identity = identity.clone();
        for part in [
            ProjectPart::Settings,
            ProjectPart::Chat,
            ProjectPart::Sidebar,
        ] {
            ch.part(part);
        }
        Ok(())
    }

    fn setting(&mut self, change: &SettingChange, ch: &mut Ch) -> Result<(), Fail> {
        let project = self.project_mut()?;
        let mut settings = project.settings.clone();
        match change {
            SettingChange::AskMeAbout(level) => settings.ask_me_about = *level,
            SettingChange::Budget(total) => settings.budget = *total,
            SettingChange::Allow { harness, allowed } => {
                if *allowed {
                    settings.allowed.insert(*harness);
                } else {
                    settings.allowed.remove(harness);
                }
            }
            SettingChange::Homebox(link) => {
                project.homebox = link.clone();
            }
            SettingChange::Repository(full_name) => {
                project.repository = Some(full_name.clone());
            }
            SettingChange::RemoteRepo(on) => settings.remote_repo = *on,
            SettingChange::ReflectAfterAccepted(on) => settings.reflection.after_accepted = *on,
            SettingChange::ReflectEvery(every) => settings.reflection.every = *every,
            SettingChange::Effort(range) => settings.effort = *range,
            SettingChange::MergeReview(review) => settings.review.merges = *review,
            SettingChange::AgentsReview(agents) => settings.review.agents = *agents,
            SettingChange::Check(check) => settings.review.check = check.clone(),
            SettingChange::Sandbox(setup) => settings.sandbox = setup.clone(),
            SettingChange::AfterMerge(command) => {
                if command.is_none() {
                    project.after_merge.failing = None;
                }
                settings.after_merge = command.clone();
            }
            SettingChange::Pipeline(stages) => settings.pipeline = stages.clone(),
            SettingChange::Specs(on) => settings.specs = *on,
            SettingChange::SpecDir(dir) => settings.spec_dir = dir.clone(),
            SettingChange::MaxDelegationDepth(depth) => settings.max_delegation_depth = *depth,
            SettingChange::MaxOpenChildren(open) => settings.max_open_children = *open,
            SettingChange::CodeMode(on) => settings.code_mode = *on,
        }
        project.settings = settings;
        if let SettingChange::Homebox(link) = change {
            self.sync_homebox_environment(link.as_ref());
        }
        if let SettingChange::Repository(full_name) = change
            && let Some(primary) = self.codebases.get_mut(&CodebaseId::primary())
        {
            primary.repository = Some(full_name.clone());
        }
        ch.part(ProjectPart::Settings);
        if matches!(change, SettingChange::Budget(_)) {
            ch.part(ProjectPart::Budget);
        }
        if matches!(change, SettingChange::Specs(_) | SettingChange::SpecDir(_)) {
            ch.part(ProjectPart::Specs);
        }
        Ok(())
    }

    pub(super) fn project_mut(&mut self) -> Result<&mut Project, Fail> {
        self.project.as_mut().ok_or((None, Corrupt::NotCreated))
    }

    pub(super) fn agent_mut(&mut self, id: AgentId) -> Result<&mut AgentRecord, Fail> {
        self.agents.get_mut(&id).ok_or(unknown(Record::Agent(id)))
    }
}
