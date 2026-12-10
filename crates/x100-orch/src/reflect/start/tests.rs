use std::time::Duration;

use x100_core::action::AskMeAbout;
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, TaskId};
use x100_core::job::{JobEvent, ProjectJob, ProjectRoutine, Schedule};
use x100_core::money::Money;
use x100_core::party::{Actor, Party};
use x100_core::project::{Identity, SettingChange, Settings};
use x100_core::run::LeaseStart;
use x100_core::signal::{AutoTrigger, ReflectEvery, ReflectionSettings, SignalKind, Trigger};
use x100_core::task::TaskEvent;
use x100_core::testing::{LogBuilder, START, opus};
use x100_core::time::{Clock, FakeClock};

use super::{opening, schedule_job, started};

const ALL_ON: ReflectionSettings = ReflectionSettings {
    after_accepted: true,
    every: ReflectEvery::Daily,
};

struct Scene {
    b: LogBuilder,
    lead: AgentId,
    work: TaskId,
}

fn scene(reflection: ReflectionSettings) -> Scene {
    let mut b = LogBuilder::new(START);
    let lead = b.id(AgentId::new);
    b.push(
        Actor::Builder,
        ProjectEvent::Created {
            name: "Fernleaf".into(),
            lead,
            settings: Settings {
                ask_me_about: AskMeAbout::HighRiskOnly,
                budget: Money::from_dollars(50),

                review: Default::default(),
                sandbox: Default::default(),

                remote_repo: false,
                specs: true,
                spec_dir: "specs".into(),
                max_delegation_depth: x100_core::project::MAX_DELEGATION_DEPTH,
                max_open_children: x100_core::project::MAX_OPEN_CHILDREN,
                after_merge: None,
                reflection,
                allowed: Default::default(),
                effort: EffortRange::FULL,
            },
        },
    );
    b.push(
        Actor::Agent(lead),
        ProjectEvent::CodeDirSet {
            dir: "/code/shop".into(),
        },
    );
    b.push(
        Actor::Agent(lead),
        ProjectEvent::Renamed(Identity {
            name: "Shop".into(),
            intent: "A shop.".into(),
        }),
    );
    let work = b.open_delegated(Party::Builder, lead, "Build it", "Build it.", Effort::High);
    b.grant_lease(
        lead,
        opus(),
        Effort::High,
        LeaseStart::NewTask { task: work },
    );
    b.builder_says("Make it green.", None);
    Scene { b, lead, work }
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

fn every_trigger(work: TaskId) -> [(Trigger, Option<AutoTrigger>); 2] {
    [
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
        crate::builder::builder_task_open(s.state(), s.lead),
        Some(s.work),
        "the builder's task is still the builder's task"
    );
    assert_eq!(
        s.state().current_task(s.lead).map(|t| t.task.id),
        Some(s.work),
        "the project lead carries on with the builder's work"
    );
    assert_eq!(s.state().agent(s.lead).unwrap().open_tasks, [r, s.work]);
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
