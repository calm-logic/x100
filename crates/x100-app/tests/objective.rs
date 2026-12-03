//! The objective in the desktop app, against a real daemon on the fake harness and without a
//! display: set from Settings with the network on, a refusal shown beside the buttons, three rounds
//! climbing in the Budget tab's section with the curve and the table, and the section gone once it
//! is cleared. Then the curve alone, from a log where a round scores below the best: its line
//! stays at the best.

mod common;

use std::time::Duration;

use common::*;
use gpui::{
    Context, Entity, IntoElement, ParentElement, Render, Styled, TestAppContext, VisualTestContext,
    Window, WindowHandle, div,
};
use x100_app::budget::BudgetTab;
use x100_app::notice::Outcome;
use x100_app::settings::{ObjectivePart, SettingsView};
use x100_app::shell::Shell;
use x100_app::tabs::{MainPanel, Tab};
use x100_client::Client;
use x100_client::objective::Rounds;
use x100_core::action::AskMeAbout;
use x100_core::effort::EffortRange;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::ProjectState;
use x100_core::harness::HarnessKind;
use x100_core::id::{AgentId, OneOffCallId, ProjectId};
use x100_core::ledger::{Charge, ChargeSource, CostBasis, Payer};
use x100_core::money::{Money, Percent, Usage};
use x100_core::objective::{
    Direction, EvalOutcome, Objective, Round, RoundEnd, RoundEvent, RoundNo, RoundState, Score,
    Scored,
};
use x100_core::party::Actor;
use x100_core::project::{Identity, Settings};
use x100_core::time::Timestamp;
use x100_proto::CreateProject;

const CLIMB: &str = include_str!("../screenshots/climb.toml");

struct Open {
    _run: Run,
    client: Client,
    project: ProjectId,
    window: WindowHandle<Shell>,
    vcx: VisualTestContext,
}

/// A project on the climb's harness, set up by its chief, and the window open on it.
fn climb() -> Open {
    let mut run = Run::scripted(CLIMB);
    let client = run.client();
    run.long_waits(&client);
    let project = run.rt.block_on(async {
        let harness = client.with_state(|s| {
            s.daemon
                .harnesses()
                .find(|h| {
                    h.kind
                        == HarnessKind::Custom {
                            name: "fake-climb".into(),
                        }
                })
                .map(|h| h.id)
                .expect("the climb's harness")
        });
        let settings = Settings {
            ask_me_about: AskMeAbout::HighRiskOnly,
            budget: Money::from_dollars(50),
            lab_share: Percent::new(10).unwrap(),
            review: Default::default(),
            sandbox: Default::default(),
            trial_before_commit: false,
            remote_repo: false,
            after_merge: None,
            reflection: Default::default(),
            allowed: [harness].into(),
        };
        let project = client
            .request(CreateProject {
                source: x100_proto::ProjectSource::New {
                    name: "Project".into(),
                },
                settings: Some(settings),
            })
            .await
            .expect("the project is created")
            .project;
        client
            .send_chat(
                project,
                "Climb\nRaise the number in score.txt.",
                vec![],
                None,
            )
            .await
            .expect("the first message is sent");
        client
            .wait_for(WAIT, |s| {
                s.projects
                    .get(&project)?
                    .project()?
                    .code_dir
                    .is_some()
                    .then_some(())
            })
            .await
            .expect("the chief sets the project up");
        project
    });
    run.settle(&client, project);
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Budget").is_some()
    });
    Open {
        _run: run,
        client,
        project,
        window,
        vcx,
    }
}

impl Open {
    fn open<V: 'static>(&mut self, tab: Tab) -> Entity<V> {
        click(&mut self.vcx, leak(format!("tab-{}", tab.name())));
        let main: Entity<MainPanel> = self.vcx.read(|cx| {
            self.window
                .read(cx)
                .unwrap()
                .project(self.project)
                .unwrap()
                .main
                .clone()
        });
        self.vcx
            .read(|cx| main.read(cx).tab_view::<V>(tab))
            .expect("the tab's view")
    }

    fn type_into(&mut self, field: &'static str, erase: usize, text: &str) {
        click(&mut self.vcx, field);
        for _ in 0..erase {
            self.vcx.simulate_keystrokes("backspace");
        }
        self.vcx.simulate_input(text);
        pump(&mut self.vcx);
    }

    /// Presses Enter to commit the active field and waits for the daemon's answer.
    fn submit(&mut self, part: &Entity<ObjectivePart>) -> Option<Outcome> {
        let was = self
            .client
            .project(self.project)
            .and_then(|p| p.objective().cloned());
        self.vcx.simulate_keystrokes("enter");
        let (client, project) = (self.client.clone(), self.project);
        pump_until(&mut self.vcx, "the objective change has an answer", |vcx| {
            let outcome = vcx.read(|cx| part.read(cx).outcome().cloned());
            let now = client.project(project).and_then(|p| p.objective().cloned());
            outcome != Some(Outcome::Working) && (outcome.is_some() || now != was)
        });
        self.vcx.read(|cx| part.read(cx).outcome().cloned())
    }

    /// Clicks Clear and waits for the daemon's answer.
    fn send(&mut self, part: &Entity<ObjectivePart>, button: &'static str) -> Option<Outcome> {
        let was = self
            .client
            .project(self.project)
            .and_then(|p| p.objective().cloned());
        click(&mut self.vcx, button);
        let (client, project) = (self.client.clone(), self.project);
        pump_until(
            &mut self.vcx,
            "the objective's buttons have an answer",
            |vcx| {
                let outcome = vcx.read(|cx| part.read(cx).outcome().cloned());
                let now = client.project(project).and_then(|p| p.objective().cloned());
                outcome != Some(Outcome::Working) && (outcome.is_some() || now != was)
            },
        );
        self.vcx.read(|cx| part.read(cx).outcome().cloned())
    }
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

#[test]
fn the_objective_is_set_in_settings_and_its_rounds_climb_in_the_budget_tab() {
    let mut o = climb();

    let budget = o.open::<BudgetTab>(Tab::Budget);
    pump_until(&mut o.vcx, "the budget is shown", |vcx| {
        vcx.read(|cx| budget.read(cx).shown().is_some())
    });
    assert_eq!(
        o.vcx
            .read(|cx| budget.read(cx).shown().unwrap().rounds.clone()),
        None
    );
    assert!(bounds(&mut o.vcx, "objective-rounds").is_none());

    let settings = o.open::<SettingsView>(Tab::Settings);
    let part = o.vcx.read(|cx| settings.read(cx).objective().clone());
    assert!(o.vcx.read(|cx| part.read(cx).shown().set_up));

    assert!(
        bounds(&mut o.vcx, "objective-set").is_none(),
        "no Set button; objective saves in real time"
    );

    // A round's budget above the project's is refused in real time on Enter/blur.
    let command = "echo summary: three tests ran; cat score.txt";
    o.type_into("objective-command", 0, command);
    o.type_into("objective-budget", 0, "500");
    match o.submit(&part) {
        Some(Outcome::Failed(why)) => {
            assert!(
                why.contains("more than the project's whole budget"),
                "{why}"
            )
        }
        other => panic!("refused, not {other:?}"),
    }
    assert!(o.client.project(o.project).unwrap().objective().is_none());

    // Turn network on and adjust eval limit before fixing the budget so the saved objective has all three.
    assert!(!o.vcx.read(|cx| part.read(cx).network()));
    click(&mut o.vcx, "objective-network");
    assert!(o.vcx.read(|cx| part.read(cx).network()));
    o.type_into("objective-eval", 3, "1m");
    o.type_into("objective-budget", 3, "5");
    assert_eq!(o.submit(&part), None, "the daemon took it");
    let set = o.client.project(o.project).unwrap();
    let record = set.objective().unwrap();
    assert_eq!(record.objective.command, command);
    assert_eq!(record.objective.round_budget, Money::from_dollars(5));
    assert!(
        record.objective.network,
        "the eval's sandbox has the network"
    );
    assert_eq!(
        o.vcx
            .read(|cx| part.read(cx).shown().record.clone())
            .as_ref(),
        Some(record)
    );

    let (client, project) = (o.client.clone(), o.project);
    pump_until(&mut o.vcx, "three rounds are scored", |_| {
        client
            .project(project)
            .is_some_and(|p| p.round(RoundNo(4)).is_some() && quiet(&p))
    });

    let budget = o.open::<BudgetTab>(Tab::Budget);
    let p = o.client.project(o.project).unwrap();
    let want = Rounds::read(&p).expect("the rounds");
    pump_until(&mut o.vcx, "the rounds are shown", |vcx| {
        vcx.read(|cx| budget.read(cx).shown().and_then(|m| m.rounds.clone())) == Some(want.clone())
    });
    let best = want.best.expect("a best score");
    assert_eq!(
        (best.score.get(), best.round),
        (30.0, RoundNo(3)),
        "{want:?}"
    );
    assert_eq!(
        want.rows
            .iter()
            .map(|r| r.score.as_str())
            .collect::<Vec<_>>(),
        ["", "30", "20", "10"]
    );
    assert!(bounds(&mut o.vcx, "objective-rounds").is_some());
    assert!(bounds(&mut o.vcx, "objective-curve").is_some());
    let mut marks = Vec::new();
    for n in 1..=3 {
        marks.push(
            bounds(&mut o.vcx, leak(format!("curve-mark-{n}")))
                .unwrap_or_else(|| panic!("round {n}'s score is not drawn")),
        );
    }
    // Each round spent more and scored higher: its dot is right of and above the one before.
    for w in marks.windows(2) {
        assert!(w[1].origin.x > w[0].origin.x && w[1].origin.y < w[0].origin.y);
    }
    for n in 1..=4 {
        assert!(
            bounds(&mut o.vcx, leak(format!("round-row-{n}"))).is_some(),
            "round {n}'s row is not drawn"
        );
    }

    // Cleared from Settings: the open round is dropped and the section goes.
    let settings = o.open::<SettingsView>(Tab::Settings);
    let part = o.vcx.read(|cx| settings.read(cx).objective().clone());
    assert_eq!(o.send(&part, "objective-clear"), None, "the daemon took it");
    let p = o.client.project(o.project).unwrap();
    assert!(p.objective().is_none());
    assert_eq!(p.round(RoundNo(4)).unwrap().state, RoundState::Dropped);
    let budget = o.open::<BudgetTab>(Tab::Budget);
    pump_until(&mut o.vcx, "the section goes", |vcx| {
        vcx.read(|cx| budget.read(cx).shown().is_some_and(|m| m.rounds.is_none()))
    });
    assert!(bounds(&mut o.vcx, "objective-rounds").is_none());
}

/// Rounds scoring 10, 30 and 20, a dollar each, and a fourth open with a dollar spent: the best is
/// 30 from round 2 on, above round 3's own score.
fn setback() -> ProjectState {
    let dollar = |n: u128| {
        ProjectEvent::Charged(Charge {
            payer: Payer::Project,
            source: ChargeSource::OneOff {
                call: OneOffCallId::from_u128(n),
            },
            usage: Usage::default(),
            cost: Money::from_dollars(1),
            basis: CostBasis::Reported,
        })
    };
    let mut events = vec![
        ProjectEvent::Created {
            name: "Fernleaf".into(),
            ceo: AgentId::from_u128(1),
            charter: "Own the outcome.".into(),
            effort: EffortRange::FULL,
            settings: Settings {
                ask_me_about: AskMeAbout::HighRiskOnly,
                budget: Money::from_dollars(50),
                lab_share: Percent::new(10).unwrap(),
                review: Default::default(),
                sandbox: Default::default(),
                trial_before_commit: false,
                remote_repo: false,
                after_merge: None,
                reflection: Default::default(),
                allowed: Default::default(),
            },
        },
        ProjectEvent::CodeDirSet {
            dir: "/code/climb".into(),
        },
        ProjectEvent::Renamed(Identity {
            name: "Climb".into(),
            intent: "Raise a number.".into(),
        }),
        ProjectEvent::ObjectiveSet {
            objective: Objective {
                command: "cat score.txt".into(),
                dir: "".into(),
                direction: Direction::Higher,
                eval_limit: Duration::from_secs(60),
                round_budget: Money::from_dollars(5),
                round_time: None,
                network: false,
            },
            hidden: "/data/projects/p/objective".into(),
        },
    ];
    let round = |n: u32, event| ProjectEvent::Round {
        round: RoundNo(n),
        event,
    };
    let opened = |n: u32| {
        ProjectEvent::RoundOpened(Round {
            number: RoundNo(n),
            budget: Money::from_dollars(5),
            time: None,
        })
    };
    for (n, (score, best)) in [(10.0, 10.0), (30.0, 30.0), (20.0, 30.0)]
        .into_iter()
        .enumerate()
    {
        let n = n as u32 + 1;
        events.extend([
            opened(n),
            dollar(n.into()),
            round(n, RoundEvent::Ended(RoundEnd::Budget)),
            round(
                n,
                RoundEvent::Scored(Scored {
                    commit: None,
                    outcome: EvalOutcome::Score(Score::new(score).unwrap()),
                    best: Score::new(best),
                    spent: Money::from_dollars(n.into()),
                    round_spent: Money::from_dollars(1),
                    took: Duration::from_secs(3),
                    summary: vec![],
                }),
            ),
        ]);
    }
    events.extend([opened(4), dollar(4)]);
    let mut state = ProjectState::default();
    for (i, event) in events.into_iter().enumerate() {
        let envelope = Envelope {
            seq: Seq(i as u64 + 1),
            at: Timestamp::from_millis(1_000 + i as u64),
            by: Actor::Daemon,
            event,
        };
        state.apply(&envelope).expect("the log folds");
    }
    state
}

/// The Budget tab's objective section alone, for a log no scripted run produces.
struct Section(Rounds);

impl Render for Section {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(x100_app::budget::rounds(&self.0))
    }
}

#[gpui::test]
fn the_curve_follows_the_best_score_not_a_round_that_scored_below_it(cx: &mut TestAppContext) {
    cx.update(x100_app::init);
    let rounds = Rounds::read(&setback()).expect("the rounds");
    let (_, vcx) = cx.add_window_view(|_, _| Section(rounds));
    let mut vcx = vcx.clone();
    vcx.run_until_parked();
    let centre = |vcx: &mut VisualTestContext, selector: String| {
        let b = vcx
            .debug_bounds(leak(selector.clone()))
            .unwrap_or_else(|| panic!("nothing drawn as {selector}"));
        (f32::from(b.center().x), f32::from(b.center().y))
    };
    let [one, two, three] = [1, 2, 3].map(|n| centre(&mut vcx, format!("curve-mark-{n}")));
    // Each drawn step: (left, top, right, bottom).
    let mut steps = Vec::new();
    while let Some(b) = vcx.debug_bounds(leak(format!("curve-step-{}", steps.len()))) {
        steps.push((
            f32::from(b.left()),
            f32::from(b.top()),
            f32::from(b.right()),
            f32::from(b.bottom()),
        ));
    }
    let near = |a: f32, b: f32| (a - b).abs() <= 1.5;
    // The height of the line at `x`: the level step drawn across it.
    let level_at = |x: f32| {
        steps
            .iter()
            .find(|(l, t, r, b)| b - t < 3.0 && *l < x && x < *r)
            .map(|(_, t, _, b)| (t + b) / 2.0)
    };
    let between = |a: (f32, f32), b: (f32, f32)| (a.0 + b.0) / 2.0;
    assert!(
        level_at(between(one, two)).is_some_and(|y| near(y, one.1)),
        "the best is round 1's 10 until round 2: {steps:?}"
    );
    assert!(
        steps.iter().any(|(l, t, r, b)| r - l < 3.0
            && near((l + r) / 2.0, two.0)
            && near(*t, two.1)
            && near(*b, one.1)),
        "the line steps up to 30 at round 2: {steps:?}"
    );
    assert!(
        level_at(between(two, three)).is_some_and(|y| near(y, two.1)),
        "30 from round 2: {steps:?}"
    );
    assert!(
        three.1 > two.1 + 10.0,
        "round 3's own score is below the best"
    );
    let end = steps.iter().map(|s| s.2).fold(f32::MIN, f32::max);
    assert!(
        end > three.0 + 10.0,
        "the line runs on to what is spent now"
    );
    assert!(
        level_at(between(three, (end, 0.0))).is_some_and(|y| near(y, two.1)),
        "still 30 after round 3 scored 20: {steps:?}"
    );
    assert!(
        !steps
            .iter()
            .any(|(_, t, _, b)| b - t < 3.0 && near((t + b) / 2.0, three.1)),
        "no level step at round 3's score: {steps:?}"
    );
}
