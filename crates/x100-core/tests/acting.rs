//! Which task a live driver acts for, as the fold holds it to and the orchestrator's slots read
//! it. A worker with `max_concurrency > 1` runs a driver per task, each started for its own task.

use x100_core::agent::{Agent, Position};
use x100_core::driver::{Driver, DriverEvent, Purpose, StartReason, View};
use x100_core::effort::Effort;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::Corrupt;
use x100_core::id::{AgentId, DriverId, TaskId};
use x100_core::party::{Actor, Party};
use x100_core::testing::{LogBuilder, MACHINE, fernleaf, opus};

/// A swarm worker of the CEO's with room for three drivers, and two tasks of its own delegated
/// before any driver of it starts, as the App worker's load run had them.
fn swarm() -> (LogBuilder, AgentId, TaskId, TaskId) {
    let f = fernleaf();
    let mut b = LogBuilder::after(f.log);
    let worker = b.id(AgentId::new);
    let appearance = b.child_look(f.ceo, worker);
    b.push(
        Actor::Agent(f.ceo),
        ProjectEvent::AgentAdded(Agent {
            id: worker,
            role: "Optimizer".into(),
            charter: "Tries strategies side by side.".into(),
            position: Position::Worker {
                parent: f.ceo,
                effort: None,
                manager: false,
                budget: None,
            },
            appearance,
            max_concurrency: 3,
        }),
    );
    let from = Party::Agent(f.ceo);
    let a = b.open_delegated(from, worker, "Strategy A", "Index scan.", Effort::Medium);
    let c = b.open_delegated(from, worker, "Strategy C", "Bloom filter.", Effort::Medium);
    (b, worker, a, c)
}

fn started(b: &mut LogBuilder, agent: AgentId, task: TaskId) -> Driver {
    Driver {
        id: b.id(DriverId::new),
        agent,
        harness: opus().harness,
        model: opus().model,
        effort: Effort::Medium,
        machine: MACHINE,
        purpose: Purpose::Work,
        view: View::Headless,
        why: StartReason::NewTask { task },
        chosen: Default::default(),
        task: Some(task),
    }
}

/// tsk_01M8JGBKVQBNGM8HY5D5XVQVK7: the driver started for Strategy A took its first turn while
/// Strategy C was the worker's latest task, and the fold took it to act for C from then on, so
/// the driver the orchestrator started for C was refused as "already acts for this agent". A
/// driver started for a task acts for that task, whatever the worker took up last.
#[test]
fn a_driver_started_for_a_task_acts_for_that_task_only() {
    let (mut b, worker, a, c) = swarm();
    let on_a = started(&mut b, worker, a);
    b.push(Actor::Daemon, ProjectEvent::DriverStarted(on_a.clone()));
    b.push(
        Actor::Daemon,
        ProjectEvent::Driver {
            driver: on_a.id,
            event: DriverEvent::TurnStarted { given: vec![] },
        },
    );
    let s = b.state();
    assert_eq!(
        s.driver(on_a.id).unwrap().task,
        Some(a),
        "it is on its own task"
    );
    assert_eq!(s.acting_driver_for(worker, Some(c)), None);
    assert_eq!(s.acting_driver_for(worker, Some(a)), Some(on_a.id));
    let on_c = started(&mut b, worker, c);
    b.push(Actor::Daemon, ProjectEvent::DriverStarted(on_c.clone()));
    assert_eq!(b.state().acting_driver_for(worker, Some(c)), Some(on_c.id));
}

/// The rule still refuses a second driver for one task.
#[test]
fn a_second_driver_for_the_same_task_is_refused() {
    let (mut b, worker, a, _) = swarm();
    let first = started(&mut b, worker, a);
    b.push(Actor::Daemon, ProjectEvent::DriverStarted(first.clone()));
    let second = started(&mut b, worker, a);
    let mut state = b.state().clone();
    let last = b.finish();
    let envelope = Envelope {
        seq: Seq(last.len() as u64 + 1),
        at: last.last().unwrap().at,
        by: Actor::Daemon,
        event: ProjectEvent::DriverStarted(second),
    };
    let err = state.apply(&envelope).unwrap_err();
    assert_eq!(err.cause, Corrupt::SecondDriver(first.id));
}
