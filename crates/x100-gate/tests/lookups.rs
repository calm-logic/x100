//! The gate's per-request lookups read indexes the fold keeps. These tests hold them to the rulings
//! the old scan of every action gave, over varied histories with restarts in the middle, and show
//! that the lookups no longer read the history at all. The histories hold requests recorded both
//! step by step and as one `RoutineEgress` event.

mod common;

use common::rule_of;
use proptest::prelude::*;
use x100_core::action::{
    Action, ActionEvent, ActionKind, ActionState, AskMeAbout, Classification, ClassifiedBy, Ended,
    Request, Risk, RoutineEgress,
};
use x100_core::agent::{Agent, Position};
use x100_core::appearance::Appearance;
use x100_core::effort::Effort;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::ProjectState;
use x100_core::id::{ActionId, AgentId, DriverId, TaskId};
use x100_core::party::{Actor, Party};
use x100_core::project::SettingChange;
use x100_core::task::{Assignment, Opening, Outcome, Report, Task, TaskEvent, TaskState};
use x100_core::testing::{START, fernleaf};
use x100_gate::{AllowedOnce, Grant, Verdict, assess};

/// The scan the daemon ran on every request before the fold kept an index, kept word for word as
/// the reference the index must agree with.
mod old {
    use x100_core::action::{ActionState, Request};
    use x100_core::fold::ProjectState;
    use x100_gate::AllowedOnce;

    pub fn allowed_once(state: &ProjectState) -> AllowedOnce {
        let mut once = AllowedOnce::new();
        for record in state.actions() {
            let agent = record.action.agent;
            let working = state.agent(agent).is_some_and(|a| !a.open_tasks.is_empty());
            let never_tasked = || {
                state.agent(agent).is_some()
                    && !state
                        .tasks()
                        .any(|t| t.state.assignment().is_some_and(|a| a.assignee == agent))
            };
            if record.state == ActionState::Approved && (working || never_tasked()) {
                let task = state.current_task(agent).map(|t| t.task.id);
                once.grant(&record.action, task);
            }
        }
        once
    }

    fn normal(host: &str) -> String {
        let host = host.trim().to_lowercase();
        let host = host.rsplit_once(':').map_or(host.as_str(), |(h, port)| {
            if port.chars().all(|c| c.is_ascii_digit()) {
                h
            } else {
                &host
            }
        });
        host.trim_end_matches('.').to_owned()
    }

    pub fn approved(state: &ProjectState, host: &str) -> bool {
        let host = normal(host);
        state.actions().any(|a| {
            matches!(&a.action.request, Request::Egress { host: h, .. } if normal(h) == host)
                && a.decided.is_some()
                && matches!(
                    a.state,
                    ActionState::Approved | ActionState::CarriedOut | ActionState::Failed
                )
        })
    }
}

const COMMANDS: [&str; 3] = ["npm publish", "npm publish ", "NPM publish"];
/// Hosts no row of the table names, so whether the builder approved one decides its ruling.
const HOSTS: [&str; 4] = [
    "api.acme.example",
    "API.Acme.Example.",
    "api.acme.example:8443",
    "other.example",
];
const METHODS: [&str; 2] = ["POST", "GET"];

fn requests(driver: DriverId) -> Vec<Request> {
    let commands = COMMANDS.iter().map(|c| Request::Command {
        driver,
        command: (*c).into(),
    });
    let egress = HOSTS.iter().flat_map(|h| {
        METHODS.iter().map(move |m| Request::Egress {
            driver,
            host: (*h).into(),
            method: (*m).into(),
            path: String::new(),
            git: None,
        })
    });
    commands.chain(egress).collect()
}

/// A project whose log is kept, so it can be refolded the way a restarted daemon does.
struct Run {
    state: ProjectState,
    log: Vec<Envelope<ProjectEvent>>,
    agents: Vec<AgentId>,
    next: u128,
}

impl Run {
    fn fernleaf() -> Run {
        let f = fernleaf();
        let state = ProjectState::fold(&f.log).expect("fernleaf folds");
        let agents = vec![
            f.ceo,
            f.tech,
            f.product,
            f.marketing,
            f.backend,
            f.frontend,
            f.migrations,
            f.research,
        ];
        let mut run = Run {
            state,
            log: f.log,
            agents,
            next: 1,
        };
        run.push(
            Actor::Builder,
            ProjectEvent::SettingChanged(SettingChange::AskMeAbout(AskMeAbout::HighRiskOnly)),
        );
        // A worker with no task yet, so the "never had a task" grants are in play.
        let newcomer = AgentId::from_u128(run.id());
        run.push(
            Actor::Agent(f.tech),
            ProjectEvent::AgentAdded(Agent {
                id: newcomer,
                role: "QA".into(),
                charter: "Test what the others build.".into(),
                position: Position::Worker {
                    parent: f.tech,
                    effort: None,
                    manager: false,
                    budget: None,
                },
                appearance: Appearance::default(),
                max_concurrency: 1,
            }),
        );
        run.agents.push(newcomer);
        run
    }

    fn id(&mut self) -> u128 {
        self.next += 1;
        self.next
    }

    fn push(&mut self, by: Actor, event: ProjectEvent) {
        let seq = Seq(self.state.seq().map_or(1, |s| s.0 + 1));
        let at = x100_core::time::Timestamp::from_millis(START.as_millis() + 100_000_000 + seq.0);
        let envelope = Envelope { seq, at, by, event };
        self.state.apply(&envelope).expect("the event folds");
        self.log.push(envelope);
    }

    fn action(&mut self, agent: AgentId, request: Request) -> Action {
        Action {
            id: ActionId::from_u128(self.id()),
            agent,
            request,
        }
    }

    fn on(&mut self, action: ActionId, event: ActionEvent) {
        let by = if matches!(event, ActionEvent::Approved | ActionEvent::Denied) {
            Actor::Builder
        } else {
            Actor::Daemon
        };
        self.push(by, ProjectEvent::Action { action, event });
    }

    fn propose(&mut self, action: &Action) {
        self.push(
            Actor::Agent(action.agent),
            ProjectEvent::ActionProposed(action.clone()),
        );
        let classification = Classification {
            kind: ActionKind::SendOutside,
            risk: Risk::High,
            by: ClassifiedBy::Rules,
            why: "test".into(),
        };
        self.on(action.id, ActionEvent::Classified(classification));
    }

    /// Held, then the builder's decision.
    fn decide(&mut self, agent: AgentId, request: Request, approve: bool) -> ActionId {
        let action = self.action(agent, request);
        self.propose(&action);
        self.on(action.id, ActionEvent::Held);
        let decision = if approve {
            ActionEvent::Approved
        } else {
            ActionEvent::Denied
        };
        self.on(action.id, decision);
        action.id
    }

    /// Let through without the builder: by the classifier, and carried out.
    fn allow(&mut self, agent: AgentId, request: Request) {
        let action = self.action(agent, request);
        self.propose(&action);
        self.on(action.id, ActionEvent::Allowed);
        self.on(action.id, ActionEvent::CarriedOut);
    }

    /// Let through by the rules at low risk, recorded as one event, carried out or failed.
    fn routine(&mut self, agent: AgentId, request: Request, failed: bool) -> Option<ActionId> {
        let action = self.action(agent, request);
        let rated = Classification {
            kind: ActionKind::Other,
            risk: Risk::Low,
            by: ClassifiedBy::Rules,
            why: "test".into(),
        };
        let ended = Ended::of(failed.then(|| "the host did not answer".to_owned()));
        let routine = RoutineEgress::of(&action, &rated, ended)?;
        self.push(Actor::Agent(agent), ProjectEvent::RoutineEgress(routine));
        Some(action.id)
    }

    fn approved(&self) -> Vec<ActionId> {
        self.state
            .actions()
            .filter(|a| a.state == ActionState::Approved)
            .map(|a| a.action.id)
            .collect()
    }

    fn open(&mut self, agent: AgentId) -> TaskId {
        let id = TaskId::from_u128(self.id());
        let task = Task {
            id,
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
            assignee: agent,
            effort: Effort::Medium,
            models: vec![],
            parent_tier: None,
            handed_from: None,
            fresh: false,
        });
        self.push(Actor::Builder, ProjectEvent::TaskOpened { task, opening });
        id
    }

    fn in_progress(&self) -> Vec<TaskId> {
        self.state
            .tasks()
            .filter(|t| matches!(t.state, TaskState::InProgress(_)))
            .map(|t| t.task.id)
            .collect()
    }

    fn report(&mut self, task: TaskId) {
        let by = match self.state.task(task).map(|t| &t.state) {
            Some(TaskState::InProgress(a)) => Actor::Agent(a.assignee),
            _ => panic!("only a task in progress is reported"),
        };
        let report = Report {
            outcome: Outcome::Completed,
            summary: "Done.".into(),
            shown: x100_core::evidence::Shown::Nothing,
            change: None,
            coverage: Vec::new(),
        };
        self.push(
            by,
            ProjectEvent::Task {
                task,
                event: TaskEvent::Reported(report),
            },
        );
    }

    /// What a restarted daemon holds: the log folded again. A client's snapshot read back from
    /// JSON must agree too.
    fn restart(&mut self) {
        let refolded = ProjectState::fold(&self.log).expect("the log folds");
        assert_eq!(refolded, self.state, "a replay rebuilds the same state");
        let read_back: ProjectState =
            serde_json::from_str(&serde_json::to_string(&self.state).unwrap()).unwrap();
        assert_eq!(
            read_back, self.state,
            "a snapshot read back is the same state"
        );
        self.state = refolded;
    }
}

/// Every grant a request would find, in the order the daemon's take loop finds them.
fn takes(
    mut once: AllowedOnce,
    agent: AgentId,
    task: Option<TaskId>,
    request: &Request,
) -> Vec<ActionId> {
    let mut found = Vec::new();
    while let Some(id) = once.take(agent, task, request) {
        found.push(id);
    }
    found
}

/// The ruling on a request out to a host no row names: the rule that decided it, or `None` when
/// the classifier is asked.
fn egress_rule(state: &ProjectState, agent: AgentId, request: &Request) -> Option<String> {
    let action = Action {
        id: ActionId::from_u128(u128::MAX),
        agent,
        request: request.clone(),
    };
    match assess(state, &action, Some("/work/ws")) {
        Verdict::Ask(_) => None,
        Verdict::Ruled(r) => rule_of(&r),
    }
}

/// What a probe found in one state, so a scenario can count which cases it reached.
#[derive(Default)]
struct Seen {
    granted: usize,
    familiar: usize,
}

/// Compares the index with the old scan for every agent and every probe request, sent from a
/// driver other than the one the approved request came from.
fn same_as_the_old_scan(run: &Run, seen: &mut Seen) {
    let state = &run.state;
    let old_once = old::allowed_once(state);
    for &agent in &run.agents {
        let task = state.current_task(agent).map(|task| task.task.id);
        for request in requests(DriverId::from_u128(9_000)) {
            let new_once = AllowedOnce::for_request(state, agent, &request);
            let want = x100_core::action::Permit::of(&request);
            let old_grants: Vec<Grant> = old_once
                .grants()
                .iter()
                .filter(|g| g.agent == agent && Some(&g.permit) == want.as_ref())
                .cloned()
                .collect();
            assert_eq!(new_once.grants(), old_grants, "{agent} {request:?}");
            assert_eq!(
                takes(new_once, agent, task, &request),
                takes(old_once.clone(), agent, task, &request),
                "{agent} {request:?}"
            );
            seen.granted += old_grants.len();

            if let Request::Egress { host, method, .. } = &request {
                let familiar = old::approved(state, host);
                let expected = familiar.then(|| {
                    if method == "GET" {
                        "egress.seen_host.read".to_owned()
                    } else {
                        "egress.seen_host.write".to_owned()
                    }
                });
                assert_eq!(egress_rule(state, agent, &request), expected, "{host}");
                seen.familiar += usize::from(familiar);
            }
        }
    }
}

#[derive(Debug, Clone)]
enum Op {
    Decide {
        agent: u8,
        request: u8,
        approve: bool,
    },
    Use {
        pick: u8,
    },
    Fail {
        pick: u8,
    },
    Allow {
        agent: u8,
        request: u8,
    },
    Routine {
        agent: u8,
        request: u8,
        failed: bool,
    },
    Open {
        agent: u8,
    },
    Report {
        pick: u8,
    },
    Restart,
}

fn any_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => (any::<u8>(), any::<u8>(), any::<bool>())
            .prop_map(|(agent, request, approve)| Op::Decide { agent, request, approve }),
        2 => any::<u8>().prop_map(|pick| Op::Use { pick }),
        1 => any::<u8>().prop_map(|pick| Op::Fail { pick }),
        2 => (any::<u8>(), any::<u8>()).prop_map(|(agent, request)| Op::Allow { agent, request }),
        2 => (any::<u8>(), any::<u8>(), any::<bool>())
            .prop_map(|(agent, request, failed)| Op::Routine { agent, request, failed }),
        2 => any::<u8>().prop_map(|agent| Op::Open { agent }),
        2 => any::<u8>().prop_map(|pick| Op::Report { pick }),
        1 => Just(Op::Restart),
    ]
}

fn pick<T: Copy>(from: &[T], n: u8) -> Option<T> {
    (!from.is_empty()).then(|| from[usize::from(n) % from.len()])
}

fn apply(run: &mut Run, op: Op) {
    let all = requests(DriverId::from_u128(77));
    match op {
        Op::Decide {
            agent,
            request,
            approve,
        } => {
            let agent = pick(&run.agents, agent).expect("agents");
            let request = all[usize::from(request) % all.len()].clone();
            run.decide(agent, request, approve);
        }
        Op::Use { pick: n } => {
            if let Some(id) = pick(&run.approved(), n) {
                run.on(id, ActionEvent::CarriedOut);
            }
        }
        Op::Fail { pick: n } => {
            if let Some(id) = pick(&run.approved(), n) {
                let error = "the host did not answer".into();
                run.on(id, ActionEvent::Failed { error });
            }
        }
        Op::Allow { agent, request } => {
            let agent = pick(&run.agents, agent).expect("agents");
            let request = all[usize::from(request) % all.len()].clone();
            run.allow(agent, request);
        }
        Op::Routine {
            agent,
            request,
            failed,
        } => {
            let agent = pick(&run.agents, agent).expect("agents");
            // Commands are never recorded this way; `routine` passes them over.
            let request = all[usize::from(request) % all.len()].clone();
            run.routine(agent, request, failed);
        }
        Op::Open { agent } => {
            let agent = pick(&run.agents, agent).expect("agents");
            run.open(agent);
        }
        Op::Report { pick: n } => {
            if let Some(task) = pick(&run.in_progress(), n) {
                run.report(task);
            }
        }
        Op::Restart => run.restart(),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn the_folded_lookups_rule_as_the_old_scan_did(ops in prop::collection::vec(any_op(), 1..40)) {
        let mut run = Run::fernleaf();
        let mut seen = Seen::default();
        same_as_the_old_scan(&run, &mut seen);
        for op in ops {
            apply(&mut run, op);
            same_as_the_old_scan(&run, &mut seen);
        }
        run.restart();
        same_as_the_old_scan(&run, &mut seen);
    }
}

/// One history written out, with the rulings it must give, so each case is known to be reached:
/// a grant used, one unused, one for another agent, near misses of the exact command, a grant
/// that lapses when its agent's task ends and comes back with a new task, familiar and unknown
/// hosts, and a restart in the middle.
#[test]
fn a_written_history_gives_the_rulings_the_old_scan_gave() {
    let mut run = Run::fernleaf();
    let mut seen = Seen::default();
    let newcomer = *run.agents.last().expect("the newcomer");
    let backend = run.agents[4];
    let publish = |driver| Request::Command {
        driver,
        command: "npm publish".into(),
    };
    let post = |host: &str| Request::Egress {
        driver: DriverId::from_u128(77),
        host: host.into(),
        method: "POST".into(),
        path: String::new(),
        git: None,
    };
    let retry = DriverId::from_u128(9_000);
    let grants = |run: &Run, agent, request: &Request| {
        takes(
            AllowedOnce::for_request(&run.state, agent, request),
            agent,
            run.state.current_task(agent).map(|task| task.task.id),
            request,
        )
    };

    // An agent that never had a task holds its grant; another agent holds none of it.
    let first = run.decide(newcomer, publish(DriverId::from_u128(77)), true);
    let second = run.decide(newcomer, publish(DriverId::from_u128(77)), true);
    assert_eq!(grants(&run, newcomer, &publish(retry)), vec![first, second]);
    assert!(grants(&run, backend, &publish(retry)).is_empty());
    let near = Request::Command {
        driver: retry,
        command: "npm publish ".into(),
    };
    assert!(
        grants(&run, newcomer, &near).is_empty(),
        "only the exact command"
    );
    same_as_the_old_scan(&run, &mut seen);

    // Using one leaves the other.
    run.on(first, ActionEvent::CarriedOut);
    assert_eq!(grants(&run, newcomer, &publish(retry)), vec![second]);

    // A request the classifier let through does not make its host familiar, nor does one the rules
    // let through recorded as one event; an approved one does.
    let unknown = post("api.acme.example");
    run.allow(backend, unknown.clone());
    assert_eq!(egress_rule(&run.state, backend, &unknown), None);
    let read = Request::Egress {
        driver: DriverId::from_u128(77),
        host: "api.acme.example".into(),
        method: "GET".into(),
        path: String::new(),
        git: None,
    };
    assert!(run.routine(backend, read.clone(), false).is_some());
    assert!(run.routine(backend, read.clone(), true).is_some());
    assert_eq!(egress_rule(&run.state, backend, &unknown), None);
    assert_eq!(egress_rule(&run.state, backend, &read), None);
    assert!(
        grants(&run, backend, &read).is_empty(),
        "nothing to use once"
    );
    run.decide(backend, post("API.Acme.Example.:443"), false);
    assert_eq!(egress_rule(&run.state, backend, &unknown), None, "a denial");
    let approved = run.decide(backend, post("API.Acme.Example.:443"), true);
    assert_eq!(
        egress_rule(&run.state, backend, &unknown).as_deref(),
        Some("egress.seen_host.write")
    );
    same_as_the_old_scan(&run, &mut seen);

    run.restart();
    assert_eq!(grants(&run, newcomer, &publish(retry)), vec![second]);
    assert_eq!(
        egress_rule(&run.state, backend, &unknown).as_deref(),
        Some("egress.seen_host.write"),
        "familiar after a restart"
    );

    // Using the approved request keeps its host familiar.
    run.on(approved, ActionEvent::CarriedOut);
    assert_eq!(
        egress_rule(&run.state, backend, &unknown).as_deref(),
        Some("egress.seen_host.write")
    );

    // A task's end hides the grant; a new task brings it back, as the old scan did.
    let task = run.open(newcomer);
    assert_eq!(grants(&run, newcomer, &publish(retry)), vec![second]);
    run.report(task);
    assert!(grants(&run, newcomer, &publish(retry)).is_empty());
    same_as_the_old_scan(&run, &mut seen);
    run.restart();
    assert!(grants(&run, newcomer, &publish(retry)).is_empty());
    run.open(newcomer);
    assert_eq!(grants(&run, newcomer, &publish(retry)), vec![second]);
    same_as_the_old_scan(&run, &mut seen);

    assert!(
        seen.granted > 0 && seen.familiar > 0,
        "both lookups were exercised"
    );
}
