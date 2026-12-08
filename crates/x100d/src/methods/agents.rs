use x100_harness::terminal::Size;
use x100_proto::{
    CancelJob, DecideAction, Done, ErrorCode, Inbox, InboxEntry, InterruptTurn, ReadInbox,
    ReadWaits, ResizeTerminal, RevertTeamChange, RpcError, SetAppearance, SetEffortRange,
    SetTeamLeadBudget, Waits,
};

use super::{project, refused, terminal_of};
use crate::hub::Hub;

pub async fn cancel_job(hub: &Hub, p: CancelJob) -> Result<Done, RpcError> {
    project(hub, p.project)?;
    hub.orch
        .cancel_job(p.project, p.job)
        .await
        .map_err(refused)?;
    Ok(Done {})
}

pub async fn decide(hub: &Hub, p: DecideAction) -> Result<Done, RpcError> {
    project(hub, p.project)?;
    hub.orch
        .decide(p.project, p.action, p.decision)
        .await
        .map_err(refused)?;
    Ok(Done {})
}

pub fn waits(hub: &Hub, p: ReadWaits) -> Result<Waits, RpcError> {
    project(hub, p.project)?;
    hub.orch
        .waits(p.project, p.agent)
        .map(|waits| Waits { waits })
        .ok_or_else(|| RpcError::new(ErrorCode::NotFound, format!("no agent {}", p.agent)))
}

pub fn inbox(hub: &Hub, p: ReadInbox) -> Result<Inbox, RpcError> {
    let store = project(hub, p.project)?;
    store
        .log
        .with_state(|s| {
            let a = s.agent(p.agent)?;
            let waiting: Vec<_> = a.inbox.waiting().collect();
            Some(Inbox {
                items: a
                    .inbox
                    .unhandled()
                    .filter_map(|id| {
                        Some(InboxEntry {
                            id,
                            item: a.items.get(&id)?.clone(),
                            being_handled: !waiting.contains(&id),
                        })
                    })
                    .collect(),
            })
        })
        .ok_or_else(|| RpcError::new(ErrorCode::NotFound, format!("no agent {}", p.agent)))
}

pub async fn interrupt_turn(hub: &Hub, p: InterruptTurn) -> Result<Done, RpcError> {
    let store = project(hub, p.project)?;
    store
        .log
        .with_state(|s| s.agent(p.agent).map(|_| ()))
        .ok_or_else(|| RpcError::new(ErrorCode::NotFound, format!("no agent {}", p.agent)))?;
    hub.orch
        .interrupt_turn(p.project, p.agent)
        .await
        .map_err(|_| {
            RpcError::new(
                ErrorCode::WrongState,
                format!("{} has no turn running to stop", p.agent),
            )
        })?;
    Ok(Done {})
}

pub async fn resize_terminal(hub: &Hub, p: ResizeTerminal) -> Result<Done, RpcError> {
    let (store, lease) = terminal_of(hub, p.project, p.run, None)?;
    let (min, max) = (ResizeTerminal::MIN, ResizeTerminal::MAX);
    if !(min.0..=max.0).contains(&p.cols) || !(min.1..=max.1).contains(&p.rows) {
        return Err(RpcError::new(
            ErrorCode::Rejected,
            format!(
                "a terminal is {} by {} to {} by {} cells, not {} by {}",
                min.0, min.1, max.0, max.1, p.cols, p.rows
            ),
        ));
    }
    let live = store
        .log
        .with_state(|s| s.lease(lease).is_some_and(|d| d.state.is_live()));
    if !live {
        return Err(ended());
    }
    let size = Size {
        cols: p.cols,
        rows: p.rows,
    };
    hub.orch
        .resize_terminal(p.project, lease, size)
        .await
        .map_err(|_| ended())?;
    Ok(Done {})
}

fn ended() -> RpcError {
    RpcError::new(ErrorCode::WrongState, "the connection has ended already")
}

pub async fn set_budget(hub: &Hub, p: SetTeamLeadBudget) -> Result<Done, RpcError> {
    project(hub, p.project)?;
    hub.orch
        .set_budget(p.project, p.team_lead, p.budget)
        .await
        .map_err(refused)?;
    Ok(Done {})
}

pub async fn set_effort(hub: &Hub, p: SetEffortRange) -> Result<Done, RpcError> {
    project(hub, p.project)?;
    hub.orch
        .set_effort(p.project, p.agent, p.range)
        .await
        .map_err(refused)?;
    Ok(Done {})
}

pub async fn set_appearance(hub: &Hub, p: SetAppearance) -> Result<Done, RpcError> {
    project(hub, p.project)?;
    hub.orch
        .set_appearance(p.project, p.agent, p.appearance)
        .await
        .map_err(refused)?;
    Ok(Done {})
}

pub async fn revert_team_change(hub: &Hub, p: RevertTeamChange) -> Result<Done, RpcError> {
    project(hub, p.project)?;
    hub.orch
        .revert_team_change(p.project, p.change)
        .await
        .map_err(refused)?;
    Ok(Done {})
}
