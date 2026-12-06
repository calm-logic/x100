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

pub const MCP_TOOL_TIMEOUT_MS: u64 = 600_000;

pub const AUTOCOMPACT_PCT: u8 = 75;

pub use failure::{classify_antigravity, classify_claude, classify_codex, is_prompt_too_long};
pub use handle::{DriverControl, DriverHandle, DriverInfo, InputError};
pub use harness::{
    ApiKey, CommandLine, CommandWrapper, DriverSpec, Expose, Harness, LoginPlace, Permissions,
    SpawnHook, StallPolicy, StartError, ToolEndpoint,
};
pub use output::{Decision, DriverOutput, PermissionId, PermissionRequest, Spent, TurnEnd};
pub use process::group_is_empty;
