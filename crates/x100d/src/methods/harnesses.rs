use std::collections::BTreeSet;
use std::path::PathBuf;

use x100_core::credential::{Credential, CredentialScope, Projects};
use x100_core::event::DaemonEvent;
use x100_core::harness::{HarnessAccount, HarnessAuth, HarnessProvider, Login};
use x100_core::id::{CredentialRef, HarnessId};
use x100_core::party::Actor;
use x100_core::settings::{DaemonSetting, DaemonSettings};
use x100_proto::{
    ConnectAuth, ConnectHarness, DisconnectHarness, Done, ErrorCode, HarnessConnected, RpcError,
    Secret,
};
use x100_store::DaemonLog;
use x100_vault::{SecretValue, Vault};

use super::credentials::vault_error;
use super::{blocking, daemon, store_error};
use crate::contain::on_path;
use crate::hub::Hub;

fn program_name(provider: HarnessProvider) -> &'static str {
    match provider {
        HarnessProvider::ClaudeCode => "claude",
        HarnessProvider::Codex => "codex",
        HarnessProvider::Antigravity => "agy",
    }
}

fn expand_home(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    if trimmed == "~"
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home);
    }
    PathBuf::from(trimmed)
}

pub async fn connect(hub: &Hub, p: ConnectHarness) -> Result<HarnessConnected, RpcError> {
    let program = program_name(p.provider);
    if hub.config.scripts_dir.is_none() && on_path(program).is_none() {
        return Err(RpcError::new(
            ErrorCode::Unavailable,
            format!(
                "{} (`{program}`) is not installed on PATH",
                p.provider.name()
            ),
        ));
    }
    let label = p
        .label
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let id = x100_orch::new_id(&*hub.clock, HarnessId::new);
    match p.auth {
        ConnectAuth::Login { dir } => {
            let trimmed = dir.trim();
            if trimmed.is_empty() {
                return Err(RpcError::new(
                    ErrorCode::Rejected,
                    "give the path to the login directory",
                ));
            }
            let path = expand_home(trimmed);
            if !path.is_dir() {
                return Err(RpcError::new(
                    ErrorCode::Rejected,
                    format!(
                        "login directory does not exist: {}. Sign in with `{program}` pointed at \
                         that folder first.",
                        path.display()
                    ),
                ));
            }
            let login = Login(path.display().to_string());
            let account = HarnessAccount {
                id,
                provider: p.provider,
                label,
                auth: HarnessAuth::Login(login.clone()),
            };
            let log = hub.log.clone();
            blocking(move || {
                let mut accounts = log.with_state(|d| d.settings().accounts.clone());
                let dup = accounts.iter().any(|a| {
                    a.provider == account.provider
                        && matches!(&a.auth, HarnessAuth::Login(l) if *l == login)
                });
                if dup {
                    return Err(RpcError::new(
                        ErrorCode::Rejected,
                        format!("{} at {} is already connected", p.provider.name(), login.0),
                    ));
                }
                accounts.push(account);
                log.append(
                    Actor::Builder,
                    DaemonEvent::SettingChanged(DaemonSetting::HarnessAccounts(accounts)),
                )
                .map_err(|e| store_error(&e))?;
                Ok(())
            })
            .await?;
        }
        ConnectAuth::ApiKey { key } => {
            keep(
                hub,
                id,
                p.provider,
                label,
                key,
                "API key",
                HarnessAuth::ApiKey,
            )
            .await?;
        }
        ConnectAuth::Token { token } => {
            if p.provider != HarnessProvider::ClaudeCode {
                return Err(RpcError::new(
                    ErrorCode::Rejected,
                    format!(
                        "{} does not run on a token: use a login directory or an API key",
                        p.provider.name()
                    ),
                ));
            }
            let whole = whole_token(&token)?;
            keep(
                hub,
                id,
                p.provider,
                label,
                whole,
                "token",
                HarnessAuth::Token,
            )
            .await?;
        }
    }
    daemon::rediscover(hub).await?;
    hub.orch.reconsider();
    Ok(HarnessConnected { harness: id })
}

pub(super) fn whole_token(pasted: &Secret) -> Result<Secret, RpcError> {
    let whole: String = pasted.expose().split_whitespace().collect();
    if whole.is_empty() {
        return Err(RpcError::new(
            ErrorCode::Rejected,
            "give the token that `claude setup-token` prints",
        ));
    }
    Ok(Secret::new(whole))
}

async fn keep(
    hub: &Hub,
    id: HarnessId,
    provider: HarnessProvider,
    label: Option<String>,
    secret: Secret,
    what: &str,
    auth: fn(CredentialRef) -> HarnessAuth,
) -> Result<(), RpcError> {
    let (vault, log) = (hub.vault.clone(), hub.log.clone());
    let credential = Credential {
        reference: x100_orch::new_id(&*hub.clock, CredentialRef::new),
        name: match &label {
            Some(l) => format!("{} ({l}) {what}", provider.name()),
            None => format!("{} {what}", provider.name()),
        },
        scope: CredentialScope {
            hosts: BTreeSet::from([provider.api_host().to_owned()]),
            commands: BTreeSet::new(),
            projects: Projects::All,
        },
        vault: x100_core::credential::VaultScope::Global,
    };
    let reference = credential.reference;
    let value = SecretValue::from(secret.expose());
    let account = HarnessAccount {
        id,
        provider,
        label,
        auth: auth(reference),
    };
    blocking(move || {
        let mut accounts = log.with_state(|d| d.settings().accounts.clone());
        vault.add(credential.clone(), value).map_err(vault_error)?;
        let undo = |e: x100_store::Error| {
            let _ = vault.remove(reference);
            store_error(&e)
        };
        log.append(Actor::Builder, DaemonEvent::CredentialAdded(credential))
            .map_err(undo)?;
        accounts.push(account);
        if let Err(e) = log.append(
            Actor::Builder,
            DaemonEvent::SettingChanged(DaemonSetting::HarnessAccounts(accounts)),
        ) {
            forget(&vault, &log, reference);
            return Err(store_error(&e));
        }
        Ok(())
    })
    .await
}

pub async fn disconnect(hub: &Hub, p: DisconnectHarness) -> Result<Done, RpcError> {
    let (vault, log) = (hub.vault.clone(), hub.log.clone());
    blocking(move || {
        let mut accounts = log.with_state(|d| d.settings().accounts.clone());
        let Some(pos) = accounts.iter().position(|a| a.id == p.harness) else {
            return Err(RpcError::new(
                ErrorCode::NotFound,
                format!("no connected harness account {}", p.harness),
            ));
        };
        let removed = accounts.remove(pos);
        log.append(
            Actor::Builder,
            DaemonEvent::SettingChanged(DaemonSetting::HarnessAccounts(accounts)),
        )
        .map_err(|e| store_error(&e))?;
        if let Some(cred) = removed.auth.credential() {
            forget(&vault, &log, cred);
        }
        Ok(())
    })
    .await?;
    daemon::rediscover(hub).await?;
    hub.orch.reconsider();
    Ok(Done {})
}

fn forget(vault: &Vault, log: &DaemonLog, credential: CredentialRef) {
    if let Err(e) = vault.remove(credential) {
        eprintln!("x100d: harness key {credential} could not be removed: {e}");
        return;
    }
    if let Err(e) = log.append(
        Actor::Builder,
        DaemonEvent::CredentialRemoved { credential },
    ) {
        eprintln!("x100d: removal of {credential} is not in the log: {e}");
    }
}

pub(super) fn removed(log: &DaemonLog, credential: CredentialRef) -> Result<(), RpcError> {
    let Some(setting) = log.with_state(|d| without(d.settings(), credential)) else {
        return Ok(());
    };
    log.append(Actor::Builder, DaemonEvent::SettingChanged(setting))
        .map(drop)
        .map_err(|e| store_error(&e))
}

pub(crate) fn without(
    settings: &DaemonSettings,
    credential: CredentialRef,
) -> Option<DaemonSetting> {
    let before = settings.accounts.len();
    let kept: Vec<_> = settings
        .accounts
        .iter()
        .filter(|a| a.auth.credential() != Some(credential))
        .cloned()
        .collect();
    (kept.len() < before).then_some(DaemonSetting::HarnessAccounts(kept))
}
