use std::sync::Arc;

use x100_core::bytes::Bytes;
use x100_core::event::DaemonEvent;
use x100_core::id::ComputerId;
use x100_core::outside::OutsideMessage;
use x100_orch::new_id;
use x100_proto::{
    ComputerInfo, ComputerJoined, ComputerList, ComputerView, Done, ErrorCode, InviteComputer,
    JoinComputer, LeaveComputer, LinkComputer, PairingOffer, ReadComputer, RpcError, Secret,
    SharedPhone, UnlinkComputer,
};

use super::gateway::{Denial, append, internal, invalid, not_listening, rejected};
use crate::computers::{self, dial::Dialed, dial::Failed, dial::authority, public_key};
use crate::gateway::{self, auth, pairing};
use crate::hub::Hub;

fn info(hub: &Hub, computer: ComputerId) -> Option<ComputerInfo> {
    let seen = hub.computers.seen(computer);
    hub.log.with_state(|s| {
        s.computer(computer).map(|c| ComputerInfo {
            computer,
            name: c.name.clone(),
            gateway: c.gateway.clone(),
            fingerprint: c.fingerprint.clone(),
            linked_at: c.linked,
            reachable: seen.reachable,
            problem: seen.problem,
        })
    })
}

pub(crate) fn list(hub: &Hub) -> ComputerList {
    let ids: Vec<ComputerId> = hub
        .log
        .with_state(|s| s.computers().map(|(id, _)| id).collect());
    ComputerList {
        name: pairing::this_computer(),
        computers: ids.into_iter().filter_map(|id| info(hub, id)).collect(),
    }
}

pub(crate) fn invite(hub: &Hub, _: InviteComputer) -> Result<PairingOffer, RpcError> {
    let (gateway, fingerprint) = gateway::reached_at(hub).ok_or_else(|| not_listening(hub))?;
    let name = pairing::this_computer();
    let (secret, expires) = hub
        .computers
        .linking()
        .issue(hub.clock.now())
        .map_err(internal)?;
    let uri = pairing::uri(
        pairing::LINK,
        &gateway,
        &fingerprint,
        &secret,
        expires,
        &name,
    );
    Ok(PairingOffer {
        secret: Secret::new(secret),
        expires_at: expires.as_millis(),
        gateway,
        fingerprint,
        name,
        uri: Secret::new(uri),
    })
}

struct Other {
    name: String,
    key: Bytes,
    gateway: String,
    fingerprint: String,
}

async fn linked(hub: &Arc<Hub>, other: Other) -> Result<ComputerId, RpcError> {
    let old = hub.log.with_state(|s| s.computer_with_key(&other.key));
    if let Some(old) = old {
        computers::forget(hub, old).await.map_err(internal)?;
    }
    let _one_at_a_time = hub.computers.changing.lock().await;
    let computer = new_id(&*hub.clock, ComputerId::new);
    let event = DaemonEvent::ComputerLinked {
        computer,
        name: other.name,
        key: other.key,
        gateway: other.gateway,
        fingerprint: other.fingerprint,
    };
    append(hub, event).await?;
    computers::apply(hub);
    Ok(computer)
}

fn named(name: &str) -> Result<String, RpcError> {
    pairing::device_name(name)
        .map(str::to_owned)
        .ok_or_else(|| invalid("a name is 1 to 100 characters"))
}

pub(crate) async fn link(hub: &Arc<Hub>, p: LinkComputer) -> Result<ComputerInfo, RpcError> {
    let offer = pairing::read_link(p.code.expose())
        .ok_or_else(|| invalid("this is not a link code: it starts with x100://link?"))?;
    let (gateway, fingerprint) = gateway::reached_at(hub).ok_or_else(|| not_listening(hub))?;
    let identity = hub.gateway.identity().ok_or_else(|| not_listening(hub))?;
    if offer.fingerprint == fingerprint {
        return Err(rejected(
            "this code is this computer's own: run it on the other one",
        ));
    }
    let failed = |failed: Failed| match failed {
        Failed::Answered(e) if e.code == ErrorCode::NotFound => {
            rejected("the code was used or has expired: make a new one on the other computer")
        }
        Failed::Answered(e) => rejected(e.message),
        other => rejected(format!(
            "the other computer cannot be reached: {}",
            other.words()
        )),
    };
    let mut dialed = Dialed::open(&offer.gateway, &offer.fingerprint)
        .await
        .map_err(failed)?;
    let joined = dialed
        .call(JoinComputer {
            secret: Secret::new(offer.secret),
            name: pairing::this_computer(),
            key: public_key(&identity),
            gateway,
            fingerprint,
        })
        .await
        .map_err(failed)?;
    if auth::point(&joined.key.0).is_none() {
        return Err(rejected("the other computer gave no usable key"));
    }
    let other = Other {
        name: named(&joined.name)?,
        key: joined.key,
        gateway: offer.gateway,
        fingerprint: offer.fingerprint,
    };
    let computer = linked(hub, other).await?;
    info(hub, computer).ok_or_else(|| internal("the link was ended at once"))
}

pub(crate) async fn join(hub: &Arc<Hub>, p: JoinComputer) -> Result<ComputerJoined, Denial> {
    let name = named(&p.name).map_err(Denial::Error)?;
    if auth::point(&p.key.0).is_none() {
        return Err(Denial::Error(invalid("the key is not a P-256 public key")));
    }
    if authority(&p.gateway).is_none() {
        return Err(Denial::Error(invalid(
            "the gateway is not a wss:// address",
        )));
    }
    let now = hub.clock.now();
    if !hub.computers.linking().redeem(p.secret.expose(), now) {
        return Err(Denial::Refused);
    }
    let identity = hub
        .gateway
        .identity()
        .ok_or_else(|| Denial::Error(not_listening(hub)))?;
    Dialed::open(&p.gateway, &p.fingerprint)
        .await
        .map_err(|e| {
            Denial::Error(rejected(format!(
                "the other computer cannot reach this one back: {}",
                e.words()
            )))
        })?;
    let other = Other {
        name,
        key: p.key,
        gateway: p.gateway,
        fingerprint: p.fingerprint,
    };
    linked(hub, other).await.map_err(Denial::Error)?;
    Ok(ComputerJoined {
        name: pairing::this_computer(),
        key: public_key(&identity),
    })
}

pub(crate) async fn unlink(hub: &Arc<Hub>, p: UnlinkComputer) -> Result<Done, RpcError> {
    let computer = p.computer;
    if hub.log.with_state(|s| s.computer(computer).is_none()) {
        return Err(RpcError::new(
            ErrorCode::NotFound,
            format!("no computer {computer}"),
        ));
    }
    if hub.computers.seen(computer).reachable {
        let _ = computers::tell(hub, computer, LeaveComputer {}).await;
    }
    computers::forget(hub, computer).await.map_err(internal)?;
    Ok(Done {})
}

pub(crate) async fn read(
    hub: &Hub,
    computer: ComputerId,
    p: ReadComputer,
) -> Result<ComputerView, RpcError> {
    let moved = hub
        .log
        .with_state(|s| s.computer(computer).is_some_and(|c| c.gateway != p.gateway));
    if moved && authority(&p.gateway).is_some() {
        let gateway = p.gateway;
        append(hub, DaemonEvent::ComputerMoved { computer, gateway }).await?;
    }
    hub.computers.heard_from(computer);
    computers::unpair(hub, &p.revoked).await.map_err(internal)?;
    let projects = hub.orch.agents().await;
    Ok(hub.log.with_state(|s| ComputerView {
        name: pairing::this_computer(),
        phones: s
            .devices()
            .filter(|(_, d)| d.from.is_none())
            .map(|(device, d)| SharedPhone {
                device,
                name: d.name.clone(),
                key: d.key.clone(),
            })
            .collect(),
        revoked: s.revoked_devices().iter().copied().collect(),
        revoked_phones: computers::revoked_phones(s),
        refuses: p
            .revoked
            .into_iter()
            .filter(|p| s.device_with_key(&p.key).is_none())
            .map(|p| p.device)
            .collect(),
        projects,
    }))
}

pub(crate) async fn deliver(
    hub: &Hub,
    computer: ComputerId,
    mut message: OutsideMessage,
) -> Result<Done, RpcError> {
    message.sender.computer = hub
        .log
        .with_state(|s| s.computer(computer).map(|c| c.name.clone()));
    hub.orch.take_in(message).await.map_err(rejected)?;
    Ok(Done {})
}

pub(crate) async fn leave(hub: &Arc<Hub>, computer: ComputerId) -> Result<Done, RpcError> {
    computers::forget(hub, computer).await.map_err(internal)?;
    Ok(Done {})
}
