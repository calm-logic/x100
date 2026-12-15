use std::fmt;
use std::net::Ipv6Addr;
use std::num::NonZeroU16;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MachineKind {
    Agent,
    Lease,
    Job,
    Action,
    Task,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
#[error("{machine:?} in state {state} does not accept {event}")]
pub struct Rejected {
    pub machine: MachineKind,
    pub state: &'static str,
    pub event: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AddressError {
    #[error("`{0}` is not a host name, an IP address or a name from your SSH config")]
    Host(String),
    #[error("`{0}` is not a user name")]
    User(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SshHost(String);

impl SshHost {
    const LONGEST: usize = 253;

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for SshHost {
    type Error = AddressError;

    fn try_from(text: String) -> Result<Self, AddressError> {
        let named = is_plain_word(&text, Self::LONGEST) || text.parse::<Ipv6Addr>().is_ok();
        if named {
            Ok(Self(text))
        } else {
            Err(AddressError::Host(text))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SshUser(String);

impl SshUser {
    const LONGEST: usize = 64;

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for SshUser {
    type Error = AddressError;

    fn try_from(text: String) -> Result<Self, AddressError> {
        if is_plain_word(&text, Self::LONGEST) {
            Ok(Self(text))
        } else {
            Err(AddressError::User(text))
        }
    }
}

fn is_plain_word(text: &str, longest: usize) -> bool {
    let starts_plainly = text.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
    starts_plainly
        && text.len() <= longest
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

macro_rules! text_of {
    ($($name:ident),*) => {$(
        impl From<$name> for String {
            fn from(value: $name) -> String {
                value.0
            }
        }

        impl FromStr for $name {
            type Err = AddressError;

            fn from_str(text: &str) -> Result<Self, AddressError> {
                text.to_owned().try_into()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    )*};
}

text_of!(SshHost, SshUser);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HostKey {
    pub algorithm: String,
    pub sha256: String,
}

impl HostKey {
    pub fn fingerprint(&self) -> String {
        format!("SHA256:{}", self.sha256)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    Here,
    Ssh {
        host: SshHost,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        user: Option<SshUser>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        port: Option<NonZeroU16>,
        host_key: HostKey,
    },
}

impl Reach {
    pub fn is_here(&self) -> bool {
        matches!(self, Reach::Here)
    }

    pub fn shares_address_with(&self, other: &Reach) -> bool {
        match (self, other) {
            (
                Reach::Ssh { host, port, .. },
                Reach::Ssh {
                    host: other_host,
                    port: other_port,
                    ..
                },
            ) => {
                let number = |port: &Option<NonZeroU16>| port.map_or(22, NonZeroU16::get);
                host.0.eq_ignore_ascii_case(&other_host.0) && number(port) == number(other_port)
            }
            (Reach::Here, Reach::Here) => true,
            _ => false,
        }
    }
}

pub fn is_machine_name(text: &str) -> bool {
    is_plain_word(text, 64)
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MachineHealth {
    Reachable {
        system: String,
        architecture: String,
        user: String,
    },
    Unreachable {
        why: String,
    },
    HostKeyChanged,
    NoKeyAccepted,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_is_a_name_or_an_address() {
        for good in [
            "mac-mini",
            "mini.local",
            "192.168.1.20",
            "::1",
            "fe80::1",
            "_x",
        ] {
            assert_eq!(good.parse::<SshHost>().unwrap().as_str(), good);
        }
    }

    #[test]
    fn text_ssh_or_a_shell_would_read_as_more_than_a_name_is_refused() {
        let hostile = [
            "",
            "-oProxyCommand=x",
            "-",
            "a b",
            "a\nb",
            "a\tb",
            "a\0b",
            "a;b",
            "a$b",
            "a`b`",
            "a'b",
            "a\"b",
            "a@b",
            "a/b",
            "a%h",
            "a*",
            "!a",
            "a,b",
            "mini:22",
            "ssh://a",
            ".a",
            "héé",
            "a\\b",
            "a|b",
            "(a)",
        ];
        for text in hostile {
            assert!(text.parse::<SshHost>().is_err(), "host {text:?}");
            assert!(text.parse::<SshUser>().is_err(), "user {text:?}");
            let json = serde_json::to_string(text).unwrap();
            assert!(
                serde_json::from_str::<SshHost>(&json).is_err(),
                "stored host {text:?}"
            );
            assert!(
                serde_json::from_str::<SshUser>(&json).is_err(),
                "stored user {text:?}"
            );
        }
        assert!("a".repeat(254).parse::<SshHost>().is_err());
        assert!("a".repeat(65).parse::<SshUser>().is_err());
        assert!("::1".parse::<SshUser>().is_err());
    }

    #[test]
    fn a_reach_round_trips() {
        let reach = Reach::Ssh {
            host: "mini.local".parse().unwrap(),
            user: Some("ant".parse().unwrap()),
            port: NonZeroU16::new(2222),
            host_key: HostKey {
                algorithm: "ssh-ed25519".into(),
                sha256: "abc".into(),
            },
        };
        let json = serde_json::to_string(&reach).unwrap();
        assert_eq!(serde_json::from_str::<Reach>(&json).unwrap(), reach);
    }
}
