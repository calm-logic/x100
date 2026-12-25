use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use x100_core::action::{Action, AskMeAbout, Request};
use x100_core::credential::{Credential, CredentialScope, Projects, VaultScope};
use x100_core::fold::ProjectState;
use x100_core::id::{ActionId, AgentId, CredentialRef, ProjectId, RunId};
use x100_core::run::{Lease, RunPurpose};
use x100_gate::{Asked, Ruling, Verdict};
use x100_harness::ApiKey;
use x100_vault::{
    Admission, Admit, NoKeychain, Proxy, ProxyConfig, Requester, Route, SecretValue, Vault,
};

use crate::record::OperatorAct;
use crate::task::{Rule, Waits};

pub fn requester() -> Requester {
    Requester {
        project: ProjectId::from_u128(1),
        agent: AgentId::from_u128(1),
        lease: Lease::first(RunId::from_u128(1)),
        purpose: RunPurpose::Work,
    }
}

pub struct Key {
    pub at: ApiKey,
    pub value: SecretValue,
}

pub struct Way {
    pub env: Vec<(String, String)>,
    pub endpoint: std::net::SocketAddr,
    pub certificate: PathBuf,
    pub gate: Arc<Gate>,
    _route: Route,
    _reports: tokio::task::JoinHandle<()>,
}

pub async fn open(dir: &Path, key: Option<Key>, provider: &str, gate: Gate) -> Result<Way, String> {
    let vault_dir = dir.to_path_buf();
    let opened = tokio::task::spawn_blocking(move || {
        let vault = Vault::open(&vault_dir, &NoKeychain)?;
        let authority = vault.authority()?;
        Ok::<_, x100_vault::VaultError>((vault, authority))
    })
    .await
    .map_err(|e| format!("the vault could not be opened: {e}"))?;
    let (vault, authority) = opened.map_err(|e| format!("the vault could not be opened: {e}"))?;
    let certificate = authority.certificate_path().to_path_buf();
    let mut env = Vec::new();
    if let Some(key) = key {
        let reference = CredentialRef::from_u128(1);
        let credential = Credential {
            reference,
            name: "the provider's key".into(),
            vault: VaultScope::Global,
            scope: CredentialScope {
                hosts: [key.at.host.clone()].into(),
                commands: Default::default(),
                projects: Projects::All,
            },
        };
        vault
            .add(credential, key.value)
            .map_err(|e| format!("the provider's key could not be put in the vault: {e}"))?;
        env.push((key.at.env, reference.to_string()));
    }
    let (proxy, mut reports) = Proxy::new(vault, authority, ProxyConfig::default())
        .map_err(|e| format!("the proxy could not be made: {e}"))?;
    let gate = Arc::new(gate);
    proxy.admit_with(Arc::clone(&gate) as Arc<dyn Admission>);
    let route = proxy
        .open_route(requester(), &[], &[provider])
        .await
        .map_err(|e| format!("the proxy could not open a route: {e}"))?;
    let reports_task = tokio::spawn(async move { while reports.recv().await.is_some() {} });
    env.extend(x100_vault::sandbox_env(&route.url(), &certificate, &[]));
    Ok(Way {
        env,
        endpoint: route.addr(),
        certificate,
        gate,
        _route: route,
        _reports: reports_task,
    })
}

pub struct Gate {
    level: AskMeAbout,
    held: Option<Rule>,
    pub round: AtomicU32,
    next: AtomicU64,
    acts: Mutex<Vec<OperatorAct>>,
    blocked: Mutex<Option<String>>,
}

impl Gate {
    pub fn new(level: AskMeAbout, held: Option<Rule>) -> Gate {
        Gate {
            level,
            held,
            round: AtomicU32::new(0),
            next: AtomicU64::new(1),
            acts: Mutex::new(Vec::new()),
            blocked: Mutex::new(None),
        }
    }

    pub fn rule(
        &self,
        method: &str,
        host: &str,
        path: &str,
        git: Option<x100_core::action::GitService>,
        private: &[IpAddr],
    ) -> Result<(), String> {
        let requester = requester();
        let action = Action {
            id: ActionId::from_u128(u128::from(self.next.fetch_add(1, Ordering::Relaxed))),
            agent: requester.agent,
            request: Request::Egress {
                lease: requester.lease,
                host: host.to_owned(),
                method: method.to_owned(),
                path: path.to_owned(),
                git,
                private: private.to_vec(),
            },
        };
        let classification = match x100_gate::assess(&ProjectState::default(), &action, None) {
            Verdict::Ruled(ruling) => ruling.classification().clone(),
            Verdict::Ask(pending) => pending
                .resolve(Asked::NotConnected, x100_core::money::Percent::ZERO)
                .classification()
                .clone(),
        };
        if let Ruling::Allow(_) = Ruling::new(self.level, classification.clone()) {
            return Ok(());
        }
        let what = format!(
            "a request of the agent held for the builder: {}: {}",
            held_line(method, host, path),
            classification.why
        );
        let did = match &self.held {
            Some(Rule::Approve) => "approved",
            Some(Rule::Deny) => "denied",
            Some(Rule::Leave | Rule::Answer(_)) => "left it to the team",
            None => {
                *self.blocked.lock().expect("blocked lock") = Some(what.clone());
                "nothing: the script has no rule"
            }
        };
        self.acts.lock().expect("acts lock").push(OperatorAct {
            round: Some(self.round.load(Ordering::Relaxed)).filter(|n| *n > 0),
            waits: Some(Waits::Held),
            what,
            did: did.into(),
            waited_ms: 0,
        });
        if matches!(self.held, Some(Rule::Approve)) {
            return Ok(());
        }
        Err(format!(
            "x100-bench refused this: {} An x100 agent's request would wait for the builder, and \
             the operator's script did not approve it.",
            classification.why
        ))
    }

    pub fn acts(&self) -> Vec<OperatorAct> {
        self.acts.lock().expect("acts lock").clone()
    }

    pub fn blocked(&self) -> Option<String> {
        self.blocked.lock().expect("blocked lock").clone()
    }
}

fn held_line(method: &str, host: &str, path: &str) -> String {
    format!("{} {host}{path}", method.to_uppercase())
}

#[async_trait::async_trait]
impl Admission for Gate {
    async fn admit(
        &self,
        _requester: Requester,
        method: &str,
        host: &str,
        path: &str,
        git: Option<x100_core::action::GitService>,
        private: &[IpAddr],
    ) -> Admit {
        match self.rule(method, host, path, git, private) {
            Ok(()) => Admit::Go {
                action: ActionId::from_u128(0),
            },
            Err(why) => Admit::Refuse { action: None, why },
        }
    }

    async fn asks_about(&self, _requester: Requester, _host: &str, _private: &[IpAddr]) -> bool {
        self.level.holds(x100_core::action::Risk::High)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_solo_agent_s_requests_are_ruled_as_an_x100_agent_s_at_the_same_level() {
        let gate = Gate::new(AskMeAbout::HighRiskOnly, Some(Rule::Deny));
        gate.round.store(3, Ordering::Relaxed);
        for (method, host) in [
            ("GET", "github.com"),
            ("GET", "pypi.org"),
            ("GET", "example.org"),
        ] {
            assert_eq!(
                gate.rule(method, host, "", None, &[]),
                Ok(()),
                "{method} {host}"
            );
        }
        let refused = gate.rule("POST", "example.org", "", None, &[]).unwrap_err();
        assert!(refused.starts_with("x100-bench refused this"), "{refused}");
        let acts = gate.acts();
        assert_eq!(acts.len(), 1);
        assert_eq!(
            (acts[0].round, acts[0].waits, acts[0].did.as_str()),
            (Some(3), Some(Waits::Held), "denied")
        );
        assert!(gate.blocked().is_none());

        let gate = Gate::new(AskMeAbout::HighRiskOnly, None);
        assert!(gate.rule("POST", "example.org", "", None, &[]).is_err());
        assert!(gate.blocked().unwrap().contains("POST example.org"));
        let gate = Gate::new(AskMeAbout::EveryDecision, Some(Rule::Deny));
        assert!(gate.rule("GET", "github.com", "", None, &[]).is_err());
    }

    #[test]
    fn a_held_request_is_recorded_by_its_host_then_its_path() {
        let gate = Gate::new(AskMeAbout::HighRiskOnly, Some(Rule::Deny));
        for path in ["/", "/hooks/<cut>"] {
            assert!(
                gate.rule("POST", "off-list.invalid", path, None, &[])
                    .is_err()
            );
        }
        let acts = gate.acts();
        assert!(
            acts[0].what.contains("POST off-list.invalid/: "),
            "{}",
            acts[0].what
        );
        assert!(
            acts[1].what.contains("POST off-list.invalid/hooks/<cut>: "),
            "{}",
            acts[1].what
        );
        let gate = Gate::new(AskMeAbout::HighRiskOnly, None);
        assert!(gate.rule("POST", "example.org", "/o/r", None, &[]).is_err());
        assert!(gate.blocked().unwrap().contains("POST example.org/o/r"));
    }
}
