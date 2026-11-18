//! The project's objective and its rounds: what the builder's setting does, what ends a round,
//! and what a score does once it is in. These decide from the folded state alone; the eval that
//! makes a score runs in [`crate::eval`], outside the writer lock.
//!
//! A round ends in one of three ways, each in the same append as its cause: the merge into main of
//! the chief's report on the builder's task, the charge that takes the round's spend to its
//! budget, or the round's time job firing. An ended round stops every new turn (the router's
//! rule 6) until its score is recorded, and the score, the next round, the chief's inbox items
//! and the reflection the score starts, if any, are one append, so the chief's turn on the score
//! runs in the new round.

use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{JobId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::{Job, JobEvent, JobState, ProjectJob, ProjectRoutine, Schedule};
use x100_core::money::Money;
use x100_core::objective::{
    EvalOutcome, Objective, Round, RoundEnd, RoundEvent, RoundNo, RoundState, Score, Scored,
};
use x100_core::party::Actor;
use x100_core::time::Clock;

use crate::builder::{Refused, builder_task, builder_task_open};
use crate::ctx::{Events, ProjectCtx};
use crate::eval::Eval;
use crate::ids::new_id;
use crate::settle::deliver;

/// The builder sets the objective, changes it, or clears it with `None`. Setting one on a project
/// with no round going opens round 1, or the next, and gives the chief a task for it if it holds
/// none of the builder's. A change to an open round's objective holds from the next round on.
/// Clearing drops an open round. Neither is taken while a round waits for its score, so a score is
/// always of the objective its round ended under. Blocks.
pub(crate) fn set(ctx: &ProjectCtx, objective: Option<Objective>) -> Result<(), Refused> {
    let hidden = ctx.store.dir.join("objective");
    if objective.is_some() {
        make_private(&hidden)
            .map_err(|e| Refused::Rejected(format!("could not make {}: {e}", hidden.display())))?;
    }
    ctx.commit(|s, clock| -> (Events, Result<(), Refused>) {
        let decided = match objective {
            Some(o) => setting(s, clock, o, hidden),
            None => clearing(s),
        };
        match decided {
            Ok(events) => (events, Ok(())),
            Err(e) => (Vec::new(), Err(e)),
        }
    })?
}

/// Only the builder's user may read or write the hidden files' directory. No sandbox shows the
/// daemon's data directory, so this guards against other users of the machine, not agents.
fn make_private(dir: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

fn setting(
    s: &ProjectState,
    clock: &dyn Clock,
    objective: Objective,
    hidden: std::path::PathBuf,
) -> Result<Events, Refused> {
    objective.check().map_err(Refused::Rejected)?;
    let project = s
        .project()
        .ok_or_else(|| Refused::NotFound("no project".into()))?;
    if project.code_dir.is_none() || !project.is_set_up() {
        return Err(Refused::WrongState(
            "the project is not set up yet: an objective scores its main branch, which it does \
             not have until its chief sets it up"
                .into(),
        ));
    }
    if objective.round_budget > project.settings.budget {
        return Err(Refused::Rejected(format!(
            "a round's budget of {} is more than the project's whole budget of {}",
            dollars(objective.round_budget),
            dollars(project.settings.budget)
        )));
    }
    if let Some(r) = s
        .latest_round()
        .filter(|r| matches!(r.state, RoundState::Ended(_)))
    {
        return Err(Refused::WrongState(format!(
            "round {} is being scored; change the objective once its score is in",
            r.round.number
        )));
    }
    let mut events = vec![(
        Actor::Builder,
        ProjectEvent::ObjectiveSet {
            objective: objective.clone(),
            hidden,
        },
    )];
    match s.latest_round() {
        None => events.extend(open(s, clock, &objective, Actor::Builder, RoundNo(1))),
        Some(r) if r.state.is_final() => {
            let next = r.round.number.next();
            events.extend(open(s, clock, &objective, Actor::Builder, next));
        }
        Some(_) => {}
    }
    Ok(events)
}

fn clearing(s: &ProjectState) -> Result<Events, Refused> {
    if s.objective().is_none() {
        return Err(Refused::WrongState("the project has no objective".into()));
    }
    let mut events = Vec::new();
    if let Some(r) = s.latest_round() {
        match &r.state {
            RoundState::Open => {
                events.push(round_event(r.round.number, RoundEvent::Dropped));
                events.extend(cancel_time(s, r.round.number));
            }
            RoundState::Ended(_) => {
                return Err(Refused::WrongState(format!(
                    "round {} is being scored; clear the objective once its score is in",
                    r.round.number
                )));
            }
            RoundState::Scored(..) | RoundState::Dropped => {}
        }
    }
    events.push((Actor::Builder, ProjectEvent::ObjectiveCleared));
    Ok(events)
}

/// Round `number`, its time job, and a task of the builder's for the chief if it holds none.
fn open(
    s: &ProjectState,
    clock: &dyn Clock,
    objective: &Objective,
    by: Actor,
    number: RoundNo,
) -> Events {
    let mut events = vec![(
        Actor::Daemon,
        ProjectEvent::RoundOpened(Round {
            number,
            budget: objective.round_budget,
            time: objective.round_time,
        }),
    )];
    if let Some(time) = objective.round_time {
        events.push((
            Actor::Daemon,
            ProjectEvent::JobScheduled(Job {
                id: new_id(clock, JobId::new),
                when: Schedule::Once {
                    at: clock.now() + time,
                },
                does: ProjectJob::Routine(ProjectRoutine::RoundTime { round: number }),
            }),
        ));
    }
    if let Some(ceo) = s.project().map(|p| p.ceo)
        && builder_task_open(s, ceo).is_none()
    {
        let title = format!("Round {number} of the objective");
        // A round's task serves the builder's objective, which is no section of a spec.
        let (task, (_, opened)) =
            builder_task(s, clock, ceo, title, &ask(objective), Vec::new(), None);
        events.push((by, opened));
        events.push(deliver(clock, ceo, InboxItem::Task { task }));
    }
    events
}

/// What the chief is asked in each round's task.
fn ask(o: &Objective) -> String {
    let time = o
        .round_time
        .map(|t| format!(", or after {} minutes", t.as_secs().div_ceil(60)))
        .unwrap_or_default();
    format!(
        "Raise the project's score on its objective: {}. At the end of this round x100 runs the \
         builder's eval on the project's main branch and records the score. The round ends when \
         you report this task, and its work is merged into main; when the round has spent its \
         budget of {}{time}. Hand the work to your leads, accept what is good, and report before \
         the budget runs out, since only reported work is scored. You will get the score, the \
         best so far and the eval's public summary; the eval's command and its files are hidden \
         from every agent.",
        direction(o),
        dollars(o.round_budget)
    )
}

pub(crate) fn direction(o: &Objective) -> &'static str {
    match o.direction {
        x100_core::objective::Direction::Higher => "higher is better",
        x100_core::objective::Direction::Lower => "lower is better",
    }
}

fn round_event(round: RoundNo, event: RoundEvent) -> (Actor, ProjectEvent) {
    (Actor::Daemon, ProjectEvent::Round { round, event })
}

/// The round's time job, called off, if it is still to fire.
fn cancel_time(s: &ProjectState, round: RoundNo) -> Events {
    s.jobs()
        .filter(|j| matches!(j.state, JobState::Scheduled { .. }))
        .filter(|j| {
            matches!(&j.job.does, ProjectJob::Routine(ProjectRoutine::RoundTime { round: r }) if *r == round)
        })
        .map(|j| {
            (
                Actor::Daemon,
                ProjectEvent::Job {
                    job: j.job.id,
                    event: JobEvent::Cancelled { by: Actor::Daemon },
                },
            )
        })
        .collect()
}

/// The open round, if there is one.
fn open_round(s: &ProjectState) -> Option<RoundNo> {
    s.latest_round()
        .filter(|r| r.state == RoundState::Open)
        .map(|r| r.round.number)
}

fn end(s: &ProjectState, round: RoundNo, why: RoundEnd) -> Events {
    let mut events = vec![round_event(round, RoundEvent::Ended(why))];
    events.extend(cancel_time(s, round));
    events
}

/// The builder's task was reported and merged into main: the open round ends.
pub(crate) fn ended_by_report(s: &ProjectState, task: TaskId) -> Events {
    open_round(s)
        .map(|r| end(s, r, RoundEnd::Reported { task }))
        .unwrap_or_default()
}

/// A charge of `cost` takes the open round's spend to its budget: the round ends.
pub(crate) fn ended_by_charge(s: &ProjectState, cost: Money) -> Events {
    let Some(r) = s.latest_round().filter(|r| r.state == RoundState::Open) else {
        return Vec::new();
    };
    if r.spent + cost >= r.round.budget {
        end(s, r.round.number, RoundEnd::Budget)
    } else {
        Vec::new()
    }
}

/// A round's time job fired: the round ends if it is still the open one.
pub(crate) fn ended_by_time(s: &ProjectState, round: RoundNo) -> Events {
    match open_round(s) {
        Some(open) if open == round => end(s, round, RoundEnd::Time),
        _ => Vec::new(),
    }
}

/// The score of an ended round, the next round if the objective is still set, and the chief told.
/// Nothing if the round is not waiting for its score, so a score is recorded once however many
/// times the eval ran.
pub(crate) fn scored(s: &ProjectState, clock: &dyn Clock, round: RoundNo, eval: &Eval) -> Events {
    let Some(r) = s
        .round(round)
        .filter(|r| matches!(r.state, RoundState::Ended(_)))
    else {
        return Vec::new();
    };
    let Some(objective) = s.objective().map(|o| o.objective.clone()) else {
        return Vec::new();
    };
    let direction = objective.direction;
    let earlier = s
        .rounds()
        .filter_map(|r| r.scored()?.outcome.score())
        .fold(None, |best: Option<Score>, sc| {
            Some(direction.best(best, sc))
        });
    let best = match eval.outcome.score() {
        Some(sc) => Some(direction.best(earlier, sc)),
        None => earlier,
    };
    let record = Scored {
        commit: eval.commit.clone(),
        outcome: eval.outcome.clone(),
        best,
        spent: s.budget().map_or(Money::ZERO, |b| b.project.spent),
        round_spent: r.spent,
        took: eval.took,
        summary: eval.summary.clone(),
    };
    let mut events = vec![round_event(round, RoundEvent::Scored(record))];
    events.extend(open(s, clock, &objective, Actor::Daemon, round.next()));
    if let Some(ceo) = s.project().map(|p| p.ceo) {
        events.push(deliver(clock, ceo, InboxItem::Scored { round }));
    }
    let reflection = crate::reflect::started(s, clock, &events, |after| {
        crate::reflect::at_score(after, round)
    });
    events.extend(reflection);
    events
}

/// A round's score in words for the chief: its turn's input and its start pack.
pub(crate) fn words(s: &ProjectState, round: RoundNo) -> String {
    let Some(r) = s.round(round) else {
        return format!("Round {round} is not in the log.");
    };
    let Some(scored) = r.scored() else {
        return format!("Round {round} has no score yet.");
    };
    let why = match &r.state {
        RoundState::Scored(RoundEnd::Reported { .. }, _) => "you reported the builder's task",
        RoundState::Scored(RoundEnd::Budget, _) => "it spent its budget",
        RoundState::Scored(RoundEnd::Time, _) => "its time ran out",
        _ => "it ended",
    };
    let outcome = match &scored.outcome {
        EvalOutcome::Score(sc) => format!("Score: {sc}"),
        EvalOutcome::Failed(f) => format!("No score: {}", failure(f)),
    };
    let best = scored
        .best
        .map_or_else(|| "none yet".to_owned(), |b| b.to_string());
    let way = s.objective().map_or("", |o| direction(&o.objective));
    let mut text = format!(
        "Round {round} of the objective is scored. It ended because {why}.\n{outcome}\nBest so \
         far: {best} ({way})\nRound: {round}\nSpent in the round: {}\nSpent in the project: {}\n\
         The eval took {} seconds.",
        dollars(scored.round_spent),
        dollars(scored.spent),
        scored.took.as_secs()
    );
    if scored.summary.is_empty() {
        text.push_str("\nThe eval printed no public summary.");
    } else {
        text.push_str("\nThe eval's public summary:");
        for line in &scored.summary {
            text.push_str(&format!("\n- {line}"));
        }
    }
    match s.latest_round().filter(|n| n.state == RoundState::Open) {
        Some(next) => text.push_str(&format!(
            "\nRound {} is open, with a budget of {}.",
            next.round.number,
            dollars(next.round.budget)
        )),
        None => text.push_str("\nThe builder cleared the objective, so no round follows."),
    }
    text
}

fn failure(f: &x100_core::objective::EvalFailure) -> String {
    use x100_core::objective::EvalFailure;
    match f {
        EvalFailure::NoScore { exit: Some(code) } => {
            format!("the eval's last line was not a number (it exited with {code})")
        }
        EvalFailure::NoScore { exit: None } => {
            "the eval's last line was not a number (a signal stopped it)".into()
        }
        EvalFailure::TimedOut => "the eval ran past its time limit and was stopped".into(),
        EvalFailure::CouldNotRun { why } => format!("the eval could not run: {why}"),
    }
}

pub(crate) fn dollars(m: Money) -> String {
    format!(
        "${}.{:02}",
        m.micros() / 1_000_000,
        m.micros() % 1_000_000 / 10_000
    )
}

/// Where the objective stands, for the chief's start pack. `None` with no objective.
pub(crate) fn standing(s: &ProjectState) -> Option<String> {
    let o = &s.objective()?.objective;
    let mut text = format!(
        "The builder's objective scores the project's main branch at the end of each round, {}. \
         Its command and its files are hidden from every agent; you get the score and its public \
         summary.",
        direction(o)
    );
    if let Some(r) = s.latest_round() {
        let n = r.round.number;
        text.push_str(&match &r.state {
            RoundState::Open => format!(
                "\nRound {n} is open: {} spent of its budget of {}.",
                dollars(r.spent),
                dollars(r.round.budget)
            ),
            RoundState::Ended(_) => format!("\nRound {n} is over and being scored."),
            RoundState::Scored(..) | RoundState::Dropped => String::new(),
        });
    }
    let last = s
        .rounds()
        .rev()
        .find_map(|r| Some((r.round.number, r.scored()?)));
    if let Some((n, scored)) = last {
        let best = scored
            .best
            .map_or_else(|| "none yet".to_owned(), |b| b.to_string());
        text.push_str(&format!(
            "\nRound {n} scored {}; the best so far is {best}, with {} spent in all.",
            scored
                .outcome
                .score()
                .map_or_else(|| "nothing".to_owned(), |sc| sc.to_string()),
            dollars(scored.spent)
        ));
        for line in &scored.summary {
            text.push_str(&format!("\n- {line}"));
        }
    }
    Some(text)
}
