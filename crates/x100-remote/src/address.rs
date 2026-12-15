use std::num::NonZeroU16;

use x100_core::machine::{HostKey, Reach, SshHost, SshUser};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Address {
    pub host: SshHost,
    pub user: Option<SshUser>,
    pub port: Option<NonZeroU16>,
}

impl Address {
    pub(crate) fn name_in_known_hosts(&self) -> String {
        let host = self.host.as_str().to_ascii_lowercase();
        match self.port {
            Some(port) => format!("[{host}]:{port}"),
            None => host,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Target {
    pub address: Address,
    pub host_key: HostKey,
}

impl Target {
    pub fn of(reach: &Reach) -> Option<Target> {
        let Reach::Ssh {
            host,
            user,
            port,
            host_key,
        } = reach
        else {
            return None;
        };
        Some(Target {
            address: Address {
                host: host.clone(),
                user: user.clone(),
                port: *port,
            },
            host_key: host_key.clone(),
        })
    }
}
