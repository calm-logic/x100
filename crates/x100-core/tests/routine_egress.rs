//! A request out that the rules let through at low risk is one `RoutineEgress` event. Logs written
//! before that event existed hold such requests as a proposal and three steps, and a log may hold
//! both. Either form folds to the same record, and the fold refuses a one-event record it would
//! refuse step by step.

use x100_core::action::{
    Action, ActionEvent, ActionKind, ActionState, Classification, ClassifiedBy, Ended, Request,
    Risk, RoutineEgress,
};
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{ActionRecord, Corrupt, ProjectState, Record};
use x100_core::id::{ActionId, AgentId, DriverId};
use x100_core::party::Actor;
use x100_core::testing::fernleaf;
use x100_core::time::Timestamp;

const DRIVER: DriverId = DriverId::from_u128(900);
const WHY: &str = "Downloads packages. [egress.registry.read: GET registry.npmjs.org]";

struct Log {
    state: ProjectState,
    events: Vec<Envelope<ProjectEvent>>,
    ceo: AgentId,
}

impl Log {
    fn new() -> Log {
        let f = fernleaf();
        Log {
            state: ProjectState::fold(&f.log).expect("the scenario folds"),
            events: f.log,
            ceo: f.ceo,
        }
    }

    fn envelope(&self, by: Actor, event: ProjectEvent) -> Envelope<ProjectEvent> {
        let seq = Seq(self.events.len() as u64 + 1);
        let at = Timestamp::from_millis(1_900_000_000_000 + seq.0 * 1_000);
        Envelope { seq, at, by, event }
    }

    fn push(&mut self, by: Actor, event: ProjectEvent) {
        let e = self.envelope(by, event);
        self.state.apply(&e).expect("the event folds");
        self.events.push(e);
    }

    /// The step-by-step form the daemon wrote before it wrote one event.
    fn old_form(&mut self, id: u128, error: Option<&str>) -> ActionId {
        let id = ActionId::from_u128(id);
        let (agent, request) = (self.ceo, registry_read());
        self.push(
            Actor::Agent(agent),
            ProjectEvent::ActionProposed(Action { id, agent, request }),
        );
        let rated = Classification {
            kind: ActionKind::Other,
            risk: Risk::Low,
            by: ClassifiedBy::Rules,
            why: WHY.into(),
        };
        let end = match error {
            None => ActionEvent::CarriedOut,
            Some(e) => ActionEvent::Failed { error: e.into() },
        };
        for event in [ActionEvent::Classified(rated), ActionEvent::Allowed, end] {
            self.push(Actor::Daemon, ProjectEvent::Action { action: id, event });
        }
        id
    }

    fn routine(&self, id: u128, error: Option<&str>) -> RoutineEgress {
        RoutineEgress {
            action: ActionId::from_u128(id),
            agent: self.ceo,
            driver: DRIVER,
            host: "registry.npmjs.org".into(),
            method: "GET".into(),
            path: String::new(),
            git: None,
            kind: ActionKind::Other,
            why: WHY.into(),
            ended: Ended::of(error.map(str::to_owned)),
        }
    }

    fn new_form(&mut self, id: u128, error: Option<&str>) -> ActionId {
        let r = self.routine(id, error);
        self.push(Actor::Agent(self.ceo), ProjectEvent::RoutineEgress(r));
        ActionId::from_u128(id)
    }

    fn record(&self, id: ActionId) -> ActionRecord {
        self.state.action(id).expect("the action's record").clone()
    }
}

fn registry_read() -> Request {
    Request::Egress {
        driver: DRIVER,
        host: "registry.npmjs.org".into(),
        method: "GET".into(),
        path: String::new(),
        git: None,
    }
}

/// The record with what tells two actions apart set aside: the id, and when it was recorded.
fn content(r: &ActionRecord) -> ActionRecord {
    let mut r = r.clone();
    r.action.id = ActionId::from_u128(0);
    r.proposed = Timestamp::from_millis(0);
    r
}

#[test]
fn a_log_with_both_forms_folds_each_request_to_the_same_record() {
    let mut log = Log::new();
    let old_done = log.old_form(1, None);
    let new_done = log.new_form(2, None);
    let old_failed = log.old_form(3, Some("connection reset"));
    let new_failed = log.new_form(4, Some("connection reset"));
    let again = log.old_form(5, None);

    let done = log.record(new_done);
    assert_eq!(done.state, ActionState::CarriedOut);
    assert_eq!(done.action.request, registry_read());
    let rated = done.classification.clone().expect("rated");
    assert_eq!(
        (rated.kind, rated.risk, rated.by, rated.why.as_str()),
        (ActionKind::Other, Risk::Low, ClassifiedBy::Rules, WHY)
    );
    assert_eq!(done.decided, None, "nobody was asked");
    assert_eq!(content(&done), content(&log.record(old_done)));
    assert_eq!(content(&log.record(again)), content(&done));

    let failed = log.record(new_failed);
    assert_eq!(failed.state, ActionState::Failed);
    assert_eq!(failed.error.as_deref(), Some("connection reset"));
    assert_eq!(content(&failed), content(&log.record(old_failed)));
    assert!(log.state.held_actions().next().is_none());

    // A restarted daemon folds the same log to the same state, and a client reads it back.
    assert_eq!(
        ProjectState::fold(&log.events).expect("the mixed log folds"),
        log.state
    );
    let read_back: ProjectState =
        serde_json::from_str(&serde_json::to_string(&log.state).unwrap()).unwrap();
    assert_eq!(read_back, log.state);
}

#[test]
fn one_event_that_reuses_an_action_or_names_a_stranger_is_corruption() {
    let mut log = Log::new();
    let taken = log.old_form(1, None);
    let reused = log.routine(1, None);
    let e = log.envelope(Actor::Agent(log.ceo), ProjectEvent::RoutineEgress(reused));
    let err = log
        .state
        .clone()
        .apply(&e)
        .expect_err("an action id is used once");
    assert_eq!(
        (err.record, err.cause),
        (Some(Record::Action(taken)), Corrupt::Duplicate)
    );

    let mut stranger = log.routine(2, None);
    stranger.agent = AgentId::from_u128(77);
    let e = log.envelope(
        Actor::Agent(stranger.agent),
        ProjectEvent::RoutineEgress(stranger),
    );
    let err = log
        .state
        .clone()
        .apply(&e)
        .expect_err("the agent is not on the team");
    assert_eq!(err.record, Some(Record::Agent(AgentId::from_u128(77))));
}

#[test]
fn only_a_request_out_the_rules_rate_low_is_routine() {
    let action = Action {
        id: ActionId::from_u128(1),
        agent: AgentId::from_u128(2),
        request: registry_read(),
    };
    let rated = |risk, by| Classification {
        kind: ActionKind::Other,
        risk,
        by,
        why: WHY.into(),
    };
    let classifier = ClassifiedBy::Classifier(x100_core::id::OneOffCallId::from_u128(3));
    let routine =
        |a: &Action, c: &Classification| RoutineEgress::of(a, c, Ended::CarriedOut).is_some();
    assert!(routine(&action, &rated(Risk::Low, ClassifiedBy::Rules)));
    assert!(!routine(&action, &rated(Risk::Medium, ClassifiedBy::Rules)));
    assert!(!routine(&action, &rated(Risk::High, ClassifiedBy::Rules)));
    assert!(
        !routine(&action, &rated(Risk::Low, classifier)),
        "the decision model judged it"
    );
    let command = Action {
        request: Request::Command {
            driver: DRIVER,
            command: "ls".into(),
        },
        ..action
    };
    assert!(!routine(&command, &rated(Risk::Low, ClassifiedBy::Rules)));
}
