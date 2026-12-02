//! Finding and allocating drivers, budgets, cool-offs, and the upkeep of warm drivers.
//!
//! Everything here is a pure function of the folded states: the daemon's (harnesses, machines,
//! cool-offs, usage windows, settings) and the project's (team, ranges, budgets, spend, drivers),
//! plus three things only the running daemon knows: which harnesses it can start ([`Installed`]),
//! how many live drivers every project together holds on each machine and login ([`Occupancy`]),
//! and the machine's free memory and disk ([`World::room`]). Which login a
//! harness runs on, and the cap per login, are in the daemon's log. The log is the
//! record, so nothing here is stored; the orchestrator calls these and appends what they decide.
//!
//! - [`choose`]: the first compatible choice in task-list or tier order, keeping a warm driver
//!   at the same priority, or every reason no driver fits. [`rules`] checks compatibility.
//! - [`upkeep`]: what becomes of a warm driver between turns: kept or ended. Whether it compacts,
//!   or is replaced because its context is past the daemon's share, is decided with its agent's
//!   next turn, in [`choose`].
//! - [`hand_off`]: why a healthy driver mid-task should hand its task to another.
//! - [`bill`]: who pays for a turn and which budgets the charge reaches.
//! - [`cool_off`] and [`cool_off_over`]: a harness and model cooling off for every project.
//! - [`rank`]: which work goes first when capacity is short, and where a usage window stops it.
//! - [`floor`]: the least tier the chief's new drivers run on, from the rating of the
//!   builder's first message.
//! - [`heard`], [`spent`] and [`window_reset`]: an account's usage windows as its harness reports
//!   them, a limit reached, and the reset that lets queued work start again. [`release`] is the
//!   builder ending a hold that x100 set wrongly.

mod choose;
mod cool;
mod ledger;
mod rank;
mod rules;
mod tier;
mod upkeep;
mod usage;
mod world;

pub use choose::{Choice, Compact, Decision, Ending, Need, Warm, choose};
pub use cool::{cool_off, cool_off_over};
pub use ledger::{Billed, bill};
pub use rank::{Rank, Role, rank};
pub use rules::{Pick, needs, pick_for};
pub use tier::{floor, leaf_tier};
pub use upkeep::{
    DEFAULT_WARM, LONG_CACHE_LIFETIME, Upkeep, hand_off, has_active_tasks, upkeep, warm_until,
    warm_until_with,
};
pub use usage::{
    FIRST_HOLD, NotHeld, REHEAR, Released, backoff, heard, release, spent, turn_completed,
    window_reset,
};
pub use world::{Installed, Managers, Occupancy, Slot, World, slot};
