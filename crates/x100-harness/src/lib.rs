pub mod antigravity;
pub mod catalog;
pub mod claude;
pub mod codex;
mod entry;
mod failure;
pub mod fake;
mod handle;
mod harness;
mod http;
pub mod limits;
mod output;
mod process;
mod protocol;
#[cfg(test)]
mod replay_store_tests;
mod source;
mod supervisor;
pub mod terminal;
#[cfg(feature = "testing")]
pub mod testing;
#[cfg(test)]
mod tool_usage_tests;
mod version;
mod wire;

pub const MCP_TOOL_TIMEOUT_MS: u64 = 600_000;

pub const AUTOCOMPACT_PCT: u8 = 75;

pub const AUTOCOMPACT_WINDOW: u64 = 200_000;

pub const LONG_AUTOCOMPACT_WINDOW: u64 = 300_000;

pub use entry::Entry;
pub use failure::{classify_antigravity, classify_claude, classify_codex, is_prompt_too_long};
pub use handle::{ConnectionControl, ConnectionHandle, ConnectionInfo, InputError};
pub use harness::{
    ApiKey, CommandLine, CommandWrapper, ConnectionSpec, Expose, Harness, LoginPlace, Permissions,
    SpawnHook, StallPolicy, StartError, ToolEndpoint,
};
pub use output::{ConnectionOutput, Decision, PermissionId, PermissionRequest, Spent, TurnEnd};
pub use process::group_is_empty;
