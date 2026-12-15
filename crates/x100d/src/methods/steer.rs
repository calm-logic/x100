use crate::hub::Hub;
use x100_proto::{Done, RpcError, SteerAgent};

pub async fn send(hub: &Hub, p: SteerAgent) -> Result<Done, RpcError> {
    hub.orch
        .steer_with(p.project, p.agent, p.body, p.attachments, p.pick)
        .await
        .map_err(super::refused)?;
    Ok(Done {})
}
