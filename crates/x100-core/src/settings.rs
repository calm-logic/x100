//! The daemon's settings: thresholds that are the same for every project. Each starts at a default
//! and changes only by an event in the daemon's log, so every client sees the values in force.
//!
//! The defaults are first guesses, to be measured and tuned against real providers in M17. How long
//! a driver stays warm is not among them: it is the prompt cache lifetime of the driver's model, on
//! its [`crate::harness::ModelOffer`].

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::capacity::ByteCount;
use crate::decision::{ConfiguredDecisionModel, DecisionModel};
use crate::harness::HarnessAccount;
use crate::integration::{GitHubConnection, HomeboxConnection};
use crate::job::Interval;
use crate::money::Percent;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DaemonSettings {
    /// No turn starts on a driver whose context is past this share of the model's window, for
    /// any agent, mid-task or between tasks: it compacts first, or is retired for a new driver
    /// if its harness cannot compact or compacting leaves it past the share. A `wait` held open
    /// in a turn past it ends the turn.
    pub retire_at_context: Percent,
    /// After a task a warm driver carried is accepted, compact before its next turn once its
    /// reported context reaches this share of the window (0 compacts after every accepted task).
    /// Below `retire_at_context`, so a driver compacts where a task ends before it would be
    /// forced to mid-task.
    #[serde(default = "default_compact_at_context")]
    pub compact_at_context: Percent,
    /// A driver is retired once it has carried this many tasks.
    pub retire_after_tasks: u32,
    /// A driver is retired once it has been alive this long.
    pub retire_after_age: Duration,
    /// A running driver silent for this long has failed. Longer while a command it started is
    /// still running, which is the driver's own business.
    pub stall_timeout: Duration,
    /// Once the daemon's program has been replaced on disk, how long the daemon waits for a moment
    /// with no agent turn running to start again on the new one. Past it, it drains: no new turn
    /// starts, and it starts again once the running turns end, or after the stall timeout.
    #[serde(default = "twenty_minutes")]
    pub upgrade_wait: Duration,
    /// The deadline of a wait whose `wait` call named none.
    pub default_wait_deadline: Duration,
    /// The shortest repeat a builder or an agent may schedule.
    pub minimum_repeat: Interval,
    /// The most of a new model's context window its start pack may take.
    pub start_pack_share: Percent,
    /// The time limit on the last turn of a planned handoff. Past it, the handoff becomes a
    /// takeover.
    pub last_turn_limit: Duration,
    /// After this many turns in a row that end with the task neither reported nor waited on, the
    /// task is reported failed.
    pub turns_without_progress: u32,
    /// The watchdog tells a delegator of a task in review it has not reviewed this long: a failed
    /// report, or one with nothing under it still going.
    #[serde(default = "an_hour")]
    pub stuck_review_after: Duration,
    /// The watchdog tells a worker's manager of tasks that have waited this long in the worker's
    /// queue.
    #[serde(default = "two_hours")]
    pub stuck_queue_after: Duration,
    /// The watchdog tells an agent's manager that it has waited this long for a driver, past
    /// when it was expected to start, or been held this long after its drivers kept failing.
    #[serde(default = "an_hour")]
    pub stuck_driver_after: Duration,
    /// The watchdog tells a manager of the same stuck work again only after this long. Anything
    /// new stuck under it is told at once.
    #[serde(default = "four_hours")]
    pub stuck_renudge_after: Duration,
    /// How long a harness and model are skipped after a failure that looks like the provider's.
    pub cool_off: Duration,
    /// The most terminal drivers that may run at once on one provider login, across every
    /// project. A subscription's limits assume one person's use. A worker's new driver leaves a
    /// slot for each chief and lead without a driver, up to all but one.
    pub terminal_drivers_per_login: u32,
    /// Past this share of any of a login's usage windows, new work below the chief and the leads
    /// is queued until the window resets. The rest of the window is the reserve.
    pub new_work_below: Percent,
    /// Past this share, the chief's and the leads' turns are queued as well. What is left above it
    /// is kept for work already in flight, which runs until the window is spent.
    pub chief_and_leads_below: Percent,
    /// The longest an account is held when its harness stops on a limit and nothing gives a reset
    /// time x100 can read: such a hold starts at two minutes and doubles on each repeat up to
    /// this. Also how long a full window reported with no reset time holds work back.
    pub limit_fallback: Duration,
    /// No driver starts while the machine has less free memory than this.
    pub memory_floor: ByteCount,
    /// No driver starts while the disk that holds the daemon's data or the projects' code has
    /// less free space than this.
    pub disk_floor: ByteCount,
    /// Where a new project's code directory is made when it is set up, as
    /// `<projects root>/<its name as a slug>`. `None` is the daemon's own default, `~/x100`, which
    /// the daemon works out since this crate reads no environment.
    pub projects_root: Option<PathBuf>,
    /// Drivers run as the builder with no sandbox: they can read and change everything the
    /// builder can, and reach the network directly. Off by default. Without it, a daemon that
    /// cannot make a sandbox on its machine starts no driver at all.
    pub run_without_sandbox: bool,
    /// Directories or files a sandbox shows read-only besides the programs the daemon finds on
    /// its search path: a toolchain installed somewhere unusual.
    pub sandbox_programs: Vec<PathBuf>,
    /// The most builds that run at once in all sandboxes together (ADD-29): a build in one takes
    /// one of this many slot files with an exclusive `flock` for as long as cargo runs, and waits
    /// while every one is held. 0 limits nothing.
    #[serde(default = "two")]
    pub build_slots: u32,
    /// The folder holding the build slots, `slot0` to `slot<n-1>`, shown read-only to every
    /// sandbox. `None` is one of x100's own, under its data folder. A wrapper of the builder's
    /// that takes the same files with `flock -n` shares the slots with sandboxes' builds.
    #[serde(default)]
    pub build_slots_dir: Option<PathBuf>,
    /// A build that holds its slot waits, before cargo starts, while the machine has less free
    /// memory than this.
    #[serde(default = "eight_gib")]
    pub build_memory_floor: ByteCount,
    /// The most disk one agent's build output may take (ADD-29): its cargo target directories in
    /// its worktree, sandbox home and sandbox `/tmp`. Past it, the agent's next turn says to run
    /// `cargo clean` or remove them. 0 limits nothing.
    #[serde(default = "thirty_gib")]
    pub build_output_cap: ByteCount,
    /// How far above `disk_floor` the free disk may fall before the daemon removes the cargo
    /// target directories of agents that are idle or between tasks, largest first, until it is
    /// back above. An agent mid-turn, running a process or holding a build is never touched.
    #[serde(default = "twenty_gib")]
    pub build_cleanup_margin: ByteCount,
    /// The active decision model that classifies actions no rule covers. Kept in step with the
    /// first enabled entry in `decision_models`, and read as fallback for logs written before
    /// multiple providers existed.
    pub decision_model: Option<DecisionModel>,
    /// Configured decision model providers, each independently toggled on or off.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decision_models: Vec<ConfiguredDecisionModel>,
    /// A decision model's answer whose confidence is below this share has its risk raised one
    /// level.
    pub decision_threshold: Percent,
    /// The Homebox x100 deploys to, once the builder connects one.
    pub homebox: Option<HomeboxConnection>,
    /// The GitHub account x100 creates repositories under and pushes to. Until it is connected,
    /// a project's repository stays on this machine.
    pub github: Option<GitHubConnection>,
    /// The builder connected glab for repository cloning. Its login stays with the CLI.
    #[serde(default)]
    pub gitlab: bool,
    /// The desktop app shows a notification for each new thing that waits for the builder. The
    /// app's own setting, kept here with the rest so every window and machine reads one value.
    #[serde(default = "on")]
    pub desktop_notifications: bool,
    /// Builder-connected harness accounts (multiple Claude Code, Codex, or Antigravity logins or
    /// API keys). Persisted here so rescans and restarts recreate every account with its id.
    #[serde(default)]
    pub accounts: Vec<HarnessAccount>,
}

fn on() -> bool {
    true
}

fn two() -> u32 {
    2
}

fn eight_gib() -> ByteCount {
    ByteCount::gib(8)
}

fn thirty_gib() -> ByteCount {
    ByteCount::gib(30)
}

fn twenty_gib() -> ByteCount {
    ByteCount::gib(20)
}

fn twenty_minutes() -> Duration {
    minutes(20)
}

fn an_hour() -> Duration {
    minutes(60)
}

fn two_hours() -> Duration {
    minutes(2 * 60)
}

fn four_hours() -> Duration {
    minutes(4 * 60)
}

fn default_compact_at_context() -> Percent {
    percent(40)
}

const fn minutes(n: u64) -> Duration {
    Duration::from_secs(n * 60)
}

impl Default for DaemonSettings {
    fn default() -> Self {
        Self {
            retire_at_context: percent(50),
            compact_at_context: default_compact_at_context(),
            retire_after_tasks: 10,
            retire_after_age: minutes(4 * 60),
            stall_timeout: minutes(5),
            upgrade_wait: twenty_minutes(),
            default_wait_deadline: minutes(24 * 60),
            minimum_repeat: Interval::new(minutes(5)).expect("not zero"),
            start_pack_share: percent(50),
            last_turn_limit: minutes(3),
            turns_without_progress: 3,
            stuck_review_after: an_hour(),
            stuck_queue_after: two_hours(),
            stuck_driver_after: an_hour(),
            stuck_renudge_after: four_hours(),
            cool_off: minutes(10),
            terminal_drivers_per_login: 4,
            new_work_below: percent(90),
            chief_and_leads_below: percent(97),
            limit_fallback: minutes(60),
            memory_floor: ByteCount::gib(2),
            disk_floor: ByteCount::gib(50),
            projects_root: None,
            run_without_sandbox: false,
            sandbox_programs: Vec::new(),
            build_slots: two(),
            build_slots_dir: None,
            build_memory_floor: eight_gib(),
            build_output_cap: thirty_gib(),
            build_cleanup_margin: twenty_gib(),
            decision_model: None,
            decision_models: Vec::new(),
            decision_threshold: percent(70),
            homebox: None,
            gitlab: false,
            github: None,
            desktop_notifications: true,
            accounts: Vec::new(),
        }
    }
}

fn percent(n: u8) -> Percent {
    Percent::new(n).expect("a percentage")
}

/// A change to one of the daemon's settings, as the daemon's log records it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DaemonSetting {
    RetireAtContext(Percent),
    CompactAtContext(Percent),
    RetireAfterTasks(u32),
    RetireAfterAge(Duration),
    StallTimeout(Duration),
    UpgradeWait(Duration),
    DefaultWaitDeadline(Duration),
    MinimumRepeat(Interval),
    StartPackShare(Percent),
    LastTurnLimit(Duration),
    TurnsWithoutProgress(u32),
    StuckReviewAfter(Duration),
    StuckQueueAfter(Duration),
    StuckDriverAfter(Duration),
    StuckRenudgeAfter(Duration),
    CoolOff(Duration),
    TerminalDriversPerLogin(u32),
    NewWorkBelow(Percent),
    ChiefAndLeadsBelow(Percent),
    LimitFallback(Duration),
    MemoryFloor(ByteCount),
    DiskFloor(ByteCount),
    ProjectsRoot(PathBuf),
    RunWithoutSandbox(bool),
    SandboxPrograms(Vec<PathBuf>),
    BuildSlots(u32),
    BuildSlotsDir(Option<PathBuf>),
    BuildMemoryFloor(ByteCount),
    BuildOutputCap(ByteCount),
    BuildCleanupMargin(ByteCount),
    DecisionModel(Option<DecisionModel>),
    DecisionModels(Vec<ConfiguredDecisionModel>),
    DecisionThreshold(Percent),
    Homebox(Option<HomeboxConnection>),
    GitLab(bool),
    GitHub(Option<GitHubConnection>),
    DesktopNotifications(bool),
    HarnessAccounts(Vec<HarnessAccount>),
}

impl DaemonSettings {
    pub fn set(&mut self, change: DaemonSetting) {
        use DaemonSetting as S;
        match change {
            S::RetireAtContext(v) => self.retire_at_context = v,
            S::CompactAtContext(v) => self.compact_at_context = v,
            S::RetireAfterTasks(v) => self.retire_after_tasks = v,
            S::RetireAfterAge(v) => self.retire_after_age = v,
            S::StallTimeout(v) => self.stall_timeout = v,
            S::UpgradeWait(v) => self.upgrade_wait = v,
            S::DefaultWaitDeadline(v) => self.default_wait_deadline = v,
            S::MinimumRepeat(v) => self.minimum_repeat = v,
            S::StartPackShare(v) => self.start_pack_share = v,
            S::LastTurnLimit(v) => self.last_turn_limit = v,
            S::TurnsWithoutProgress(v) => self.turns_without_progress = v,
            S::StuckReviewAfter(v) => self.stuck_review_after = v,
            S::StuckQueueAfter(v) => self.stuck_queue_after = v,
            S::StuckDriverAfter(v) => self.stuck_driver_after = v,
            S::StuckRenudgeAfter(v) => self.stuck_renudge_after = v,
            S::CoolOff(v) => self.cool_off = v,
            S::TerminalDriversPerLogin(v) => self.terminal_drivers_per_login = v,
            S::NewWorkBelow(v) => self.new_work_below = v,
            S::ChiefAndLeadsBelow(v) => self.chief_and_leads_below = v,
            S::LimitFallback(v) => self.limit_fallback = v,
            S::MemoryFloor(v) => self.memory_floor = v,
            S::DiskFloor(v) => self.disk_floor = v,
            S::ProjectsRoot(v) => self.projects_root = Some(v),
            S::RunWithoutSandbox(v) => self.run_without_sandbox = v,
            S::SandboxPrograms(v) => self.sandbox_programs = v,
            S::BuildSlots(v) => self.build_slots = v,
            S::BuildSlotsDir(v) => self.build_slots_dir = v,
            S::BuildMemoryFloor(v) => self.build_memory_floor = v,
            S::BuildOutputCap(v) => self.build_output_cap = v,
            S::BuildCleanupMargin(v) => self.build_cleanup_margin = v,
            S::DecisionModel(v) => {
                self.decision_model = v;
                match v {
                    Some(m) => {
                        if let Some(existing) = self
                            .decision_models
                            .iter_mut()
                            .find(|e| e.provider == m.provider)
                        {
                            existing.credential = m.credential;
                            existing.enabled = true;
                        } else {
                            self.decision_models.push(ConfiguredDecisionModel {
                                provider: m.provider,
                                credential: m.credential,
                                enabled: true,
                            });
                        }
                    }
                    None => self.decision_models.clear(),
                }
            }
            S::DecisionModels(v) => {
                self.decision_model = v
                    .iter()
                    .find(|m| m.enabled)
                    .map(ConfiguredDecisionModel::as_model);
                self.decision_models = v;
            }
            S::DecisionThreshold(v) => self.decision_threshold = v,
            S::Homebox(v) => self.homebox = v,
            S::GitLab(v) => self.gitlab = v,
            S::GitHub(v) => self.github = v,
            S::DesktopNotifications(v) => self.desktop_notifications = v,
            S::HarnessAccounts(v) => self.accounts = v,
        }
    }

    /// Every configured decision model provider, falling back to the legacy single
    /// `decision_model` slot for logs written before multi-provider settings existed.
    pub fn configured_decision_models(&self) -> Vec<ConfiguredDecisionModel> {
        if !self.decision_models.is_empty() {
            return self.decision_models.clone();
        }
        self.decision_model
            .map(|m| {
                vec![ConfiguredDecisionModel {
                    provider: m.provider,
                    credential: m.credential,
                    enabled: true,
                }]
            })
            .unwrap_or_default()
    }

    /// The first enabled decision model, used by the gate and `classify_batch`.
    pub fn active_decision_model(&self) -> Option<DecisionModel> {
        self.configured_decision_models()
            .into_iter()
            .find(|m| m.enabled)
            .map(|m| m.as_model())
    }
}
