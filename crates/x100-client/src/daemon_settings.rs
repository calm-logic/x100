use std::path::PathBuf;
use std::time::Duration;

use x100_core::capacity::ByteCount;
use x100_core::job::Interval;
use x100_core::money::Percent;
use x100_core::settings::{DaemonSetting, DaemonSettings};

use crate::words;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    Agents,
    Windows,
    Room,
    Scheduling,
    Stuck,
    Sandbox,
    Decision,
    App,
}

impl Group {
    pub const ALL: [Group; 8] = [
        Group::Agents,
        Group::Windows,
        Group::Room,
        Group::Scheduling,
        Group::Stuck,
        Group::Sandbox,
        Group::Decision,
        Group::App,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Group::Agents => "Agents and connections",
            Group::Windows => "Usage windows",
            Group::Room => "The machine's room",
            Group::Scheduling => "Scheduling",
            Group::Stuck => "Stuck work",
            Group::Sandbox => "Sandbox",
            Group::Decision => "Decision model",
            Group::App => "The desktop app",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Share,
    Count,
    Time,
    Bytes,
    Folder,
    Paths,
    Switch,
}

impl Kind {
    pub fn hint(self) -> &'static str {
        match self {
            Kind::Share => "a share from 0 to 100, such as 70",
            Kind::Count => "a whole number, such as 4",
            Kind::Time => "minutes or hours, such as 10m or 2h",
            Kind::Bytes => "a size, such as 50G or 512M",
            Kind::Folder => "an absolute path",
            Kind::Paths => "absolute paths separated by :, or none",
            Kind::Switch => "on or off",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    RetireAtContext,
    CompactAtContext,
    RetireAfterTasks,
    RetireAfterAge,
    StallTimeout,
    UpgradeWait,
    LastTurnLimit,
    TurnsWithoutProgress,
    StartPackShare,
    CoolOff,
    TerminalConnectionsPerLogin,
    NewWorkBelow,
    LeadAndDelegatorsBelow,
    LimitFallback,
    MemoryFloor,
    DiskFloor,
    ProjectsRoot,
    BuildOutputCap,
    BuildCleanupMargin,
    DefaultWaitDeadline,
    MinimumRepeat,
    StuckReviewAfter,
    StuckQueueAfter,
    StuckConnectionAfter,
    StuckRenudgeAfter,
    SandboxPrograms,
    RunWithoutSandbox,
    BuildSlots,
    BuildSlotsDir,
    BuildMemoryFloor,
    DecisionThreshold,
    DesktopNotifications,
}

const DAEMON_ROOT: &str = "~/x100, or the folder the daemon was started with";

const OWN_SLOTS: &str = "x100's own, in its data folder";

impl Field {
    pub const ALL: [Field; 32] = [
        Field::RetireAtContext,
        Field::CompactAtContext,
        Field::RetireAfterTasks,
        Field::RetireAfterAge,
        Field::StallTimeout,
        Field::UpgradeWait,
        Field::LastTurnLimit,
        Field::TurnsWithoutProgress,
        Field::StartPackShare,
        Field::CoolOff,
        Field::TerminalConnectionsPerLogin,
        Field::NewWorkBelow,
        Field::LeadAndDelegatorsBelow,
        Field::LimitFallback,
        Field::MemoryFloor,
        Field::DiskFloor,
        Field::ProjectsRoot,
        Field::BuildOutputCap,
        Field::BuildCleanupMargin,
        Field::DefaultWaitDeadline,
        Field::MinimumRepeat,
        Field::StuckReviewAfter,
        Field::StuckQueueAfter,
        Field::StuckConnectionAfter,
        Field::StuckRenudgeAfter,
        Field::SandboxPrograms,
        Field::RunWithoutSandbox,
        Field::BuildSlots,
        Field::BuildSlotsDir,
        Field::BuildMemoryFloor,
        Field::DecisionThreshold,
        Field::DesktopNotifications,
    ];

    pub fn group(self) -> Group {
        use Field as F;
        match self {
            F::RetireAtContext
            | F::CompactAtContext
            | F::RetireAfterTasks
            | F::RetireAfterAge
            | F::StallTimeout
            | F::UpgradeWait
            | F::LastTurnLimit
            | F::TurnsWithoutProgress
            | F::StartPackShare
            | F::CoolOff
            | F::TerminalConnectionsPerLogin => Group::Agents,
            F::NewWorkBelow | F::LeadAndDelegatorsBelow | F::LimitFallback => Group::Windows,
            F::MemoryFloor
            | F::DiskFloor
            | F::ProjectsRoot
            | F::BuildOutputCap
            | F::BuildCleanupMargin => Group::Room,
            F::DefaultWaitDeadline | F::MinimumRepeat => Group::Scheduling,
            F::StuckReviewAfter
            | F::StuckQueueAfter
            | F::StuckConnectionAfter
            | F::StuckRenudgeAfter => Group::Stuck,
            F::SandboxPrograms
            | F::RunWithoutSandbox
            | F::BuildSlots
            | F::BuildSlotsDir
            | F::BuildMemoryFloor => Group::Sandbox,
            F::DecisionThreshold => Group::Decision,
            F::DesktopNotifications => Group::App,
        }
    }

    pub fn kind(self) -> Kind {
        use Field as F;
        match self {
            F::RetireAtContext
            | F::CompactAtContext
            | F::StartPackShare
            | F::NewWorkBelow
            | F::LeadAndDelegatorsBelow
            | F::DecisionThreshold => Kind::Share,
            F::RetireAfterTasks
            | F::TurnsWithoutProgress
            | F::TerminalConnectionsPerLogin
            | F::BuildSlots => Kind::Count,
            F::RetireAfterAge
            | F::StallTimeout
            | F::UpgradeWait
            | F::LastTurnLimit
            | F::CoolOff
            | F::LimitFallback
            | F::DefaultWaitDeadline
            | F::MinimumRepeat
            | F::StuckReviewAfter
            | F::StuckQueueAfter
            | F::StuckConnectionAfter
            | F::StuckRenudgeAfter => Kind::Time,
            F::MemoryFloor
            | F::DiskFloor
            | F::BuildMemoryFloor
            | F::BuildOutputCap
            | F::BuildCleanupMargin => Kind::Bytes,
            F::ProjectsRoot | F::BuildSlotsDir => Kind::Folder,
            F::SandboxPrograms => Kind::Paths,
            F::RunWithoutSandbox | F::DesktopNotifications => Kind::Switch,
        }
    }

    pub fn label(self) -> &'static str {
        use Field as F;
        match self {
            F::RetireAtContext => "Keep a connection's context under",
            F::CompactAtContext => "Compact after a task at context",
            F::RetireAfterTasks => "Retire an agent after runs",
            F::RetireAfterAge => "Retire an idle agent after",
            F::StallTimeout => "Stall timeout",
            F::UpgradeWait => "Wait for a quiet moment to upgrade",
            F::LastTurnLimit => "Last turn of a handoff",
            F::TurnsWithoutProgress => "Turns without progress",
            F::StartPackShare => "Start pack, at most",
            F::CoolOff => "Cool-off after a provider fails",
            F::TerminalConnectionsPerLogin => "Terminal connections per login",
            F::NewWorkBelow => "New work waits past",
            F::LeadAndDelegatorsBelow => "Agents that delegate wait past",
            F::LimitFallback => "A limit with no reset time lasts",
            F::MemoryFloor => "Free memory, at least",
            F::DiskFloor => "Free disk, at least",
            F::ProjectsRoot => "New projects' folders",
            F::DefaultWaitDeadline => "A wait with no deadline ends after",
            F::MinimumRepeat => "Shortest repeat",
            F::StuckReviewAfter => "A report unreviewed is stuck after",
            F::StuckQueueAfter => "Queued work is stuck after",
            F::StuckConnectionAfter => "A wait for a connection is stuck after",
            F::StuckRenudgeAfter => "Tell an agent again after",
            F::SandboxPrograms => "Also shown to every sandbox",
            F::RunWithoutSandbox => "Run without a sandbox (unsafe)",
            F::BuildSlots => "Builds at once, at most",
            F::BuildSlotsDir => "Build slots' folder",
            F::BuildMemoryFloor => "Free memory before a build",
            F::BuildOutputCap => "Build output one agent may keep",
            F::BuildCleanupMargin => "Free disk margin before idle cleanup",
            F::DecisionThreshold => "Raise the risk when it is less sure than",
            F::DesktopNotifications => "Desktop notifications",
        }
    }

    pub fn about(self) -> &'static str {
        use Field as F;
        match self {
            F::RetireAtContext => {
                "No turn starts on a connection whose context is past this share of its model's \
                 window: it is compacted first, or replaced by a new connection if its harness cannot \
                 compact or compacting leaves it past the share. A held wait past it ends the turn."
            }
            F::CompactAtContext => {
                "After a task it carried is accepted, a warm connection compacts its context once it \
                 reaches this share of its model's window, before it would be forced to. At 0, it \
                 compacts after every accepted task."
            }
            F::RetireAfterTasks => {
                "An agent with no open work retires once it has had this many runs, and a warm \
                 connection is replaced once it has carried this many tasks."
            }
            F::RetireAfterAge => {
                "An agent with no open work retires once it has been quiet this long, and a warm \
                 connection is replaced once it has been alive this long."
            }
            F::StallTimeout => {
                "A connection silent this long has failed and is taken over. While a command it \
                 started still runs, it gets six times as long."
            }
            F::UpgradeWait => {
                "Once a new daemon is installed, the daemon starts again on it at the first moment \
                 no agent turn runs. Past this, it starts no new turn, ends held waits, and starts \
                 again once the running turns end or the stall timeout passes."
            }
            F::LastTurnLimit => {
                "How long a connection has to finish its last turn before a planned handoff. Past \
                 it, the next connection takes over."
            }
            F::TurnsWithoutProgress => {
                "After this many turns in a row that neither report the task nor wait on it, \
                 the task is reported failed."
            }
            F::StartPackShare => {
                "The most of a new connection's context window the notes it starts with may take."
            }
            F::CoolOff => {
                "How long a harness and model are skipped after a failure that looks like the \
                 provider's."
            }
            F::TerminalConnectionsPerLogin => {
                "The most terminal connections that run at once on one provider login, across \
                 every project."
            }
            F::NewWorkBelow => {
                "Past this share of any of a login's usage windows, new work by agents that have \
                 not delegated waits until the window resets."
            }
            F::LeadAndDelegatorsBelow => {
                "Past this share, the turns of the project lead and of agents that have delegated \
                 wait as well. What is left is kept for work already in flight."
            }
            F::LimitFallback => {
                "How long a login counts as spent when its harness stops on a limit without \
                 saying when it resets."
            }
            F::MemoryFloor => {
                "No connection starts while the machine has less free memory than this."
            }
            F::DiskFloor => {
                "No connection starts while the disk with x100's data or the projects' code has \
                 less free space than this."
            }
            F::ProjectsRoot => {
                "Where a new project's code folder is made, as this folder and the project's \
                 name. A project already made stays where it is."
            }
            F::DefaultWaitDeadline => "When an agent waits without naming a deadline.",
            F::MinimumRepeat => "The shortest interval you or an agent may repeat a job at.",
            F::StuckReviewAfter => {
                "How long a task may wait for its delegator's review before the watchdog tells \
                 the delegator: a failed report, or one with nothing under it still going."
            }
            F::StuckQueueAfter => {
                "How long tasks may wait in a busy agent's queue before the watchdog tells the \
                 agent that delegated them, with the queue's depth and order."
            }
            F::StuckConnectionAfter => {
                "How long an agent may wait for a connection past when it was expected to start, or \
                 be held after its connections kept failing, before the watchdog tells its delegator."
            }
            F::StuckRenudgeAfter => {
                "The watchdog tells an agent of the same stuck work again only after this long. \
                 Anything new that is stuck is told at once."
            }
            F::SandboxPrograms => {
                "Folders or files every sandbox shows read-only, besides the programs on the \
                 daemon's search path: a toolchain installed somewhere unusual."
            }
            F::RunWithoutSandbox => {
                "Connections run as you, with your files, your logins and your network. Anything an \
                 agent runs can read or change them."
            }
            F::BuildSlots => {
                "The most builds that run at once in all sandboxes together. Each takes one \
                 slot file for as long as cargo runs; the rest wait. 0 limits nothing."
            }
            F::BuildSlotsDir => {
                "The folder of the slot files, slot0 and on. Every sandbox shows those files \
                 alone, read-only. A cargo wrapper of yours that takes the same files with \
                 flock -n shares the slots. A sandbox made before a change keeps x100's own \
                 until it is made again, as the daemon's restart does."
            }
            F::BuildMemoryFloor => {
                "A build that has its slot waits until the machine has this much free memory."
            }
            F::BuildOutputCap => {
                "The most disk one agent's cargo target directories may take, in its worktree, \
                 sandbox home and sandbox /tmp. Past it, the agent's next turn says to run \
                 cargo clean or remove them. 0 limits nothing."
            }
            F::BuildCleanupMargin => {
                "When free disk falls below the disk floor plus this, the daemon removes the \
                 cargo target directories of agents that are idle or between tasks, largest \
                 first, until it is above again. An agent mid-turn, running a process or \
                 holding a build is never touched."
            }
            F::DecisionThreshold => {
                "A decision model's answer less sure than this has its risk raised one level. \
                 From 50 to 95."
            }
            F::DesktopNotifications => {
                "The desktop app shows a notification for each new thing that waits for you."
            }
        }
    }

    pub fn ask_before_on(self) -> Option<&'static str> {
        (self == Field::RunWithoutSandbox).then_some(
            "Run every connection as you, with no sandbox? Anything an agent runs could then read \
             or change your files and logins and reach the network directly.",
        )
    }

    pub fn shown(self, s: &DaemonSettings) -> String {
        use Field as F;
        let share = |p: Percent| format!("{}%", p.value());
        let on = |b: bool| if b { "On" } else { "Off" }.to_owned();
        match self {
            F::RetireAtContext => share(s.retire_at_context),
            F::CompactAtContext => share(s.compact_at_context),
            F::RetireAfterTasks => s.retire_after_tasks.to_string(),
            F::RetireAfterAge => words::duration(s.retire_after_age),
            F::StallTimeout => words::duration(s.stall_timeout),
            F::UpgradeWait => words::duration(s.upgrade_wait),
            F::LastTurnLimit => words::duration(s.last_turn_limit),
            F::TurnsWithoutProgress => s.turns_without_progress.to_string(),
            F::StartPackShare => share(s.start_pack_share),
            F::CoolOff => words::duration(s.cool_off),
            F::TerminalConnectionsPerLogin => s.terminal_connections_per_login.to_string(),
            F::NewWorkBelow => share(s.new_work_below),
            F::LeadAndDelegatorsBelow => share(s.lead_and_delegators_below),
            F::LimitFallback => words::duration(s.limit_fallback),
            F::MemoryFloor => bytes(s.memory_floor),
            F::DiskFloor => bytes(s.disk_floor),
            F::ProjectsRoot => s
                .projects_root
                .as_ref()
                .map_or_else(|| DAEMON_ROOT.to_owned(), |p| p.display().to_string()),
            F::DefaultWaitDeadline => words::duration(s.default_wait_deadline),
            F::MinimumRepeat => words::duration(s.minimum_repeat.get()),
            F::StuckReviewAfter => words::duration(s.stuck_review_after),
            F::StuckQueueAfter => words::duration(s.stuck_queue_after),
            F::StuckConnectionAfter => words::duration(s.stuck_connection_after),
            F::StuckRenudgeAfter => words::duration(s.stuck_renudge_after),
            F::SandboxPrograms if s.sandbox_programs.is_empty() => "none".to_owned(),
            F::SandboxPrograms => paths(&s.sandbox_programs),
            F::RunWithoutSandbox => on(s.run_without_sandbox),
            F::BuildSlots => s.build_slots.to_string(),
            F::BuildSlotsDir => s
                .build_slots_dir
                .as_ref()
                .map_or_else(|| OWN_SLOTS.to_owned(), |p| p.display().to_string()),
            F::BuildMemoryFloor => bytes(s.build_memory_floor),
            F::BuildOutputCap => bytes(s.build_output_cap),
            F::BuildCleanupMargin => bytes(s.build_cleanup_margin),
            F::DecisionThreshold => share(s.decision_threshold),
            F::DesktopNotifications => on(s.desktop_notifications),
        }
    }

    pub fn typed(self, s: &DaemonSettings) -> String {
        match self {
            Field::ProjectsRoot if s.projects_root.is_none() => String::new(),
            Field::SandboxPrograms if s.sandbox_programs.is_empty() => String::new(),
            Field::BuildSlotsDir if s.build_slots_dir.is_none() => String::new(),
            _ => self.shown(s),
        }
    }

    pub fn name(self) -> &'static str {
        use Field as F;
        match self {
            F::RetireAtContext => "retire_at_context",
            F::CompactAtContext => "compact_at_context",
            F::RetireAfterTasks => "retire_after_tasks",
            F::RetireAfterAge => "retire_after_age",
            F::StallTimeout => "stall_timeout",
            F::UpgradeWait => "upgrade_wait",
            F::LastTurnLimit => "last_turn_limit",
            F::TurnsWithoutProgress => "turns_without_progress",
            F::StartPackShare => "start_pack_share",
            F::CoolOff => "cool_off",
            F::TerminalConnectionsPerLogin => "terminal_connections_per_login",
            F::NewWorkBelow => "new_work_below",
            F::LeadAndDelegatorsBelow => "lead_and_delegators_below",
            F::LimitFallback => "limit_fallback",
            F::MemoryFloor => "memory_floor",
            F::DiskFloor => "disk_floor",
            F::ProjectsRoot => "projects_root",
            F::DefaultWaitDeadline => "default_wait_deadline",
            F::MinimumRepeat => "minimum_repeat",
            F::StuckReviewAfter => "stuck_review_after",
            F::StuckQueueAfter => "stuck_queue_after",
            F::StuckConnectionAfter => "stuck_connection_after",
            F::StuckRenudgeAfter => "stuck_renudge_after",
            F::SandboxPrograms => "sandbox_programs",
            F::RunWithoutSandbox => "run_without_sandbox",
            F::BuildSlots => "build_slots",
            F::BuildSlotsDir => "build_slots_dir",
            F::BuildMemoryFloor => "build_memory_floor",
            F::BuildOutputCap => "build_output_cap",
            F::BuildCleanupMargin => "build_cleanup_margin",
            F::DecisionThreshold => "decision_threshold",
            F::DesktopNotifications => "desktop_notifications",
        }
    }

    pub fn switched(self, on: bool) -> Option<DaemonSetting> {
        match self {
            Field::RunWithoutSandbox => Some(DaemonSetting::RunWithoutSandbox(on)),
            Field::DesktopNotifications => Some(DaemonSetting::DesktopNotifications(on)),
            _ => None,
        }
    }

    pub fn is_on(self, s: &DaemonSettings) -> Option<bool> {
        match self {
            Field::RunWithoutSandbox => Some(s.run_without_sandbox),
            Field::DesktopNotifications => Some(s.desktop_notifications),
            _ => None,
        }
    }

    pub fn setting(self, s: &DaemonSettings) -> Option<DaemonSetting> {
        use DaemonSetting as S;
        use Field as F;
        Some(match self {
            F::RetireAtContext => S::RetireAtContext(s.retire_at_context),
            F::CompactAtContext => S::CompactAtContext(s.compact_at_context),
            F::RetireAfterTasks => S::RetireAfterTasks(s.retire_after_tasks),
            F::RetireAfterAge => S::RetireAfterAge(s.retire_after_age),
            F::StallTimeout => S::StallTimeout(s.stall_timeout),
            F::UpgradeWait => S::UpgradeWait(s.upgrade_wait),
            F::LastTurnLimit => S::LastTurnLimit(s.last_turn_limit),
            F::TurnsWithoutProgress => S::TurnsWithoutProgress(s.turns_without_progress),
            F::StartPackShare => S::StartPackShare(s.start_pack_share),
            F::CoolOff => S::CoolOff(s.cool_off),
            F::TerminalConnectionsPerLogin => {
                S::TerminalConnectionsPerLogin(s.terminal_connections_per_login)
            }
            F::NewWorkBelow => S::NewWorkBelow(s.new_work_below),
            F::LeadAndDelegatorsBelow => S::LeadAndDelegatorsBelow(s.lead_and_delegators_below),
            F::LimitFallback => S::LimitFallback(s.limit_fallback),
            F::MemoryFloor => S::MemoryFloor(s.memory_floor),
            F::DiskFloor => S::DiskFloor(s.disk_floor),
            F::ProjectsRoot => S::ProjectsRoot(s.projects_root.clone()?),
            F::DefaultWaitDeadline => S::DefaultWaitDeadline(s.default_wait_deadline),
            F::MinimumRepeat => S::MinimumRepeat(s.minimum_repeat),
            F::StuckReviewAfter => S::StuckReviewAfter(s.stuck_review_after),
            F::StuckQueueAfter => S::StuckQueueAfter(s.stuck_queue_after),
            F::StuckConnectionAfter => S::StuckConnectionAfter(s.stuck_connection_after),
            F::StuckRenudgeAfter => S::StuckRenudgeAfter(s.stuck_renudge_after),
            F::SandboxPrograms => S::SandboxPrograms(s.sandbox_programs.clone()),
            F::RunWithoutSandbox => S::RunWithoutSandbox(s.run_without_sandbox),
            F::BuildSlots => S::BuildSlots(s.build_slots),
            F::BuildSlotsDir => S::BuildSlotsDir(s.build_slots_dir.clone()),
            F::BuildMemoryFloor => S::BuildMemoryFloor(s.build_memory_floor),
            F::BuildOutputCap => S::BuildOutputCap(s.build_output_cap),
            F::BuildCleanupMargin => S::BuildCleanupMargin(s.build_cleanup_margin),
            F::DecisionThreshold => S::DecisionThreshold(s.decision_threshold),
            F::DesktopNotifications => S::DesktopNotifications(s.desktop_notifications),
        })
    }

    pub fn reset(self) -> Option<DaemonSetting> {
        self.setting(&DaemonSettings::default())
    }

    pub fn at_default(self, s: &DaemonSettings) -> bool {
        self.shown(s) == self.shown(&DaemonSettings::default())
    }

    pub fn parse(self, text: &str) -> Result<DaemonSetting, String> {
        use DaemonSetting as S;
        use Field as F;
        let text = text.trim();
        Ok(match self {
            F::RetireAtContext => S::RetireAtContext(share(text)?),
            F::CompactAtContext => S::CompactAtContext(share(text)?),
            F::RetireAfterTasks => S::RetireAfterTasks(count(text)?),
            F::RetireAfterAge => S::RetireAfterAge(time(text)?),
            F::StallTimeout => S::StallTimeout(time(text)?),
            F::UpgradeWait => S::UpgradeWait(time(text)?),
            F::LastTurnLimit => S::LastTurnLimit(time(text)?),
            F::TurnsWithoutProgress => S::TurnsWithoutProgress(count(text)?),
            F::StartPackShare => S::StartPackShare(share(text)?),
            F::CoolOff => S::CoolOff(time(text)?),
            F::TerminalConnectionsPerLogin => S::TerminalConnectionsPerLogin(count(text)?),
            F::NewWorkBelow => S::NewWorkBelow(share(text)?),
            F::LeadAndDelegatorsBelow => S::LeadAndDelegatorsBelow(share(text)?),
            F::LimitFallback => S::LimitFallback(time(text)?),
            F::MemoryFloor => S::MemoryFloor(parse_bytes(text)?),
            F::DiskFloor => S::DiskFloor(parse_bytes(text)?),
            F::ProjectsRoot => S::ProjectsRoot(folder(text)?),
            F::DefaultWaitDeadline => S::DefaultWaitDeadline(time(text)?),
            F::MinimumRepeat => S::MinimumRepeat(
                Interval::new(time(text)?).map_err(|_| "A repeat must be above zero".to_owned())?,
            ),
            F::StuckReviewAfter => S::StuckReviewAfter(time(text)?),
            F::StuckQueueAfter => S::StuckQueueAfter(time(text)?),
            F::StuckConnectionAfter => S::StuckConnectionAfter(time(text)?),
            F::StuckRenudgeAfter => S::StuckRenudgeAfter(time(text)?),
            F::SandboxPrograms => S::SandboxPrograms(path_list(text)),
            F::RunWithoutSandbox => S::RunWithoutSandbox(switch(text)?),
            F::BuildSlots => S::BuildSlots(count(text)?),
            F::BuildSlotsDir if text.is_empty() => S::BuildSlotsDir(None),
            F::BuildSlotsDir => S::BuildSlotsDir(Some(folder(text)?)),
            F::BuildMemoryFloor => S::BuildMemoryFloor(parse_bytes(text)?),
            F::BuildOutputCap => S::BuildOutputCap(parse_bytes(text)?),
            F::BuildCleanupMargin => S::BuildCleanupMargin(parse_bytes(text)?),
            F::DecisionThreshold => S::DecisionThreshold(share(text)?),
            F::DesktopNotifications => S::DesktopNotifications(switch(text)?),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub field: Field,
    pub now: String,
    pub typed: String,
    pub default: String,
    pub at_default: bool,
    pub on: Option<bool>,
}

impl Row {
    pub fn default_words(&self) -> String {
        if self.at_default {
            "the default".to_owned()
        } else {
            format!("default {}", self.default)
        }
    }
}

pub fn rows(s: &DaemonSettings) -> Vec<Row> {
    let defaults = DaemonSettings::default();
    Field::ALL
        .into_iter()
        .map(|field| Row {
            field,
            now: field.shown(s),
            typed: field.typed(s),
            default: field.shown(&defaults),
            at_default: field.at_default(s),
            on: field.is_on(s),
        })
        .collect()
}

pub mod decision {
    use x100_core::decision::DecisionProvider;
    use x100_core::settings::DaemonSettings;

    use crate::words;

    pub const LABEL: &str = "Decision models";

    pub const ABOUT: &str = "A connected decision model that is on classifies the actions no rule \
         covers and rates each new project's first message. With none on, an unruled read goes \
         through and an unruled write waits for you.";

    pub const NEEDS_KEY: &str = "Connecting a decision model, or removing one, takes its key, \
         which only the desktop app takes.";

    pub const ALL: [DecisionProvider; 3] = [
        DecisionProvider::Gemini,
        DecisionProvider::OpenAi,
        DecisionProvider::Jev,
    ];

    pub fn name(p: DecisionProvider) -> &'static str {
        match p {
            DecisionProvider::Gemini => "gemini",
            DecisionProvider::OpenAi => "openai",
            DecisionProvider::Jev => "jev",
        }
    }

    pub fn connected(s: &DaemonSettings) -> Vec<(DecisionProvider, bool)> {
        s.decision_models
            .iter()
            .map(|m| (m.provider, m.enabled))
            .collect()
    }

    pub fn shown(s: &DaemonSettings) -> String {
        let all = connected(s);
        if all.is_empty() {
            return "none connected".to_owned();
        }
        all.into_iter()
            .map(|(p, on)| {
                format!(
                    "{}, {}",
                    words::decision_provider(p),
                    if on { "on" } else { "off" }
                )
            })
            .collect::<Vec<_>>()
            .join("; ")
    }

    pub fn parse(text: &str) -> Result<(DecisionProvider, bool), String> {
        let mut parts = text.split_whitespace();
        let (Some(model), Some(state), None) = (parts.next(), parts.next(), parts.next()) else {
            return Err(format!(
                "{} is not a decision model and on or off: write it as gemini off",
                crate::wording::quote(text)
            ));
        };
        let provider = ALL
            .into_iter()
            .find(|p| name(*p).eq_ignore_ascii_case(model))
            .ok_or_else(|| {
                format!(
                    "{} is not a decision model: write gemini, openai or jev",
                    crate::wording::quote(model)
                )
            })?;
        Ok((provider, super::switch(state)?))
    }
}

fn share(text: &str) -> Result<Percent, String> {
    text.trim_end_matches('%')
        .trim()
        .parse::<u8>()
        .ok()
        .and_then(|n| Percent::new(n).ok())
        .ok_or_else(|| {
            format!(
                "{} is not a share: write a whole number from 0 to 100",
                crate::wording::quote(text)
            )
        })
}

fn count(text: &str) -> Result<u32, String> {
    text.parse()
        .map_err(|_| format!("{} is not a whole number", crate::wording::quote(text)))
}

fn time(text: &str) -> Result<Duration, String> {
    words::parse_duration(text).ok_or_else(|| {
        format!(
            "{} is not a length of time: write it as 10m, 2h or 90s",
            crate::wording::quote(text)
        )
    })
}

fn folder(text: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(text);
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(format!(
            "{} is not an absolute path: write it from /",
            crate::wording::quote(text)
        ))
    }
}

fn path_list(text: &str) -> Vec<PathBuf> {
    if text.eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    text.split([':', '\n'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .collect()
}

fn paths(list: &[PathBuf]) -> String {
    list.iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(":")
}

fn switch(text: &str) -> Result<bool, String> {
    match text.to_ascii_lowercase().as_str() {
        "on" | "yes" | "y" => Ok(true),
        "off" | "no" | "n" => Ok(false),
        _ => Err(format!(
            "{} is neither on nor off",
            crate::wording::quote(text)
        )),
    }
}

pub fn bytes(b: ByteCount) -> String {
    const MIB: u64 = 1 << 20;
    const GIB: u64 = 1 << 30;
    match b.0 {
        n if n >= GIB && n % GIB == 0 => format!("{}G", n / GIB),
        n if n >= MIB && n % MIB == 0 => format!("{}M", n / MIB),
        n => format!("{n}B"),
    }
}

pub(crate) fn parse_bytes(text: &str) -> Result<ByteCount, String> {
    let t = text.trim().to_ascii_lowercase();
    let strip = |ends: &[&str]| ends.iter().find_map(|e| t.strip_suffix(e));
    let (number, shift) = if let Some(n) = strip(&["gib", "gb", "g"]) {
        (n, 30)
    } else if let Some(n) = strip(&["mib", "mb", "m"]) {
        (n, 20)
    } else if let Some(n) = strip(&["b"]) {
        (n, 0)
    } else {
        ("", 0)
    };
    number
        .trim()
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(1 << shift))
        .map(ByteCount)
        .ok_or_else(|| {
            format!(
                "{} is not a size: write it as 50G or 512M",
                crate::wording::quote(text)
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use x100_core::testing::RETIRED_TITLE;

    #[test]
    fn no_setting_words_say_the_retired_title() {
        let words = |f: Field| format!("{} {}", f.label(), f.about());
        for field in Field::ALL {
            let text = words(field).to_lowercase();
            assert!(
                !text.contains(RETIRED_TITLE),
                "`{}` says the retired title",
                field.name()
            );
        }
        for group in Group::ALL {
            assert!(!group.title().to_lowercase().contains(RETIRED_TITLE));
        }
    }

    fn changed() -> DaemonSettings {
        DaemonSettings {
            retire_at_context: Percent::new(60).unwrap(),
            compact_at_context: Percent::new(35).unwrap(),
            retire_after_tasks: 7,
            retire_after_age: Duration::from_secs(3600),
            stall_timeout: Duration::from_secs(600),
            upgrade_wait: Duration::from_secs(300),
            default_wait_deadline: Duration::from_secs(7200),
            minimum_repeat: Interval::new(Duration::from_secs(60)).unwrap(),
            start_pack_share: Percent::new(40).unwrap(),
            last_turn_limit: Duration::from_secs(240),
            turns_without_progress: 5,
            stuck_review_after: Duration::from_secs(1800),
            stuck_queue_after: Duration::from_secs(3 * 3600),
            stuck_connection_after: Duration::from_secs(2 * 3600),
            stuck_renudge_after: Duration::from_secs(8 * 3600),
            cool_off: Duration::from_secs(1200),
            terminal_connections_per_login: 2,
            new_work_below: Percent::new(80).unwrap(),
            lead_and_delegators_below: Percent::new(95).unwrap(),
            limit_fallback: Duration::from_secs(1800),
            memory_floor: ByteCount::gib(4),
            disk_floor: ByteCount::gib(70),
            projects_root: Some("/srv/x100".into()),
            run_without_sandbox: true,
            sandbox_programs: vec!["/opt/tool".into()],
            build_slots: 3,
            build_slots_dir: Some("/srv/slots".into()),
            build_memory_floor: ByteCount::gib(4),
            build_output_cap: ByteCount::gib(40),
            build_cleanup_margin: ByteCount::gib(15),
            decision_models: Vec::new(),
            homebox: None,
            gitlab: false,
            github: None,
            decision_threshold: Percent::new(80).unwrap(),
            desktop_notifications: false,
            accounts: Vec::new(),
        }
    }

    #[test]
    fn every_setting_the_daemon_takes_is_here() {
        let want = changed();
        let mut got = DaemonSettings::default();
        for field in Field::ALL {
            assert!(
                !field.at_default(&want),
                "{field:?} differs from its default"
            );
            got.set(field.setting(&want).expect("a value of its own"));
        }
        assert_eq!(got, want);
        for field in Field::ALL {
            let json = serde_json::to_value(field.setting(&want).unwrap()).unwrap();
            let key = json.as_object().and_then(|o| o.keys().next().cloned());
            assert_eq!(key.as_deref(), Some(field.name()), "{field:?}");
            if let Some(on) = field.is_on(&want) {
                assert_eq!(field.switched(on), field.setting(&want));
            }
        }
        let mut groups: Vec<Group> = Field::ALL.iter().map(|f| f.group()).collect();
        groups.dedup();
        assert_eq!(
            groups,
            Group::ALL,
            "each group's settings are together, in order"
        );
    }

    #[test]
    fn each_default_reads_back_as_the_change_that_resets_it() {
        let d = DaemonSettings::default();
        for field in Field::ALL {
            match field.reset() {
                Some(reset) => {
                    assert_eq!(field.parse(&field.typed(&d)), Ok(reset), "{field:?}");
                }
                None => assert_eq!(field, Field::ProjectsRoot),
            }
            assert!(field.at_default(&d));
        }
    }

    #[test]
    fn a_typed_value_is_read_as_the_builder_means_it() {
        let set = |f: Field, t: &str| f.parse(t);
        assert_eq!(
            set(Field::StallTimeout, "10"),
            Ok(DaemonSetting::StallTimeout(Duration::from_secs(600)))
        );
        assert_eq!(
            set(Field::StallTimeout, "1h 30m"),
            Ok(DaemonSetting::StallTimeout(Duration::from_secs(5400)))
        );
        assert_eq!(
            set(Field::DiskFloor, "70G"),
            Ok(DaemonSetting::DiskFloor(ByteCount::gib(70)))
        );
        assert_eq!(
            set(Field::MemoryFloor, "512 MB"),
            Ok(DaemonSetting::MemoryFloor(ByteCount::mib(512)))
        );
        assert_eq!(
            set(Field::NewWorkBelow, "85%"),
            Ok(DaemonSetting::NewWorkBelow(Percent::new(85).unwrap()))
        );
        assert_eq!(
            set(Field::SandboxPrograms, "/opt/a:/opt/b"),
            Ok(DaemonSetting::SandboxPrograms(vec![
                "/opt/a".into(),
                "/opt/b".into()
            ]))
        );
        assert_eq!(
            set(Field::SandboxPrograms, "none"),
            Ok(DaemonSetting::SandboxPrograms(vec![]))
        );
        for (field, bad, says) in [
            (Field::StallTimeout, "soon", "not a length of time"),
            (Field::DiskFloor, "50", "not a size"),
            (Field::DiskFloor, "lots", "not a size"),
            (Field::NewWorkBelow, "120", "not a share"),
            (Field::RetireAfterTasks, "-1", "not a whole number"),
            (Field::ProjectsRoot, "x100", "not an absolute path"),
            (Field::MinimumRepeat, "0", "above zero"),
        ] {
            let why = set(field, bad).expect_err(bad);
            assert!(why.contains(says), "{bad}: {why}");
        }
    }

    #[test]
    fn a_decision_model_is_switched_by_its_name() {
        use x100_core::decision::DecisionProvider;
        assert_eq!(
            decision::parse("gemini off"),
            Ok((DecisionProvider::Gemini, false))
        );
        assert_eq!(
            decision::parse("OpenAI on"),
            Ok((DecisionProvider::OpenAi, true))
        );
        assert!(decision::parse("gemini").is_err());
        assert!(decision::parse("claude on").is_err());
        assert!(decision::parse("jev maybe").is_err());
        for p in decision::ALL {
            let json = serde_json::to_value(p).unwrap();
            assert_eq!(
                json.as_str(),
                Some(decision::name(p)),
                "the protocol's name"
            );
        }
        assert_eq!(
            decision::shown(&DaemonSettings::default()),
            "none connected"
        );
    }

    #[test]
    fn a_size_reads_as_it_is_written() {
        for b in [ByteCount::gib(50), ByteCount::mib(512), ByteCount(1000)] {
            assert_eq!(parse_bytes(&bytes(b)), Ok(b));
        }
    }
}
