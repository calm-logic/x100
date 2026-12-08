use x100_core::event::ProjectEvent;
use x100_core::id::DriverId;
use x100_core::party::Actor;
use x100_core::process::ProcessEnd;
use x100_core::run::{Failure, LeaseEvent, LeaseState, StopReason};
use x100_core::thread::{ItemBody, NewThreadItem, ThreadKey, TurnEnd};
use x100_core::time::Clock;
use x100_store::ProjectStore;

pub fn recover(store: &ProjectStore, clock: &dyn Clock) -> x100_store::Result<Vec<DriverId>> {
    let live: Vec<_> = store.log.with_state(|s| {
        s.live_leases()
            .map(|d| {
                (
                    d.lease.id,
                    d.lease.agent,
                    d.lease.run,
                    d.task.or(d.lease.task),
                    d.turns,
                    d.state.clone(),
                )
            })
            .collect()
    });
    let unfinished = store
        .log
        .with_state(|s| crate::desk::environment::recover(s, clock));
    store.log.append_all(unfinished)?;
    let mut recovered = Vec::new();
    for (lease, agent, run, task, turns, state) in live {
        let mut items = Vec::new();
        let event = match state {
            LeaseState::Warm => LeaseEvent::Stopped(StopReason::DaemonRestarted),
            LeaseState::Running => {
                let mut ended = NewThreadItem::for_run(
                    &ThreadKey::lease(agent, lease),
                    run,
                    format!("x100:{lease}:recover:turn_end"),
                    clock.now(),
                    ItemBody::TurnEnded {
                        how: TurnEnd::Failed {
                            detail: "the daemon restarted".into(),
                        },
                    },
                );
                ended.task_id = task;
                ended.turn = (turns > 0).then_some(turns);
                items.push(ended);
                LeaseEvent::Failed(Failure::DaemonRestarted)
            }
            _ => LeaseEvent::Failed(Failure::DaemonRestarted),
        };
        store.log.commit_with_items(
            vec![(Actor::Daemon, ProjectEvent::Driver { lease, event })],
            items,
        )?;
        recovered.push(lease);
    }
    let running: Vec<_> = store.log.with_state(|s| {
        s.agents()
            .flat_map(|a| a.processes.keys().map(move |name| (a.id, name.clone())))
            .collect()
    });
    for (agent, name) in running {
        let end = ProcessEnd::SandboxDestroyed;
        store.log.append(
            Actor::Daemon,
            ProjectEvent::ProcessStopped { agent, name, end },
        )?;
    }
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
    Ok(recovered)
}
