use serde::{Deserialize, Serialize};

use crate::capacity::{Account, Backoff, UsageWindow};
use crate::credential::{Credential, CredentialScope};
use crate::harness::{Blocked, CoolOff, Harness, HarnessModel, Machine, PassedOver};
use crate::id::{CredentialRef, HarnessId, JobId, MachineId, ProjectId};
use crate::job::{DaemonJob, Job, JobEvent};
use crate::settings::DaemonSetting;

/// An event in the daemon's log: what belongs to no project.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DaemonEvent {
    MachineAdded(Machine),
    MachineCapSet {
        machine: MachineId,
        cap: u32,
    },
    /// A scan of the machine changed what it found: the harnesses it can run, and those it passed
    /// over. The whole list replaces the old one.
    MachineHarnessesSet {
        machine: MachineId,
        harnesses: Vec<HarnessId>,
        passed_over: Vec<PassedOver>,
    },
    /// A harness was found on this machine, with its models, effort levels and prices.
    HarnessAdded(Harness),
    /// What a harness supports or offers changed. The whole record replaces the old one.
    HarnessUpdated(Harness),
    /// A harness and model failed in a way that looks like the provider's, and are skipped for
    /// every project until the cool-off ends. `ends` is the job that ends it.
    CoolOffStarted {
        cool_off: CoolOff,
        ends: JobId,
    },
    CoolOffEnded(HarnessModel),
    /// A driver of the harness failed in a way no driver of it gets past: the harness is kept out
    /// of every project, except for one driver at a time the daemon lets start to try it again,
    /// until it is unblocked. Recorded when the harness becomes blocked or its reason changes, not
    /// for each try that fails the same way.
    HarnessBlocked {
        harness: HarnessId,
        why: Blocked,
    },
    /// A turn on the harness completed, which proves it works again, so the daemon unblocked it. A
    /// new credential, or the harness found again, unblocks it too, without this.
    HarnessUnblocked {
        harness: HarnessId,
    },
    /// A refused key outlasted the daemon's tries for
    /// [`KEY_REFUSED_LIMIT`](crate::harness::KEY_REFUSED_LIMIT): it needs the builder,
    /// who is told. The daemon goes on trying, and the next try that works unblocks it.
    HarnessStillBlocked {
        harness: HarnessId,
    },
    /// What a harness reported of an account's usage windows. Each window named replaces what was
    /// known of it, and windows not named stay as they were. Recorded when a window changes by a
    /// whole point or more, when its reset time changes, or after a while unchanged, so the log
    /// says when each was last heard without a line per turn.
    UsageReported {
        account: Account,
        windows: Vec<UsageWindow>,
        /// What the harness said when a turn stopped on one of these windows: the login is spent
        /// until it resets. `None` for a report of how full the windows are.
        #[serde(default)]
        limit: Option<String>,
        /// Set when nothing gave the limit's reset: the account is held for its backoff, which
        /// the next such limit doubles.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        backoff: Option<Backoff>,
    },
    /// A turn completed on an account that had a backoff: the next limit with no reset given
    /// starts again from the shortest hold.
    BackoffReset {
        account: Account,
    },
    /// A usage window's reset time came: it is empty again.
    WindowReset {
        account: Account,
        window: String,
    },
    /// The value went to the vault. It is never in the log.
    CredentialAdded(Credential),
    /// A new value replaced the old one in the vault.
    CredentialReplaced {
        credential: CredentialRef,
    },
    CredentialScopeSet {
        credential: CredentialRef,
        scope: CredentialScope,
    },
    CredentialRemoved {
        credential: CredentialRef,
    },
    /// A project joined the daemon's list. Its own log, kept in the daemon's data directory under
    /// its id, holds the rest: its name, once it has one, and its code directory.
    ProjectAdded {
        project: ProjectId,
    },
    /// The builder hid the project from the sidebar's active list; it can be unarchived later.
    ProjectArchived {
        project: ProjectId,
    },
    /// The builder restored an archived project to the sidebar's active list.
    ProjectUnarchived {
        project: ProjectId,
    },
    /// The builder permanently deleted the project from the daemon's list.
    ProjectDeleted {
        project: ProjectId,
    },
    /// The builder changed one of the daemon's settings. Until the first change each is at its
    /// default.
    SettingChanged(DaemonSetting),
    JobScheduled(Job<DaemonJob>),
    Job {
        job: JobId,
        event: JobEvent,
    },
    /// The daemon moves onto a new build of itself, installed over its program.
    Upgrade(Upgrade),
}

/// A step of the daemon moving onto the program installed over its own, between agent turns.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Upgrade {
    /// The daemon's program was replaced on disk. The daemon, of `build`, starts again on the new
    /// one at the first moment no agent turn runs in any project.
    Pending { build: String },
    /// No such moment came within the `upgrade_wait` setting: no new turn starts, a held `wait`
    /// ends its turn, and the daemon starts again once the `turns` running end, or once the stall
    /// timeout has passed, when a turn still running is taken over by the new build.
    Draining { turns: u32 },
    /// The daemon of build `to` started in place of the one of build `from`.
    Started { from: String, to: String },
}
