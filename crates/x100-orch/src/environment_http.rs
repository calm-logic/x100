//! Validates the builder's capability and builds the one origin-form request the gate sees.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use http::{HeaderName, HeaderValue, Uri};
use serde_json::Value;
use x100_core::environment::http::{
    HttpCapability, HttpInput, HttpMethod, HttpRequestView, canonical_host, sensitive_field,
};
use x100_core::environment::{Environment, EnvironmentPurpose};
use x100_core::id::{CredentialRef, MachineId, ProjectId};
use x100_vault::{DaemonCall, EnvironmentCall, Proxy, Redactor, Requester, Scheme};

const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_BODY: usize = 64 << 10;
const MAX_TARGET: usize = 8 << 10;
const MAX_HEADERS: usize = 8 << 10;
const MASK: &str = "[masked]";

const METHODS: [HttpMethod; 6] = [
    HttpMethod::Get,
    HttpMethod::Head,
    HttpMethod::Post,
    HttpMethod::Put,
    HttpMethod::Patch,
    HttpMethod::Delete,
];

struct Base {
    scheme: Scheme,
    host: String,
    port: Option<u16>,
    path: String,
}

pub(crate) struct Built {
    pub call: DaemonCall,
    pub request: HttpRequestView,
    pub approval_request: Option<HttpRequestView>,
    pub read: bool,
}

pub(crate) fn methods(config: &HttpCapability) -> Vec<HttpMethod> {
    METHODS
        .into_iter()
        .filter(|method| config.allows_method(*method))
        .collect()
}

pub(crate) fn validate_http(
    purpose: EnvironmentPurpose,
    config: &HttpCapability,
) -> Result<String, String> {
    let base = base(&config.base_url)?;
    if base.scheme == Scheme::Http
        && (purpose == EnvironmentPurpose::Production
            || !config.allowed_addresses.iter().any(|ip| ip.is_loopback()))
    {
        return Err(
            "plain HTTP requires an explicit loopback grant and a non-production purpose".into(),
        );
    }
    if config.credential.is_some() != config.auth_header_template.is_some()
        || config
            .auth_header_template
            .as_ref()
            .is_some_and(|auth| auth.parts().is_none())
    {
        return Err("use a vault reference with an authorization, x-api-key or api-key template containing the credential placeholder".into());
    }
    if let Some(paths) = &config.allowed_paths {
        for prefix in paths {
            path(prefix)?;
            if !within(&base.path, prefix) {
                return Err("an allowed path is outside the base URL path".into());
            }
        }
    }
    for endpoint in &config.read_endpoints {
        path(&endpoint.path)?;
        if !config.allows_method(endpoint.method)
            || !route_allowed(config, &base.path, &endpoint.path)
        {
            return Err("a read endpoint is outside the routes allowed by this capability".into());
        }
    }
    for header in &config.allowed_response_headers {
        if HeaderName::from_bytes(header.as_bytes()).is_err()
            || header != &header.to_ascii_lowercase()
            || sensitive_field(header)
            || matches!(
                header.as_str(),
                "location" | "refresh" | "link" | "proxy-authenticate" | "www-authenticate"
            )
        {
            return Err("a response header is invalid or reserved".into());
        }
    }
    if config
        .approved_request_fields
        .iter()
        .chain(&config.approved_response_fields)
        .chain(&config.approved_query_parameters)
        .any(|name| sensitive_field(name))
    {
        return Err("sensitive field names cannot be approved for disclosure".into());
    }
    Ok(base.path)
}

pub(crate) fn credential_visible(
    proxy: &Proxy,
    project: ProjectId,
    config: &HttpCapability,
    reference: CredentialRef,
) -> bool {
    base(&config.base_url).is_ok_and(|base| {
        proxy.environment_credential_available(project, reference, &authority(&base))
    })
}

fn base(url: &str) -> Result<Base, String> {
    if url.len() > MAX_TARGET || url.contains(['#', '?', '%', '\\', '@']) {
        return Err("the HTTP capability needs an origin and optional canonical path".into());
    }
    let uri: Uri = url.parse().map_err(|_| "invalid HTTP base URL")?;
    let scheme = match uri.scheme_str() {
        Some("https") => Scheme::Https,
        Some("http") => Scheme::Http,
        _ => return Err("the HTTP base URL needs http or https".into()),
    };
    let authority = uri.authority().ok_or("the base URL needs a host")?;
    let written_host = authority.host();
    let port = authority.port_u16();
    if written_host.is_empty()
        || (authority.as_str() != written_host && port.is_none_or(|p| p == 0))
    {
        return Err("the base URL host or port is invalid".into());
    }
    let host = canonical_host(written_host);
    if host.is_empty() || host.ends_with('.') {
        return Err("the base URL host is invalid".into());
    }
    let path = uri.path().trim_end_matches('/');
    let path = if path.is_empty() { "/" } else { path };
    path_check_base(uri.path(), path)?;
    Ok(Base {
        scheme,
        host,
        port,
        path: path.to_owned(),
    })
}

fn path_check_base(raw: &str, normalized: &str) -> Result<(), String> {
    if raw.ends_with("//") {
        return Err("the base URL path contains empty segments".into());
    }
    path(normalized)
}

fn authority(base: &Base) -> String {
    match base.port {
        Some(port) if port != default_port(base.scheme) => format!("{}:{port}", base.host),
        _ => base.host.clone(),
    }
}

fn default_port(scheme: Scheme) -> u16 {
    match scheme {
        Scheme::Https => 443,
        Scheme::Http => 80,
    }
}

/// Permit only a canonical spelling. Decoders cannot turn one admitted segment into several or
/// give it a different routing meaning.
fn path(target: &str) -> Result<(), String> {
    let valid = target.strip_prefix('/').is_some_and(|tail| {
        tail.is_empty()
            || tail.split('/').all(|seg| {
                !seg.is_empty()
                    && seg != "."
                    && seg != ".."
                    && seg
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
            })
    });
    if valid && target.len() <= MAX_TARGET {
        Ok(())
    } else {
        Err("the HTTP path must contain canonical origin-form segments".into())
    }
}

fn within(prefix: &str, path: &str) -> bool {
    prefix == "/"
        || prefix == path
        || path
            .strip_prefix(prefix)
            .is_some_and(|tail| tail.starts_with('/'))
}

fn route_allowed(config: &HttpCapability, base: &str, path: &str) -> bool {
    within(base, path)
        && config
            .allowed_paths
            .as_ref()
            .is_none_or(|paths| paths.iter().any(|p| within(p, path)))
}

pub(crate) async fn prepare(
    proxy: &Proxy,
    redactor: &Redactor,
    requester: Requester,
    env: &Environment,
    input: &HttpInput,
    machine: MachineId,
) -> Result<Built, String> {
    if !env.http_available_on(machine) {
        return Err("this environment is unavailable to the run".into());
    }
    let config = &env
        .http
        .as_ref()
        .ok_or("the environment has no HTTP capability")?
        .config;
    validate_http(env.purpose, config)?;
    if !config.allows_method(input.method) {
        return Err("this HTTP method is outside the capability grant".into());
    }
    path(&input.path)?;
    let base = base(&config.base_url)?;
    let effective = match (base.path.as_str(), input.path.as_str()) {
        ("/", _) => input.path.clone(),
        (_, "/") => base.path.clone(),
        _ => format!("{}{}", base.path, input.path),
    };
    if !route_allowed(config, &base.path, &effective) {
        return Err("the HTTP path is outside the capability grant".into());
    }
    let query = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(&input.query)
        .finish();
    let target = if query.is_empty() {
        effective.clone()
    } else {
        format!("{effective}?{query}")
    };
    if target.len() > MAX_TARGET {
        return Err("the HTTP request target is too long".into());
    }
    let headers = caller_headers(&input.headers)?;
    if input.body.is_some() && matches!(input.method, HttpMethod::Get | HttpMethod::Head) {
        return Err("GET and HEAD do not accept a body".into());
    }
    let body = input
        .body
        .as_ref()
        .map(|body| serde_json::to_vec(body).expect("JSON body serializes"))
        .unwrap_or_default();
    if body.len() > MAX_BODY {
        return Err("the HTTP request body is too large".into());
    }
    if contains_credential(redactor, &target)
        || contains_credential(redactor, &config.base_url)
        || headers
            .values()
            .any(|value| contains_credential(redactor, value))
        || std::str::from_utf8(&body).is_ok_and(|body| contains_credential(redactor, body))
    {
        return Err("a request contained a known credential outside the vault template".into());
    }
    if let Some(reference) = config.credential
        && !proxy.environment_credential_available(requester.project, reference, &authority(&base))
    {
        return Err(
            "the environment credential is unavailable to this project and destination".into(),
        );
    }
    let port = base.port.unwrap_or(default_port(base.scheme));
    let address = tokio::time::timeout(
        TIMEOUT,
        proxy.environment_address(&base.host, port, base.scheme, &config.allowed_addresses),
    )
    .await
    .map_err(|_| "environment DNS lookup timed out")??;
    let production = env.purpose == EnvironmentPurpose::Production;
    let read = input.query.is_empty()
        && input.body.is_none()
        && headers.is_empty()
        && config
            .read_endpoints
            .iter()
            .any(|e| e.method == input.method && e.path == effective);
    let auth = config.auth_header_template.as_ref().and_then(|a| a.parts());
    let mut headers = headers;
    if input.body.is_some() {
        headers.insert("content-type".into(), "application/json".into());
    }
    let mut display_headers = headers
        .iter()
        .map(|(key, value)| (key.clone(), redactor.remask(value)))
        .collect::<BTreeMap<_, _>>();
    display_headers.insert("accept-encoding".into(), "identity".into());
    display_headers.insert("host".into(), authority(&base));
    if input.method == HttpMethod::Post || !body.is_empty() {
        display_headers.insert("content-length".into(), body.len().to_string());
    }
    if let Some((name, prefix)) = auth {
        display_headers.insert(name.into(), format!("{prefix}{MASK}"));
    }

    let view = HttpRequestView {
        base: format!(
            "{}://{}",
            if base.scheme == Scheme::Https {
                "https"
            } else {
                "http"
            },
            authority(&base)
        ),
        address,
        method: input.method,
        path: redactor.remask(&effective),
        query: input
            .query
            .iter()
            .map(|(key, value)| {
                (
                    redactor.remask(key),
                    if sensitive_field(key) {
                        MASK.into()
                    } else {
                        redactor.remask(value)
                    },
                )
            })
            .collect(),
        headers: display_headers,
        body: input
            .body
            .as_ref()
            .map(|body| view_body(redactor, body, None)),
    };
    let approval_request = production.then(|| view.clone());
    let request = if production {
        HttpRequestView {
            path: view_path(redactor, config, &base.path, &effective),
            query: input
                .query
                .iter()
                .enumerate()
                .map(|(i, (key, value))| {
                    let show = config.approved_query_parameters.contains(key);
                    (
                        view_key(redactor, key, i, show),
                        if show && !sensitive_field(key) {
                            redactor.remask(value)
                        } else {
                            MASK.into()
                        },
                    )
                })
                .collect(),
            headers: view
                .headers
                .iter()
                .map(|(key, value)| {
                    (
                        key.clone(),
                        if input
                            .headers
                            .keys()
                            .any(|name| name.eq_ignore_ascii_case(key))
                        {
                            MASK.into()
                        } else {
                            value.clone()
                        },
                    )
                })
                .collect(),
            body: input
                .body
                .as_ref()
                .map(|body| view_body(redactor, body, Some(&config.approved_request_fields))),
            ..view
        }
    } else {
        HttpRequestView {
            path: redactor.remask(&x100_core::action::cut_secrets(&effective)),
            ..view
        }
    };
    let call = DaemonCall {
        method: input.method,
        scheme: base.scheme,
        host: base.host,
        port: base.port,
        path: target,
        credential: config.credential,
        headers: headers.into_iter().collect(),
        body,
        timeout: TIMEOUT,
        environment: Some(EnvironmentCall {
            requester,
            address,
            allowed_addresses: config.allowed_addresses.clone(),
            auth_header_template: config.auth_header_template.clone(),
            allowed_response_headers: config.allowed_response_headers.clone(),
            approved_response_fields: production.then(|| config.approved_response_fields.clone()),
        }),
    };
    Ok(Built {
        call,
        request,
        approval_request,
        read,
    })
}

fn contains_credential(redactor: &Redactor, s: &str) -> bool {
    redactor.remask(s) != s
}

fn caller_headers(input: &BTreeMap<String, String>) -> Result<BTreeMap<String, String>, String> {
    if input.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>() > MAX_HEADERS {
        return Err("the HTTP request headers are too large".into());
    }
    let mut headers = BTreeMap::new();
    for (name, value) in input {
        let name = name.to_ascii_lowercase();
        if !matches!(
            name.as_str(),
            "accept" | "accept-language" | "if-match" | "if-none-match" | "if-unmodified-since"
        ) || HeaderValue::from_str(value).is_err()
            || value.trim() != value
        {
            return Err("a caller header is invalid or reserved".into());
        }
        if headers.insert(name, value.clone()).is_some() {
            return Err("a caller header was supplied twice".into());
        }
    }
    Ok(headers)
}

fn view_path(r: &Redactor, c: &HttpCapability, base: &str, path: &str) -> String {
    if path == "/"
        || c.read_endpoints
            .iter()
            .any(|endpoint| endpoint.path == path)
    {
        return r.remask(path);
    }
    let prefix = c
        .allowed_paths
        .iter()
        .flatten()
        .filter(|prefix| within(prefix, path))
        .max_by_key(|prefix| prefix.len())
        .map_or(base, String::as_str);
    let suffix = path
        .strip_prefix(prefix.trim_end_matches('/'))
        .unwrap_or("");
    let keep = if suffix.is_empty() {
        prefix.to_owned()
    } else {
        format!(
            "{}{}",
            prefix.trim_end_matches('/'),
            "/[masked]".repeat(suffix.matches('/').count())
        )
    };
    r.remask(&keep)
}

fn view_key(r: &Redactor, s: &str, i: usize, show: bool) -> String {
    if show {
        r.remask(s)
    } else {
        format!("[masked field {}]", i + 1)
    }
}

fn view_body(r: &Redactor, body: &Value, fields: Option<&BTreeSet<String>>) -> Value {
    match body {
        Value::Object(object) => Value::Object(
            object
                .iter()
                .enumerate()
                .map(|(i, (key, value))| {
                    let show = fields.is_none_or(|fields| fields.contains(key));
                    let value = if !show
                        || sensitive_field(key)
                        || (fields.is_some() && (value.is_array() || value.is_object()))
                    {
                        Value::String(MASK.into())
                    } else {
                        view_body(r, value, None)
                    };
                    (view_key(r, key, i, show), value)
                })
                .collect(),
        ),
        _ if fields.is_some() => Value::String(MASK.into()),
        Value::Array(items) => Value::Array(items.iter().map(|v| view_body(r, v, None)).collect()),
        Value::String(s) => Value::String(r.remask(s)),
        value => value.clone(),
    }
}

impl crate::Orchestrator {
    pub async fn set_environment_http(
        &self,
        project: ProjectId,
        environment: x100_core::id::EnvironmentId,
        expected_revision: Option<x100_core::event::Seq>,
        capability: Option<HttpCapability>,
    ) -> Result<(), crate::Refused> {
        use x100_core::event::ProjectEvent;
        use x100_core::party::Actor;

        let ctx = self.ctx(project)?;
        let shared = std::sync::Arc::clone(&self.shared);
        crate::store::blocking(move || {
            let w = ctx.writer();
            let env = w
                .read(|s| s.environment(environment).cloned())
                .ok_or_else(|| crate::Refused::NotFound("no such environment".into()))?;
            if let Some(expected) = expected_revision
                && env.http.as_ref().map(|http| http.revision) != Some(expected)
            {
                return Err(crate::Refused::WrongState(
                    "the HTTP capability changed while it was being edited".into(),
                ));
            }
            if let Some(config) = &capability {
                validate_http(env.purpose, config).map_err(crate::Refused::Rejected)?;
                let encoded = serde_json::to_string(config).expect("HTTP configuration serializes");
                if contains_credential(&shared.redactor, &encoded) {
                    return Err(crate::Refused::Rejected(
                        "use a vault reference for a credential".into(),
                    ));
                }
                if let Some(reference) = config.credential
                    && !shared
                        .sandboxes
                        .proxy()
                        .is_some_and(|proxy| credential_visible(proxy, project, config, reference))
                {
                    return Err(crate::Refused::Rejected(
                        "the vault reference must allow this project and destination".into(),
                    ));
                }
            }
            w.append(vec![(
                Actor::Builder,
                ProjectEvent::EnvironmentHttpConfigured {
                    environment,
                    capability: capability.map(Box::new),
                },
            )])?;
            if let Err(error) = shared.desk.prune_environment_calls(project, &w) {
                eprintln!("x100: could not prune superseded environment operations: {error}");
            }
            Ok(())
        })
        .await
    }

    pub async fn reconcile_environment_http(
        &self,
        project: ProjectId,
        operation: x100_core::id::ActionId,
    ) -> Result<(), crate::Refused> {
        use x100_core::environment::http::HttpStatus;
        use x100_core::event::ProjectEvent;
        use x100_core::party::Actor;

        let ctx = self.ctx(project)?;
        crate::store::blocking(move || {
            let w = ctx.writer();
            let reconciled = w.read(|s| match s.http_evidence(operation) {
                Some(e) if e.status == HttpStatus::Unknown => Ok(s.http_reconciled(operation)),
                Some(_) => Err(crate::Refused::WrongState(
                    "the operation has a known outcome".into(),
                )),
                None => Err(crate::Refused::NotFound(
                    "there is no such environment HTTP outcome".into(),
                )),
            })?;
            if !reconciled {
                w.append(vec![(
                    Actor::Builder,
                    ProjectEvent::EnvironmentHttpReconciled { operation },
                )])?;
            }
            Ok(())
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_root_remains_a_root_and_the_base_host_is_canonical() {
        let config = HttpCapability::default();
        let redactor = Redactor::for_values(&[]);
        assert_eq!(view_path(&redactor, &config, "/", "/"), "/");
        assert_eq!(
            base("https://EXAMPLE.TEST.:8443/").unwrap().host,
            "example.test"
        );
    }

    #[test]
    fn path_admission_uses_effective_segments_and_rejects_ambiguous_spelling() {
        let config = HttpCapability {
            base_url: "https://example.test/api".into(),
            allowed_paths: Some(vec!["/api/profile".into()]),
            ..HttpCapability::default()
        };
        let base = validate_http(EnvironmentPurpose::Production, &config).unwrap();
        assert!(route_allowed(&config, &base, "/api/profile/name"));
        assert!(!route_allowed(&config, &base, "/api/profiles"));
        for target in [
            "//example.test/api",
            "https://example.test/api",
            "/api/../profile",
            "/api/%2e%2e/profile",
            "/api/%252e%252e/profile",
            "/api\\profile",
            "/api/profile;path=/other",
            "/api/profile?name=other",
        ] {
            assert!(path(target).is_err(), "{target}");
        }
    }

    #[tokio::test]
    async fn only_the_configured_exact_endpoint_without_caller_parameters_is_a_read() {
        use x100_core::driver::Purpose;
        use x100_core::environment::http::HttpEndpoint;
        use x100_core::environment::{EnvironmentKind, EnvironmentStatus};
        use x100_core::id::{AgentId, DriverId, EnvironmentId};
        use x100_vault::{NoKeychain, ProxyConfig, Vault};

        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path(), &NoKeychain).unwrap();
        let clean = vault.redactor();
        let authority = vault.authority().unwrap();
        let (proxy, _reports) = Proxy::new(vault, authority, ProxyConfig::default()).unwrap();
        let env = Environment {
            id: EnvironmentId::local(),
            name: "Development".into(),
            kind: EnvironmentKind::Local {
                machine: None,
                workdir: None,
            },
            purpose: EnvironmentPurpose::Development,
            url: None,
            status: EnvironmentStatus::Active,
            http: Some(x100_core::environment::http::ConfiguredHttp {
                revision: x100_core::event::Seq(2),
                config: HttpCapability {
                    base_url: "http://127.0.0.1:7700/api".into(),
                    read_endpoints: vec![HttpEndpoint {
                        method: HttpMethod::Post,
                        path: "/api/lookup".into(),
                    }],
                    allowed_addresses: ["127.0.0.1".parse().unwrap()].into(),
                    ..HttpCapability::default()
                },
            }),
        };
        let actor = Requester {
            project: ProjectId::from_u128(2),
            agent: AgentId::from_u128(3),
            driver: DriverId::from_u128(4),
            purpose: Purpose::Work,
        };
        let machine = MachineId::from_u128(5);
        let mut input = HttpInput {
            environment: env.id,
            method: HttpMethod::Post,
            path: "/lookup".into(),
            query: BTreeMap::new(),
            headers: BTreeMap::new(),
            body: None,
            operation_id: None,
        };
        assert!(
            prepare(&proxy, &clean, actor, &env, &input, machine)
                .await
                .unwrap()
                .read
        );
        input.query.insert("mode".into(), "different".into());
        assert!(
            !prepare(&proxy, &clean, actor, &env, &input, machine)
                .await
                .unwrap()
                .read
        );
        input.query.clear();
        input.method = HttpMethod::Get;
        assert!(
            !prepare(&proxy, &clean, actor, &env, &input, machine)
                .await
                .unwrap()
                .read
        );
    }

    #[test]
    fn production_requires_https_even_with_an_explicit_loopback_grant() {
        let config = HttpCapability {
            base_url: "http://localhost:7700".into(),
            allowed_addresses: ["127.0.0.1".parse().unwrap()].into(),
            ..HttpCapability::default()
        };
        assert!(validate_http(EnvironmentPurpose::Development, &config).is_ok());
        assert!(validate_http(EnvironmentPurpose::Production, &config).is_err());
        for url in [
            "https://example.test:65536/api",
            "https://example.test:/api",
            "https://example.test:0/api",
        ] {
            assert!(base(url).is_err(), "{url}");
        }
    }
}
