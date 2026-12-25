use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

use crate::action::{Action, ActionState, Permit, Request, normal_host};
use crate::fold::records::{ActionRecord, TaskRecord};
use crate::id::{ActionId, AgentId, TaskId};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct GateIndex {
    unused: BTreeMap<AgentId, BTreeMap<Permit, BTreeSet<ActionId>>>,
    familiar: BTreeSet<String>,
    private: BTreeSet<(String, IpAddr)>,
    assigned: BTreeSet<AgentId>,
}

impl GateIndex {
    pub(crate) fn of(
        actions: &BTreeMap<ActionId, ActionRecord>,
        tasks: &BTreeMap<TaskId, TaskRecord>,
    ) -> Self {
        let mut index = Self::default();
        for record in actions.values() {
            match record.state {
                ActionState::Approved => index.approved(&record.action),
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

    pub(crate) fn approved(&mut self, action: &Action) {
        if let Request::Egress { host, private, .. } = &action.request {
            let host = normal_host(host);
            self.private
                .extend(private.iter().map(|ip| (host.clone(), *ip)));
            self.familiar.insert(host);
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

    pub(crate) fn left_approved(&mut self, action: &Action) {
        let Some(permit) = Permit::of(&action.request) else {
            return;
        };
        let Some(by_permit) = self.unused.get_mut(&action.agent) else {
            return;
        };
        if let Some(ids) = by_permit.get_mut(&permit) {
            ids.remove(&action.id);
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

    pub(crate) fn knows_private(&self, host: &str, private: &[IpAddr]) -> bool {
        let host = normal_host(host);
        private
            .iter()
            .all(|ip| self.private.contains(&(host.clone(), *ip)))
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
    use crate::effort::Effort;
    use crate::event::{Envelope, ProjectEvent, Seq};
    use crate::fold::ProjectState;
    use crate::id::{ActionId, AgentId, RunId, TaskId};
    use crate::money::Money;
    use crate::party::{Actor, Party};
    use crate::project::Settings;
    use crate::run::Lease;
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
            agent: LEAD,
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

    const LEAD: AgentId = AgentId::from_u128(1);
    const STRANGER: AgentId = AgentId::from_u128(2);
    const LEASE: Lease = Lease::first(RunId::from_u128(3));

    fn command(command: &str) -> Request {
        Request::Command {
            lease: LEASE,
            command: command.into(),
        }
    }

    fn post(host: &str) -> Request {
        Request::Egress {
            lease: LEASE,
            host: host.into(),
            method: "POST".into(),
            path: String::new(),
            git: None,
            private: Vec::new(),
        }
    }

    fn answers(state: &ProjectState) -> (Vec<ActionId>, Vec<ActionId>, [bool; 4]) {
        let publish = Permit::of(&command("npm publish")).expect("a permit");
        let send = Permit::of(&post("api.acme.example")).expect("a permit");
        (
            state.unused_approvals(LEAD, &publish).collect(),
            state.unused_approvals(LEAD, &send).collect(),
            [
                state.host_approved("api.acme.example"),
                state.host_approved("history.example"),
                state.ever_assigned(LEAD),
                state.ever_assigned(STRANGER),
            ],
        )
    }

    #[test]
    fn the_gate_lookups_read_no_action_and_no_task() {
        let mut state = ProjectState::default();
        push(
            &mut state,
            ProjectEvent::Created {
                name: "Fernleaf".into(),
                lead: LEAD,
                settings: Settings {
                    ask_me_about: AskMeAbout::HighRiskOnly,
                    budget: Money::from_dollars(50),

                    review: Default::default(),
                    sandbox: Default::default(),

                    remote_repo: false,
                    specs: true,
                    spec_dir: "specs".into(),
                    max_delegation_depth: crate::project::MAX_DELEGATION_DEPTH,
                    max_open_children: crate::project::MAX_OPEN_CHILDREN,
                    code_mode: false,
                    after_merge: None,
                    pipeline: Vec::new(),
                    reflection: Default::default(),
                    allowed: Default::default(),
                    effort: crate::effort::EffortRange::FULL,
                },
            },
        );
        let approve = [ActionEvent::Held, ActionEvent::Approved];
        act(&mut state, 10, command("npm publish"), &approve);
        act(&mut state, 11, command("npm publish"), &approve);
        act(&mut state, 12, post("api.acme.example"), &approve);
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
                conversation: None,
                raised_by: Party::Builder,
                attachments: Vec::new(),
                parent: None,
                specs: Vec::new(),
                codebases: Vec::new(),
            };
            let opening = Opening::Delegated(Assignment {
                reuse: None,
                delegator: Party::Builder,
                parent_run: None,
                assignee: LEAD,
                effort: Effort::Medium,
                image_generation: false,
                models: vec![],
                parent_tier: None,
                handed_from: None,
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
