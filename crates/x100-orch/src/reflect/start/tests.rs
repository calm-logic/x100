//! When a reflection starts, as the folded state alone decides it: each trigger only while the
//! builder leaves it on, only with something new since the last one, and one at a time.

use std::time::Duration;

use x100_core::action::AskMeAbout;
use x100_core::driver::StartReason;
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, TaskId};
use x100_core::job::{JobEvent, ProjectJob, ProjectRoutine, Schedule};
use x100_core::money::{Money, Percent};
use x100_core::objective::{
    Direction, EvalOutcome, Objective, Round, RoundEnd, RoundEvent, RoundNo, Score, Scored,
};
use x100_core::party::{Actor, Party};
use x100_core::project::{Identity, SettingChange, Settings};
use x100_core::signal::{AutoTrigger, ReflectEvery, ReflectionSettings, SignalKind, Trigger};
use x100_core::task::TaskEvent;
use x100_core::testing::{LogBuilder, START, commit, opus};
use x100_core::time::{Clock, FakeClock};

use super::{at_score, opening, schedule_job, started};

const ALL_ON: ReflectionSettings = ReflectionSettings {
    at_round_end: true,
    when_stalled: true,
    after_accepted: true,
    every: ReflectEvery::Daily,
    reshape_team: false,
};

struct Scene {
    b: LogBuilder,
    ceo: AgentId,
    work: TaskId,
}

/// A project set up with the builder's task in the chief's hands and one signal: the builder
/// steering it.
fn scene(reflection: ReflectionSettings) -> Scene {
    let mut b = LogBuilder::new(START);
    let ceo = b.id(AgentId::new);
    b.push(
        Actor::Builder,
        ProjectEvent::Created {
            name: "Fernleaf".into(),
            ceo,
            charter: "Own it.".into(),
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
                reflection,
                allowed: Default::default(),
            },
        },
    );
    b.push(
        Actor::Agent(ceo),
        ProjectEvent::CodeDirSet {
            dir: "/code/shop".into(),
        },
    );
    b.push(
        Actor::Agent(ceo),
        ProjectEvent::Renamed(Identity {
            name: "Shop".into(),
            intent: "A shop.".into(),
        }),
    );
    let work = b.open_delegated(Party::Builder, ceo, "Build it", "Build it.", Effort::High);
    b.start_driver(
        ceo,
        opus(),
        Effort::High,
        StartReason::NewTask { task: work },
    );
    b.builder_says("Make it green.", None);
    Scene { b, ceo, work }
}

impl Scene {
    fn state(&self) -> &ProjectState {
        self.b.state()
    }

    fn clock(&self) -> FakeClock {
        FakeClock::new(self.b.now())
    }

    fn starts(&self, trigger: Trigger) -> Option<Trigger> {
        let events = started(self.state(), &self.clock(), &Vec::new(), |_| Some(trigger));
        events.iter().find_map(|(_, e)| match e {
            ProjectEvent::ReflectionStarted(r) => Some(r.trigger),
            _ => None,
        })
    }

    /// Appends a reflection as `started` would, and returns its task.
    fn reflect(&mut self, trigger: Trigger) -> TaskId {
        let events = started(self.state(), &self.clock(), &Vec::new(), |_| Some(trigger));
        assert!(!events.is_empty(), "{trigger:?} started nothing");
        let mut task = None;
        for (by, e) in events {
            if let ProjectEvent::ReflectionStarted(r) = &e {
                task = Some(r.task);
            }
            self.b.push(by, e);
        }
        task.unwrap()
    }

    fn close(&mut self, task: TaskId) {
        let report = x100_core::task::Report {
            outcome: x100_core::task::Outcome::Completed,
            summary: "Nothing to change.".into(),
            shown: Default::default(),
            change: None,
            coverage: Vec::new(),
        };
        for event in [TaskEvent::Reported(report), TaskEvent::Closed] {
            self.b
                .push(Actor::Daemon, ProjectEvent::Task { task, event });
        }
    }
}

fn every_trigger(work: TaskId) -> [(Trigger, Option<AutoTrigger>); 4] {
    [
        (
            Trigger::RoundEnd { round: RoundNo(1) },
            Some(AutoTrigger::RoundEnd),
        ),
        (
            Trigger::Stalled { round: RoundNo(3) },
            Some(AutoTrigger::Stalled),
        ),
        (
            Trigger::Accepted { task: work },
            Some(AutoTrigger::Accepted),
        ),
        (Trigger::Schedule, None),
    ]
}

#[test]
fn each_trigger_starts_a_reflection_while_on_and_none_once_the_builder_turns_it_off() {
    let on = scene(ALL_ON);
    for (trigger, _) in every_trigger(on.work) {
        assert_eq!(on.starts(trigger), Some(trigger), "{trigger:?} while on");
    }
    for (trigger, setting) in every_trigger(on.work) {
        let mut off = scene(ALL_ON);
        let change = match setting {
            Some(when) => SettingChange::Reflect { when, on: false },
            None => SettingChange::ReflectEvery(ReflectEvery::Off),
        };
        off.b
            .push(Actor::Builder, ProjectEvent::SettingChanged(change));
        assert_eq!(
            off.starts(trigger),
            None,
            "{trigger:?} turned off still started one"
        );
        let others = every_trigger(off.work)
            .into_iter()
            .filter(|(t, _)| *t != trigger)
            .all(|(t, _)| off.starts(t) == Some(t));
        assert!(others, "turning {trigger:?} off stopped another");
    }
}

#[test]
fn a_reflection_starts_only_with_a_signal_since_the_last_and_one_at_a_time() {
    let mut s = scene(ALL_ON);
    assert_eq!(s.state().new_signals().count(), 1);
    let first = s.reflect(Trigger::Schedule);
    assert_eq!(s.starts(Trigger::Schedule), None, "one is open");
    assert!(
        opening(s.state(), &s.clock(), Trigger::Builder).is_err(),
        "Reflect now waits for the open one too"
    );
    s.close(first);
    assert_eq!(s.state().new_signals().count(), 0);
    assert_eq!(
        s.starts(Trigger::Schedule),
        None,
        "nothing new since the last"
    );
    assert!(
        opening(s.state(), &s.clock(), Trigger::Builder).is_ok(),
        "the builder may ask with nothing new"
    );
    s.b.builder_says("And blue.", None);
    assert_eq!(s.starts(Trigger::Schedule), Some(Trigger::Schedule));
}

#[test]
fn a_reflection_never_stands_in_for_the_builders_task_or_comes_before_it() {
    let mut s = scene(ALL_ON);
    let r = s.reflect(Trigger::Schedule);
    assert_eq!(
        crate::builder::builder_task_open(s.state(), s.ceo),
        Some(s.work),
        "the builder's task is still the builder's task"
    );
    assert_eq!(
        s.state().current_task(s.ceo).map(|t| t.task.id),
        Some(s.work),
        "the chief carries on with the builder's work"
    );
    assert_eq!(s.state().agent(s.ceo).unwrap().open_tasks, [r, s.work]);
    let given = &s.state().task(r).unwrap().task.ask;
    let steer = s
        .state()
        .signals()
        .iter()
        .find(|g| g.kind == SignalKind::Steered)
        .unwrap();
    assert!(
        given.contains(&format!("#{} steered by the builder", steer.seq.0)),
        "{given}"
    );
    assert!(given.contains("Make it green."), "{given}");
}

fn objective() -> Objective {
    Objective {
        command: "echo 5".into(),
        dir: "".into(),
        direction: Direction::Higher,
        eval_limit: Duration::from_secs(60),
        round_budget: Money::from_dollars(5),
        round_time: None,
        network: false,
    }
}

fn scored(s: &mut Scene, n: u32, score: f64) {
    let round = RoundNo(n);
    let open = Round {
        number: round,
        budget: Money::from_dollars(5),
        time: None,
    };
    s.b.push(Actor::Daemon, ProjectEvent::RoundOpened(open));
    let ended = RoundEvent::Ended(RoundEnd::Budget);
    s.b.push(
        Actor::Daemon,
        ProjectEvent::Round {
            round,
            event: ended,
        },
    );
    let sc = Score::new(score).unwrap();
    let best = s
        .state()
        .rounds()
        .filter_map(|r| r.scored()?.best)
        .fold(sc, |a, b| Direction::Higher.best(Some(a), b));
    let record = Scored {
        commit: Some(commit("main")),
        outcome: EvalOutcome::Score(sc),
        best: Some(best),
        spent: Money::ZERO,
        round_spent: Money::ZERO,
        took: Duration::ZERO,
        summary: vec![],
    };
    s.b.push(
        Actor::Daemon,
        ProjectEvent::Round {
            round,
            event: RoundEvent::Scored(record),
        },
    );
}

#[test]
fn a_stalled_score_is_reflected_on_as_a_stall_and_any_other_as_the_rounds_end() {
    let mut s = scene(ALL_ON);
    s.b.push(
        Actor::Builder,
        ProjectEvent::ObjectiveSet {
            objective: objective(),
            hidden: "/data/hidden".into(),
        },
    );
    scored(&mut s, 1, 5.0);
    assert_eq!(
        at_score(s.state(), RoundNo(1)),
        Some(Trigger::RoundEnd { round: RoundNo(1) })
    );
    scored(&mut s, 2, 5.0);
    scored(&mut s, 3, 5.0);
    assert_eq!(
        at_score(s.state(), RoundNo(3)),
        Some(Trigger::Stalled { round: RoundNo(3) })
    );
    let stall_off = SettingChange::Reflect {
        when: AutoTrigger::Stalled,
        on: false,
    };
    s.b.push(Actor::Builder, ProjectEvent::SettingChanged(stall_off));
    assert_eq!(
        at_score(s.state(), RoundNo(3)),
        Some(Trigger::RoundEnd { round: RoundNo(3) }),
        "with the stall trigger off, a round's end still is one"
    );
    let end_off = SettingChange::Reflect {
        when: AutoTrigger::RoundEnd,
        on: false,
    };
    s.b.push(Actor::Builder, ProjectEvent::SettingChanged(end_off));
    assert_eq!(at_score(s.state(), RoundNo(3)), None);
}

#[test]
fn the_schedule_job_follows_the_setting_and_running_twice_changes_nothing() {
    let mut s = scene(ReflectionSettings::default());
    let clock = s.clock();
    assert!(schedule_job(s.state(), &clock).is_empty(), "off: no job");
    s.b.push(
        Actor::Builder,
        ProjectEvent::SettingChanged(SettingChange::ReflectEvery(ReflectEvery::SixHours)),
    );
    let made = schedule_job(s.state(), &clock);
    let [(_, ProjectEvent::JobScheduled(job))] = made.as_slice() else {
        panic!("one job: {made:?}");
    };
    assert_eq!(job.does, ProjectJob::Routine(ProjectRoutine::Reflect));
    let Schedule::Every { first, every } = job.when else {
        panic!("a repeating job");
    };
    assert_eq!(every.get(), Duration::from_secs(6 * 3600));
    assert_eq!(first, clock.now() + every.get());
    for (by, e) in made {
        s.b.push(by, e);
    }
    assert!(
        schedule_job(s.state(), &clock).is_empty(),
        "already in step"
    );
    s.b.push(
        Actor::Builder,
        ProjectEvent::SettingChanged(SettingChange::ReflectEvery(ReflectEvery::Off)),
    );
    let off = schedule_job(s.state(), &clock);
    assert!(
        matches!(
            off.as_slice(),
            [(
                _,
                ProjectEvent::Job {
                    event: JobEvent::Cancelled { .. },
                    ..
                }
            )]
        ),
        "{off:?}"
    );
}

/// Scores round `n` at `score` and starts the reflection its score would, closing it at once as a
/// chief that reports it in the next round does. Returns what started.
fn score_and_reflect(s: &mut Scene, n: u32, score: f64) -> Option<Trigger> {
    scored(s, n, score);
    let round = RoundNo(n);
    let events = started(s.state(), &s.clock(), &Vec::new(), |after| {
        at_score(after, round)
    });
    let mut started = None;
    for (by, e) in events {
        if let ProjectEvent::ReflectionStarted(r) = &e {
            started = Some(r.clone());
        }
        s.b.push(by, e);
    }
    let r = started?;
    s.close(r.task);
    Some(r.trigger)
}

fn with_objective(reflection: ReflectionSettings) -> Scene {
    let mut s = scene(reflection);
    s.b.push(
        Actor::Builder,
        ProjectEvent::ObjectiveSet {
            objective: objective(),
            hidden: "/data/hidden".into(),
        },
    );
    s
}

#[test]
fn with_only_the_stall_trigger_a_flat_score_reflects_at_rounds_3_5_7_and_9() {
    let mut s = with_objective(ReflectionSettings {
        when_stalled: true,
        ..ReflectionSettings::default()
    });
    let started: Vec<(u32, Trigger)> = (1..=10)
        .filter_map(|n| score_and_reflect(&mut s, n, 5.0).map(|t| (n, t)))
        .collect();
    let stall = |n| (n, Trigger::Stalled { round: RoundNo(n) });
    assert_eq!(started, [stall(3), stall(5), stall(7), stall(9)]);
}

#[test]
fn a_flat_round_with_something_else_new_still_reflects_and_the_count_starts_from_it() {
    let mut s = with_objective(ReflectionSettings {
        at_round_end: true,
        when_stalled: true,
        ..ReflectionSettings::default()
    });
    let mut started = Vec::new();
    for n in 1..=10 {
        if n == 4 {
            // The builder steers the work during round 4, while the score stays flat.
            s.b.builder_says("Make it blue.", None);
        }
        if let Some(t) = score_and_reflect(&mut s, n, 5.0) {
            started.push(t);
        }
    }
    let end = |n| Trigger::RoundEnd { round: RoundNo(n) };
    let stall = |n| Trigger::Stalled { round: RoundNo(n) };
    // Round 4's stall repeats the one reflected on at round 3, so the round's end starts its
    // reflection, for the steer, and that one is told of the stall: the next is two rounds on.
    assert_eq!(
        started,
        [end(1), stall(3), end(4), stall(6), stall(8), stall(10)]
    );
    let fourth = s.state().reflections()[2].clone();
    let ask = &s.state().task(fourth.reflection.task).unwrap().task.ask;
    assert!(ask.contains("Make it blue."), "{ask}");
    assert!(ask.contains("not improved for 3 scored rounds"), "{ask}");
}
