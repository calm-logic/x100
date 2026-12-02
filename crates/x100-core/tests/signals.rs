//! Each outcome signal is made by the events that make it and not by their near misses, a
//! reflection's own task makes none, and a reflection covers the signals since the last one.

use std::time::Duration;

use x100_core::action::{ActionKind, AskMeAbout, ClassifiedBy, Decision, Request};
use x100_core::agent::{Agent, AgentEvent, Position};
use x100_core::appearance::Appearance;
use x100_core::comment::{Comment, Target};
use x100_core::driver::{
    DriverEvent, Failure, Handoff, HandoffCause, InFlight, PlannedReason, StartReason,
    TakeoverCause,
};
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::ProjectEvent;
use x100_core::evidence::{Evidence, Shown};
use x100_core::file::{ContentHash, FileRef};
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, CommentId, DriverId, FileId, TaskId};
use x100_core::money::{Money, Percent};
use x100_core::objective::{
    Direction, EvalFailure, EvalOutcome, Objective, Round, RoundEnd, RoundEvent, RoundNo, Score,
    Scored,
};
use x100_core::party::{Actor, Party};
use x100_core::project::Settings;
use x100_core::signal::{Reflection, Signal, SignalKind, Strength, Trigger};
use x100_core::task::{
    Assignment, Opening, Outcome, Report, Task, TaskEvent, TaskFailure, Verdict,
};
use x100_core::testing::{LogBuilder, START, commit, opus, sonnet};
use x100_core::wait::{WaitEnd, WaitOn};

struct P {
    b: LogBuilder,
    ceo: AgentId,
    lead: AgentId,
    dc: DriverId,
    dl: DriverId,
}

fn project() -> P {
    let mut b = LogBuilder::new(START);
    let ceo = b.id(AgentId::new);
    b.push(
        Actor::Builder,
        ProjectEvent::Created {
            ceo,
            charter: "Own the outcome.".into(),
            effort: EffortRange::FULL,
            settings: Settings {
                ask_me_about: AskMeAbout::HighRiskOnly,
                budget: Money::from_dollars(100),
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
    );
    b.push(
        Actor::Agent(ceo),
        ProjectEvent::CodeDirSet {
            dir: "/code/shop".into(),
        },
    );
    b.set_up(ceo, "Shop", "A shop.");
    let lead = b.id(AgentId::new);
    b.push(
        Actor::Agent(ceo),
        ProjectEvent::AgentAdded(Agent {
            id: lead,
            role: "Tech".into(),
            charter: "Build it.".into(),
            position: Position::Lead {
                effort: EffortRange::FULL,
                budget: Money::from_dollars(50),
            },
            appearance: Appearance::default(),
            max_concurrency: 1,
        }),
    );
    let dc = b.start_driver(ceo, opus(), Effort::High, StartReason::Wake);
    let dl = b.start_driver(lead, sonnet(), Effort::High, StartReason::Wake);
    P {
        b,
        ceo,
        lead,
        dc,
        dl,
    }
}

impl P {
    /// The lead hands a worker a task, and the worker's driver.
    fn worker_task(&mut self, title: &str) -> (TaskId, AgentId, DriverId) {
        self.worker_task_at(title, Effort::High)
    }

    fn worker_task_at(&mut self, title: &str, effort: Effort) -> (TaskId, AgentId, DriverId) {
        let dl = self.dl;
        let mut made = None;
        self.b.turn(dl, 1_000, |b| {
            made = Some(b.delegate_new(dl, "Frontend", title, "Do it.", effort));
        });
        let (task, worker) = made.unwrap();
        let dw = self.b.start_driver(
            worker,
            sonnet(),
            Effort::High,
            StartReason::NewTask { task },
        );
        (task, worker, dw)
    }

    fn report(&mut self, dw: DriverId, task: TaskId, cost: u64) {
        self.b.turn(dw, cost, |b| b.report(dw, task, "Done."));
    }

    fn accept(&mut self, task: TaskId, conflict: Option<&str>) {
        let dl = self.dl;
        self.b.turn(dl, 1_000, |b| {
            let merge = b.accept(dl, task);
            b.merge(merge, task, conflict);
        });
    }

    fn send_back(&mut self, task: TaskId, note: &str) {
        let dl = self.dl;
        self.b
            .turn(dl, 1_000, |b| b.send_back(dl, task, note, None));
    }

    fn state(&self) -> &ProjectState {
        self.b.state()
    }

    fn of(&self, kind: SignalKind) -> Vec<&Signal> {
        self.state()
            .signals()
            .iter()
            .filter(|s| s.kind == kind)
            .collect()
    }

    /// The builder's task for the chief, opened and delivered.
    fn builder_task(&mut self, title: &str) -> TaskId {
        let ceo = self.ceo;
        self.b
            .open_delegated(Party::Builder, ceo, title, "Do it.", Effort::High)
    }

    /// The chief reports the builder's task, and the daemon accepts and merges it.
    fn chief_reports(&mut self, task: TaskId) {
        let dc = self.dc;
        self.b.turn(dc, 1_000, |b| b.report(dc, task, "Done."));
        self.b.push(
            Actor::Daemon,
            ProjectEvent::Task {
                task,
                event: TaskEvent::Reviewed(Verdict::Accept),
            },
        );
        self.b.push(
            Actor::Daemon,
            ProjectEvent::Task {
                task,
                event: TaskEvent::Merged {
                    commit: commit("main"),
                },
            },
        );
    }
}

fn reported(p: &mut P, dw: DriverId, task: TaskId, outcome: Outcome, shown: Shown) {
    let worker = p.state().driver(dw).unwrap().driver.agent;
    p.b.turn(dw, 1_000, |b| {
        b.push(
            Actor::Agent(worker),
            ProjectEvent::Task {
                task,
                event: TaskEvent::Reported(Report {
                    outcome,
                    summary: "Here it is.".into(),
                    shown,
                }),
            },
        );
    });
}

#[test]
fn a_send_back_is_a_signal_on_the_assignee_and_a_second_one_is_stronger() {
    let mut p = project();
    let (task, worker, dw) = p.worker_task("Build the list");
    p.report(dw, task, 1_000);
    p.send_back(task, "The list does not sort.");
    let sent = p.of(SignalKind::SentBack);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].strength, Strength::Medium);
    assert_eq!(sent[0].task, Some(task));
    assert_eq!(sent[0].agent, Some(worker));
    assert_eq!(sent[0].words, "The list does not sort.");
    let model = sent[0].model.as_ref().expect("the worker's driver");
    assert_eq!(
        (model.model.0.as_str(), model.effort),
        ("claude-sonnet", Effort::High)
    );
    p.report(dw, task, 1_000);
    p.send_back(task, "Still unsorted.");
    assert_eq!(p.of(SignalKind::SentBack)[1].strength, Strength::Strong);
    p.report(dw, task, 1_000);
    p.accept(task, None);
    assert!(
        p.of(SignalKind::AcceptedFirstTime).is_empty(),
        "work accepted after being sent back is not accepted first time"
    );
}

#[test]
fn work_accepted_first_time_is_a_good_signal_and_not_a_send_back() {
    let mut p = project();
    let (task, worker, dw) = p.worker_task("Build the list");
    p.report(dw, task, 1_000);
    p.accept(task, None);
    assert!(p.of(SignalKind::SentBack).is_empty());
    let good = p.of(SignalKind::AcceptedFirstTime);
    assert_eq!(good.len(), 1);
    assert!(good[0].kind.good());
    assert_eq!((good[0].task, good[0].agent), (Some(task), Some(worker)));
}

#[test]
fn a_failed_merge_makes_the_work_redone_and_a_clean_one_does_not() {
    let mut p = project();
    let (task, _, dw) = p.worker_task("Build the list");
    p.report(dw, task, 1_000);
    p.accept(task, Some("both changed index.html"));
    let redone = p.of(SignalKind::Redone);
    assert_eq!(redone.len(), 1);
    assert_eq!(redone[0].words, "both changed index.html");
    p.report(dw, task, 1_000);
    p.accept(task, None);
    assert_eq!(p.of(SignalKind::Redone).len(), 1);
    assert_eq!(
        p.of(SignalKind::AcceptedFirstTime).len(),
        1,
        "the first review accepted it; the one after the failed merge is not first time"
    );
}

#[test]
fn a_failed_report_is_a_strong_signal_and_a_completed_one_is_none() {
    let mut p = project();
    let (task, _, dw) = p.worker_task("Build the list");
    let failed = Outcome::Failed(TaskFailure::Assignee {
        reason: "The API is down.".into(),
    });
    reported(&mut p, dw, task, failed, Shown::Nothing);
    let f = p.of(SignalKind::Failed);
    assert_eq!(f.len(), 1);
    assert_eq!(
        (f[0].strength, f[0].words.as_str()),
        (Strength::Strong, "The API is down.")
    );
    let (other, _, dw2) = p.worker_task("Build the form");
    reported(&mut p, dw2, other, Outcome::Completed, Shown::Nothing);
    assert_eq!(p.of(SignalKind::Failed).len(), 1);
}

#[test]
fn a_report_without_the_recording_it_needed_is_no_evidence() {
    let mut p = project();
    let (task, _, dw) = p.worker_task("Build the page");
    let missing = Shown::Missing {
        pages: vec!["index.html".into()],
        why: "the browser would not start".into(),
    };
    reported(&mut p, dw, task, Outcome::Completed, missing);
    let none = p.of(SignalKind::NoEvidence);
    assert_eq!(none.len(), 1);
    assert_eq!(none[0].words, "the browser would not start");
    let (other, _, dw2) = p.worker_task("Build the form");
    let recorded = Shown::Recorded(vec![]);
    reported(&mut p, dw2, other, Outcome::Completed, recorded);
    assert_eq!(p.of(SignalKind::NoEvidence).len(), 1);
}

#[test]
fn an_action_the_builder_denies_is_a_signal_and_one_approved_is_not() {
    let mut p = project();
    let (lead, dl) = (p.lead, p.dl);
    let held = |b: &mut LogBuilder, command: &str| {
        b.held(
            lead,
            Request::Command {
                driver: dl,
                command: command.into(),
            },
            ActionKind::SendOutside,
            ClassifiedBy::Rules,
            "It sends mail.",
        )
    };
    let approved = held(&mut p.b, "mail --to all");
    p.b.decide(approved, Decision::Approved);
    assert!(p.of(SignalKind::Denied).is_empty());
    let denied = held(&mut p.b, "mail --to everyone");
    p.b.decide(denied, Decision::Denied);
    let d = p.of(SignalKind::Denied);
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].agent, Some(lead));
    assert_eq!(d[0].strength, Strength::Strong);
    assert!(d[0].words.contains("mail --to everyone"), "{}", d[0].words);
}

#[test]
fn the_builders_first_message_after_a_report_is_a_correction_and_the_next_is_not() {
    let mut p = project();
    let task = p.builder_task("Build the shop");
    p.chief_reports(task);
    p.b.builder_says("The basket is missing.", None);
    let c = p.of(SignalKind::Corrected);
    assert_eq!(c.len(), 1);
    assert_eq!((c[0].task, c[0].agent), (Some(task), Some(p.ceo)));
    assert_eq!(c[0].words, "The basket is missing.");
    p.b.builder_says("And the footer.", None);
    assert_eq!(
        p.of(SignalKind::Corrected).len(),
        1,
        "only the first after the report"
    );
}

#[test]
fn the_builders_message_mid_task_steers_it_unless_it_answers_the_chief() {
    let mut p = project();
    let task = p.builder_task("Build the shop");
    p.b.builder_says("Use green, not blue.", None);
    let s = p.of(SignalKind::Steered);
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].task, Some(task));
    assert!(p.of(SignalKind::Corrected).is_empty());
    let dc = p.dc;
    let mut question = None;
    p.b.turn(dc, 1_000, |b| {
        let q = b.message(
            dc,
            x100_core::tool::Recipient::Builder,
            "Which payment provider?",
            None,
        );
        let on = WaitOn::Reply {
            message: q,
            from: Party::Builder,
        };
        b.wait(dc, task, on, "Asked about payments.", 10);
        question = Some(q);
    });
    p.b.builder_says("Stripe.", None);
    p.b.builder_says("The other one.", question);
    assert_eq!(
        p.of(SignalKind::Steered).len(),
        1,
        "an answer is not a steer"
    );
}

#[test]
fn a_legacy_wait_on_a_status_stays_in_history_but_leaves_the_inbox_and_steer_alone() {
    let mut p = project();
    let task = p.builder_task("Build the shop");
    let (driver, chief) = (p.dc, p.ceo);
    let body = "The old checkout task is discarded.";
    let mut status = None;
    p.b.turn(driver, 1_000, |b| {
        let message = b.message(driver, x100_core::tool::Recipient::Builder, body, None);
        b.wait(
            driver,
            task,
            WaitOn::Reply {
                message,
                from: Party::Builder,
            },
            "Discarded the old task.",
            10,
        );
        status = Some(message);
    });
    let status = status.unwrap();
    let wait = p
        .state()
        .agent(chief)
        .unwrap()
        .waits
        .values()
        .next()
        .unwrap()
        .clone();
    assert!(
        p.state().open_questions().next().is_none(),
        "the open legacy wait is not a question"
    );

    p.b.push(
        Actor::Daemon,
        ProjectEvent::Job {
            job: wait.deadline_job,
            event: x100_core::job::JobEvent::Fired { at: wait.deadline },
        },
    );
    p.b.push(
        Actor::Daemon,
        ProjectEvent::Agent {
            agent: chief,
            event: AgentEvent::WaitEnded {
                wait: wait.id,
                end: WaitEnd::Expired,
            },
        },
    );
    p.b.builder_says("Keep the checkout changes in this release.", None);
    let replay = ProjectState::fold(&p.b.finish()).expect("the historical log still folds");
    assert!(replay.open_questions().next().is_none());
    assert!(!replay.agent(chief).unwrap().waits.contains_key(&wait.id));
    let record = replay.message(status).expect("the original status is kept");
    assert_eq!(record.message.body, body);
    assert!(record.awaited, "the original wait is still recorded");
    let steer = replay
        .signals()
        .iter()
        .find(|s| s.kind == SignalKind::Steered)
        .expect("the unrelated builder message steers the work");
    assert_eq!(steer.task, Some(task));
    assert_eq!(steer.words, "Keep the checkout changes in this release.");
}

#[test]
fn a_takeover_after_a_crash_is_a_signal_on_the_failed_driver_and_a_planned_handoff_is_not() {
    let mut p = project();
    let (task, worker, dw) = p.worker_task("Build the list");
    p.b.push(
        Actor::Daemon,
        ProjectEvent::Driver {
            driver: dw,
            event: DriverEvent::Failed(Failure::ProcessExited { code: Some(137) }),
        },
    );
    let handoff = |replaces, cause| {
        StartReason::Handoff(Handoff {
            replaces,
            cause,
            in_flight: InFlight::Nothing,
        })
    };
    let crash = HandoffCause::Takeover(TakeoverCause::Failed(Failure::ProcessExited {
        code: Some(137),
    }));
    let next =
        p.b.start_driver(worker, opus(), Effort::High, handoff(dw, crash));
    let h = p.of(SignalKind::HandedOff);
    assert_eq!(h.len(), 1);
    assert_eq!((h[0].agent, h[0].task), (Some(worker), Some(task)));
    assert_eq!(
        h[0].model.as_ref().unwrap().model.0,
        "claude-sonnet",
        "the one that failed"
    );
    p.b.turn(next, 1_000, |_| {});
    p.b.push(
        Actor::Daemon,
        ProjectEvent::Driver {
            driver: next,
            event: DriverEvent::HandoffStarted(PlannedReason::ContextFull),
        },
    );
    p.b.push(
        Actor::Daemon,
        ProjectEvent::Driver {
            driver: next,
            event: DriverEvent::TurnEnded,
        },
    );
    let planned = HandoffCause::Planned(PlannedReason::ContextFull);
    p.b.start_driver(worker, sonnet(), Effort::High, handoff(next, planned));
    assert_eq!(
        p.of(SignalKind::HandedOff).len(),
        1,
        "a planned handoff is no crash"
    );
}

#[test]
fn a_task_costing_over_twice_the_usual_at_its_effort_is_over_effort() {
    let mut p = project();
    for title in ["One", "Two", "Three"] {
        let (task, _, dw) = p.worker_task(title);
        p.report(dw, task, 1_000_000);
        p.accept(task, None);
    }
    let (near, _, dw) = p.worker_task("Near");
    p.report(dw, near, 1_900_000);
    p.accept(near, None);
    assert!(
        p.of(SignalKind::OverEffort).is_empty(),
        "under twice the median"
    );
    assert_eq!(
        p.state().task(near).unwrap().spent,
        Money::from_micros(1_900_000)
    );
    let (dear, worker, dw) = p.worker_task("Dear");
    p.report(dw, dear, 3_000_000);
    p.accept(dear, None);
    let o = p.of(SignalKind::OverEffort);
    assert_eq!(o.len(), 1);
    assert_eq!((o[0].task, o[0].agent), (Some(dear), Some(worker)));
    assert!(o[0].words.contains("$3.00"), "{}", o[0].words);
}

/// Workers' tasks at `effort`, each costing `cost` micro-dollars, reported and accepted.
fn done_at(p: &mut P, titles: &[&str], effort: Effort, cost: u64) {
    for title in titles {
        let (task, _, dw) = p.worker_task_at(title, effort);
        p.report(dw, task, cost);
        p.accept(task, None);
    }
}

#[test]
fn two_earlier_tasks_are_too_few_to_call_a_cost_over_effort() {
    let mut p = project();
    done_at(&mut p, &["One", "Two"], Effort::High, 1_000_000);
    done_at(&mut p, &["Dear"], Effort::High, 3_000_000);
    assert!(p.of(SignalKind::OverEffort).is_empty());
}

#[test]
fn tasks_at_another_effort_are_no_measure_of_a_tasks_cost() {
    let mut p = project();
    done_at(&mut p, &["One", "Two", "Three"], Effort::Low, 1_000_000);
    done_at(&mut p, &["Dear"], Effort::High, 3_000_000);
    assert!(p.of(SignalKind::OverEffort).is_empty());
}

#[test]
fn workers_tasks_are_no_measure_of_a_leads() {
    let mut p = project();
    done_at(&mut p, &["One", "Two", "Three"], Effort::High, 1_000_000);
    let (dc, dl, lead) = (p.dc, p.dl, p.lead);
    let mut plan = None;
    p.b.turn(dc, 1_000, |b| {
        plan = Some(b.delegate(dc, lead, "Plan", "Plan it.", Effort::High));
    });
    let plan = plan.unwrap();
    p.b.turn(dl, 3_000_000, |b| b.report(dl, plan, "Planned."));
    p.b.turn(dc, 1_000, |b| {
        let merge = b.accept(dc, plan);
        b.merge(merge, plan, None);
    });
    assert_eq!(
        p.state().task(plan).unwrap().spent,
        Money::from_micros(3_000_000)
    );
    assert!(p.of(SignalKind::OverEffort).is_empty());
}

#[test]
fn failed_tasks_do_not_move_the_usual_cost() {
    let mut p = project();
    done_at(&mut p, &["One", "Two", "Three"], Effort::High, 2_000_000);
    for title in ["Bad one", "Bad two", "Bad three", "Bad four"] {
        let (task, _, dw) = p.worker_task(title);
        let failed = Outcome::Failed(TaskFailure::Assignee {
            reason: "It broke.".into(),
        });
        let worker = p.state().driver(dw).unwrap().driver.agent;
        p.b.turn(dw, 500_000, |b| {
            b.push(
                Actor::Agent(worker),
                ProjectEvent::Task {
                    task,
                    event: TaskEvent::Reported(Report {
                        outcome: failed,
                        summary: "Failed.".into(),
                        shown: Shown::default(),
                    }),
                },
            );
        });
        p.accept(task, None);
    }
    // Twice the median of the completed tasks is $4; with the failed ones it would be $1.
    done_at(&mut p, &["Dear"], Effort::High, 3_000_000);
    assert!(p.of(SignalKind::OverEffort).is_empty());
}

fn objective() -> Objective {
    Objective {
        command: "cat score".into(),
        dir: "".into(),
        direction: Direction::Higher,
        eval_limit: Duration::from_secs(60),
        round_budget: Money::from_dollars(5),
        round_time: None,
        network: false,
    }
}

/// Opens round `n`, ends it and scores it `score`, with the best worked out as the daemon does.
fn round(p: &mut P, n: u32, score: Option<f64>) {
    let number = RoundNo(n);
    p.b.push(
        Actor::Daemon,
        ProjectEvent::RoundOpened(Round {
            number,
            budget: Money::from_dollars(5),
            time: None,
        }),
    );
    p.b.push(
        Actor::Daemon,
        ProjectEvent::Round {
            round: number,
            event: RoundEvent::Ended(RoundEnd::Budget),
        },
    );
    let earlier = p
        .state()
        .rounds()
        .filter_map(|r| r.scored()?.best)
        .fold(None, |best: Option<Score>, s| {
            Some(Direction::Higher.best(best, s))
        });
    let outcome = match score.and_then(Score::new) {
        Some(s) => EvalOutcome::Score(s),
        None => EvalOutcome::Failed(EvalFailure::TimedOut),
    };
    let best = match outcome.score() {
        Some(s) => Some(Direction::Higher.best(earlier, s)),
        None => earlier,
    };
    p.b.push(
        Actor::Daemon,
        ProjectEvent::Round {
            round: number,
            event: RoundEvent::Scored(Scored {
                commit: Some(commit("main")),
                outcome,
                best,
                spent: Money::ZERO,
                round_spent: Money::ZERO,
                took: Duration::ZERO,
                summary: vec![],
            }),
        },
    );
}

fn kinds_in(p: &P, n: u32) -> Vec<SignalKind> {
    p.state()
        .signals()
        .iter()
        .filter(|s| s.round == Some(RoundNo(n)))
        .map(|s| s.kind)
        .collect()
}

#[test]
fn a_score_rises_falls_and_stalls_over_rounds_and_a_failed_eval_improves_nothing() {
    let mut p = project();
    p.b.push(
        Actor::Builder,
        ProjectEvent::ObjectiveSet {
            objective: objective(),
            hidden: "/data/hidden".into(),
        },
    );
    round(&mut p, 1, Some(5.0));
    assert_eq!(kinds_in(&p, 1), [SignalKind::ScoreRose]);
    round(&mut p, 2, Some(4.0));
    assert_eq!(
        kinds_in(&p, 2),
        [SignalKind::ScoreFell],
        "one round without gain is no stall"
    );
    assert!(p.state().stall().is_none());
    round(&mut p, 3, Some(5.0));
    assert_eq!(kinds_in(&p, 3), [SignalKind::ScoreStalled]);
    assert!(p.state().stall().is_some());
    round(&mut p, 4, Some(7.0));
    assert_eq!(kinds_in(&p, 4), [SignalKind::ScoreRose]);
    assert!(p.state().stall().is_none());
    round(&mut p, 5, None);
    assert_eq!(
        kinds_in(&p, 5),
        [] as [SignalKind; 0],
        "a failed eval is not a fall"
    );
    round(&mut p, 6, Some(6.0));
    assert_eq!(kinds_in(&p, 6), [SignalKind::ScoreStalled]);
    let stall = p.of(SignalKind::ScoreStalled)[0];
    assert_eq!(
        (stall.agent, stall.strength),
        (Some(p.ceo), Strength::Strong)
    );
}

#[test]
fn a_reflection_makes_no_signals_of_its_own_and_covers_those_since_the_last() {
    let mut p = project();
    let (task, _, dw) = p.worker_task("Build the list");
    p.report(dw, task, 1_000);
    p.send_back(task, "Unsorted.");
    let first = p.builder_task("Reflect on the last piece of work");
    p.b.push(
        Actor::Builder,
        ProjectEvent::ReflectionStarted(Reflection {
            task: first,
            trigger: Trigger::Builder,
        }),
    );
    let r = &p.state().reflections()[0];
    assert_eq!((r.signals, r.after), (1, None));
    assert_eq!(p.state().new_signals().count(), 0);
    assert_eq!(
        p.state().open_reflection().map(|r| r.reflection.task),
        Some(first)
    );
    let failed = Outcome::Failed(TaskFailure::NoProgress { turns: 3 });
    p.b.push(
        Actor::Daemon,
        ProjectEvent::Task {
            task: first,
            event: TaskEvent::Reported(Report {
                outcome: failed,
                summary: "Stuck.".into(),
                shown: Shown::Nothing,
            }),
        },
    );
    p.b.push(
        Actor::Daemon,
        ProjectEvent::Task {
            task: first,
            event: TaskEvent::Closed,
        },
    );
    assert!(
        p.of(SignalKind::Failed).is_empty(),
        "a reflection's failure is not a signal"
    );
    assert!(p.state().open_reflection().is_none());
    assert!(
        in_chat(&p, first),
        "the builder's own Reflect now answers in the chat"
    );
    p.report(dw, task, 1_000);
    p.send_back(task, "Still unsorted.");
    assert_eq!(p.state().new_signals().count(), 1);
    let second = p.builder_task("Reflect again");
    p.b.push(
        Actor::Daemon,
        ProjectEvent::ReflectionStarted(Reflection {
            task: second,
            trigger: Trigger::Schedule,
        }),
    );
    let r = &p.state().reflections()[1];
    assert_eq!(
        (r.signals, r.after),
        (1, Some(p.state().reflections()[0].seq))
    );
    let dc = p.dc;
    p.b.turn(dc, 1_000, |b| b.report(dc, second, "Nothing to change."));
    p.b.push(
        Actor::Daemon,
        ProjectEvent::Task {
            task: second,
            event: TaskEvent::Closed,
        },
    );
    assert!(
        !in_chat(&p, second),
        "one that started by itself is in the Log, not the chat"
    );
    assert!(p.state().open_reflection().is_none());
}

fn in_chat(p: &P, task: TaskId) -> bool {
    p.state()
        .chat()
        .iter()
        .any(|e| matches!(&e.item, x100_core::fold::ChatItem::Report { task: t, .. } if *t == task))
}

fn comment(p: &mut P, id: u128, on: Target, by: Party, reply: Option<u128>, body: &str) {
    let actor = match by {
        Party::Builder => Actor::Builder,
        Party::Agent(a) => Actor::Agent(a),
    };
    p.b.push(
        actor,
        ProjectEvent::Commented(Comment {
            id: CommentId::from_u128(id),
            on,
            by,
            body: body.into(),
            in_reply_to: reply.map(CommentId::from_u128),
            at: None,
            mentions: vec![],
            evidence: vec![],
            stop: false,
        }),
    );
}

fn file(p: &mut P, id: u128, by: Party, evidence: Option<TaskId>) -> FileId {
    let file = FileId::from_u128(id);
    p.b.push(
        Actor::Daemon,
        ProjectEvent::FileAdded(FileRef {
            id: file,
            name: format!("f{id}.gif"),
            media_type: "image/gif".into(),
            size: 10,
            hash: ContentHash("h".into()),
            added_by: by,
            attached_to: None,
            evidence: evidence.map(|task| Evidence {
                task,
                of: "index.html".into(),
                steps: vec![],
            }),
        }),
    );
    file
}

#[test]
fn the_builders_comment_steers_the_work_it_is_on_and_stays_there() {
    let mut p = project();
    let epic = p.builder_task("Build the shop");
    let (task, worker, _) = p.worker_task("Build the basket");

    comment(
        &mut p,
        1,
        Target::Task(task),
        Party::Builder,
        None,
        "Round the corners.",
    );
    let seq = p.state().seq().unwrap();
    let c = p.of(SignalKind::SteeringComment);
    assert_eq!(c.len(), 1);
    assert_eq!(
        (c[0].seq, c[0].task, c[0].agent, c[0].strength),
        (seq, Some(task), Some(worker), Strength::Weak),
        "on the task commented on and its owner, weak on live work"
    );
    assert_eq!(c[0].words, "Round the corners.");
    assert!(
        p.of(SignalKind::Steered).is_empty() && p.of(SignalKind::Corrected).is_empty(),
        "one act is one signal, though the builder's task is in progress"
    );

    // On a file an agent made: the agent, and the task it is evidence of.
    let gif = file(&mut p, 50, Party::Agent(worker), Some(task));
    comment(
        &mut p,
        2,
        Target::File(gif),
        Party::Builder,
        None,
        "The button is cut off.",
    );
    let c = p.of(SignalKind::SteeringComment);
    assert_eq!(
        (c[1].task, c[1].agent),
        (Some(task), Some(worker)),
        "a file's comment lands on the task that made it"
    );

    // On finished work it is as strong as a correction.
    p.chief_reports(epic);
    comment(
        &mut p,
        3,
        Target::Task(epic),
        Party::Builder,
        None,
        "The total is wrong.",
    );
    let c = p.of(SignalKind::SteeringComment);
    assert_eq!(
        (c[2].task, c[2].agent, c[2].strength),
        (Some(epic), Some(p.ceo), Strength::Medium)
    );
}

#[test]
fn comments_that_are_answers_by_agents_or_on_the_builders_own_upload_make_no_signal() {
    let mut p = project();
    let (task, worker, _) = p.worker_task("Build the basket");
    let lead = p.lead;
    comment(
        &mut p,
        1,
        Target::Task(task),
        Party::Agent(lead),
        None,
        "Check the totals.",
    );
    comment(
        &mut p,
        2,
        Target::Task(task),
        Party::Agent(worker),
        Some(1),
        "Done.",
    );
    assert!(
        p.of(SignalKind::SteeringComment).is_empty(),
        "agents' comments"
    );

    comment(
        &mut p,
        3,
        Target::Task(task),
        Party::Builder,
        None,
        "Use green.",
    );
    comment(
        &mut p,
        4,
        Target::Task(task),
        Party::Agent(worker),
        Some(3),
        "Green it is.",
    );
    comment(
        &mut p,
        5,
        Target::Task(task),
        Party::Builder,
        Some(4),
        "Thanks, perfect.",
    );
    assert_eq!(
        p.of(SignalKind::SteeringComment).len(),
        1,
        "the builder's reply in the thread answers, as a reply to the chief's question does"
    );

    let upload = file(&mut p, 60, Party::Builder, None);
    comment(
        &mut p,
        6,
        Target::File(upload),
        Party::Builder,
        None,
        "Use this logo.",
    );
    assert_eq!(
        p.of(SignalKind::SteeringComment).len(),
        1,
        "an upload no task holds is no agent's work"
    );
}

#[test]
fn the_builders_comment_on_an_upload_a_task_holds_steers_that_task() {
    let mut p = project();
    let sketch = file(&mut p, 61, Party::Builder, None);
    let task = TaskId::from_u128(62);
    let ceo = p.ceo;
    p.b.push(
        Actor::Builder,
        ProjectEvent::TaskOpened {
            task: Task {
                id: task,
                title: "Build the shop".into(),
                ask: "Like the sketch.".into(),
                part: None,
                raised_by: Party::Builder,
                attachments: vec![sketch],
                parent: None,
                serves: None,
                also_serves: vec![],
                spec_ids: vec![],
                codebases: vec![],
            },
            opening: Opening::Delegated(Assignment {
                delegator: Party::Builder,
                assignee: ceo,
                effort: Effort::High,
                models: vec![],
                parent_tier: None,
                handed_from: None,
            }),
        },
    );
    comment(
        &mut p,
        1,
        Target::File(sketch),
        Party::Builder,
        None,
        "Use this one for the hero.",
    );
    let c = p.of(SignalKind::SteeringComment);
    assert_eq!(c.len(), 1);
    assert_eq!((c[0].task, c[0].agent), (Some(task), Some(ceo)));
}

#[test]
fn a_comment_on_a_file_since_removed_leaves_no_signal() {
    let mut p = project();
    let (task, worker, _) = p.worker_task("Build the basket");
    let gif = file(&mut p, 50, Party::Agent(worker), Some(task));
    let kept = file(&mut p, 51, Party::Agent(worker), Some(task));
    comment(
        &mut p,
        1,
        Target::File(gif),
        Party::Builder,
        None,
        "Blurry.",
    );
    comment(
        &mut p,
        2,
        Target::File(kept),
        Party::Builder,
        None,
        "Too dark.",
    );
    assert_eq!(p.of(SignalKind::SteeringComment).len(), 2);
    p.b.push(Actor::Builder, ProjectEvent::FileRemoved { file: gif });
    let left: Vec<&str> = p
        .of(SignalKind::SteeringComment)
        .iter()
        .map(|g| g.words.as_str())
        .collect();
    assert_eq!(left, ["Too dark."]);
    assert_eq!(
        p.state()
            .new_signals()
            .filter(|g| g.kind == SignalKind::SteeringComment)
            .count(),
        1,
        "nor is it among the signals a reflection would be given"
    );
}
