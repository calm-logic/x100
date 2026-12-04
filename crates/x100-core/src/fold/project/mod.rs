//! The fold of one project's log into what its tabs and views show.

mod access;
mod after_merge;
mod control;
mod entities;
mod gate;
mod history;
mod rating;
mod review;
mod rounds;
mod signals;
mod team;
mod trail;
mod tree;
mod waiting;
mod work;

pub use access::{Denial, GrantRecord, requested};
pub use control::StopRecord;
pub use history::{CannotRevert, ChangedBy, TeamChangeRecord};
pub use rating::FirstMessage;
pub use review::{MergeStage, MergeView};
pub use tree::Rollup;
pub use waiting::{Act, Key, Stuck, Waiting, WaitingKind};

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use self::gate::GateIndex;
pub use self::rounds::{CurvePoint, ObjectiveRecord, RoundRecord};
use self::trail::Trail;
use super::records::{
    ActionRecord, AgentRecord, ChatEntry, DriverRecord, EvidenceEntry, FileRecord, JobRecord,
    MessageRecord, ReflectionRecord, SkillRecord, SpecDocRecord, SpecItemRecord, SpecRecord, Spent,
    TaskRecord, TrialRecord,
};
use super::{Changes, Corrupt, Fail, FoldError, Record, expected_after, on, unknown};
use crate::after_merge::AfterMergeRecord;
use crate::agent::AgentState;
use crate::appearance::Appearance;
use crate::codebase::{Branch, Codebase, CommitRecord};
use crate::effort::EffortRange;
use crate::environment::Environment;
use crate::event::{Envelope, ProjectEvent, Seq};
use crate::id::{
    ActionId, AgentId, BranchId, CodebaseId, DriverId, EnvironmentId, EvidenceId, FileId, JobId,
    MessageId, SpecDocId, SpecId, TaskId, TrialId,
};
use crate::job::ProjectJob;
use crate::ledger::{Budgets, Spend};
use crate::money::Usage;
use crate::objective::RoundNo;
use crate::party::Actor;
use crate::project::{Identity, SettingChange, Settings};
use crate::spec::SpecKind;
use crate::team::{Team, TeamOp, TeamStep};
use crate::time::Timestamp;

/// The parts of a project's interface an event can change: the main panel's tabs, and the chat,
/// the held actions and the project's line in the sidebar. An agent's view is part of Team.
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
    /// An agent's look changed: everything that draws its face, in any tab.
    Looks,
}

/// The project itself, once its log has created it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    /// Its name and intent, from the moment the CEO sets it up. `None` while it is not set up.
    pub identity: Option<Identity>,
    /// Where its repository is. `None` until it is set up, unless it started on an existing
    /// folder.
    pub code_dir: Option<PathBuf>,
    pub ceo: AgentId,
    pub created: Timestamp,
    pub settings: Settings,
    /// When the project was initialized, by `initialize_project`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initialized: Option<Timestamp>,
    /// Whether the project was opened on a folder that held something, whose specifications must
    /// be written before it is initialized. A project on an empty folder is a new one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub imported: bool,
    /// The address of the development build, from `set_preview`.
    pub preview: Option<String>,
    /// How to start the project's preview server when none is running. Derived from exposed
    /// processes so the Preview tab can restart the server after a daemon restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_command: Option<crate::process::PreviewCommand>,
    /// The tree, each agent's effort range and each lead's budget.
    pub team: Team,
    /// The Homebox project it deploys to, once linked.
    pub homebox: Option<crate::integration::HomeboxLink>,
    /// The repository on GitHub its main branch is pushed to, once x100 published it.
    pub repository: Option<String>,
    /// The objective the builder set, scored at the end of each round.
    #[serde(default)]
    pub objective: Option<ObjectiveRecord>,
    /// Since when the builder has had it paused, while it is.
    #[serde(default)]
    pub paused: Option<Timestamp>,
    /// The model and effort the builder picked in the chat for the chief, until set back to
    /// Auto, which is `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_pick: Option<crate::message::ChatPick>,
    /// What x100 merged into main last, and the after-merge command's runs.
    #[serde(default, skip_serializing_if = "AfterMergeRecord::is_default")]
    pub after_merge: AfterMergeRecord,
}

impl Project {
    /// The name the CEO gave it, once it is set up.
    pub fn name(&self) -> Option<&str> {
        self.identity.as_ref().map(|i| i.name.as_str())
    }

    pub fn is_set_up(&self) -> bool {
        self.identity.is_some()
    }

    /// Whether a lead or a worker may join the team. A log from before initialization existed
    /// reads as not initialized, though the team it folds to stands as it is.
    pub fn is_initialized(&self) -> bool {
        self.initialized.is_some()
    }
}

/// Everything every tab and view of one project draws, folded from its log.
// `remote = "Self"` makes the derives inherent functions, so the trait impls below can rebuild
// the gate's index after reading a snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct ProjectState {
    pub(super) seq: Option<Seq>,
    pub(super) project: Option<Project>,
    pub(super) agents: BTreeMap<AgentId, AgentRecord>,
    pub(super) drivers: BTreeMap<DriverId, DriverRecord>,
    pub(super) tasks: BTreeMap<TaskId, TaskRecord>,
    pub(super) messages: BTreeMap<MessageId, MessageRecord>,
    pub(super) chat: Vec<ChatEntry>,
    pub(super) jobs: BTreeMap<JobId, JobRecord<ProjectJob>>,
    pub(super) actions: BTreeMap<ActionId, ActionRecord>,
    pub(super) specs: BTreeMap<SpecKind, SpecRecord>,
    pub(super) files: BTreeMap<FileId, FileRecord>,
    pub(super) trials: BTreeMap<TrialId, TrialRecord>,
    pub(super) skills: Vec<SkillRecord>,
    pub(super) spend: Spend,
    pub(super) usage: Usage,
    #[serde(default)]
    pub(super) rounds: BTreeMap<RoundNo, RoundRecord>,
    /// Every signal the log makes, in the order of the events that made them.
    #[serde(default)]
    pub(super) signals: Vec<crate::signal::Signal>,
    #[serde(default)]
    pub(super) reflections: Vec<ReflectionRecord>,
    #[serde(default)]
    pub(super) first_message: FirstMessage,
    /// The rating in force: the latest the chief had.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) rating: Option<rating::InForce>,
    /// A new task of the builder's whose rating the chief's next turn on it waits for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) task_due: Option<TaskId>,
    /// Every task the builder gave the chief, a reflection's aside, so a task started again is not
    /// new.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub(super) builder_tasks: BTreeSet<TaskId>,
    #[serde(default)]
    pub(super) chief_range_set: bool,
    /// The builder's stops in force, by what each named.
    #[serde(default, with = "pairs")]
    pub(super) stops: BTreeMap<crate::control::StopTarget, StopRecord>,
    /// Since when each budget that stops turns has stopped them.
    #[serde(default, with = "pairs")]
    pub(super) budgets_reached: BTreeMap<crate::ledger::BudgetReached, Timestamp>,
    /// Since when each agent waiting for a driver has waited.
    #[serde(default)]
    pub(super) driver_wait_since: BTreeMap<AgentId, Timestamp>,
    /// The builder's messages the daemon has reminded the chief of, as unanswered.
    #[serde(default)]
    pub(super) reminded: std::collections::BTreeSet<MessageId>,
    /// Agents that have waited too long for a driver, and since when they have, until their wait
    /// ends: its deadline fired, or the watchdog told their manager of it.
    #[serde(default)]
    pub(super) driver_wait_overdue: BTreeMap<AgentId, Timestamp>,
    /// The last nudge about stuck work each manager was given: when, and what it named.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) stuck_told: BTreeMap<AgentId, crate::stuck::StuckTold>,
    /// How many times running each agent's drivers failed since its last turn ended, the last
    /// failure and when, and whether anything new has reached it since.
    #[serde(default)]
    pub(super) failures_in_row: BTreeMap<AgentId, waiting::FailureRun>,
    /// Every change to the team after the chief was created, oldest first.
    #[serde(default)]
    pub(super) team_history: Vec<history::TeamChangeRecord>,
    /// The paths the builder gave the project's agents, and the requests denied.
    #[serde(default)]
    pub(super) access: access::AccessIndex,
    /// First-class specification documents (0..* per project).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) spec_docs: BTreeMap<SpecDocId, SpecDocRecord>,
    /// First-class specification items inside specification documents.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) spec_items: BTreeMap<SpecId, SpecItemRecord>,
    /// Explicit removals also block Markdown from silently recreating an item under its code.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) removed_specs: BTreeMap<SpecId, (SpecDocId, Option<String>)>,
    /// First-class git codebases (0..* per project).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) codebases: BTreeMap<CodebaseId, Codebase>,
    /// First-class per-task git branches.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) branches: BTreeMap<BranchId, Branch>,
    /// First-class commit records.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) commits: Vec<CommitRecord>,
    /// First-class execution and deployment environments (local and Homebox remote).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) environments: BTreeMap<EnvironmentId, Environment>,
    /// First-class evidence items linked to tasks and environments.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) evidences: BTreeMap<EvidenceId, EvidenceEntry>,
    /// Not on the wire, so the protocol's snapshot is unchanged.
    #[serde(skip)]
    pub(super) gate: GateIndex,
    /// What the gate did about each driver's actions, for threads. Not on the wire either.
    #[serde(skip)]
    pub(super) trail: Trail,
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
        Ok(state)
    }
}

type Ch = Changes<ProjectPart>;

/// A map whose keys are not strings, as JSON's objects need, written as a list of pairs.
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

/// Where an event sits in its log and when it happened.
#[derive(Clone, Copy)]
pub(super) struct Stamp {
    pub(super) seq: Seq,
    pub(super) at: Timestamp,
    pub(super) by: Actor,
}

impl AgentRecord {
    fn new(
        id: AgentId,
        role: &str,
        charter: &str,
        joined: Timestamp,
        appearance: Appearance,
    ) -> Self {
        Self {
            id,
            role: role.to_owned(),
            charter: charter.to_owned(),
            joined,
            appearance,
            state: AgentState::INITIAL,
            inbox: Default::default(),
            items: BTreeMap::new(),
            waits: BTreeMap::new(),
            open_tasks: Vec::new(),
            queued: Vec::new(),
            drivers: Vec::new(),
            memories: BTreeMap::new(),
            scratchpad: Default::default(),
            skills: Vec::new(),
            processes: BTreeMap::new(),
            build_output: None,
            spent: Spent::default(),
            max_concurrency: 1,
        }
    }
}

impl ProjectState {
    /// Folds a whole log.
    pub fn fold<'a>(
        log: impl IntoIterator<Item = &'a Envelope<ProjectEvent>>,
    ) -> Result<Self, FoldError> {
        let mut state = Self::default();
        for e in log {
            state.apply(e)?;
        }
        Ok(state)
    }

    /// Whether `e` may be appended next: the rules a new event is held to that a stored log is
    /// not. A log written before a rule existed may break it, and still folds, so the rule is
    /// checked here, before the event is written, and never by [`Self::apply`] on replay.
    ///
    /// Initialization is such a rule. A lead or a worker joins the team only once the project is
    /// initialized, and the project is initialized once, when what it needs is written. A log from
    /// before initialization holds a team and no `ProjectInitialized`: it folds with its team,
    /// reads as not initialized, and takes no new agent until its chief initializes it.
    pub fn admit(&self, e: &Envelope<ProjectEvent>) -> Result<(), FoldError> {
        let refuse = |cause| {
            Err(FoldError {
                seq: e.seq,
                record: None,
                cause,
            })
        };
        // Before `Created` there is nothing to judge; `apply` refuses whatever is not it.
        let Some(project) = &self.project else {
            return Ok(());
        };
        let joins = match &e.event {
            ProjectEvent::AgentAdded(_) => true,
            ProjectEvent::TeamChanged(c) => c.steps.iter().any(|s| matches!(s, TeamStep::Join(_))),
            ProjectEvent::ProjectInitialized => {
                if project.is_initialized() {
                    return refuse(Corrupt::AlreadyInitialized);
                }
                let missing = self.initialization_missing();
                if !missing.is_empty() {
                    return refuse(Corrupt::NotReadyToInitialize(missing.join("; ")));
                }
                false
            }
            // Every driver starts within its agent's effort range, but the builder's chat pick
            // may run the chief beyond it without widening it. Admission, not apply: until
            // PRD-83 the override was a builder message at that effort waiting in the chief's
            // inbox, so a log written then may hold a start this rule would refuse, and it must
            // still open as it was.
            // Admission only: a log written before the rule still reads, with its titles as they were.
            ProjectEvent::SpecWritten(rev) => {
                if let Some(item) = crate::spec::untitled_items(rev).first() {
                    return refuse(Corrupt::Untitled(format!(
                        "line {} `{}` has no title after its code",
                        item.line,
                        item.text.trim()
                    )));
                }
                false
            }
            ProjectEvent::SpecificationWritten(spec) => {
                let title = spec.title.trim();
                let code_only = crate::spec::code_only_title(title, spec.code.as_deref());
                if title.is_empty() || code_only {
                    return refuse(Corrupt::Untitled(format!(
                        "the title is {}; write the title in words, such as `{}: The builder controls its team.`",
                        if title.is_empty() {
                            "empty".to_owned()
                        } else {
                            format!("only the code {title}")
                        },
                        spec.code.as_deref().unwrap_or("BRD-1"),
                    )));
                }
                false
            }
            ProjectEvent::DriverStarted(d) => {
                if let Some(range) = project.team.effort(d.agent) {
                    // The builder's pick may hold the chief to an effort outside its range, and
                    // a turn held to the pick's model to the model's nearest level when it
                    // offers none inside.
                    let picked = project.chat_pick.as_ref().is_some_and(|c| {
                        let chief = project.ceo == d.agent;
                        let held = match d.chosen {
                            crate::driver::Chosen::Pick => chief,
                            crate::driver::Chosen::Fixed => c.fix_subagents,
                            _ => false,
                        };
                        (chief && c.effort == Some(d.effort))
                            || (held && c.model.as_ref() == Some(&d.model))
                    });
                    if !range.contains(d.effort) && !picked {
                        return Err(FoldError {
                            seq: e.seq,
                            record: Some(Record::Driver(d.id)),
                            cause: Corrupt::OutOfRange {
                                effort: d.effort,
                                range,
                            },
                        });
                    }
                }
                false
            }
            _ => false,
        };
        if joins && !project.is_initialized() {
            return refuse(Corrupt::NotInitialized);
        }
        Ok(())
    }

    /// Applies the next event of the log and says what it changed. Events must come in order,
    /// each once. A new event is first [admitted](Self::admit); a stored one is only applied.
    pub fn apply(&mut self, e: &Envelope<ProjectEvent>) -> Result<Changes<ProjectPart>, FoldError> {
        let expected = expected_after(self.seq);
        if e.seq != expected {
            return Err(FoldError {
                seq: e.seq,
                record: None,
                cause: Corrupt::OutOfOrder { expected },
            });
        }
        let mut ch = Changes::new();
        ch.part(ProjectPart::Log);
        let stamp = Stamp {
            seq: e.seq,
            at: e.at,
            by: e.by,
        };
        let bare = self.bare_team_step(&e.event);
        self.event(stamp, &e.event, &mut ch)
            .map_err(|(record, cause)| FoldError {
                seq: e.seq,
                record,
                cause,
            })?;
        if let Some(step) = bare {
            self.bare_team_history(stamp, step);
        }
        self.signals_of(stamp, &e.event, &mut ch);
        self.first_message_after(&e.event, e.by);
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
                ceo,
                charter,
                effort,
                settings,
            } => self.create(s.at, *ceo, charter, *effort, settings, ch),
            P::CodeDirSet { dir } => self.code_dir_set(dir, ch),
            // A record for the builder: what the folder held and what x100 added, which the
            // project's state does not need.
            P::Opened(opened) => {
                self.project_mut()?.imported = opened.held;
                Ok(())
            }
            P::SetUp(identity) => self.identify(identity, false, ch),
            P::Renamed(identity) => self.identify(identity, true, ch),
            P::ProjectInitialized => self.initialize(s.at, ch),
            P::SettingChanged(
                SettingChange::ReshapeTeam(_)
                | SettingChange::MergeReview(_)
                | SettingChange::Check(_)
                | SettingChange::Sandbox(_)
                | SettingChange::AfterMerge(_),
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
            P::Agent { agent, event: e } => self.agent_event(s.seq, *agent, e, event, ch),
            P::DriverStarted(d) => self.driver_started(s, d, ch),
            P::Driver { driver, event } => self.driver_event(s.at, *driver, event, ch),
            P::ProcessStarted(p) => self.process_started(s, p, ch),
            P::PortExposed {
                agent,
                name,
                exposed,
            } => self.port_exposed(*agent, name, *exposed, ch),
            P::ProcessStopped { agent, name, .. } => self.process_stopped(agent, name, ch),
            P::Checkpointed { agent, .. } | P::BranchRefreshed { agent, .. } => {
                self.agent_mut(*agent).map(|_| ())
            }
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
            P::OneOffCalled(_) | P::CredentialUsed(_) | P::Removed { .. } => Ok(()),
            P::ChiefRated(r) => self.chief_rated(r, ch),
            P::Charged(c) => self.charged(c, ch),
            P::BudgetReached(_) => {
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
            P::MergePrepared { task, commit } => self.merge_prepared(s, *task, commit, ch),
            P::Checked(run) => self.checked(s, run, ch),
            P::MergeApproved { task, approval } => self.merge_approved(*task, approval, ch),
            P::MergeRemade(r) => self.merge_remade(s, r, ch),
            P::MessageSent(m) => self.message_sent(s, m, ch),
            P::ChatPickSet(_) if s.by != Actor::Builder => Err((None, Corrupt::BuildersOnly)),
            P::ChatPickSet(pick) => {
                self.project_mut()?.chat_pick = pick.clone().and_then(|p| p.normalized());
                ch.part(ProjectPart::Settings);
                ch.part(ProjectPart::Chat);
                Ok(())
            }
            P::JobScheduled(j) => self.job_scheduled(s, j, ch),
            P::Job { job, event } => self.job_event(job, event, ch),
            P::ActionProposed(a) => {
                self.action_proposed(s, a, ch)?;
                self.trail.proposed(s.seq, s.at, a);
                Ok(())
            }
            P::Action { action, event } => {
                self.action_event(s.at, *action, event, ch)?;
                self.trail.stepped(s.seq, s.at, *action, event);
                Ok(())
            }
            P::RoutineEgress(r) => self.routine_egress(s, r, ch),
            P::SpecWritten(spec) => self.spec_written(s, spec, ch),
            P::FileAdded(f) => self.file_added(s, f, ch),
            P::FileRemoved { file } => self.file_removed(file, ch),
            P::MemoryWritten {
                agent,
                note,
                commit,
            } => self.memory_written(agent, note, commit, ch),
            P::NoteRead { agent, .. } => self.note_read(agent),
            P::ScratchWritten {
                agent,
                entry,
                text,
                expires,
            } => self.scratch_written(s, agent, entry, text, expires, ch),
            P::ScratchUpdated {
                agent,
                entry,
                text,
                expires,
            } => self.scratch_updated(s, agent, entry, text, expires, ch),
            P::ScratchPruned { agent, entries } => self.scratch_pruned(agent, entries, ch),
            P::ScratchPromoted {
                agent,
                entry,
                into,
                note,
                commit,
                pruned,
                ..
            } => self.scratch_promoted(agent, entry, into, note, commit, *pruned, ch),
            P::SkillLoaded {
                agent,
                skill,
                version,
            } => self.skill_loaded(agent, skill, version, ch),
            P::TrialProposed(t) => self.trial_proposed(s, t, ch),
            P::Trial { trial, event } => self.trial_event(trial, event, ch),
            P::SkillCommitted {
                skill,
                version,
                commit,
                trial,
            } => self.skill_committed(skill, version, commit, trial, ch),
            P::MemoryCompacted { agent, trial, .. } => self.memory_compacted(agent, trial, ch),
            P::ObjectiveSet { objective, hidden } => self.objective_set(objective, hidden, ch),
            P::ObjectiveCleared => self.objective_cleared(ch),
            P::RoundOpened(round) => self.round_opened(s, round, ch),
            P::Round { round, event } => self.round_event(*round, event, ch),
            P::ReflectionStarted(r) => self.reflection_started(s, r, ch),
            P::Paused => self.paused(s, ch),
            P::Resumed => self.resumed(s, ch),
            P::Stopped(stop) => self.stopped(s, stop, ch),
            P::StartedAgain { target } => self.started_again(*target, ch),
            P::TeamChanged(c) => self.team_changed(s, c, ch),
            P::AccessGranted(grant) => self.access_granted(s, grant, ch),
            P::AccessRevoked { path } => self.access_revoked(s, path, ch),
            P::SpecDocumentWritten(doc) => self.spec_document_written(s, doc, ch),
            P::SpecDocumentRemoved { doc } => self.spec_document_removed(*doc, ch),
            P::SpecificationWritten(spec) => self.specification_written(s, spec, ch),
            P::SpecificationRemoved { spec } => self.specification_removed(*spec, ch),
            P::SpecificationReordered { doc, order } => {
                self.specification_reordered(*doc, order, ch)
            }
            P::CodebaseAdded(c) => self.codebase_added(c, ch),
            P::CodebaseRemoved { codebase } => self.codebase_removed(*codebase, ch),
            P::BranchCreated(b) => self.branch_created(b, ch),
            P::BranchUpdated {
                branch,
                head,
                status,
            } => self.branch_updated(*branch, head, *status, ch),
            P::CommitRecorded(c) => self.commit_recorded(c, ch),
            P::EnvironmentAdded(env) => self.environment_added(env, ch),
            P::EnvironmentUpdated(env) => self.environment_updated(env, ch),
            P::EnvironmentRemoved { environment } => self.environment_removed(*environment, ch),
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
                | P::BudgetReached(_)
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
        ceo: AgentId,
        charter: &str,
        effort: EffortRange,
        settings: &Settings,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        if self.project.is_some() {
            return Err((None, Corrupt::AlreadyCreated));
        }
        self.project = Some(Project {
            identity: None,
            code_dir: None,
            ceo,
            created: at,
            settings: settings.clone(),
            preview: None,
            preview_command: None,
            initialized: None,
            imported: false,
            team: Team::new(ceo, effort),
            homebox: None,
            repository: None,
            objective: None,
            paused: None,
            chat_pick: None,
            after_merge: AfterMergeRecord::default(),
        });
        self.agents.insert(
            ceo,
            AgentRecord::new(ceo, "Chief", charter, at, Appearance::default()),
        );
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
        ch.record(Record::Agent(ceo));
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

    /// The first naming sets the project up; a later one renames it. Neither moves anything.
    fn identify(&mut self, identity: &Identity, rename: bool, ch: &mut Ch) -> Result<(), Fail> {
        let project = self.project_mut()?;
        match (rename, project.is_set_up()) {
            (false, true) => return Err((None, Corrupt::AlreadySetUp)),
            (true, false) => return Err((None, Corrupt::NotSetUp)),
            _ => {}
        }
        project.identity = Some(identity.clone());
        for part in [
            ProjectPart::Settings,
            ProjectPart::Chat,
            ProjectPart::Sidebar,
        ] {
            ch.part(part);
        }
        Ok(())
    }

    /// What stands between the project and its initialization, one phrase each, in the order the
    /// chief would write them: its name and intent, then the specifications of an imported folder.
    /// Empty when `initialize_project` may run.
    pub fn initialization_missing(&self) -> Vec<String> {
        let mut missing = Vec::new();
        let Some(project) = &self.project else {
            return vec!["the project does not exist".into()];
        };
        if !project.is_set_up() {
            missing
                .push("the project has no name and intent yet: `set_up_project` names it".into());
        }
        if project.imported {
            for (kind, name) in [
                (SpecKind::Brd, "BRD"),
                (SpecKind::Prd, "PRD"),
                (SpecKind::Add, "ADD"),
            ] {
                // A specification is an item of the document, whether `write_spec` wrote it as a
                // line of the body or `upsert_spec` on its own.
                let doc = crate::id::SpecDocId::legacy(kind);
                if !self.spec_items.values().any(|r| r.spec.doc == doc) {
                    missing.push(format!("the {name} has no specifications yet"));
                }
            }
        }
        missing
    }

    /// Records the initialization. Whether it was ready is [`Self::admit`]'s to judge.
    fn initialize(&mut self, at: Timestamp, ch: &mut Ch) -> Result<(), Fail> {
        self.project_mut()?.initialized.get_or_insert(at);
        ch.part(ProjectPart::Settings).part(ProjectPart::Sidebar);
        Ok(())
    }

    fn setting(&mut self, change: &SettingChange, ch: &mut Ch) -> Result<(), Fail> {
        let project = self.project_mut()?;
        let mut settings = project.settings.clone();
        match change {
            SettingChange::AskMeAbout(level) => settings.ask_me_about = *level,
            SettingChange::Budget(total) => settings.budget = *total,
            SettingChange::LabShare(share) => settings.lab_share = *share,
            SettingChange::TrialBeforeCommit(on) => settings.trial_before_commit = *on,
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
            SettingChange::Reflect { when, on } => settings.reflection.set(*when, *on),
            SettingChange::ReflectEvery(every) => settings.reflection.every = *every,
            SettingChange::ReshapeTeam(on) => settings.reflection.reshape_team = *on,
            SettingChange::MergeReview(review) => settings.review.merges = *review,
            SettingChange::Check(check) => settings.review.check = check.clone(),
            SettingChange::Sandbox(setup) => settings.sandbox = setup.clone(),
            SettingChange::AfterMerge(command) => {
                // A cleared command has nothing left to fail.
                if command.is_none() {
                    project.after_merge.failing = None;
                }
                settings.after_merge = command.clone();
            }
        }
        Budgets::in_force(&settings, &project.team)
            .check_leads()
            .map_err(|e| (None, e.into()))?;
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
        if matches!(
            change,
            SettingChange::Budget(_) | SettingChange::LabShare(_)
        ) {
            ch.part(ProjectPart::Budget);
        }
        Ok(())
    }

    /// Applies a change to the team's shape, refusing one that breaks the tree or puts the leads'
    /// budgets over the project's total.
    pub(super) fn change_team(&mut self, op: &TeamOp, record: Record) -> Result<(), Fail> {
        let project = self.project_mut()?;
        let team = project.team.apply(op).map_err(on(record))?;
        Budgets::in_force(&project.settings, &team)
            .check_leads()
            .map_err(on(record))?;
        project.team = team;
        Ok(())
    }

    pub(super) fn project_mut(&mut self) -> Result<&mut Project, Fail> {
        self.project.as_mut().ok_or((None, Corrupt::NotCreated))
    }

    pub(super) fn agent_mut(&mut self, id: AgentId) -> Result<&mut AgentRecord, Fail> {
        self.agents.get_mut(&id).ok_or(unknown(Record::Agent(id)))
    }
}
