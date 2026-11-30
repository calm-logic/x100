//! The chief's model and effort from the rating of the builder's first message, on the real
//! Claude Code and Codex catalogues: each rating gives the tier and effort the table states, on
//! either harness, whatever it calls its models; no rating gives the mid tier at the chief's
//! range; what the allowed harnesses offer bounds the tier and never stops the chief; nobody else's driver
//! is chosen by tier; and a log from before ratings chooses as it did.

mod common;

use common::{MACHINE, fold_daemon, occupied, world};
use x100_core::driver::Purpose;
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::{DaemonEvent, ProjectEvent};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::harness::{
    Harness, HarnessKind, HarnessModel, Machine, ModelName, ModelOffer, Support,
};
use x100_core::id::{AgentId, HarnessId, MessageId, OneOffCallId};
use x100_core::message::{Message, Route};
use x100_core::money::{Money, Percent};
use x100_core::party::Actor;
use x100_core::project::Settings;
use x100_core::rating::{ChiefRating, Difficulty, Rated};
use x100_core::testing::{LogBuilder, START};
use x100_router::{Decision, Installed, Need, choose};

use Difficulty::{Easy, Hard, VeryHard};
use Effort::*;

const CLAUDE: HarnessId = HarnessId::from_u128(2);
const CODEX: HarnessId = HarnessId::from_u128(3);
const CEO: AgentId = AgentId::from_u128(1);
const LEAD: AgentId = AgentId::from_u128(2);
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
    daemon_offering(x100_drivers::claude::models())
}

/// Claude Code reporting only `claude`, and Codex its whole catalogue.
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
            x100_drivers::codex::models(),
        )),
    ])
}

fn on(harness: HarnessId, model: &str) -> HarnessModel {
    HarnessModel {
        harness,
        model: ModelName(model.into()),
    }
}

/// A new project allowing `allowed`, its chief at the range a new project's chief has, with a
/// lead, and the builder's first message.
fn project(allowed: &[HarnessId]) -> LogBuilder {
    let mut b = LogBuilder::new(START);
    b.push(
        Actor::Builder,
        ProjectEvent::Created {
            ceo: CEO,
            charter: "c".into(),
            effort: EffortRange::new(Low, Medium).unwrap(),
            settings: Settings {
                ask_me_about: x100_core::action::AskMeAbout::HighRiskOnly,
                budget: Money::from_dollars(50),
                lab_share: Percent::new(10).unwrap(),
                review: Default::default(),
                sandbox: Default::default(),
                trial_before_commit: false,
                remote_repo: false,
                reflection: Default::default(),
                allowed: allowed.iter().copied().collect(),
            },
        },
    );
    b.set_up(CEO, "Shop", "A shop.");
    b.push(
        Actor::Agent(CEO),
        ProjectEvent::AgentAdded(x100_core::agent::Agent {
            id: LEAD,
            role: "Tech".into(),
            charter: "c".into(),
            position: x100_core::agent::Position::Lead {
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
            route: Route::BuilderToCeo,
            body: "build it".into(),
            attachments: Vec::new(),
            in_reply_to: None,
        }),
    );
    b
}

/// The rating's append as the daemon makes it: the rating, then the chief's range set to its
/// effort alone, unless the range was set before.
fn rate(b: &mut LogBuilder, rated: Option<Difficulty>) {
    let rated = match rated {
        Some(difficulty) => Rated::Answered {
            call: OneOffCallId::from_u128(1),
            difficulty,
            confidence: Percent::new(90).unwrap(),
        },
        None => Rated::NotConnected,
    };
    let rating = ChiefRating::new(FIRST, rated);
    let set = rating
        .effort
        .filter(|_| !b.state().chief_range_set())
        .map(|e| EffortRange::new(e, e).unwrap());
    b.push(Actor::Daemon, ProjectEvent::ChiefRated(rating));
    if let Some(range) = set {
        b.push(
            Actor::Daemon,
            ProjectEvent::Agent {
                agent: CEO,
                event: x100_core::agent::AgentEvent::EffortSet(range),
            },
        );
    }
}

/// The model and effort `agent`'s first driver starts on.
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
        purpose: Purpose::Work,
        warm: None,
        avoid: Default::default(),
        in_flight: false,
        model: None,
        effort: None,
        advisory_effort: None,
    };
    match choose(&w, &need) {
        Ok(Decision::Start { choice, .. }) => (choice.model.0, choice.effort),
        other => panic!("no driver for {agent}: {other:?}"),
    }
}

fn rated_on(harness: HarnessId, rated: Option<Difficulty>) -> (String, Effort) {
    rated_with(&daemon(), harness, rated)
}

/// The chief's choice when Claude Code, the one harness allowed, reports only `models`.
fn rated_offering(models: &[&str], rated: Option<Difficulty>) -> (String, Effort) {
    let offered = x100_drivers::claude::models()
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
    chosen(daemon, b.state(), CEO)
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
        (Hard, ("claude-fable-5-2", "gpt-6-astra"), High),
        (VeryHard, ("claude-fable-5-2", "gpt-6-astra"), Max),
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
fn with_no_rating_the_chief_gets_the_mid_tier_at_the_effort_of_its_range() {
    // A new project's chief runs from Low to Medium, and a turn with no task needs the bottom.
    assert_eq!(
        rated_on(CLAUDE, None),
        ("claude-sonnet-5-5".to_owned(), Low)
    );
    assert_eq!(rated_on(CODEX, None), ("gpt-6.1-sol".to_owned(), Low));
}

#[test]
fn what_the_allowed_harness_offers_bounds_the_tier_and_never_stops_the_chief() {
    let haiku = "claude-haiku-5-5";
    let sonnet = "claude-sonnet-5-5";
    let opus = "claude-opus-5-5";
    // Nothing on the top tier: hard work goes to the highest tier offered, at its effort.
    assert_eq!(
        rated_offering(&[haiku, sonnet], Some(Hard)),
        ("claude-sonnet-5-5".to_owned(), High)
    );
    // Only a model below the mid tier: the chief still starts, on it.
    assert_eq!(
        rated_offering(&[haiku], Some(VeryHard)),
        ("claude-haiku-5-5".to_owned(), Max)
    );
    // Nothing on the mid tier but the top tier and one below: easy work goes up, never down.
    assert_eq!(
        rated_offering(&[haiku, opus], Some(Easy)),
        ("claude-opus-5-5".to_owned(), Low)
    );
    // One model offered is the chief's whatever the rating.
    assert_eq!(
        rated_offering(&[opus], Some(Easy)),
        ("claude-opus-5-5".to_owned(), Low)
    );
}

#[test]
fn a_range_set_before_the_rating_stays_and_the_tier_still_holds() {
    let d = daemon();
    let mut b = project(&[CLAUDE]);
    b.push(
        Actor::Builder,
        ProjectEvent::Agent {
            agent: CEO,
            event: x100_core::agent::AgentEvent::EffortSet(EffortRange::new(Low, Medium).unwrap()),
        },
    );
    rate(&mut b, Some(VeryHard));
    assert_eq!(
        b.state().project().unwrap().team.effort(CEO),
        Some(EffortRange::new(Low, Medium).unwrap())
    );
    assert_eq!(
        chosen(&d, b.state(), CEO),
        ("claude-opus-5-5".to_owned(), Low)
    );
}

#[test]
fn only_the_chiefs_drivers_are_chosen_by_tier() {
    let d = daemon();
    let mut b = project(&[CLAUDE]);
    rate(&mut b, Some(VeryHard));
    assert_eq!(
        chosen(&d, b.state(), LEAD),
        ("claude-haiku-5-5".to_owned(), Low)
    );
}

#[test]
fn a_log_from_before_ratings_chooses_as_it_did() {
    let d = daemon();
    let mut b = project(&[CLAUDE]);
    // The chief's driver answered the first message with no rating, as every chief did then.
    b.start_driver(
        CEO,
        on(CLAUDE, "claude-haiku-5-5"),
        Low,
        x100_core::driver::StartReason::Wake,
    );
    assert_eq!(b.state().rating_due(), None);
    assert_eq!(b.state().chief_rating(), None);
    assert_eq!(chosen(&d, b.state(), CEO).0, "claude-haiku-5-5");
}

#[test]
fn benchmark_choice_changes_with_domain_and_avoids_legacy_opus() {
    let worker = AgentId::from_u128(3);
    let high = EffortRange::new(High, High).unwrap();
    let mut b = project(&[CLAUDE, CODEX]);
    b.push(
        Actor::Agent(LEAD),
        ProjectEvent::AgentAdded(x100_core::agent::Agent {
            id: worker,
            role: "Developer".into(),
            charter: "Write code".into(),
            position: x100_core::agent::Position::Worker {
                parent: LEAD,
                effort: Some(high),
                manager: false,
                budget: None,
            },
            appearance: Default::default(),
            max_concurrency: 1,
        }),
    );
    b.push(
        Actor::Daemon,
        ProjectEvent::Agent {
            agent: LEAD,
            event: x100_core::agent::AgentEvent::EffortSet(high),
        },
    );

    // Identical offers isolate measured strength from harness price, effort and capacity.
    let offering = |ids: &[&str]| {
        let offer = x100_drivers::claude::models().remove(0);
        let make = |model: &str| ModelOffer {
            model: ModelName(model.into()),
            ..offer.clone()
        };
        let mut events = vec![DaemonEvent::MachineAdded(Machine {
            id: MACHINE,
            name: "local".into(),
            harnesses: vec![CLAUDE, CODEX],
            cap: 8,
            passed_over: vec![],
        })];
        let mut kinds = std::collections::BTreeMap::new();
        for &model in ids {
            let (key, kind) = if model.starts_with("claude-") {
                (CLAUDE, HarnessKind::ClaudeCode)
            } else if model.starts_with("gemini-") {
                (CODEX, HarnessKind::Antigravity)
            } else {
                (CODEX, HarnessKind::Codex)
            };
            kinds
                .entry(key)
                .or_insert_with(|| (kind, Vec::new()))
                .1
                .push(make(model));
        }
        for (id, (kind, offers)) in kinds {
            events.push(DaemonEvent::HarnessAdded(harness(id, kind, offers)));
        }
        fold_daemon(events)
    };
    let models = offering(&["claude-fable-5-2", "gemini-4-neon"]);
    assert_eq!(chosen(&models, b.state(), LEAD).0, "claude-fable-5-2");
    assert_eq!(chosen(&models, b.state(), worker).0, "gemini-4-neon");
    let opus = offering(&["claude-opus-4-6", "claude-opus-4-8", "claude-opus-5-5"]);
    assert_eq!(chosen(&opus, b.state(), LEAD).0, "claude-opus-5-5");
    let sol = offering(&["gpt-6.1-sol", "gpt-6.2-sol"]);
    assert_eq!(chosen(&sol, b.state(), LEAD).0, "gpt-6.2-sol");
    // GPT-6.1-sol's 52 intelligence cannot beat GPT-6.2-sol's 49 coding on a coding task.
    assert_eq!(chosen(&sol, b.state(), worker).0, "gpt-6.2-sol");
    let fast = offering(&["claude-fable-5-2", "claude-sonnet-5-5"]);
    assert_eq!(chosen(&fast, b.state(), CEO).0, "claude-sonnet-5-5");
    assert_eq!(chosen(&fast, b.state(), LEAD).0, "claude-fable-5-2");
}
