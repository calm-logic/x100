//! The solo agent's way out, made of the pieces the daemon makes an x100 driver's from, so the
//! solo arm runs under the same rules as the x100 arms.
//!
//! - The provider's key is held in a vault of the run's own, never in the agent's environment:
//!   the agent is given a reference where its harness reads its key, and the vault's proxy puts
//!   the value on requests to the provider's host.
//! - The proxy is the sandbox's only way out. A request to the provider goes without asking, as
//!   an x100 driver's does. Every other request is put to the gate's rules at the operator's
//!   approval level, with no decision model connected; what an x100 agent's request would wait
//!   for the builder on is answered by the operator's script, as the x100 arms' are.
//! - The proxy refuses the host's own loopback, and the sandbox has no other network.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use x100_core::action::{Action, AskMeAbout, Request};
use x100_core::credential::{Credential, CredentialScope, Projects, VaultScope};
use x100_core::driver::Purpose;
use x100_core::fold::ProjectState;
use x100_core::id::{ActionId, AgentId, CredentialRef, DriverId, ProjectId};
use x100_drivers::ApiKey;
use x100_gate::{Asked, Ruling, Verdict};
use x100_vault::{
    Admission, Admit, NoKeychain, Proxy, ProxyConfig, Requester, Route, SecretValue, Vault,
};

use crate::record::OperatorAct;
use crate::task::{Rule, Waits};

/// The one driver of the solo arm, as the proxy and the vault know it.
pub fn requester() -> Requester {
    Requester {
        project: ProjectId::from_u128(1),
        agent: AgentId::from_u128(1),
        driver: DriverId::from_u128(1),
        purpose: Purpose::Work,
    }
}

/// The provider's key and where the agent's harness reads it.
pub struct Key {
    pub at: ApiKey,
    pub value: SecretValue,
}

/// An open way out: what the agent's environment gets, the address its sandbox must reach and
/// the certificate it must trust, and what the operator's script did with requests that would
/// have waited for the builder.
pub struct Way {
    pub env: Vec<(String, String)>,
    pub endpoint: std::net::SocketAddr,
    pub certificate: PathBuf,
    pub gate: Arc<Gate>,
    _route: Route,
    _reports: tokio::task::JoinHandle<()>,
}

/// Opens the vault in `dir`, puts `key` in it if there is one, and opens a route on a proxy of
/// its own for the solo driver. `provider` is the host the driver's model provider answers at.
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
            vault: Some(VaultScope::Global),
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
    // The proxy's reports must be read for it to go on; the gate has recorded what matters.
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

/// The gate's rules for the solo agent's requests out, at the operator's approval level, with
/// the operator's script answering what would wait for the builder.
pub struct Gate {
    level: AskMeAbout,
    /// The script's rule for an action held for the builder; `None` blocks the run.
    held: Option<Rule>,
    /// The round open now, for the record of what the operator did.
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

    /// Whether a request of `method` to `host` goes, and why not if it does not.
    pub fn rule(
        &self,
        method: &str,
        host: &str,
        path: &str,
        git: Option<x100_core::action::GitService>,
    ) -> Result<(), String> {
        let requester = requester();
        let action = Action {
            id: ActionId::from_u128(u128::from(self.next.fetch_add(1, Ordering::Relaxed))),
            agent: requester.agent,
            request: Request::Egress {
                driver: requester.driver,
                host: host.to_owned(),
                method: method.to_owned(),
                path: path.to_owned(),
                git,
            },
        };
        // The rules read the project only for hosts its builder approved before; the solo arm
        // has no project, so none is.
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

    /// What the operator's script did, in order.
    pub fn acts(&self) -> Vec<OperatorAct> {
        self.acts.lock().expect("acts lock").clone()
    }

    /// What blocked the run, if a request waited for the builder with no rule to answer it.
    pub fn blocked(&self) -> Option<String> {
        self.blocked.lock().expect("blocked lock").clone()
    }
}

/// A held request as the operator's record names it: its method, then its address, host first,
/// so a report's reader finds each held request by its host. The path is the proxy's, already
/// without its query and with what looks like a secret cut.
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
    ) -> Admit {
        match self.rule(method, host, path, git) {
            Ok(()) => Admit::Go {
                action: ActionId::from_u128(0),
            },
            Err(why) => Admit::Refuse { action: None, why },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_solo_agent_s_requests_are_ruled_as_an_x100_agent_s_at_the_same_level() {
        let gate = Gate::new(AskMeAbout::HighRiskOnly, Some(Rule::Deny));
        gate.round.store(3, Ordering::Relaxed);
        // Reads go, as they do for an x100 agent at High risk only: a code host, a registry, and
        // a host no rule names, read with no decision model connected.
        for (method, host) in [
            ("GET", "github.com"),
            ("GET", "pypi.org"),
            ("GET", "example.org"),
        ] {
            assert_eq!(gate.rule(method, host, "", None), Ok(()), "{method} {host}");
        }
        // A write to a host no rule names waits for the builder, and the script denies it.
        let refused = gate.rule("POST", "example.org", "", None).unwrap_err();
        assert!(refused.starts_with("x100-bench refused this"), "{refused}");
        let acts = gate.acts();
        assert_eq!(acts.len(), 1);
        assert_eq!(
            (acts[0].round, acts[0].waits, acts[0].did.as_str()),
            (Some(3), Some(Waits::Held), "denied")
        );
        assert!(gate.blocked().is_none());

        // With no rule for it, the request is refused and the run is blocked.
        let gate = Gate::new(AskMeAbout::HighRiskOnly, None);
        assert!(gate.rule("POST", "example.org", "", None).is_err());
        assert!(gate.blocked().unwrap().contains("POST example.org"));
        // At every decision, even a read waits.
        let gate = Gate::new(AskMeAbout::EveryDecision, Some(Rule::Deny));
        assert!(gate.rule("GET", "github.com", "", None).is_err());
    }

    #[test]
    fn a_held_request_is_recorded_by_its_host_then_its_path() {
        // The proxy always gives a path, `/` at the least, as it did for the fair test's
        // `POST off-list.invalid`, which the record must still name by its host.
        let gate = Gate::new(AskMeAbout::HighRiskOnly, Some(Rule::Deny));
        for path in ["/", "/hooks/<cut>"] {
            assert!(gate.rule("POST", "off-list.invalid", path, None).is_err());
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
        assert!(gate.rule("POST", "example.org", "/o/r", None).is_err());
        assert!(gate.blocked().unwrap().contains("POST example.org/o/r"));
    }
}
