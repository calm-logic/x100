mod encode;
mod keychain;
mod proxy;
mod redact;
mod refs;
mod scope;
mod seal;
mod secret;
mod store;
mod wrapper;

use std::path::PathBuf;

use x100_core::id::CredentialRef;

pub use keychain::{Keychain, NoKeychain, OsKeychain, Unavailable};
pub use proxy::{
    Admission, Admit, Authority, CallMethod, Called, DaemonCall, EgressOutcome, EgressReport,
    EnvironmentCall, Proxy, ProxyConfig, Resolved, Route, Scheme, UpstreamTrust, sandbox_env,
};
pub use redact::{RedactStream, Redactor};
pub use scope::Requester;
pub use seal::{KeySource, write_atomic};
pub use secret::SecretValue;
pub use store::Vault;
pub use wrapper::{WrapError, WrapOutput, WrapRequest, Wrapper};

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("{0}: {1}")]
    Io(PathBuf, std::io::Error),
    #[error("the vault's key is missing: {0}")]
    KeyMissing(String),
    #[error("the vault's key does not open {0}: the key is wrong or the file was changed")]
    WrongKey(PathBuf),
    #[error("the vault's key is in the OS keychain, which cannot be reached: {0}")]
    KeychainUnavailable(String),
    #[error("{0} can be read by others (mode {1:o}); it must be 600")]
    KeyFileExposed(PathBuf, u32),
    #[error("{0}")]
    Corrupt(String),
    #[error("no credential {0}")]
    Unknown(CredentialRef),
    #[error("a credential {0} already exists")]
    Exists(CredentialRef),
    #[error("a value must be at least {0} bytes, or it cannot be told apart in output")]
    TooShort(usize),
    #[error("certificate: {0}")]
    Certificate(String),
}
