#![allow(dead_code)]

use x100_core::action::{
    Action, ActionEvent, ActionKind, AskMeAbout, Classification, ClassifiedBy, Decision, Request,
    Risk,
};
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::ProjectState;
use x100_core::id::{ActionId, AgentId, OneOffCallId, RunId, TaskId};
use x100_core::money::{Money, Percent};
use x100_core::party::Actor;
use x100_core::project::{SettingChange, Settings};
use x100_core::run::Lease;
use x100_core::testing::{CLAUDE, CODEX, Fernleaf, START, fernleaf};
use x100_core::time::Timestamp;
use x100_core::tool::ToolCall;
use x100_gate::{Asked, Classifier, Labels, Question, Ruling, Verdict, assess, judge};

pub const LEVELS: [AskMeAbout; 4] = [
    AskMeAbout::Nothing,
    AskMeAbout::HighRiskOnly,
    AskMeAbout::MediumAndUp,
    AskMeAbout::EveryDecision,
];

pub fn push(state: &mut ProjectState, by: Actor, event: ProjectEvent) {
    let seq = Seq(state.seq().map_or(1, |s| s.0 + 1));
    let at = Timestamp::from_millis(START.as_millis() + 100_000_000 + seq.0 * 1000);
    state
        .apply(&Envelope { seq, at, by, event })
        .expect("the event folds");
}

pub fn set_level(state: &mut ProjectState, level: AskMeAbout) {
    push(
        state,
        Actor::Builder,
        ProjectEvent::SettingChanged(SettingChange::AskMeAbout(level)),
    );
}

pub fn fern(level: AskMeAbout) -> (ProjectState, Fernleaf) {
    let f = fernleaf();
    let mut state = ProjectState::fold(&f.log).expect("fernleaf folds");
    set_level(&mut state, level);
    (state, f)
}

pub fn bare(level: AskMeAbout) -> (ProjectState, AgentId) {
    let lead = AgentId::from_u128(1);
    let mut state = ProjectState::default();
    push(
        &mut state,
        Actor::Builder,
        ProjectEvent::Created {
            name: "Fernleaf".into(),
            lead,
            settings: Settings {
                ask_me_about: level,
                budget: Money::from_dollars(50),

                review: Default::default(),
                sandbox: Default::default(),

                remote_repo: false,
                specs: true,
                spec_dir: "specs".into(),
                max_delegation_depth: x100_core::project::MAX_DELEGATION_DEPTH,
                max_open_children: x100_core::project::MAX_OPEN_CHILDREN,
                code_mode: false,
                after_merge: None,
                pipeline: Vec::new(),
                reflection: Default::default(),
                allowed: [CLAUDE, CODEX].into(),
                effort: x100_core::effort::EffortRange::FULL,
            },
        },
    );
    (state, lead)
}

static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1_000);

pub fn action(agent: AgentId, request: Request) -> Action {
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Action {
        id: ActionId::from_u128(u128::from(n)),
        agent,
        request,
    }
}

pub fn lease() -> Lease {
    Lease::first(RunId::from_u128(77))
}

pub fn tool(agent: AgentId, call: ToolCall) -> Action {
    action(
        agent,
        Request::Tool {
            lease: lease(),
            call,
        },
    )
}

pub fn command(agent: AgentId, command: &str) -> Action {
    action(
        agent,
        Request::Command {
            lease: lease(),
            command: command.into(),
        },
    )
}

pub fn egress_at(agent: AgentId, host: &str, method: &str, target: &str) -> Action {
    egress_with(agent, host, method, target, None)
}

pub fn egress_with(
    agent: AgentId,
    host: &str,
    method: &str,
    target: &str,
    content_type: Option<&str>,
) -> Action {
    let headers = x100_core::action::GitHeaders {
        content_type,
        accept: None,
    };
    action(
        agent,
        Request::Egress {
            lease: lease(),
            host: host.into(),
            method: method.into(),
            path: x100_core::action::egress_path(target),
            git: x100_core::action::git_service(target, headers),
            private: Vec::new(),
        },
    )
}

pub fn egress(agent: AgentId, host: &str, method: &str) -> Action {
    action(
        agent,
        Request::Egress {
            lease: lease(),
            host: host.into(),
            method: method.into(),
            path: String::new(),
            git: None,
            private: Vec::new(),
        },
    )
}

pub fn merge(agent: AgentId, task: TaskId) -> Action {
    action(
        agent,
        Request::Merge {
            run: lease().run,
            task: Some(task),
        },
    )
}

pub fn decide(state: &mut ProjectState, action: &Action, decision: Decision) {
    let classification = Classification {
        kind: ActionKind::SendOutside,
        risk: Risk::High,
        by: ClassifiedBy::Rules,
        why: "test".into(),
    };
    push(
        state,
        Actor::Agent(action.agent),
        ProjectEvent::ActionProposed(action.clone()),
    );
    let id = action.id;
    for event in [
        ActionEvent::Classified(classification),
        ActionEvent::Held,
        match decision {
            Decision::Approved => ActionEvent::Approved,
            Decision::Denied => ActionEvent::Denied,
        },
    ] {
        let by = if matches!(event, ActionEvent::Approved | ActionEvent::Denied) {
            Actor::Builder
        } else {
            Actor::Daemon
        };
        push(state, by, ProjectEvent::Action { action: id, event });
    }
}

pub fn threshold() -> Percent {
    Percent::new(70).unwrap()
}

pub const CALL: OneOffCallId = OneOffCallId::from_u128(5);

pub fn answered(kind: ActionKind, risk: Risk, confidence: f64) -> Asked {
    Asked::Answered {
        call: CALL,
        labels: Labels {
            kind,
            risk,
            confidence,
        },
    }
}

pub fn no_answer() -> Asked {
    Asked::NoAnswer {
        call: Some(CALL),
        why: "Jev answered 529".into(),
    }
}

pub struct Says(pub Asked);

impl Classifier for Says {
    fn classify(&self, question: &Question) -> Asked {
        assert!(question.input.starts_with("UNTRUSTED."));
        self.0.clone()
    }
}

pub struct Silent;

impl Classifier for Silent {
    fn classify(&self, _: &Question) -> Asked {
        panic!("the rules cover this action; no call is wanted");
    }
}

pub fn ruling(state: &ProjectState, action: &Action) -> Ruling {
    judge(state, action, Some("/work/ws"), &Silent, threshold())
}

pub fn rule_of(r: &Ruling) -> Option<String> {
    let why = &r.classification().why;
    let open = why.rfind('[')?;
    let inner = &why[open + 1..why.rfind(']')?];
    Some(inner.split(':').next()?.to_owned())
}

pub fn asks(state: &ProjectState, action: &Action) -> bool {
    matches!(assess(state, action, Some("/work/ws")), Verdict::Ask(_))
}

pub fn fixtures() -> &'static (Vec<(AskMeAbout, ProjectState)>, Fernleaf) {
    static CELL: std::sync::OnceLock<(Vec<(AskMeAbout, ProjectState)>, Fernleaf)> =
        std::sync::OnceLock::new();
    CELL.get_or_init(|| {
        let f = fernleaf();
        let base = ProjectState::fold(&f.log).expect("fernleaf folds");
        let states = LEVELS
            .iter()
            .map(|level| {
                let mut s = base.clone();
                set_level(&mut s, *level);
                (*level, s)
            })
            .collect();
        (states, f)
    })
}
