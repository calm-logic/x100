//! What the gate looks up on every request, kept up to date as events are folded, so a lookup costs
//! the same however long the project's log is.
//!
//! It is not serialised: everything in it follows from the actions and tasks, so a snapshot read
//! back rebuilds it with [`GateIndex::of`], and a restart rebuilds it by folding the log.

use std::collections::{BTreeMap, BTreeSet};

use crate::action::{Action, ActionState, Permit, Request, normal_host};
use crate::fold::records::{ActionRecord, TaskRecord};
use crate::id::{ActionId, AgentId, TaskId};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct GateIndex {
    /// Approved commands and requests out that were not carried out or failed, by agent and
    /// exact permit. Ordered by id, which is the order the old scan of every action found them.
    unused: BTreeMap<AgentId, BTreeMap<Permit, BTreeSet<ActionId>>>,
    /// Hosts, in their normal form, that the builder approved a request to. Only the builder's
    /// decision counts: if a request the classifier allowed made its host familiar, an agent could
    /// make any host familiar with a harmless read and then send to it.
    familiar: BTreeSet<String>,
    /// Agents that have been assigned a task. An assignment never changes hands and never goes
    /// away, so this only grows.
    assigned: BTreeSet<AgentId>,
}

impl GateIndex {
    /// The index the fold would have built, from the records alone.
    pub(crate) fn of(
        actions: &BTreeMap<ActionId, ActionRecord>,
        tasks: &BTreeMap<TaskId, TaskRecord>,
    ) -> Self {
        let mut index = Self::default();
        for record in actions.values() {
            match record.state {
                ActionState::Approved => index.approved(&record.action),
                // Only an Approve or a Deny sets `decided`, and a denied action never runs.
                ActionState::CarriedOut | ActionState::Failed if record.decided.is_some() => {
                    index.approved(&record.action);
                    index.left_approved(&record.action);
                }
                _ => {}
            }
        }
        for task in tasks.values() {
            if let Some(a) = task.state.assignment() {
                index.assigned.insert(a.assignee);
            }
        }
        index
    }

    /// The builder approved `action`.
    pub(crate) fn approved(&mut self, action: &Action) {
        if let Request::Egress { host, .. } = &action.request {
            self.familiar.insert(normal_host(host));
        }
        if let Some(permit) = Permit::of(&action.request) {
            self.unused
                .entry(action.agent)
                .or_default()
                .entry(permit)
                .or_default()
                .insert(action.id);
        }
    }

    /// An approved `action` was carried out or failed, so it lets nothing more through.
    pub(crate) fn left_approved(&mut self, action: &Action) {
        let Some(permit) = Permit::of(&action.request) else {
            return;
        };
        let Some(by_permit) = self.unused.get_mut(&action.agent) else {
            return;
        };
        if let Some(ids) = by_permit.get_mut(&permit) {
            ids.remove(&action.id);
            // Empty entries are dropped so the index equals the one `of` rebuilds.
            if ids.is_empty() {
                by_permit.remove(&permit);
            }
        }
        if by_permit.is_empty() {
            self.unused.remove(&action.agent);
        }
    }

    pub(crate) fn assigned(&mut self, agent: AgentId) {
        self.assigned.insert(agent);
    }

    pub(crate) fn unused(&self, agent: AgentId, permit: &Permit) -> impl Iterator<Item = ActionId> {
        self.unused
            .get(&agent)
            .and_then(|by_permit| by_permit.get(permit))
            .into_iter()
            .flatten()
            .copied()
    }

    pub(crate) fn is_familiar(&self, host: &str) -> bool {
        self.familiar.contains(host)
    }

    pub(crate) fn was_assigned(&self, agent: AgentId) -> bool {
        self.assigned.contains(&agent)
    }
}

#[cfg(test)]
mod tests {
    use crate::action::{
        Action, ActionEvent, ActionKind, AskMeAbout, Classification, ClassifiedBy, Permit, Request,
        Risk,
    };
    use crate::effort::{Effort, EffortRange};
    use crate::event::{Envelope, ProjectEvent, Seq};
    use crate::fold::ProjectState;
    use crate::id::{ActionId, AgentId, DriverId, TaskId};
    use crate::money::{Money, Percent};
    use crate::party::{Actor, Party};
    use crate::project::Settings;
    use crate::task::{Assignment, Opening, Task};
    use crate::time::Timestamp;

    fn push(state: &mut ProjectState, event: ProjectEvent) {
        let seq = Seq(state.seq().map_or(1, |s| s.0 + 1));
        let at = Timestamp::from_millis(1_000 * seq.0);
        let by = Actor::Daemon;
        state
            .apply(&Envelope { seq, at, by, event })
            .expect("the event folds");
    }

    fn act(state: &mut ProjectState, id: u128, request: Request, ends: &[ActionEvent]) {
        let action = Action {
            id: ActionId::from_u128(id),
            agent: CEO,
            request,
        };
        push(state, ProjectEvent::ActionProposed(action));
        let classification = Classification {
            kind: ActionKind::SendOutside,
            risk: Risk::High,
            by: ClassifiedBy::Rules,
            why: "test".into(),
        };
        let events = [ActionEvent::Classified(classification)]
            .into_iter()
            .chain(ends.iter().cloned());
        for event in events {
            let action = ActionId::from_u128(id);
            push(state, ProjectEvent::Action { action, event });
        }
    }

    const CEO: AgentId = AgentId::from_u128(1);
    const STRANGER: AgentId = AgentId::from_u128(2);
    const DRIVER: DriverId = DriverId::from_u128(3);

    fn command(command: &str) -> Request {
        Request::Command {
            driver: DRIVER,
            command: command.into(),
        }
    }

    fn post(host: &str) -> Request {
        Request::Egress {
            driver: DRIVER,
            host: host.into(),
            method: "POST".into(),
            path: String::new(),
            git: None,
        }
    }

    fn answers(state: &ProjectState) -> (Vec<ActionId>, Vec<ActionId>, [bool; 4]) {
        let publish = Permit::of(&command("npm publish")).expect("a permit");
        let send = Permit::of(&post("api.acme.example")).expect("a permit");
        (
            state.unused_approvals(CEO, &publish).collect(),
            state.unused_approvals(CEO, &send).collect(),
            [
                state.host_approved("api.acme.example"),
                state.host_approved("history.example"),
                state.ever_assigned(CEO),
                state.ever_assigned(STRANGER),
            ],
        )
    }

    /// The lookups answer from the index alone: with the actions and tasks taken out of the state,
    /// they give the same answers, so their cost cannot depend on how many there are.
    #[test]
    fn the_gate_lookups_read_no_action_and_no_task() {
        let mut state = ProjectState::default();
        push(
            &mut state,
            ProjectEvent::Created {
                name: "Fernleaf".into(),
                ceo: CEO,
                charter: "Test".into(),
                effort: EffortRange::FULL,
                settings: Settings {
                    ask_me_about: AskMeAbout::HighRiskOnly,
                    budget: Money::from_dollars(50),
                    lab_share: Percent::new(10).expect("a percentage"),
                    review: Default::default(),
                    sandbox: Default::default(),
                    trial_before_commit: false,
                    remote_repo: false,
                    after_merge: None,
                    reflection: Default::default(),
                    allowed: Default::default(),
                },
            },
        );
        let approve = [ActionEvent::Held, ActionEvent::Approved];
        act(&mut state, 10, command("npm publish"), &approve);
        act(&mut state, 11, command("npm publish"), &approve);
        act(&mut state, 12, post("api.acme.example"), &approve);
        // A long history the old scan read on every request: classifier-allowed requests to a host
        // that never becomes familiar, approvals used up, and tasks.
        for n in 0..2_000u128 {
            let allowed = [ActionEvent::Allowed, ActionEvent::CarriedOut];
            act(&mut state, 1_000 + n, post("history.example"), &allowed);
            let used = [
                ActionEvent::Held,
                ActionEvent::Approved,
                ActionEvent::CarriedOut,
            ];
            act(&mut state, 10_000 + n, command("cargo publish"), &used);
            let task = Task {
                id: TaskId::from_u128(100_000 + n),
                title: "A task".into(),
                ask: "Do it.".into(),
                part: None,
                raised_by: Party::Builder,
                attachments: Vec::new(),
                parent: None,
                serves: None,
                also_serves: Vec::new(),
                spec_ids: Vec::new(),
                codebases: Vec::new(),
            };
            let opening = Opening::Delegated(Assignment {
                delegator: Party::Builder,
                assignee: CEO,
                effort: Effort::Medium,
                models: vec![],
                parent_tier: None,
                handed_from: None,
                fresh: false,
            });
            push(&mut state, ProjectEvent::TaskOpened { task, opening });
        }
        assert_eq!(state.actions.len(), 4_003);
        let before = answers(&state);
        assert_eq!(
            before,
            (
                vec![ActionId::from_u128(10), ActionId::from_u128(11)],
                vec![ActionId::from_u128(12)],
                [true, false, true, false],
            )
        );
        assert_eq!(
            state.gate.unused.values().map(|m| m.len()).sum::<usize>(),
            2,
            "the 2,000 used approvals leave nothing behind"
        );

        state.actions.clear();
        state.tasks.clear();
        assert_eq!(answers(&state), before);
    }
}
