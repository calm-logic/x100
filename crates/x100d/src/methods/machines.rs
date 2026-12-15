use x100_proto::{
    AddMachine, ConfirmMachine, Done, GrantMachine, HostKeysOffered, ListMachines, MachineGranted,
    MachineJoined, MachineList, MachineProbed, ProbeMachine, RemoveMachine, RpcError, ScanMachine,
    SetMachineRiskFloor, WithdrawMachine,
};
use x100_remote::Address;

use super::refused;
use crate::hub::Hub;

pub fn list(hub: &Hub, _: ListMachines) -> MachineList {
    MachineList {
        machines: hub.log.with_state(|d| d.machines().cloned().collect()),
    }
}

pub async fn scan(hub: &Hub, p: ScanMachine) -> Result<HostKeysOffered, RpcError> {
    let address = Address {
        host: p.host,
        user: p.user,
        port: p.port,
    };
    let keys = hub.orch.scan_machine(&address).await.map_err(refused)?;
    Ok(HostKeysOffered { keys })
}

pub async fn add(hub: &Hub, p: AddMachine) -> Result<MachineJoined, RpcError> {
    let address = Address {
        host: p.host,
        user: p.user,
        port: p.port,
    };
    let machine = hub
        .orch
        .add_machine(p.name, address, p.host_key, p.risk_floor)
        .await
        .map_err(refused)?;
    Ok(MachineJoined { machine })
}

pub async fn confirm(hub: &Hub, p: ConfirmMachine) -> Result<Done, RpcError> {
    hub.orch
        .confirm_machine(p.machine, p.host_key)
        .await
        .map_err(refused)?;
    Ok(Done {})
}

pub async fn probe(hub: &Hub, p: ProbeMachine) -> Result<MachineProbed, RpcError> {
    let health = hub.orch.probe_machine(p.machine).await.map_err(refused)?;
    Ok(MachineProbed { health })
}

pub async fn set_risk_floor(hub: &Hub, p: SetMachineRiskFloor) -> Result<Done, RpcError> {
    hub.orch
        .set_machine_risk_floor(p.machine, p.floor)
        .await
        .map_err(refused)?;
    Ok(Done {})
}

pub async fn remove(hub: &Hub, p: RemoveMachine) -> Result<Done, RpcError> {
    hub.orch.remove_machine(p.machine).await.map_err(refused)?;
    Ok(Done {})
}

pub async fn grant(hub: &Hub, p: GrantMachine) -> Result<MachineGranted, RpcError> {
    let environment = hub
        .orch
        .grant_machine(p.project, p.name, p.machine, p.workdir, p.purpose)
        .await
        .map_err(refused)?;
    Ok(MachineGranted { environment })
}

pub async fn withdraw(hub: &Hub, p: WithdrawMachine) -> Result<Done, RpcError> {
    hub.orch
        .withdraw_machine(p.project, p.environment)
        .await
        .map_err(refused)?;
    Ok(Done {})
}
