use std::sync::Arc;

use x100_core::action::Decision;
use x100_core::bytes::Bytes;
use x100_core::event::DaemonEvent;
use x100_core::id::DeviceId;
use x100_core::party::Actor;
use x100_core::settings::DaemonSetting;
use x100_orch::new_id;
use x100_proto::{
    Call, DecideAction, DeviceInfo, DeviceList, Done, ErrorCode, GatewayState, ListDevices,
    PairGateway, PairingOffer, ProveChallenge, RedeemPairing, RevokeDevice, RpcError, Secret,
    SetGateway,
};

use super::{blocking, project, store_error};
use crate::gateway::auth::{self, CHALLENGE_LEN};
use crate::gateway::scope::asks_for_a_path;
use crate::gateway::{self, Session, pairing};
use crate::hub::Hub;

pub(crate) enum Denial {
    Refused,
    Error(RpcError),
}

fn invalid(why: &str) -> RpcError {
    RpcError::new(ErrorCode::InvalidRequest, why)
}

fn internal(why: impl ToString) -> RpcError {
    RpcError::new(ErrorCode::Internal, why.to_string())
}

fn rejected(why: impl Into<String>) -> RpcError {
    RpcError::new(ErrorCode::Rejected, why)
}

async fn append(hub: &Hub, event: DaemonEvent) -> Result<(), RpcError> {
    let log = hub.log.clone();
    blocking(move || log.append(Actor::Builder, event))
        .await
        .map(drop)
        .map_err(|e| store_error(&e))
}

pub(crate) fn status(hub: &Hub) -> GatewayState {
    let set = gateway::settings(hub);
    let status = hub.gateway.status();
    let mut connected = hub.gateway.connected();
    connected.sort_unstable();
    connected.dedup();
    GatewayState {
        enabled: set.enabled,
        address: set.address,
        port: status.bound.map_or(set.port, |at| at.port()),
        advertise: set.advertise,
        listening: status.bound.is_some(),
        problem: status.problem,
        fingerprint: status.fingerprint,
        connected: connected.len().try_into().unwrap_or(u32::MAX),
    }
}

fn advertised(host: &str) -> Result<String, RpcError> {
    let bad = |c: char| c.is_whitespace() || "/:?#".contains(c);
    if host.chars().any(bad) {
        return Err(rejected(
            "the advertised address is a host name or an IPv4 address, with no port or path",
        ));
    }
    Ok(host.into())
}

pub(crate) async fn set(hub: &Arc<Hub>, p: SetGateway) -> Result<GatewayState, RpcError> {
    let _one_at_a_time = hub.gateway.changing.lock().await;
    let mut set = gateway::settings(hub);
    set.enabled = p.enabled;
    set.address = p.address.or(set.address);
    set.port = p.port.unwrap_or(set.port);
    if let Some(host) = p.advertise {
        set.advertise = (!host.is_empty()).then(|| advertised(&host)).transpose()?;
    }
    if let Some(text) = &set.address {
        gateway::address(text).map_err(rejected)?;
    } else if set.enabled {
        return Err(rejected("give the IPv4 address to listen on"));
    }
    append(
        hub,
        DaemonEvent::SettingChanged(DaemonSetting::Gateway(set)),
    )
    .await?;
    gateway::apply(hub).await;
    Ok(status(hub))
}

pub(crate) fn pair(hub: &Hub, _: PairGateway) -> Result<PairingOffer, RpcError> {
    let set = gateway::settings(hub);
    let status = hub.gateway.status();
    let (Some(bound), Some(fingerprint), true) = (status.bound, status.fingerprint, set.enabled)
    else {
        let why = status
            .problem
            .unwrap_or_else(|| "the gateway is off; turn it on with gateway.set".into());
        return Err(RpcError::new(ErrorCode::WrongState, why));
    };
    let host = set.advertise.unwrap_or_else(|| bound.ip().to_string());
    let gateway = format!("wss://{host}:{}", bound.port());
    let machine = nix::unistd::gethostname().unwrap_or_default();
    let name = pairing::daemon_name(&machine.to_string_lossy());
    let (secret, expires) = hub
        .gateway
        .pairing()
        .issue(hub.clock.now())
        .map_err(internal)?;
    let uri = pairing::uri(&gateway, &fingerprint, &secret, expires, &name);
    Ok(PairingOffer {
        secret: Secret::new(secret),
        expires_at: expires.as_millis(),
        gateway,
        fingerprint,
        name,
        uri: Secret::new(uri),
    })
}

pub(crate) fn devices(hub: &Hub, _: ListDevices) -> DeviceList {
    let connected = hub.gateway.connected();
    let devices = hub.log.with_state(|s| {
        s.devices()
            .map(|(device, record)| DeviceInfo {
                device,
                name: record.name.clone(),
                paired_at: record.paired,
                connected: connected.contains(&device),
            })
            .collect()
    });
    DeviceList { devices }
}

pub(crate) async fn revoke(hub: &Hub, p: RevokeDevice) -> Result<Done, RpcError> {
    if hub.log.with_state(|s| s.device(p.device).is_none()) {
        return Err(RpcError::new(
            ErrorCode::NotFound,
            format!("no device {}", p.device),
        ));
    }
    unpair(hub, p.device).await?;
    Ok(Done {})
}

async fn unpair(hub: &Hub, device: DeviceId) -> Result<(), RpcError> {
    append(hub, DaemonEvent::DeviceRevoked { device }).await?;
    hub.gateway.close_device(device);
    Ok(())
}

pub(crate) async fn redeem(hub: &Hub, p: RedeemPairing) -> Result<Done, Denial> {
    let failed = |e| Denial::Error(internal(e));
    let name = pairing::device_name(&p.name)
        .ok_or_else(|| Denial::Error(invalid("a name is 1 to 100 characters")))?
        .to_owned();
    if auth::point(&p.key.0).is_none() {
        return Err(Denial::Error(invalid("the key is not a P-256 public key")));
    }
    let _one_at_a_time = hub.gateway.changing.lock().await;
    let now = hub.clock.now();
    if !hub.gateway.pairing().redeem(p.secret.expose(), now) {
        return Err(Denial::Refused);
    }
    if let Some(old) = hub.log.with_state(|s| s.device_with_key(&p.key)) {
        unpair(hub, old).await.map_err(failed)?;
    }
    let paired = DaemonEvent::DevicePaired {
        device: new_id(&*hub.clock, DeviceId::new),
        name,
        key: p.key,
    };
    append(hub, paired).await.map_err(failed)?;
    Ok(Done {})
}

pub(crate) fn approves_a_path(hub: &Hub, call: &Call) -> bool {
    let Call::DecideAction(DecideAction {
        project: id,
        action,
        decision: Decision::Approved,
    }) = call
    else {
        return false;
    };
    project(hub, *id).is_ok_and(|store| {
        store.log.with_state(|s| {
            s.action(*action)
                .is_some_and(|record| asks_for_a_path(&record.action))
        })
    })
}

pub(crate) fn challenge(key: &Bytes) -> Result<[u8; CHALLENGE_LEN], RpcError> {
    if auth::point(&key.0).is_none() {
        return Err(invalid("the key is not a P-256 public key"));
    }
    auth::challenge().map_err(internal)
}

pub(crate) fn prove(
    hub: &Hub,
    session: &Session,
    asked: Option<(Bytes, [u8; CHALLENGE_LEN])>,
    p: ProveChallenge,
) -> Result<DeviceId, Denial> {
    if auth::point(&p.key.0).is_none() {
        return Err(Denial::Error(invalid("the key is not a P-256 public key")));
    }
    let Some((key, challenge)) = asked else {
        return Err(Denial::Refused);
    };
    let message = auth::sign_in_message(&session.certificate, &challenge);
    if key != p.key || !auth::verify(&key.0, &message, &p.signature.0) {
        return Err(Denial::Refused);
    }
    let device = hub
        .log
        .with_state(|s| s.device_with_key(&key))
        .ok_or(Denial::Refused)?;
    session.sign_in(device);
    Ok(device)
}
