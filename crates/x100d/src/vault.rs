use std::path::PathBuf;

use tokio::sync::mpsc;
use x100_core::event::DaemonEvent;
use x100_core::party::Actor;
use x100_core::settings::DaemonSetting;
use x100_orch::{EgressEnd, Orchestrator};
use x100_store::DaemonLog;
use x100_vault::{
    EgressOutcome, EgressReport, Keychain, NoKeychain, OsKeychain, Proxy, ProxyConfig,
    UpstreamTrust, Vault,
};

use crate::config::Config;
use crate::error::Error;

pub struct Opened {
    pub vault: Vault,
    pub proxy: Proxy,
    pub certificate: PathBuf,
    pub reports: mpsc::UnboundedReceiver<EgressReport>,
}

pub fn open(config: &Config) -> Result<Opened, Error> {
    let keychain: Box<dyn Keychain> = if config.no_keychain {
        Box::new(NoKeychain)
    } else {
        Box::new(OsKeychain::connect())
    };
    let vault = Vault::open(&config.data_dir.join("vault"), &*keychain)?;
    let authority = vault.authority()?;
    let certificate = authority.certificate_path().to_path_buf();
    let upstream = match &config.proxy_upstream_ca {
        Some(pem) => UpstreamTrust::from_pem_file(pem)?,
        None => UpstreamTrust::System,
    };
    let proxy_config = ProxyConfig {
        upstream,
        resolve: config.proxy_resolve.clone(),
        closed: !config.proxy_resolve.is_empty(),
    };
    let (proxy, reports) = Proxy::new(vault.clone(), authority, proxy_config)?;
    Ok(Opened {
        vault,
        proxy,
        certificate,
        reports,
    })
}

pub fn reconcile(vault: &Vault, log: &DaemonLog) -> Result<(), Error> {
    let logged: Vec<_> =
        log.with_state(|d| d.credentials().map(|r| r.credential.clone()).collect());
    for held in vault.list() {
        match logged.iter().find(|c| c.reference == held.reference) {
            None => {
                eprintln!(
                    "x100d: credential {} is in the vault but not in the log; removed",
                    held.reference
                );
                vault.remove(held.reference)?;
            }
            Some(c) if c.scope != held.scope => {
                eprintln!(
                    "x100d: credential {}'s scope differs from the log's; set to the log's",
                    held.reference
                );
                vault.set_scope(held.reference, c.scope.clone())?;
            }
            Some(_) => {}
        }
    }
    for c in logged {
        if vault.get(c.reference).is_none() {
            eprintln!(
                "x100d: credential {} is in the log but its value is gone; recorded removed",
                c.reference
            );
            log.append(
                Actor::Daemon,
                DaemonEvent::CredentialRemoved {
                    credential: c.reference,
                },
            )?;
            let kept: Vec<_> = log.with_state(|d| {
                d.settings()
                    .decision_models
                    .iter()
                    .filter(|m| m.credential != c.reference)
                    .cloned()
                    .collect()
            });
            if kept.len() != log.with_state(|d| d.settings().decision_models.len()) {
                let kept = DaemonSetting::DecisionModels(kept);
                log.append(Actor::Daemon, DaemonEvent::SettingChanged(kept))?;
            }
            if let Some(none) =
                log.with_state(|d| crate::methods::integration_without(d.settings(), c.reference))
            {
                log.append(Actor::Daemon, DaemonEvent::SettingChanged(none))?;
            }
            if let Some(kept) =
                log.with_state(|d| crate::methods::harness_without(d.settings(), c.reference))
            {
                log.append(Actor::Daemon, DaemonEvent::SettingChanged(kept))?;
            }
        }
    }
    Ok(())
}

pub fn drain(
    mut reports: mpsc::UnboundedReceiver<EgressReport>,
    orch: Orchestrator,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        while let Some(report) = reports.recv().await {
            let end = match &report.outcome {
                EgressOutcome::Answered(_) | EgressOutcome::Tunnelled => EgressEnd::Went,
                EgressOutcome::HostRefused => EgressEnd::RefusedByProxy,
                EgressOutcome::NotAdmitted => EgressEnd::NotAdmitted,
                EgressOutcome::Dropped => EgressEnd::Dropped,
                EgressOutcome::NotSent(why) => EgressEnd::NotSent(why.clone()),
                EgressOutcome::Failed(why) => EgressEnd::Failed(why.clone()),
            };
            let requester = report.requester;
            orch.egress(
                requester.project,
                requester.agent,
                report.request(),
                report.action,
                report.credential_uses(),
                end,
            )
            .await;
        }
    })
}
