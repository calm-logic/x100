//! Repository and review identities shared by the daemon, review workflow and clients.
use crate::git::CommitId;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Forge {
    GitHub,
    GitLab,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "RepositoryFields")]
pub struct ForgeRepository {
    forge: Forge,
    host: String,
    namespace: Vec<String>,
    name: String,
}

#[derive(Deserialize)]
struct RepositoryFields {
    forge: Forge,
    host: String,
    namespace: Vec<String>,
    name: String,
}
impl TryFrom<RepositoryFields> for ForgeRepository {
    type Error = ForgeError;
    fn try_from(r: RepositoryFields) -> Result<Self, Self::Error> {
        Self::new(r.forge, &r.host, &r.namespace, &r.name)
    }
}

pub fn valid_part(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && !s.starts_with(['.', '-'])
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
pub fn valid_host(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 253
        && s.split('.').all(|label| {
            valid_part(label) && label.len() <= 63 && !label.ends_with('-') && !label.contains('_')
        })
}

impl ForgeRepository {
    pub fn new(
        forge: Forge,
        host: &str,
        namespace: &[String],
        name: &str,
    ) -> Result<Self, ForgeError> {
        if !valid_host(host)
            || !valid_part(name)
            || namespace.is_empty()
            || namespace.len() > 32
            || !namespace.iter().all(|s| valid_part(s))
            || (forge == Forge::GitHub && namespace.len() != 1)
        {
            return Err(ForgeError::Invalid);
        }
        Ok(Self {
            forge,
            host: host.to_ascii_lowercase(),
            namespace: namespace.to_vec(),
            name: name.into(),
        })
    }
    pub fn forge(&self) -> Forge {
        self.forge
    }
    pub fn host(&self) -> &str {
        &self.host
    }
    pub fn namespace(&self) -> &[String] {
        &self.namespace
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn full_name(&self) -> String {
        format!("{}/{}", self.namespace.join("/"), self.name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ForgeError {
    #[error("invalid forge input")]
    Invalid,
    #[error("forge resource absent or hidden")]
    Absent,
    #[error("review lookup is ambiguous")]
    Ambiguous,
    #[error("forge login required")]
    Authentication,
    #[error("the forge refused this actor or operation")]
    Forbidden,
    #[error("review or branch has changed")]
    Conflict,
    #[error("the forge cannot perform the requested operation")]
    Unsupported,
    #[error("forge temporarily unavailable")]
    Transient,
    #[error("forge outcome unknown; refresh before retrying")]
    Indeterminate,
}
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ReviewRefs {
    pub head: String,
    pub target: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DiffRefs {
    pub base: CommitId,
    pub start: CommitId,
    pub head: CommitId,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStatus {
    Draft,
    Open,
    Approved,
    ChangesRequested,
    Merged,
    Closed,
}
impl ReviewStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Open => "open",
            Self::Approved => "approved",
            Self::ChangesRequested => "changes requested",
            Self::Merged => "merged",
            Self::Closed => "closed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ReviewObservation {
    pub repository: ForgeRepository,
    pub number: u64,
    pub url: String,
    pub refs: ReviewRefs,
    pub title: String,
    pub head: CommitId,
    pub diff: Option<DiffRefs>,
    pub target_tip: Option<CommitId>,
    pub status: ReviewStatus,
    pub updated_at: crate::time::Timestamp,
    pub merge_commit: Option<CommitId>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Comment,
    Approve,
    RequestChanges,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Old,
    New,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineLocation {
    pub old_path: String,
    pub new_path: String,
    pub side: Side,
    pub line: u32,
}
