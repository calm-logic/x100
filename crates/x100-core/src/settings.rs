use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::capacity::ByteCount;
use crate::decision::{ConfiguredDecisionModel, DecisionModel};
use crate::harness::{HarnessAccount, HarnessAuth};
use crate::id::CredentialRef;
use crate::integration::{GitHubConnection, HomeboxConnection};
use crate::job::Interval;
use crate::money::Percent;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DaemonSettings {
    pub retire_at_context: Percent,
    #[serde(default = "default_compact_at_context")]
    pub compact_at_context: Percent,
    pub retire_after_tasks: u32,
    pub retire_after_age: Duration,
    pub stall_timeout: Duration,
    #[serde(default = "twenty_minutes")]
    pub upgrade_wait: Duration,
    pub default_wait_deadline: Duration,
    pub minimum_repeat: Interval,
    pub start_pack_share: Percent,
    pub last_turn_limit: Duration,
    pub turns_without_progress: u32,
    #[serde(default = "an_hour")]
    pub stuck_review_after: Duration,
    #[serde(default = "an_hour")]
    pub stuck_connection_after: Duration,
    #[serde(default = "four_hours")]
    pub stuck_renudge_after: Duration,
    pub cool_off: Duration,
    pub terminal_connections_per_login: u32,
    pub new_work_below: Percent,
    pub lead_and_delegators_below: Percent,
    pub limit_fallback: Duration,
    pub memory_floor: ByteCount,
    pub disk_floor: ByteCount,
    pub projects_root: Option<PathBuf>,
    pub run_without_sandbox: bool,
    pub sandbox_programs: Vec<PathBuf>,
    #[serde(default = "two")]
    pub build_slots: u32,
    #[serde(default)]
    pub build_slots_dir: Option<PathBuf>,
    #[serde(default = "eight_gib")]
    pub build_memory_floor: ByteCount,
    #[serde(default = "thirty_gib")]
    pub build_output_cap: ByteCount,
    #[serde(default = "twenty_gib")]
    pub build_cleanup_margin: ByteCount,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decision_models: Vec<ConfiguredDecisionModel>,
    pub decision_threshold: Percent,
    pub homebox: Option<HomeboxConnection>,
    pub github: Option<GitHubConnection>,
    #[serde(default)]
    pub gitlab: bool,
    #[serde(default = "on")]
    pub desktop_notifications: bool,
    #[serde(default)]
    pub accounts: Vec<HarnessAccount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway: Option<GatewaySettings>,
}

pub const GATEWAY_PORT: u16 = 8443;

fn gateway_port() -> u16 {
    GATEWAY_PORT
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GatewaySettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(default = "gateway_port")]
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advertise: Option<String>,
}

impl Default for GatewaySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            address: None,
            port: GATEWAY_PORT,
            advertise: None,
        }
    }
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

fn four_hours() -> Duration {
    minutes(4 * 60)
}

fn default_compact_at_context() -> Percent {
    percent(40)
}

const fn minutes(n: u64) -> Duration {
    Duration::from_secs(n * 60)
}

pub const NEW_DAEMON_DISK_FLOOR: ByteCount = ByteCount::gib(25);

impl DaemonSettings {
    pub fn is_an_accounts_token(&self, credential: CredentialRef) -> bool {
        self.accounts
            .iter()
            .any(|a| a.auth == HarnessAuth::Token(credential))
    }

    pub fn new_daemon() -> DaemonSettings {
        DaemonSettings {
            disk_floor: NEW_DAEMON_DISK_FLOOR,
            ..DaemonSettings::default()
        }
    }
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
            stuck_connection_after: an_hour(),
            stuck_renudge_after: four_hours(),
            cool_off: minutes(10),
            terminal_connections_per_login: 4,
            new_work_below: percent(90),
            lead_and_delegators_below: percent(97),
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
            decision_models: Vec::new(),
            decision_threshold: percent(70),
            homebox: None,
            gitlab: false,
            github: None,
            desktop_notifications: true,
            accounts: Vec::new(),
            gateway: None,
        }
    }
}

fn percent(n: u8) -> Percent {
    Percent::new(n).expect("a percentage")
}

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
    StuckConnectionAfter(Duration),
    StuckRenudgeAfter(Duration),
    CoolOff(Duration),
    TerminalConnectionsPerLogin(u32),
    NewWorkBelow(Percent),
    LeadAndDelegatorsBelow(Percent),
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
    DecisionModels(Vec<ConfiguredDecisionModel>),
    DecisionThreshold(Percent),
    Homebox(Option<HomeboxConnection>),
    GitLab(bool),
    GitHub(Option<GitHubConnection>),
    DesktopNotifications(bool),
    HarnessAccounts(Vec<HarnessAccount>),
    Gateway(GatewaySettings),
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
            S::StuckConnectionAfter(v) => self.stuck_connection_after = v,
            S::StuckRenudgeAfter(v) => self.stuck_renudge_after = v,
            S::CoolOff(v) => self.cool_off = v,
            S::TerminalConnectionsPerLogin(v) => self.terminal_connections_per_login = v,
            S::NewWorkBelow(v) => self.new_work_below = v,
            S::LeadAndDelegatorsBelow(v) => self.lead_and_delegators_below = v,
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
            S::DecisionModels(v) => self.decision_models = v,
            S::DecisionThreshold(v) => self.decision_threshold = v,
            S::Homebox(v) => self.homebox = v,
            S::GitLab(v) => self.gitlab = v,
            S::GitHub(v) => self.github = v,
            S::DesktopNotifications(v) => self.desktop_notifications = v,
            S::HarnessAccounts(v) => self.accounts = v,
            S::Gateway(v) => self.gateway = Some(v),
        }
    }

    pub fn active_decision_model(&self) -> Option<DecisionModel> {
        self.decision_models
            .iter()
            .find(|m| m.enabled)
            .map(ConfiguredDecisionModel::as_model)
    }
}
