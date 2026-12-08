mod action;
mod budget;
mod dispatch;
mod job;
mod takeover;
mod team;
mod wait;

use std::fmt::Debug;
use std::hash::Hash;

use stateright::{Checker, HasDiscoveries, Model};

pub(crate) fn is_terminal<M: Model>(model: &M, state: &M::State) -> bool {
    let mut actions = Vec::new();
    model.actions(state, &mut actions);
    actions
        .into_iter()
        .all(|a| model.next_state(state, a).is_none())
}

fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

pub(crate) fn prove<M>(name: &str, model: M) -> usize
where
    M: Model + Send + Sync + 'static,
    M::State: Clone + Debug + Hash + PartialEq + Send + Sync,
    M::Action: Clone + Debug + PartialEq + Send + Sync,
{
    let names: Vec<&str> = model.properties().iter().map(|p| p.name).collect();
    let checker = model.checker().threads(threads()).spawn_bfs().join();
    checker.assert_properties();
    let unique = checker.unique_state_count();
    println!(
        "proved {name}: {unique} unique states ({} visited), max depth {}, every property holds: {}",
        checker.state_count(),
        checker.max_depth(),
        names.join("; ")
    );
    unique
}

pub(crate) fn refute<M>(name: &str, model: M, property: &'static str) -> usize
where
    M: Model + Send + Sync + 'static,
    M::State: Clone + Debug + Hash + PartialEq + Send + Sync,
    M::Action: Clone + Debug + PartialEq + Send + Sync,
{
    let checker = model
        .checker()
        .threads(threads())
        .finish_when(HasDiscoveries::AnyOf([property].into()))
        .spawn_bfs()
        .join();
    let actions = checker.assert_any_discovery(property).into_actions();
    println!(
        "refuted {name}: \"{property}\" fails after {} steps: {actions:?}",
        actions.len()
    );
    actions.len()
}
