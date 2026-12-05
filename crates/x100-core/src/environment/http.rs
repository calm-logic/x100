//! Configuration and audit records for daemon-owned environment HTTP operations.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, SocketAddr};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::action::Decision;
use crate::event::Seq;
use crate::id::{
    ActionId, AgentId, CredentialRef, DriverId, EnvironmentId, EvidenceId, MachineId, ProjectId,
    TaskId,
};
use crate::time::Timestamp;

use super::EnvironmentPurpose;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethod {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
}

impl HttpMethod {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthHeaderTemplate {
    pub name: String,
    pub template: String,
}

impl AuthHeaderTemplate {
    pub fn parts(&self) -> Option<(&'static str, &'static str)> {
        let name = match self.name.to_ascii_lowercase().as_str() {
            "authorization" => "authorization",
            "x-api-key" => "x-api-key",
            "api-key" => "api-key",
            _ => return None,
        };
        let prefix = match self.template.as_str() {
            "{credential}" => "",
            "Bearer {credential}" => "Bearer ",
            "Basic {credential}" => "Basic ",
            "Token {credential}" => "Token ",
            _ => return None,
        };
        Some((name, prefix))
    }
}

pub fn sensitive_field(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [
        "password",
        "passwd",
        "secret",
        "token",
        "cookie",
        "authorization",
        "credential",
        "api_key",
        "api-key",
        "apikey",
        "private_key",
    ]
    .iter()
    .any(|part| name.contains(part))
}

pub fn canonical_host(host: &str) -> String {
    host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase()
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpEndpoint {
    pub method: HttpMethod,
    /// Exact effective path, including the base URL path.
    pub path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HttpCapability {
    pub base_url: String,
    pub credential: Option<CredentialRef>,
    pub auth_header_template: Option<AuthHeaderTemplate>,
    pub allowed_paths: Option<Vec<String>>,
    pub methods: Option<BTreeSet<HttpMethod>>,
    pub read_endpoints: Vec<HttpEndpoint>,
    pub allowed_addresses: BTreeSet<IpAddr>,
    pub allowed_response_headers: BTreeSet<String>,
    pub approved_response_fields: BTreeSet<String>,
    pub approved_request_fields: BTreeSet<String>,
    pub approved_query_parameters: BTreeSet<String>,
}

impl HttpCapability {
    pub fn allows_method(&self, method: HttpMethod) -> bool {
        self.methods.as_ref().map_or(
            matches!(method, HttpMethod::Get | HttpMethod::Post),
            |methods| methods.contains(&method),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ConfiguredHttp {
    pub revision: Seq,
    #[serde(flatten)]
    pub config: HttpCapability,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpInput {
    pub environment: EnvironmentId,
    pub method: HttpMethod,
    pub path: String,
    #[serde(default)]
    pub query: BTreeMap<String, String>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "body_value"
    )]
    pub body: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<ActionId>,
}

fn body_value<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

/// The fingerprint covers the live grant, credential reference and effective wire request.
/// The request here is the masked view of that request.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HttpOperation {
    pub project: ProjectId,
    pub actor: AgentId,
    pub task: TaskId,
    pub run: DriverId,
    pub generation: Timestamp,
    pub executor: MachineId,
    pub environment: EnvironmentId,
    pub purpose: Option<EnvironmentPurpose>,
    pub revision: Option<Seq>,
    pub expires: Timestamp,
    pub read: bool,
    pub fingerprint: String,
    /// The disclosure policy applied to the agent's evidence and log reads.
    pub request: Option<HttpRequestView>,
    /// The full effective request, with sensitive values masked, for the builder's approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_request: Option<HttpRequestView>,
}

impl HttpOperation {
    pub fn approval_view(&self) -> Option<&HttpRequestView> {
        self.approval_request.as_ref().or(self.request.as_ref())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HttpRequestView {
    pub base: String,
    pub address: SocketAddr,
    pub method: HttpMethod,
    pub path: String,
    pub query: BTreeMap<String, String>,
    pub headers: BTreeMap<String, String>,
    pub body: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HttpStatus {
    Answered,
    Refused,
    Failed,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HttpCredentialUse {
    None,
    NotAttempted,
    Refused,
    Injected,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DigestCoverage {
    Whole,
    Prefix,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HttpOutput {
    pub status: u16,
    pub headers: BTreeMap<String, Vec<String>>,
    pub body: String,
    pub sha256: String,
    pub digest_covers: DigestCoverage,
    pub display_truncated: bool,
    pub transfer_truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HttpEvidence {
    pub operation_id: ActionId,
    pub environment: EnvironmentId,
    pub purpose: Option<EnvironmentPurpose>,
    pub executor: MachineId,
    pub request: Option<HttpRequestView>,
    pub held: bool,
    pub approval: Option<Decision>,
    pub credential_use: HttpCredentialUse,
    pub opened: Timestamp,
    pub dispatched: Option<Timestamp>,
    pub finished: Timestamp,
    pub status: HttpStatus,
    pub detail: Option<String>,
    pub output: Option<HttpOutput>,
}

impl HttpEvidence {
    pub fn id(operation: ActionId) -> EvidenceId {
        EvidenceId::new(operation.ulid())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_explicit_json_null_has_a_body() {
        let args = serde_json::json!({
            "environment": EnvironmentId::local(),
            "method": "POST",
            "path": "/api",
        });
        let absent: HttpInput = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(absent.body, None);
        let mut present = args;
        present["body"] = Value::Null;
        let present: HttpInput = serde_json::from_value(present).unwrap();
        assert_eq!(present.body, Some(Value::Null));
        assert!(serde_json::to_value(present).unwrap().get("body").is_some());
    }
}
