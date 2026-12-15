mod address;
mod keys;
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
    Command, Directory, Found, NotRun, OperationId, Outcome, Output, Run, RunError, TextError,
};
pub use ssh::{Facts, Lifeline, Programs, Ssh, Unusable};
pub use unreachable::Unreachable;
