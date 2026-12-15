mod address;
mod keys;
mod log;
mod marks;
mod operation;
mod options;
mod script;
mod ssh;
#[cfg(feature = "testing")]
pub mod standin;
mod talk;
mod unreachable;

pub use address::{Address, Target};
pub use keys::KeyError;
pub use marks::{Chunk, Kept, Stream};
pub use operation::{
    Command, Directory, Ending, Found, Limit, NotRun, OperationId, Outcome, Output, Run, RunError,
    Survivors, TextError,
};
pub use ssh::{Facts, Lifeline, Programs, Ssh, Unusable};
pub use unreachable::Unreachable;
