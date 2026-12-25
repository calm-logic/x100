mod common;

use common::{MACHINE, fold_daemon, occupied, world};
use x100_core::agent::Agent;
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::{DaemonEvent, ProjectEvent};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::harness::{
    Harness, HarnessKind, HarnessModel, Machine, ModelName, ModelOffer, Support, Tier,
};
use x100_core::id::{AgentId, HarnessId, TaskId};
use x100_core::money::Money;
use x100_core::party::{Actor, Party};
use x100_core::project::{SettingChange, Settings};
use x100_core::run::{LeaseStart, RunPurpose};
use x100_core::task::{Assignment, Opening, Task};
use x100_core::testing::{LogBuilder, START};
use x100_router::{Decision, Installed, Need, choose};

use Effort::*;

const CLAUDE: HarnessId = HarnessId::from_u128(2);
const CODEX: HarnessId = HarnessId::from_u128(3);
const LEAD: AgentId = AgentId::from_u128(1);
const CHILD: AgentId = AgentId::from_u128(2);

fn harness(id: HarnessId, kind: HarnessKind, models: Vec<ModelOffer>) -> Harness {
    Harness {
        id,
        kind,
        support: Support::default(),
        models,
        login: None,
        label: None,
        credential: None,
    }
}

fn daemon() -> DaemonState {
    daemon_offering(x100_harness::claude::models())
}

fn daemon_offering(claude: Vec<ModelOffer>) -> DaemonState {
    fold_daemon(vec![
        DaemonEvent::MachineAdded(Machine {
            id: MACHINE,
            name: "local".into(),
            harnesses: vec![CLAUDE, CODEX],
            cap: 8,
            passed_over: Vec::new(),
            reach: x100_core::machine::Reach::Here,
            risk_floor: x100_core::action::Risk::Low,
            health: None,
        }),
        DaemonEvent::HarnessAdded(harness(CLAUDE, HarnessKind::ClaudeCode, claude)),
        DaemonEvent::HarnessAdded(harness(
            CODEX,
            HarnessKind::Codex,
            x100_harness::codex::models(),
        )),
    ])
}

fn project(allowed: &[HarnessId]) -> LogBuilder {
    let mut b = LogBuilder::new(START);
    b.push(
        Actor::Builder,
        ProjectEvent::Created {
            name: "Fernleaf".into(),
            lead: LEAD,
            settings: Settings {
                ask_me_about: x100_core::action::AskMeAbout::HighRiskOnly,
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
                allowed: allowed.iter().copied().collect(),
                effort: x100_core::effort::EffortRange::FULL,
            },
        },
    );
    b.rename(LEAD, "Shop", "A shop.");
    b
}

fn chosen(daemon: &DaemonState, project: &ProjectState, agent: AgentId) -> (String, Effort) {
    let installed = Installed {
        machine: MACHINE,
        harnesses: [CLAUDE, CODEX].into(),
    };
    let occupancy = occupied(0, None);
    let w = world(daemon, project, &installed, &occupancy, START);
    let need = Need {
        agent,
        task: None,
        purpose: RunPurpose::Work,
        warm: None,
        avoid: Default::default(),
        in_flight: false,
        pick: Default::default(),
        advisory_effort: None,
        wider_than: None,
        resumes: None,
    };
    match choose(&w, &need) {
        Ok(Decision::Start { choice, .. }) => (choice.model.0, choice.effort),
        other => panic!("no connection for {agent}: {other:?}"),
    }
}

fn child(b: &mut LogBuilder, parent_tier: Tier, effort: Effort) -> TaskId {
    let task = b.id(TaskId::new);
    b.push(
        Actor::Agent(LEAD),
        ProjectEvent::AgentAdded(Agent {
            id: CHILD,
            name: "Docs".into(),
        }),
    );
    let assignment = Assignment {
        parent_tier: Some(parent_tier),
        ..Assignment::new(Party::Agent(LEAD), CHILD, effort)
    };
    b.push(
        Actor::Agent(LEAD),
        ProjectEvent::TaskOpened {
            task: Task {
                id: task,
                title: "Write the docs".into(),
                ask: "Docs.".into(),
                part: None,
                conversation: None,
                raised_by: Party::Agent(LEAD),
                attachments: vec![],
                parent: None,
                specs: vec![],
                codebases: vec![],
            },
            opening: Opening::Delegated(assignment),
        },
    );
    task
}

fn chosen_for(daemon: &DaemonState, project: &ProjectState, task: TaskId) -> (String, Effort) {
    chosen_to(daemon, project, task, CHILD, RunPurpose::Work)
}

fn chosen_to(
    daemon: &DaemonState,
    project: &ProjectState,
    task: TaskId,
    agent: AgentId,
    purpose: RunPurpose,
) -> (String, Effort) {
    let installed = Installed {
        machine: MACHINE,
        harnesses: [CLAUDE, CODEX].into(),
    };
    let occupancy = occupied(0, None);
    let w = world(daemon, project, &installed, &occupancy, START);
    let need = Need {
        agent,
        task: Some(task),
        purpose,
        warm: None,
        avoid: Default::default(),
        in_flight: false,
        pick: Default::default(),
        advisory_effort: None,
        wider_than: None,
        resumes: None,
    };
    match choose(&w, &need) {
        Ok(Decision::Start { choice, .. }) => (choice.model.0, choice.effort),
        other => panic!("no connection for {agent}: {other:?}"),
    }
}

fn set_range(b: &mut LogBuilder, min: Effort, max: Effort) {
    b.push(
        Actor::Builder,
        ProjectEvent::SettingChanged(SettingChange::Effort(EffortRange::new(min, max).unwrap())),
    );
}

#[test]
fn the_lead_has_no_tier_floor_and_starts_at_the_bottom_of_the_projects_range() {
    let d = daemon();
    let mut b = project(&[CLAUDE]);
    assert_eq!(
        chosen(&d, b.state(), LEAD),
        ("claude-haiku-5-5".to_owned(), Low)
    );
    set_range(&mut b, Medium, High);
    assert_eq!(
        chosen(&d, b.state(), LEAD),
        ("claude-haiku-5-5".to_owned(), Medium)
    );
}

#[test]
fn a_child_with_no_models_targets_one_tier_below_its_delegator_clamped_at_the_lowest() {
    let d = daemon();
    for (parent, model) in [
        (Tier::Top, "claude-sonnet-5-5"),
        (Tier::Mid, "claude-haiku-5-5"),
        (Tier::Small, "claude-haiku-5-5"),
    ] {
        let mut b = project(&[CLAUDE]);
        let task = child(&mut b, parent, Low);
        assert_eq!(
            chosen_for(&d, b.state(), task),
            (model.to_owned(), Low),
            "{parent:?}"
        );
    }
}

#[test]
fn a_delegations_effort_is_clamped_into_the_projects_range() {
    let d = daemon();
    let mut b = project(&[CLAUDE]);
    set_range(&mut b, Low, Medium);
    let task = child(&mut b, Tier::Top, Max);
    assert_eq!(chosen_for(&d, b.state(), task).1, Medium);
}

#[test]
fn the_review_of_the_builders_task_aims_at_the_tier_its_lead_ran_on() {
    let d = daemon();
    for (lead_ran_on, reviewer) in [
        ("claude-opus-5-5", Tier::Top),
        ("claude-sonnet-5-5", Tier::Mid),
        ("claude-haiku-5-5", Tier::Small),
    ] {
        let mut b = project(&[CLAUDE]);
        let task = b.open_delegated_at(Party::Builder, LEAD, Low, vec![], None);
        let of = HarnessModel {
            harness: CLAUDE,
            model: ModelName(lead_ran_on.into()),
        };
        let lead = b.grant_lease(LEAD, of, Low, LeaseStart::Wake);
        b.report(lead, task, "Done.");
        let (model, _) = chosen_to(&d, b.state(), task, CHILD, RunPurpose::Review);
        assert_eq!(
            d.model_tier(CLAUDE, &ModelName(model.clone())),
            Some(reviewer),
            "{lead_ran_on} led and {model} reviews"
        );
    }
}
