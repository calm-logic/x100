use std::fmt;

use zeroize::Zeroizing;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the OS keychain is not available: {0}")]
pub struct Unavailable(pub String);

pub trait Keychain: Send + Sync {
    fn get(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Unavailable>;
    fn set(&self, account: &str, secret: &[u8]) -> Result<(), Unavailable>;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct NoKeychain;

impl Keychain for NoKeychain {
    fn get(&self, _: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Unavailable> {
        Err(Unavailable("no keychain was asked for".into()))
    }

    fn set(&self, _: &str, _: &[u8]) -> Result<(), Unavailable> {
        Err(Unavailable("no keychain was asked for".into()))
    }
}

const SERVICE: &str = "x100";

pub struct OsKeychain {
    store: Result<std::sync::Arc<keyring_core::CredentialStore>, Unavailable>,
}

impl fmt::Debug for OsKeychain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = match &self.store {
            Ok(_) => "available",
            Err(_) => "unavailable",
        };
        f.debug_struct("OsKeychain").field("state", &state).finish()
    }
}

impl OsKeychain {
    pub fn connect() -> Self {
        Self {
            store: platform_store().map_err(|e| Unavailable(e.to_string())),
        }
    }

    fn entry(&self, account: &str) -> Result<keyring_core::Entry, Unavailable> {
        let store = self.store.as_ref().map_err(Clone::clone)?;
        store
            .build(SERVICE, account, None)
            .map_err(|e| Unavailable(e.to_string()))
    }
}

#[cfg(target_os = "macos")]
fn platform_store() -> keyring_core::Result<std::sync::Arc<keyring_core::CredentialStore>> {
    Ok(apple_native_keyring_store::keychain::Store::new()?)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_store() -> keyring_core::Result<std::sync::Arc<keyring_core::CredentialStore>> {
    Ok(zbus_secret_service_keyring_store::Store::new()?)
}

impl Keychain for OsKeychain {
    fn get(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Unavailable> {
        match self.entry(account)?.get_secret() {
            Ok(secret) => Ok(Some(Zeroizing::new(secret))),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(e) => Err(Unavailable(e.to_string())),
        }
    }

    fn set(&self, account: &str, secret: &[u8]) -> Result<(), Unavailable> {
        self.entry(account)?
            .set_secret(secret)
            .map_err(|e| Unavailable(e.to_string()))
    }
}
