//! What the Budget tab shows of capacity, for both interfaces: each login's usage windows with how
//! full they are and when they reset, the project's queued work with why and when it is expected
//! to start, and the machine's memory and disk against the daemon's floors.

use x100_core::agent::{AgentState, Position, Waiting};
use x100_core::capacity::{Account, ByteCount, Room};
use x100_core::driver::DriverWait;
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::time::Timestamp;
use x100_proto::MachineRoom;

use crate::words;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapacityView {
    pub allowances: Vec<AllowanceRow>,
    pub queue: Vec<QueuedRow>,
    pub machine: Option<MachineRow>,
}

/// One account the project can run on, with its windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowanceRow {
    pub name: String,
    pub windows: Vec<WindowRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowRow {
    pub name: String,
    pub used: u8,
    pub resets_at: Option<Timestamp>,
    pub heard: Timestamp,
    /// What the harness said when a turn stopped on it.
    pub limit: Option<String>,
    /// Past where new workers stop starting.
    pub holding: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedRow {
    pub agent: String,
    pub task: Option<String>,
    /// The reasons, in the Log's words.
    pub why: String,
    pub expected: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineRow {
    pub name: String,
    pub room: Option<Room>,
    pub memory_floor: ByteCount,
    pub disk_floor: ByteCount,
    pub live: u32,
    pub cap: u32,
}

impl CapacityView {
    /// The accounts of the harnesses the project allows, and any other that has reported
    /// windows; the agents queued for capacity, in the order they will start; and the machine,
    /// once its room has been asked for.
    pub fn read(
        project: &ProjectState,
        daemon: &DaemonState,
        room: Option<&MachineRoom>,
    ) -> CapacityView {
        let settings = daemon.settings();
        let mut accounts: Vec<Account> = Vec::new();
        let allowed = project.project().map(|p| &p.settings.allowed);
        for h in daemon.harnesses() {
            let used = allowed.is_some_and(|a| a.contains(&h.id));
            let account = Account::of(h);
            if used && !accounts.contains(&account) {
                accounts.push(account);
            }
        }
        for a in daemon.allowances() {
            if !accounts.contains(&a.account) && !a.windows.is_empty() {
                accounts.push(a.account.clone());
            }
        }
        let allowances = accounts
            .iter()
            .map(|account| AllowanceRow {
                name: words::account(daemon, account),
                windows: daemon
                    .windows(account)
                    .iter()
                    .map(|w| WindowRow {
                        // A window that holds back only some models names them.
                        name: match &w.window.models {
                            Some(models) => format!(
                                "{} ({})",
                                w.window.name,
                                models
                                    .iter()
                                    .map(|m| m.0.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ),
                            None => w.window.name.clone(),
                        },
                        used: w.window.used.value(),
                        resets_at: w.window.resets_at,
                        heard: w.heard,
                        limit: w.limit.clone(),
                        holding: w.window.used >= settings.new_work_below,
                    })
                    .collect(),
            })
            .collect();
        let names = crate::wording::Names {
            project,
            daemon,
            files: &Default::default(),
        };
        // The order the queue starts in, as far as the records say it: the chief, then the
        // leads, then the workers, each by its delegator's mark, then the oldest task first.
        let place = |a: &x100_core::fold::AgentRecord| {
            let role = match project.project().and_then(|p| p.team.position(a.id)) {
                Some(Position::Ceo { .. }) => 0,
                Some(Position::Lead { .. }) => 1,
                _ => 2,
            };
            let task = project.current_task(a.id);
            (
                role,
                std::cmp::Reverse(task.map(|t| t.priority).unwrap_or_default()),
                task.map_or(usize::MAX, |t| t.seq),
            )
        };
        let mut queue: Vec<(_, QueuedRow)> = project
            .agents()
            .filter_map(|a| {
                let AgentState::Waiting(Waiting::ForDriver(why)) = &a.state else {
                    return None;
                };
                let DriverWait::Queued { expected } = DriverWait::of(why) else {
                    return None;
                };
                let reasons: Vec<String> = why
                    .iter()
                    .filter(|w| w.is_capacity())
                    .map(|w| crate::wording::incompatible(&names, w))
                    .collect();
                let task = project.current_task(a.id);
                let row = QueuedRow {
                    agent: a.role.clone(),
                    task: task.map(|t| t.task.title.clone()),
                    why: reasons.join("; "),
                    expected,
                };
                Some((place(a), row))
            })
            .collect();
        queue.sort_by_key(|(place, _)| *place);
        let machine = room.map(|r| {
            let m = daemon.machines().find(|m| m.id == r.machine);
            MachineRow {
                name: words::machine(daemon, r.machine),
                room: r.room,
                memory_floor: settings.memory_floor,
                disk_floor: settings.disk_floor,
                live: r.live,
                cap: m.map_or(0, |m| m.cap),
            }
        });
        CapacityView {
            allowances,
            queue: queue.into_iter().map(|(_, r)| r).collect(),
            machine,
        }
    }
}

impl WindowRow {
    /// "96% used, resets 11 Nov 10:00:00", or "spent until …" once a turn stopped on it.
    pub fn summary(&self) -> String {
        let resets = self.resets_at.map_or_else(
            || "reset time not known".into(),
            |at| format!("resets {}", words::moment(at)),
        );
        match self.used {
            100 => format!("spent, {resets}"),
            used => format!("{used}% used, {resets}"),
        }
    }
}

impl QueuedRow {
    pub fn expected(&self) -> String {
        self.expected.map_or_else(
            || "when a driver ends".into(),
            |at| format!("expected {}", words::moment(at)),
        )
    }
}

impl MachineRow {
    pub fn memory(&self) -> String {
        match self.room {
            Some(r) => format!(
                "{} free of {}, floor {}",
                r.memory_free, r.memory_total, self.memory_floor
            ),
            None => "not measured".into(),
        }
    }

    pub fn disk(&self) -> String {
        match self.room {
            Some(r) => format!(
                "{} free of {}, floor {}",
                r.disk_free, r.disk_total, self.disk_floor
            ),
            None => "not measured".into(),
        }
    }

    pub fn memory_low(&self) -> bool {
        self.room.is_some_and(|r| r.memory_free < self.memory_floor)
    }

    pub fn disk_low(&self) -> bool {
        self.room.is_some_and(|r| r.disk_free < self.disk_floor)
    }

    /// Share of memory in use, for a meter.
    pub fn memory_used(&self) -> u8 {
        self.room.map_or(0, |r| used(r.memory_free, r.memory_total))
    }

    pub fn disk_used(&self) -> u8 {
        self.room.map_or(0, |r| used(r.disk_free, r.disk_total))
    }
}

fn used(free: ByteCount, total: ByteCount) -> u8 {
    if total.0 == 0 {
        return 0;
    }
    (u128::from(total.0.saturating_sub(free.0)) * 100 / u128::from(total.0)).min(100) as u8
}
