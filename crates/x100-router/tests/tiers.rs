mod common;

use common::{MACHINE, fold_daemon, occupied, world};
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::{DaemonEvent, ProjectEvent};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::harness::{
    Harness, HarnessKind, HarnessModel, Machine, ModelName, ModelOffer, Support, Tier,
};
use x100_core::id::{AgentId, HarnessId, MessageId, OneOffCallId};
use x100_core::message::{Message, Route};
use x100_core::money::{Money, Percent};
use x100_core::party::Actor;
use x100_core::project::Settings;
use x100_core::rating::{Difficulty, LeadRating, Rated};
use x100_core::run::RunPurpose;
use x100_core::testing::{LogBuilder, START};
use x100_router::{Decision, Installed, Need, choose};

use Difficulty::{Easy, Hard, VeryHard};
use Effort::*;

const CLAUDE: HarnessId = HarnessId::from_u128(2);
const CODEX: HarnessId = HarnessId::from_u128(3);
const LEAD: AgentId = AgentId::from_u128(1);
const TEAM_LEAD: AgentId = AgentId::from_u128(2);
const FIRST: MessageId = MessageId::from_u128(1);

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
        }),
        DaemonEvent::HarnessAdded(harness(CLAUDE, HarnessKind::ClaudeCode, claude)),
        DaemonEvent::HarnessAdded(harness(
            CODEX,
            HarnessKind::Codex,
            x100_harness::codex::models(),
        )),
    ])
}

fn on(harness: HarnessId, model: &str) -> HarnessModel {
    HarnessModel {
        harness,
        model: ModelName(model.into()),
    }
}

fn project(allowed: &[HarnessId]) -> LogBuilder {
    let mut b = LogBuilder::new(START);
    b.push(
        Actor::Builder,
        ProjectEvent::Created {
            name: "Fernleaf".into(),
            lead: LEAD,
            charter: "c".into(),
            effort: EffortRange::new(Low, Medium).unwrap(),
            settings: Settings {
                ask_me_about: x100_core::action::AskMeAbout::HighRiskOnly,
                budget: Money::from_dollars(50),

                review: Default::default(),
                sandbox: Default::default(),

                remote_repo: false,
                specs: true,
                spec_dir: "specs".into(),
                after_merge: None,
                reflection: Default::default(),
                allowed: allowed.iter().copied().collect(),
            },
        },
    );
    b.rename(LEAD, "Shop", "A shop.");
    b.push(
        Actor::Agent(LEAD),
        ProjectEvent::AgentAdded(x100_core::agent::Agent {
            id: TEAM_LEAD,
            role: "Tech".into(),
            charter: "c".into(),
            position: x100_core::agent::Position::TeamLead {
                effort: EffortRange::FULL,
                budget: Money::from_dollars(10),
            },
            appearance: Default::default(),
            max_concurrency: 1,
        }),
    );
    b.push(
        Actor::Builder,
        ProjectEvent::MessageSent(Message {
            id: FIRST,
            route: Route::BuilderToLead,
            body: "build it".into(),
            attachments: Vec::new(),
            in_reply_to: None,
            question: None,
        }),
    );
    b
}

fn rate(b: &mut LogBuilder, rated: Option<Difficulty>) {
    let rated = match rated {
        Some(difficulty) => Rated::Answered {
            call: OneOffCallId::from_u128(1),
            difficulty,
            confidence: Percent::new(90).unwrap(),
        },
        None => Rated::NotConnected,
    };
    let rating = LeadRating::new(FIRST, rated);
    let set = rating
        .effort
        .filter(|_| !b.state().lead_range_set())
        .map(|e| EffortRange::new(e, e).unwrap());
    b.push(Actor::Daemon, ProjectEvent::LeadRated(rating));
    if let Some(range) = set {
        b.push(
            Actor::Daemon,
            ProjectEvent::Agent {
                agent: LEAD,
                event: x100_core::agent::AgentEvent::EffortSet(range),
            },
        );
    }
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
    };
    match choose(&w, &need) {
        Ok(Decision::Start { choice, .. }) => (choice.model.0, choice.effort),
        other => panic!("no connection for {agent}: {other:?}"),
    }
}

fn rated_on(harness: HarnessId, rated: Option<Difficulty>) -> (String, Effort) {
    rated_with(&daemon(), harness, rated)
}

fn rated_offering(models: &[&str], rated: Option<Difficulty>) -> (String, Effort) {
    let offered = x100_harness::claude::models()
        .into_iter()
        .filter(|m| models.contains(&m.model.0.as_str()))
        .collect();
    rated_with(&daemon_offering(offered), CLAUDE, rated)
}

fn rated_with(
    daemon: &DaemonState,
    harness: HarnessId,
    rated: Option<Difficulty>,
) -> (String, Effort) {
    let mut b = project(&[harness]);
    rate(&mut b, rated);
    chosen(daemon, b.state(), LEAD)
}

#[test]
fn each_rating_gives_the_stated_tier_and_effort_on_either_harness() {
    let table = [
        (Easy, ("claude-sonnet-5-5", "gpt-6.1-sol"), Low),
        (
            Difficulty::Medium,
            ("claude-sonnet-5-5", "gpt-6.1-sol"),
            Medium,
        ),
        (Hard, ("claude-opus-5-5", "gpt-6-astra"), High),
        (VeryHard, ("claude-opus-5-5", "gpt-6-astra"), Max),
    ];
    for (rating, (claude, codex), effort) in table {
        assert_eq!(
            rated_on(CLAUDE, Some(rating)),
            (claude.to_owned(), effort),
            "{rating:?} on Claude Code"
        );
        assert_eq!(
            rated_on(CODEX, Some(rating)),
            (codex.to_owned(), effort),
            "{rating:?} on Codex"
        );
    }
}

#[test]
fn with_no_rating_the_lead_gets_the_mid_tier_at_the_effort_of_its_range() {
    assert_eq!(
        rated_on(CLAUDE, None),
        ("claude-sonnet-5-5".to_owned(), Low)
    );
    assert_eq!(rated_on(CODEX, None), ("gpt-6.1-sol".to_owned(), Low));
}

#[test]
fn what_the_allowed_harness_offers_bounds_the_tier_and_never_stops_the_lead() {
    let haiku = "claude-haiku-5-5";
    let sonnet = "claude-sonnet-5-5";
    let opus = "claude-opus-5-5";
    assert_eq!(
        rated_offering(&[haiku, sonnet], Some(Hard)),
        ("claude-sonnet-5-5".to_owned(), High)
    );
    assert_eq!(
        rated_offering(&[haiku], Some(VeryHard)),
        ("claude-haiku-5-5".to_owned(), Max)
    );
    assert_eq!(
        rated_offering(&[haiku, opus], Some(Easy)),
        ("claude-opus-5-5".to_owned(), Low)
    );
    assert_eq!(
        rated_offering(&[opus], Some(Easy)),
        ("claude-opus-5-5".to_owned(), Low)
    );
}

#[test]
fn at_one_price_the_lead_gets_the_newest_model_of_its_tier() {
    let at_one_price = |models: &[(&str, Tier)]| -> Vec<ModelOffer> {
        let template = |tier| {
            x100_harness::claude::models()
                .into_iter()
                .find(|m| m.tier == tier)
                .unwrap()
        };
        models
            .iter()
            .map(|(name, tier)| ModelOffer {
                model: ModelName((*name).into()),
                ..template(*tier)
            })
            .collect()
    };
    let top = [
        ("claude-opus-4-6", Tier::Top),
        ("claude-opus-5-5", Tier::Top),
        ("claude-sonnet-4-6", Tier::Mid),
        ("claude-sonnet-5", Tier::Mid),
        ("claude-sonnet-5-5", Tier::Mid),
    ];
    for models in [top.to_vec(), top.iter().rev().copied().collect()] {
        let d = daemon_offering(at_one_price(&models));
        assert_eq!(rated_with(&d, CLAUDE, Some(Hard)).0, "claude-opus-5-5");
        assert_eq!(rated_with(&d, CLAUDE, None).0, "claude-sonnet-5-5");
    }
}

#[test]
fn a_range_set_before_the_rating_stays_and_the_tier_still_holds() {
    let d = daemon();
    let mut b = project(&[CLAUDE]);
    b.push(
        Actor::Builder,
        ProjectEvent::Agent {
            agent: LEAD,
            event: x100_core::agent::AgentEvent::EffortSet(EffortRange::new(Low, Medium).unwrap()),
        },
    );
    rate(&mut b, Some(VeryHard));
    assert_eq!(
        b.state().project().unwrap().team.effort(LEAD),
        Some(EffortRange::new(Low, Medium).unwrap())
    );
    assert_eq!(
        chosen(&d, b.state(), LEAD),
        ("claude-opus-5-5".to_owned(), Low)
    );
}

#[test]
fn only_the_leads_connections_are_chosen_by_tier() {
    let d = daemon();
    let mut b = project(&[CLAUDE]);
    rate(&mut b, Some(VeryHard));
    assert_eq!(
        chosen(&d, b.state(), TEAM_LEAD),
        ("claude-haiku-5-5".to_owned(), Low)
    );
}

#[test]
fn a_log_from_before_ratings_chooses_as_it_did() {
    let d = daemon();
    let mut b = project(&[CLAUDE]);
    b.grant_lease(
        LEAD,
        on(CLAUDE, "claude-haiku-5-5"),
        Low,
        x100_core::run::LeaseStart::Wake,
    );
    assert_eq!(b.state().rating_due(), None);
    assert_eq!(b.state().lead_rating(), None);
    assert_eq!(chosen(&d, b.state(), LEAD).0, "claude-haiku-5-5");
}
