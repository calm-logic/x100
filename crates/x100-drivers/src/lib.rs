//! Drivers and harnesses.
//!
//! A harness is an agent program (Claude Code, Codex, Antigravity, or the scripted fake) and a
//! driver is one run of it: its processes, with one model at one effort level, working for one
//! agent. This crate starts drivers, streams what they do, feeds them input, and notices when they
//! fail. It records nothing: everything a driver emits goes to whoever holds its [`DriverHandle`],
//! which in x100 is the daemon.
//!
//! - [`Harness`] is the trait every harness implements: the models it offers, what it supports,
//!   and [`Harness::start`].
//! - [`DriverHandle`] yields [`DriverOutput`] and, through [`DriverControl`], takes input.
//! - [`claude::ClaudeCode`] runs Claude Code on stream-json, [`codex::Codex`] runs
//!   `codex app-server`, [`antigravity::Antigravity`] and [`antigravity::AntigravityLogin`] run
//!   `agy acp`, and [`fake::FakeHarness`] plays a script file (see [`fake::script`]).
//! - [`claude::ClaudeTerminal`] and [`codex::CodexTerminal`] run each harness's own terminal
//!   program on the builder's local login, in a pseudo-terminal, as harnesses of their own kind.
//!   They emit [`DriverOutput::Terminal`] chunks besides the outputs every driver emits, and
//!   [`terminal::Emulator`] replays those chunks into a screen.
//! - With the `testing` feature, `testing::FakeProvider` stands in for the providers' APIs.

pub mod antigravity;
pub mod catalog;
pub mod claude;
pub mod codex;
mod failure;
pub mod fake;
mod handle;
mod harness;
mod http;
pub mod limits;
mod output;
mod process;
mod protocol;
mod supervisor;
pub mod terminal;
#[cfg(feature = "testing")]
pub mod testing;
mod version;
mod wire;

/// How long a harness may keep one of the daemon's tool calls open, in milliseconds, set on every
/// driver that holds calls: well past the daemon's hold on a `wait` (four minutes), so the daemon
/// answers first.
pub const MCP_TOOL_TIMEOUT_MS: u64 = 600_000;

/// The share of its window at which Claude Code compacts by itself within a turn. x100 keeps a
/// driver under half its window between turns (`retire_at_context`); this catches one turn that
/// grows past the window, as reading a long build's output can, before the provider refuses it.
pub const AUTOCOMPACT_PCT: u8 = 75;

pub use failure::{classify_antigravity, classify_claude, classify_codex, is_prompt_too_long};
pub use handle::{DriverControl, DriverHandle, DriverInfo, InputError};
pub use harness::{
    ApiKey, CommandLine, CommandWrapper, DriverSpec, Expose, Harness, LoginPlace, Permissions,
    SpawnHook, StallPolicy, StartError, ToolEndpoint,
};
pub use output::{Decision, DriverOutput, PermissionId, PermissionRequest, Spent, TurnEnd};
pub use process::group_is_empty;
