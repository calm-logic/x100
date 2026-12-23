use std::collections::BTreeSet;

use x100_core::agent::AgentState;
use x100_core::event::ProjectEvent;
use x100_core::fold::{AgentRecord, ProjectState};
use x100_core::id::AgentId;
use x100_core::inbox::InboxItem;
use x100_core::party::Actor;
use x100_core::process::ProcessEnd;
use x100_core::run::{EndReason, Failure, LeaseState, StopReason};
use x100_core::time::Clock;
use x100_store::ProjectStore;

pub fn recover(store: &ProjectStore, clock: &dyn Clock) -> x100_store::Result<()> {
    let unfinished = store
        .log
        .with_state(|s| crate::desk::environment::recover(s, clock));
    store.log.append_all(unfinished)?;
    let never_started = store
        .log
        .with_state(|s| crate::desk::remote::recover(s, clock));
    store.log.append_all(never_started)?;
    let running: Vec<_> = store.log.with_state(|s| {
        s.agents()
            .flat_map(|a| a.processes.keys().map(move |name| (a.id, name.clone())))
            .collect()
    });
    for (agent, name) in &running {
        let (agent, name) = (*agent, name.clone());
        let end = ProcessEnd::SandboxDestroyed;
        store.log.append(
            Actor::Daemon,
            ProjectEvent::ProcessStopped { agent, name, end },
        )?;
    }
    let told = store.log.with_state(|s| {
        let mut told = told_of_the_restart(
            s,
            clock,
            running.iter().map(|(a, _)| *a).chain(left_running(s)),
        );
        let ended = crate::settle::settle(s, &told, clock);
        told.extend(ended);
        told
    });
    store.log.append_all(told)?;
    let _ = std::fs::remove_dir_all(store.dir.join(crate::check::WORK));
    let scratch = store.dir.join(crate::merging::SCRATCH);
    let code = store
        .log
        .with_state(|s| s.project().and_then(|p| p.code_dir.clone()));
    if let (Some(code), Ok(made)) = (code, std::fs::read_dir(&scratch)) {
        let git = x100_store::Git::new(code);
        for entry in made.flatten() {
            git.drop_scratch(&entry.path());
        }
    }
    let _ = std::fs::remove_dir_all(&scratch);
    Ok(())
}

pub(crate) fn left_running(s: &ProjectState) -> Vec<AgentId> {
    s.agents()
        .filter(|a| {
            a.leases
                .last()
                .and_then(|l| s.lease(*l))
                .is_some_and(|l| l.background && still_waiting(&l.state))
        })
        .map(|a| a.id)
        .collect()
}

fn still_waiting(state: &LeaseState) -> bool {
    state.is_live()
        || matches!(
            state,
            LeaseState::Ended(EndReason::Stopped(StopReason::DaemonRestarted))
        )
}

pub(crate) fn told_of_the_restart(
    s: &ProjectState,
    clock: &dyn Clock,
    agents: impl IntoIterator<Item = AgentId>,
) -> Vec<(Actor, ProjectEvent)> {
    let agents: BTreeSet<AgentId> = agents.into_iter().collect();
    agents
        .into_iter()
        .filter_map(|agent| s.agent(agent))
        .filter(|a| a.state != AgentState::Retired && !told_already(a))
        .map(|a| {
            let notice = InboxItem::TurnFailed {
                task: s.current_task(a.id).map(|t| t.task.id),
                failure: Failure::DaemonRestarted,
                redoing: Vec::new(),
            };
            crate::settle::deliver(clock, a.id, notice)
        })
        .collect()
}

fn told_already(a: &AgentRecord) -> bool {
    a.inbox.waiting().any(|i| {
        matches!(
            a.items.get(&i),
            Some(InboxItem::TurnFailed {
                failure: Failure::DaemonRestarted,
                ..
            })
        )
    })
}
