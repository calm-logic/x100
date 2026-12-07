use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
pub use ulid::Ulid;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IdError {
    #[error("expected an id starting with `{expected}_`, found `{found}`")]
    WrongKind {
        expected: &'static str,
        found: String,
    },
    #[error("`{0}` is not a valid ULID")]
    NotUlid(String),
}

macro_rules! ids {
    ($($(#[$doc:meta])* $name:ident => $prefix:literal;)*) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(Ulid);

        impl $name {
            pub const PREFIX: &'static str = $prefix;

            pub const fn new(ulid: Ulid) -> Self {
                Self(ulid)
            }

            pub const fn ulid(self) -> Ulid {
                self.0
            }

            pub const fn from_u128(n: u128) -> Self {
                Self(Ulid(n))
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}_{}", $prefix, self.0)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(self, f)
            }
        }

        impl FromStr for $name {
            type Err = IdError;

            fn from_str(s: &str) -> Result<Self, IdError> {
                let rest = s
                    .strip_prefix($prefix)
                    .and_then(|r| r.strip_prefix('_'))
                    .ok_or_else(|| IdError::WrongKind { expected: $prefix, found: s.to_owned() })?;
                Ulid::from_string(rest).map(Self).map_err(|_| IdError::NotUlid(rest.to_owned()))
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.collect_str(self)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let s = String::deserialize(d)?;
                s.parse().map_err(serde::de::Error::custom)
            }
        }
    )*};
}

ids! {
    ProjectId => "prj";
    AgentId => "agt";
    DriverId => "drv";
    RunId => "run";
    HarnessId => "hns";
    MachineId => "mch";
    TaskId => "tsk";
    MessageId => "msg";
    InboxItemId => "inb";
    JobId => "job";
    WaitId => "wai";
    ActionId => "act";
    FileId => "fil";
    CommentId => "cmt";
    OneOffCallId => "one";
    CredentialRef => "ref";
    SpecDocId => "sdc";
    SpecId => "spc";
    CodebaseId => "cdb";
    BranchId => "brn";
    EnvironmentId => "env";
    EvidenceId => "evi";
}

impl SpecDocId {
    pub const fn legacy(kind: crate::spec::SpecKind) -> Self {
        match kind {
            crate::spec::SpecKind::Brd => Self::from_u128(1),
            crate::spec::SpecKind::Prd => Self::from_u128(2),
            crate::spec::SpecKind::Add => Self::from_u128(3),
        }
    }
}

impl CodebaseId {
    pub const fn primary() -> Self {
        Self::from_u128(1)
    }
}

impl EnvironmentId {
    pub const fn local() -> Self {
        Self::from_u128(1)
    }

    pub fn homebox(project_id: &str, environment: &str) -> Self {
        let mut h: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
        for b in project_id
            .as_bytes()
            .iter()
            .chain(b":")
            .chain(environment.as_bytes())
        {
            h ^= u128::from(*b);
            h = h.wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
        }
        Self::from_u128(h.max(2))
    }
}

impl EvidenceId {
    pub(crate) const fn from_file(file: FileId) -> Self {
        Self::new(file.ulid())
    }
}

impl RunId {
    pub const fn from_driver(driver: DriverId) -> Self {
        Self::new(driver.ulid())
    }

    pub fn subagent(parent: RunId, call: &str) -> Self {
        let mut h: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
        for b in parent
            .ulid()
            .0
            .to_be_bytes()
            .iter()
            .chain(b":")
            .chain(call.as_bytes())
        {
            h ^= u128::from(*b);
            h = h.wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
        }
        Self::from_u128(h.max(2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_round_trips_through_its_text_form() {
        let id = AgentId::new(Ulid::from_parts(1_700_000_000_000, 42));
        let text = id.to_string();
        assert!(text.starts_with("agt_"));
        assert_eq!(text.parse::<AgentId>(), Ok(id));
    }

    #[test]
    fn an_id_of_another_kind_is_refused() {
        let task = TaskId::from_u128(7).to_string();
        assert!(matches!(
            task.parse::<AgentId>(),
            Err(IdError::WrongKind {
                expected: "agt",
                ..
            })
        ));
    }

    #[test]
    fn a_bad_ulid_is_refused() {
        assert!(matches!(
            "agt_nope".parse::<AgentId>(),
            Err(IdError::NotUlid(_))
        ));
    }

    #[test]
    fn ids_serialize_as_prefixed_strings() {
        let id = CredentialRef::from_u128(1);
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, format!("\"{id}\""));
        assert_eq!(serde_json::from_str::<CredentialRef>(&json).unwrap(), id);
        assert!(
            serde_json::from_str::<CredentialRef>(&format!("\"{}\"", FileId::from_u128(1)))
                .is_err()
        );
    }
}
