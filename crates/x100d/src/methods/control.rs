//! The builder's controls: pause and resume a project, stop work and start it again, and stop
//! everything. Each goes through the orchestrator, which records it before it ends anything.

use x100_proto::{
    Done, PauseProject, ResumeProject, RpcError, StartWorkAgain, StopEverything, StopWork,
};

use super::{project, refused};
use crate::hub::Hub;

pub async fn pause(hub: &Hub, p: PauseProject) -> Result<Done, RpcError> {
    project(hub, p.project)?;
    hub.orch.pause(p.project).await.map_err(refused)?;
    Ok(Done {})
}

pub async fn resume(hub: &Hub, p: ResumeProject) -> Result<Done, RpcError> {
    project(hub, p.project)?;
    hub.orch.resume(p.project).await.map_err(refused)?;
    Ok(Done {})
}

pub async fn stop(hub: &Hub, p: StopWork) -> Result<Done, RpcError> {
    project(hub, p.project)?;
    hub.orch.stop(p.project, p.target).await.map_err(refused)?;
    Ok(Done {})
}

pub async fn start_again(hub: &Hub, p: StartWorkAgain) -> Result<Done, RpcError> {
    project(hub, p.project)?;
    hub.orch
        .start_again(p.project, p.target)
        .await
        .map_err(refused)?;
    Ok(Done {})
}

pub async fn stop_everything(hub: &Hub, _: StopEverything) -> Result<Done, RpcError> {
    hub.orch.stop_everything().await;
    Ok(Done {})
}
