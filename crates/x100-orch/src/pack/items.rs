//! Inbox items in words, for a turn's input and the start pack's list of what is unhandled.
//!
//! Every id an agent needs to act on an item is on a labelled line, `Task: tsk_...`, ahead of any
//! text someone else wrote, so a model reads it as prose and a script can look it up.

use x100_core::comment::{Said, Target, ThreadEntry};
use x100_core::evidence::{Shown, Step};
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, CommentId, FileId, InboxItemId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::message::Route;
use x100_core::party::Party;
use x100_core::stuck::StuckWork;
use x100_core::task::{Outcome, ReviewState, TaskFailure, TaskState};
use x100_core::time::Timestamp;
use x100_core::wait::WaitEnd;

use crate::tools::who;

/// The text of one turn: what the given items say, then anything the daemon must add, then the
/// task the turn is for: the one its driver was `started_for`, or else the agent's current task.
pub fn turn_input(
    state: &ProjectState,
    agent: AgentId,
    started_for: Option<TaskId>,
    items: &[InboxItemId],
    notes: &[String],
) -> String {
    turn_input_within(state, agent, started_for, items, notes, usize::MAX).0
}

/// The text of one turn held to `budget` characters for its inbox items, and the items it gives.
/// Items are given in order while they fit, and always the first, cut to the budget if it alone
/// is over. The rest stay in the inbox for the next turn, and the turn says how many: a backlog
/// delivered at once once made a prompt longer than the model's window, on every driver tried.
pub fn turn_input_within(
    state: &ProjectState,
    agent: AgentId,
    started_for: Option<TaskId>,
    items: &[InboxItemId],
    notes: &[String],
    budget: usize,
) -> (String, Vec<InboxItemId>) {
    let Some(a) = state.agent(agent) else {
        return (String::new(), Vec::new());
    };
    let mut parts = Vec::new();
    let mut given = Vec::new();
    let mut used = 0;
    let mut left = 0;
    for id in items {
        let Some(item) = a.items.get(id) else {
            continue;
        };
        if given.is_empty() || left == 0 {
            let mut text = describe(state, agent, item);
            if given.is_empty() && text.len() > budget {
                const CUT: &str = "\n[cut: this item is longer than a turn may be]";
                let kept = super::cut(&text, budget.saturating_sub(CUT.len())).len();
                text.truncate(kept);
                text.push_str(CUT);
            }
            if given.is_empty() || used + text.len() <= budget {
                used += text.len();
                parts.push(text);
                given.push(*id);
                continue;
            }
        }
        left += 1;
    }
    if left > 0 {
        parts.push(format!(
            "{left} more item{} in your inbox did not fit in this turn and wait for your next one.",
            if left == 1 { "" } else { "s" }
        ));
    }
    parts.extend(notes.iter().cloned());
    // A warm driver's start pack may predate workers it started later, so remind leads and
    // workers of their existing child agents on each turn to encourage reuse.
    let is_chief = state.project().is_some_and(|p| p.ceo == agent);
    if !is_chief {
        let existing: Vec<String> = state
            .children(agent)
            .into_iter()
            .filter_map(|c| {
                let r = state.agent(c)?;
                Some(format!("{} ({c}, {:?})", r.role, r.state))
            })
            .collect();
        if !existing.is_empty() {
            parts.push(format!(
                "Your existing agents (prefer reusing with `delegate` `to: {{ child }}` for \
                 continuity): {}",
                existing.join(", ")
            ));
        }
    }
    // A warm driver's start pack may name a task that is over, so each turn says which is current.
    // Its id only: the title would read as if the task had just arrived. A driver started for a
    // task acts for it alone, even once its agent has handed it on and holds no task.
    if let Some(task_id) = started_for {
        parts.push(format!("Current task: {task_id}"));
        return (parts.join("\n\n---\n\n"), given);
    }
    let given_task = given.iter().find_map(|id| match a.items.get(id)? {
        InboxItem::Task { task } | InboxItem::Nudge { task, .. } => Some(*task),
        InboxItem::Comment {
            on: Target::Task(task),
            ..
        } => Some(*task),
        _ => None,
    });
    if let Some(task_id) = given_task
        .filter(|t| a.open_tasks.contains(t) && state.reflection_of(*t).is_none())
        .or_else(|| state.current_task(agent).map(|t| t.task.id))
    {
        parts.push(format!("Current task: {task_id}"));
    }
    (parts.join("\n\n---\n\n"), given)
}

/// One inbox item in words.
/// `reader` is the agent the item is for. Items are worded when they are read, which may be after
/// the task has moved on, so what a task item tells its reader to do depends on whether the task
/// is still with it.
pub fn describe(state: &ProjectState, reader: AgentId, item: &InboxItem) -> String {
    match item {
        InboxItem::Task { task } => match state.task(*task) {
            Some(t) => {
                let mine = match &t.state {
                    TaskState::Pending(a) => a.assignee == reader,
                    s => s.worked_by() == Some(reader),
                };
                let mut text = format!("A task for you: {}\nTask: {task}", t.task.title);
                // The id alone: the title of the task above is in the start pack's CURRENT TASK,
                // and here it would read as if that task had arrived too.
                if let Some(p) = t.task.parent {
                    text.push_str(&format!("\nUnder: {p}"));
                }
                if state.reflection_of(*task).is_some() {
                    text.push_str(&format!("\nReflection: {task}"));
                }
                if let Some(a) = t.state.assignment() {
                    text.push_str(&format!(
                        "\nDelegated by: {}\nEffort: {:?}",
                        party(state, a.delegator),
                        a.effort
                    ));
                }
                text.push_str(&format!(
                    "\n{}{}",
                    t.task.ask,
                    attachments(state, &t.task.attachments)
                ));
                if let TaskState::Cancelled(..) = &t.state {
                    text.push_str(&format!(
                        "\nIt was cancelled: {}. Stop any work on it; nothing of it lands.",
                        t.discarded.as_deref().unwrap_or("no reason given")
                    ));
                    return text;
                }
                // A task that has moved on since this item was sent is someone else's to act on.
                if !mine {
                    if let Some(a) = t.state.assignment().filter(|a| a.assignee != reader) {
                        text.push_str(&format!(
                            "\nIt is no longer with you: it is with {} now ({}), so there is \
                             nothing in it for you to do.",
                            party(state, Party::Agent(a.assignee)),
                            t.state.name()
                        ));
                    }
                    return text;
                }
                if let TaskState::Pending(_) = &t.state {
                    text.push_str(&format!(
                        "\nIt is Pending: call `start_task` on {task} first, then work on it."
                    ));
                }
                if let Some(ReviewState::ChangesRequested(by)) = t.state.review() {
                    text.push_str(&format!(
                        "\nIt is In review, {}: your turn. Work on your branch, then `report` it \
                         to ask for review again.",
                        by.words()
                    ));
                    if let Some(note) = &t.sent_back {
                        text.push_str(&format!("\nIts reviewer asked: {note}"));
                    }
                    if let Some(conflict) = &t.conflict {
                        text.push_str(&format!(
                            "\nIts merge failed, so it is back with you to resolve: {conflict}"
                        ));
                    }
                    text.push_str(&since_review(state, reader, t));
                }
                let open_below = t
                    .children
                    .iter()
                    .any(|c| state.task(*c).is_some_and(|r| !r.state.is_finished()));
                if !t.children.is_empty() && !open_below && t.state.worked_by() == Some(reader) {
                    text.push_str(
                        "\nEvery task under it is done: `report` it to ask for its review.",
                    );
                }
                // Only a task handed on has a report by someone other than whoever holds it now.
                let reported_by = t.thread.iter().rev().find_map(|e| match &e.said {
                    Said::Report { by, .. } => Some(*by),
                    _ => None,
                });
                if let (TaskState::InProgress(a), Some(by)) = (&t.state, reported_by)
                    && by != a.assignee
                {
                    text.push_str(&format!(
                        "\nYou handed it to {}, who reported on it, and it is back with you: \
                         when it is done, `report` it to {}.",
                        party(state, Party::Agent(by)),
                        party(state, a.delegator)
                    ));
                }
                text
            }
            None => format!("A task that is not in the log.\nTask: {task}"),
        },
        InboxItem::Message { message } => match state.message(*message) {
            Some(m) => {
                let from = match m.message.route {
                    Route::BuilderToCeo => Party::Builder,
                    Route::Between { from, .. } => Party::Agent(from),
                    Route::CeoToBuilder | Route::DaemonToBuilder => Party::Builder,
                };
                let mut text = format!(
                    "A message from {}.\nMessage: {message}\nFrom: {}",
                    who(state, from),
                    party(state, from)
                );
                if let Some(r) = m.message.in_reply_to {
                    text.push_str(&format!("\nIn reply to: {r}"));
                }
                // The task a builder's message opened, or the one it belongs to, so the CEO knows
                // what to report or wait on.
                if m.message.route == Route::BuilderToCeo
                    && let Some(ceo) = state.project().map(|p| p.ceo)
                    && let Some(task) = crate::builder::builder_task_open(state, ceo)
                {
                    text.push_str(&format!("\nTask for the builder: {task}"));
                }
                text.push_str(&format!(
                    "\n{}{}",
                    m.message.body,
                    attachments(state, &m.message.attachments)
                ));
                if m.message.route == Route::BuilderToCeo {
                    text.push_str(&paths_named(state, *message, &m.message.body));
                }
                text
            }
            None => format!("A message that is not in the log.\nMessage: {message}"),
        },
        InboxItem::Report { task } => match state.task(*task) {
            Some(t) => {
                let from = t.state.assignment().map(|a| Party::Agent(a.assignee));
                let report = t.state.report();
                let outcome =
                    report.map_or("no longer in review".to_owned(), |r| match &r.outcome {
                        Outcome::Completed => "completed".to_owned(),
                        Outcome::Failed(f) => format!("failed: {}", failure(f)),
                    });
                let mut text = format!(
                    "A report on {}: {outcome}.\nReport on: {task}",
                    t.task.title
                );
                if let Some(from) = from {
                    text.push_str(&format!("\nFrom: {}", party(state, from)));
                }
                let summary = report.map(|r| r.summary.as_str()).unwrap_or_default();
                text.push_str(&format!("\n{summary}"));
                if let Some(r) = report {
                    text.push_str(&shown(state, &r.shown));
                    if r.outcome == Outcome::Completed {
                        text.push_str(&merge_request(r.change.as_ref()));
                    }
                    text.push_str(&coverage(r));
                }
                let attached_items: Vec<String> = state
                    .task_evidences(*task)
                    .map(|e| format_evidence(state, &e.item))
                    .collect();
                if !attached_items.is_empty() {
                    text.push_str(&format!("\nEvidence items:\n{}", attached_items.join("\n")));
                }
                let rounds = t
                    .thread
                    .iter()
                    .filter(|e| matches!(e.said, Said::Report { .. }))
                    .count();
                if rounds > 1 {
                    text.push_str(&format!(
                        "\nReview requested again: round {rounds}. What is new since your last \
                         review:"
                    ));
                    text.push_str(&since_review(state, reader, t));
                }
                if report.is_some_and(|r| matches!(r.outcome, Outcome::Failed(_))) {
                    text.push_str(
                        "\nSend it back with `review` (`send_back`, clarifying what is needed or \
                         raising `effort`) to have the assignee fix or finish it, or accept the \
                         failure only if the task truly cannot be done.",
                    );
                } else {
                    text.push_str(
                        "\nRead the merge request before you accept, and check the coverage \
                         against the ask yourself. Accept it or send it back with `review`.",
                    );
                }
                text
            }
            None => format!("A report on a task that is not in the log.\nReport on: {task}"),
        },
        InboxItem::Raised { task } => match state.task(*task) {
            Some(t) if matches!(t.state, TaskState::Cancelled(..)) => {
                format!(
                    "A planned task was cancelled: {}\nTask: {task}",
                    t.task.title
                )
            }
            Some(t) => {
                let by = party(state, t.task.raised_by);
                let mut text = format!(
                    "A task was raised for you to hand out: {}\nTask: {task}",
                    t.task.title
                );
                if let Some(p) = t.task.parent {
                    text.push_str(&format!("\nUnder: {p}"));
                }
                text.push_str(&format!(
                    "\nRaised by: {by}\n{}{}\nIt is planned work under yours. Hand it out with \
                     `delegate` when its turn comes, or leave it planned. The chief takes up one \
                     under finished work with `start_task`.",
                    t.task.ask,
                    attachments(state, &t.task.attachments)
                ));
                text
            }
            None => format!("A raised task that is not in the log.\nTask: {task}"),
        },
        InboxItem::Comment { on, comment } => comment_text(state, on, *comment),
        InboxItem::Decision {
            action,
            decision,
            result,
        } => {
            let mut text = format!("Your held action was {decision:?} by the builder.");
            if let Some(result) = result {
                text.push_str(&format!("\n{result}"));
            }
            text.push_str(&format!("\nAction: {action}"));
            text
        }
        InboxItem::Finished { action, result } => {
            format!(
                "A call of yours that the daemon carried out in the background is done.\n{result}\nAction: {action}"
            )
        }
        InboxItem::Job { job, note } => {
            format!("A scheduled job woke you: {note}\nJob: {job}")
        }
        InboxItem::WaitEnded { wait, end } => {
            let what = match end {
                WaitEnd::Expired => "on your inbox ran out: its deadline came with nothing in it",
                WaitEnd::Arrived => "on your inbox is over: something reached it",
            };
            format!("Your wait {what}.\nWait: {wait}")
        }
        InboxItem::NotMerged { task, why } => {
            let t = state.task(*task);
            let title = t.map_or("", |t| t.task.title.as_str());
            let with = t
                .and_then(|t| t.state.assignment())
                .map_or("its assignee".to_owned(), |a| {
                    party(state, Party::Agent(a.assignee))
                });
            format!(
                "The work of a task you accepted did not land on main: {title}\nTask: \
                 {task}\nIt is back with {with} to resolve, who was told why: {why}\nMain \
                 does not have this work. Its next report comes to you: review it then, and do \
                 not report your own task without it."
            )
        }
        InboxItem::NoDriver { agent, why } => format!(
            "{} is waiting for a driver: {why:?}\nAgent: {agent}",
            who(state, Party::Agent(*agent))
        ),
        InboxItem::BudgetReached { lead } => format!(
            "{} reached its budget.\nLead: {lead}",
            who(state, Party::Agent(*lead))
        ),
        InboxItem::Scored { round } => crate::rounds::words(state, *round),
        InboxItem::TeamReverted { change } => {
            let name = |a| who(state, Party::Agent(a));
            let undone = state.team_change(*change).map_or_else(String::new, |c| {
                let steps: Vec<String> = c.change.steps.iter().map(|s| s.words(&name)).collect();
                format!(": it had {}", steps.join(", "))
            });
            format!(
                "The builder reverted the change to the team made at event #{}{undone}. The team \
                 is as it was before it; plan with the team as it is now.",
                change.0
            )
        }
        InboxItem::Unanswered { messages, turns } => {
            let said: Vec<String> = messages
                .iter()
                .filter_map(|m| state.message(*m))
                .map(|m| {
                    format!(
                        "- {} ({})",
                        m.message.body.replace('\n', "\n  "),
                        m.message.id
                    )
                })
                .collect();
            format!(
                "The builder's message has had no answer: your last {turns} turn(s) ended with it \
                 neither answered nor taken up as work, and the builder is still waiting.\n{}\n\
                 Answer it now. A question or a small request is answered in a line with \
                 `message` to the builder. New work is opened: `raise_task` at the top of the \
                 tree with `serves`, take it up with `start_task`, then delegate its parts to \
                 your leads, and tell the builder.",
                said.join("\n")
            )
        }
        InboxItem::Stopped { task } => {
            let (title, assignee) = state
                .task(*task)
                .map(|t| {
                    let who = t
                        .state
                        .assignment()
                        .map(|a| party(state, x100_core::party::Party::Agent(a.assignee)));
                    (t.task.title.clone(), who.unwrap_or_default())
                })
                .unwrap_or_default();
            format!(
                "The builder stopped a task you delegated: {title}\nTask: {task}\nAssignee: \
                 {assignee}\nIts drivers have ended, and the work done so far stays on its \
                 assignee's branch and in its worktree. It stays stopped until the builder starts \
                 it again; you cannot. No report on it comes meanwhile: carry on with your \
                 other work. If the work must go on without it, tell your delegator, or for the \
                 chief, the builder."
            )
        }
        InboxItem::Nudge { task, turns } => format!(
            "Your last {turns} turn(s) ended with your task neither reported nor waited on. If \
             its work is done, `report` it now. If it needs something first, `wait` until it reaches your inbox. \
             Otherwise carry on, and end this turn with one of the two.\nTask: {task}"
        ),
        InboxItem::TurnFailed {
            task,
            failure,
            redoing,
        } => {
            let mut text = format!(
                "Your last turn failed before it ended: {}.\nFailure: {}",
                super::why::failure(failure),
                super::why::kind(failure)
            );
            if let Some(task) = task {
                text.push_str(&format!("\nTask: {task}"));
            }
            if redoing.is_empty() {
                text.push_str("\nIt had been given nothing from your inbox.");
            } else {
                text.push_str(
                    "\nWhat it had been given waits for you again, in this turn or a later one, \
                     so you are redoing it:",
                );
                let a = state.agent(reader);
                for id in redoing {
                    let label = match a.and_then(|a| a.items.get(id)) {
                        Some(InboxItem::TurnFailed { .. }) => {
                            "word that an earlier turn failed".to_owned()
                        }
                        Some(item) => {
                            let text = describe(state, reader, item);
                            let first = text.lines().next().unwrap_or_default();
                            super::cut(first, LABEL).to_owned()
                        }
                        None => "an item since handled".to_owned(),
                    };
                    text.push_str(&format!("\n- {id}: {label}"));
                }
            }
            text.push_str(
                "\nThat turn may have done part of the work before it failed: check your \
                 worktree and what your calls recorded before you redo anything.",
            );
            text
        }
        InboxItem::CouldNotStart {
            agent,
            task,
            failure,
        } => {
            let title = state.task(*task).map_or("", |t| t.task.title.as_str());
            format!(
                "A driver for {} could not start on a task you gave it, so no turn of its began: \
                 {}.\nTask: {task} \"{title}\"\nAgent: {agent}\nFailure: {}\nNothing about the \
                 work failed, and the task stays with it: the daemon tries it again, and after \
                 three failures in a row, again after a while, and the builder is shown it. You \
                 may wait, `comment` on the task with what would help, or tell whoever gave you \
                 the work if it cannot wait.",
                party(state, Party::Agent(*agent)),
                super::why::failure(failure),
                super::why::kind(failure)
            )
        }
        InboxItem::Stuck { at, work } => stuck_text(state, *at, work),
    }
}

/// The watchdog's nudge: each piece of stuck work on a line of its own, most urgent first, with
/// how long it has been stuck and what the reader can do about it.
fn stuck_text(state: &ProjectState, at: Timestamp, work: &[StuckWork]) -> String {
    let task_line = |t: TaskId| {
        state.task(t).map_or_else(
            || t.to_string(),
            |r| {
                format!(
                    "{} {t} \"{}\", {}",
                    x100_core::task::task_code(r.seq + 1),
                    r.task.title,
                    r.priority.name()
                )
            },
        )
    };
    let mut text = String::from(
        "Work under you is stuck. The daemon's watchdog found it, and tells you again only if \
         it stays stuck for a while or something new joins it:",
    );
    for w in work {
        let waited = span(at.since(w.since()));
        let line = match w {
            StuckWork::Review {
                task, failed: true, ..
            } => format!(
                "A report you have not reviewed for {waited}, reported failed: {}. Read it, then \
                 `review` it: send it back with what would unblock it, or discard it.",
                task_line(*task)
            ),
            StuckWork::Review { task, .. } => format!(
                "A report you have not reviewed for {waited}, with nothing under it still going: \
                 {}. `review` it: accept it, send it back or discard it.",
                task_line(*task)
            ),
            StuckWork::Queue { worker, tasks, .. } => {
                let slots = state
                    .slots(*worker)
                    .map_or_else(String::new, |s| format!(" ({})", s.words()));
                let order: Vec<String> = tasks.iter().map(|t| task_line(*t)).collect();
                format!(
                    "{} task{} waiting in the queue of {}{slots} for {waited}, in the order they \
                     start: {}. Its tasks in progress are not finishing. Wait, look at what holds \
                     it, or give a Pending task to another worker with `reassign_task`.\nAgent: \
                     {worker}",
                    tasks.len(),
                    if tasks.len() == 1 { "" } else { "s" },
                    party(state, Party::Agent(*worker)),
                    order.join("; ")
                )
            }
            StuckWork::Driver {
                agent, held: true, ..
            } => format!(
                "{} has been held for {waited} after its drivers kept failing. Its work stays \
                 with it and the daemon tries it again by itself; the builder is shown it. If the \
                 work cannot wait, tell whoever gave it to you.\nAgent: {agent}",
                party(state, Party::Agent(*agent))
            ),
            StuckWork::Open { tasks, .. } => {
                let open: Vec<String> = tasks.iter().map(|t| task_line(*t)).collect();
                format!(
                    "{} task{} Open with nobody assigned, the oldest for {waited}: {}. Triage \
                     them: assign each with `delegate` when its turn comes, or cancel it with \
                     `cancel_task` and a reason.",
                    tasks.len(),
                    if tasks.len() == 1 { "" } else { "s" },
                    open.join("; ")
                )
            }
            StuckWork::Gone {
                task,
                agent,
                retired,
                ..
            } => format!(
                "{} is {} for {waited}, and holds {}, which you review. Its status stays as it \
                 is: give it to another agent with `reassign_task`, or cancel it.\nAgent: {agent}",
                party(state, Party::Agent(*agent)),
                if *retired {
                    "retired"
                } else {
                    "stopped by the builder"
                },
                task_line(*task)
            ),
            StuckWork::Driver { agent, .. } => format!(
                "{} has waited {waited} for a driver, longer than it was expected to: {}. Its \
                 work stays with it and starts by itself once a driver can be found; the builder \
                 is shown it. If the work cannot wait, tell whoever gave it to you.\nAgent: \
                 {agent}",
                party(state, Party::Agent(*agent)),
                driver_wait(state, *agent)
            ),
        };
        text.push_str("\n- ");
        text.push_str(&line);
    }
    text
}

/// What `agent` waits for a driver on, in a few words.
fn driver_wait(state: &ProjectState, agent: AgentId) -> &'static str {
    use x100_core::agent::{AgentState, Waiting};
    use x100_core::driver::DriverWait;
    match state.agent(agent).map(|a| &a.state) {
        Some(AgentState::Waiting(Waiting::ForDriver(why))) => match DriverWait::of(why) {
            DriverWait::Budget => "a budget stops it",
            DriverWait::Queued { .. } => {
                "it is queued for capacity: a usage window, the machine's room or a cap"
            }
            DriverWait::RoundEnd => "the objective's round is over",
            DriverWait::Harness => "a harness it needs is blocked until the builder acts",
            DriverWait::Setting => "nothing it may run on is allowed, or in its effort range",
        },
        _ => "it no longer waits",
    }
}

/// A length of time as an agent reads it: "2h 5m", "45m", or "under a minute".
fn span(d: std::time::Duration) -> String {
    let minutes = d.as_secs() / 60;
    match (minutes / 60, minutes % 60) {
        (0, 0) => "under a minute".into(),
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

/// The longest an item is named in the list of what a failed turn held.
const LABEL: usize = 160;

/// A comment that reached the owner of what it is on, with the thread before it, so the owner
/// can act on it and answer.
fn comment_text(state: &ProjectState, on: &Target, id: CommentId) -> String {
    // Only a file goes away: the builder may remove one before its owner reads the comment.
    let Some(thread) = state.thread(on.clone()) else {
        return format!(
            "A comment on {on}, which has since been removed. There is nothing left to act on or \
             answer.\nComment: {id}"
        );
    };
    let Some(at) = thread
        .iter()
        .position(|e| e.comment().is_some_and(|c| c.id == id))
    else {
        return format!("A comment that is not in the log.\nComment: {id}");
    };
    let Some(c) = thread[at].comment() else {
        return format!("A comment that is not in the log.\nComment: {id}");
    };
    let what = match on {
        Target::Task(t) => state.task(*t).map_or(format!("task {t}"), |r| {
            format!("the task \"{}\"", r.task.title)
        }),
        Target::File(f) => state
            .file(*f)
            .map_or(format!("file {f}"), |r| format!("the file {}", r.file.name)),
        Target::SpecItem { spec, item } => {
            let name = match spec {
                x100_core::spec::SpecKind::Brd => "BRD",
                x100_core::spec::SpecKind::Prd => "PRD",
                x100_core::spec::SpecKind::Add => "ADD",
            };
            match state
                .spec(*spec)
                .and_then(|s| s.spec.find_item_by_key(item))
            {
                Some(found) => match found.section {
                    Some(sec) => format!("the {name} item \"{}\" (under \"{sec}\")", found.text),
                    None => format!("the {name} item \"{}\"", found.text),
                },
                None => format!("the {name} item \"{item}\""),
            }
        }
        Target::Spec(s) => match state.spec_entity(*s) {
            Some(rec) => {
                let doc_title = state
                    .spec_doc(rec.spec.doc)
                    .map(|d| d.doc.title.as_str())
                    .unwrap_or("Spec");
                match &rec.spec.subcategory {
                    Some(sub) => format!(
                        "specification \"{}\" ({doc_title} / {} / {sub})",
                        rec.spec.title, rec.spec.category
                    ),
                    None => format!(
                        "specification \"{}\" ({doc_title} / {})",
                        rec.spec.title, rec.spec.category
                    ),
                }
            }
            None => format!("specification {s}"),
        },
    };
    if let Some(line) = &c.at {
        return line_comment_text(state, on, c, line, &thread[..at]);
    }
    let mut text = format!(
        "A comment from {} on {what}.\nComment: {id}\nOn: {on}\nFrom: {}",
        who(state, c.by),
        party(state, c.by)
    );
    if let Some(r) = c.in_reply_to {
        text.push_str(&format!("\nIn reply to: {r}"));
    }
    text.push_str(&format!("\n{}", c.body));
    if !c.evidence.is_empty() {
        let attached: Vec<String> = c
            .evidence
            .iter()
            .filter_map(|eid| state.evidence(*eid))
            .map(|e| format_evidence(state, &e.item))
            .collect();
        if !attached.is_empty() {
            text.push_str(&format!("\nAttached evidence:\n{}", attached.join("\n")));
        }
    }
    let earlier = thread_lines(state, &thread[..at], THREAD_BEFORE);
    if !earlier.is_empty() {
        text.push_str(&format!("\nEarlier in its thread:\n{earlier}"));
    }
    let finished = matches!(on, Target::Task(t)
        if state.task(*t).is_some_and(|r| r.state.is_finished()));
    let chief = state.project().map(|p| p.ceo);
    text.push_str(if matches!(on, Target::SpecItem { .. } | Target::Spec(_)) {
        "\nReview this comment on the specification. If it changes the requirement, update the \
         spec (with `upsert_spec` or `write_spec` as chief) and update any affected tasks or notify \
         the relevant worker via task comments, then reply in this thread with `comment` and \
         `in_reply_to` if a response is needed."
    } else if finished && state.comment_route(on.clone()) == chief {
        "\nThat work is finished. Reply in its thread with `comment` and `in_reply_to` if a \
         response is needed. If the comment asks for a change, raise it with `raise_task` under \
         that task, take it up with `start_task` and delegate it, and say so in your reply."
    } else if finished {
        "\nThat work is finished. Reply in its thread with `comment` and `in_reply_to` if a \
         response is needed. If the comment asks for a change, raise a follow-up (if you are a \
         manager) or mention your manager on the thread."
    } else {
        "\nAct on it in your work, and reply in its thread with `comment` and `in_reply_to` if a \
         response or clarification is needed (no need to post an acknowledgment-only reply if \
         nothing further is required)."
    });
    text
}

/// A comment on a line of a merge waiting for the builder's review, for the agent that wrote the
/// line: the line and those around it, the comment, and what happens next.
fn line_comment_text(
    state: &ProjectState,
    on: &Target,
    c: &x100_core::comment::Comment,
    line: &x100_core::comment::Line,
    before: &[ThreadEntry],
) -> String {
    let merged = match on {
        Target::Task(t) => state.task(*t).map_or(format!("task {t}"), |r| {
            format!("the task \"{}\"", r.task.title)
        }),
        Target::File(f) => format!("file {f}"),
        Target::SpecItem { .. } | Target::Spec(_) => on.to_string(),
    };
    let into = "the project's main branch";
    let (which, did) = match &line.removed {
        Some(_) => ("the removed line", "removed"),
        None => ("line", "wrote"),
    };
    let mut text = format!(
        "A comment from {} on {which} {} of {}, in the work of {merged}, which waits for the \
         builder's review before it merges into {into}.\nComment: {}\nOn: {on}\nFrom: {}",
        who(state, c.by),
        line.line,
        line.file,
        c.id,
        party(state, c.by)
    );
    if let Some(w) = &line.writer
        && let Some(t) = state.task(w.task)
    {
        text.push_str(&format!(
            "\nThe branches' history says you {did} that line, in your task \"{}\" ({}).",
            t.task.title, w.task
        ));
    }
    text.push_str(&format!("\n{}:\n{}\n{}", line.file, line.around, c.body));
    let earlier = thread_lines(state, before, THREAD_BEFORE);
    if !earlier.is_empty() {
        text.push_str(&format!("\nEarlier in its thread:\n{earlier}"));
    }
    text.push_str(
        "\nAnswer in its thread with `comment` and `in_reply_to`. The merge stays held while the \
         builder reviews it. If the builder sends it back, the task you wrote the line in comes \
         back to you with this comment: make the change then, and your report carries it up the \
         tree.",
    );
    text
}

/// How many entries before a comment its reader is shown.
const THREAD_BEFORE: usize = 6;

/// The last `n` entries of a thread as lines: comments with who wrote them, recordings and
/// reports by name.
pub(crate) fn thread_lines(state: &ProjectState, thread: &[ThreadEntry], n: usize) -> String {
    let skip = thread.len().saturating_sub(n);
    thread[skip..]
        .iter()
        .filter_map(|e| match &e.said {
            Said::Comment(c) => {
                let mut line = format!("- {} ({}): {}", who(state, c.by), c.id, c.body);
                if !c.evidence.is_empty() {
                    let summaries: Vec<String> = c
                        .evidence
                        .iter()
                        .filter_map(|eid| state.evidence(*eid))
                        .map(|ev| evidence_words(state, &ev.item))
                        .collect();
                    if !summaries.is_empty() {
                        line.push_str(&format!(" [Evidence: {}]", summaries.join("; ")));
                    }
                }
                Some(line)
            }
            Said::Evidence { file, .. } => state
                .file(*file)
                .map(|f| format!("- Recording {} ({file})", f.file.name)),
            Said::EvidenceItem { evidence, .. } => state.evidence(*evidence).map(|e| {
                format!(
                    "- Evidence ({evidence}): {}{}",
                    e.item.summary,
                    file_words(state, e.item.file)
                )
            }),
            Said::Report { by, report } => Some(format!(
                "- Report by {}: {}",
                who(state, Party::Agent(*by)),
                report.summary
            )),
            Said::Check(run) => Some(format!(
                "- The check `{}` on its merge: {}",
                run.of.command,
                run.outcome.words()
            )),
            Said::Size(change) => Some(format!(
                "- {} {}",
                match change.by {
                    x100_core::party::Actor::Builder => "The builder".to_owned(),
                    x100_core::party::Actor::Agent(a) => who(state, Party::Agent(a)),
                    x100_core::party::Actor::Daemon => "x100".to_owned(),
                },
                change.words()
            )),
            Said::Remade(r) => Some(format!(
                "- Its approved merge was {}",
                r.words("what it merges into")
            )),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A party as the value of a labelled line: its id first, so a lookup reads the id, or `builder`.
pub(crate) fn party(state: &ProjectState, party: Party) -> String {
    match party {
        Party::Builder => "builder".into(),
        Party::Agent(a) => match state.agent(a) {
            Some(r) => format!("{a} ({})", r.role),
            None => a.to_string(),
        },
    }
}

pub(crate) fn failure(f: &TaskFailure) -> String {
    match f {
        TaskFailure::Assignee { reason } => reason.clone(),
        TaskFailure::DriverFailures(fs) => {
            format!("its drivers failed {} times in a row", fs.len())
        }
        TaskFailure::NoProgress { turns } => {
            format!("{turns} turns in a row ended with it neither reported nor waited on")
        }
    }
}

/// What a report's recordings are, for its reviewer: each file and what it shows, or that pages
/// changed with none, and why.
fn shown(state: &ProjectState, shown: &Shown) -> String {
    match shown {
        Shown::Nothing => String::new(),
        Shown::Recorded(files) => {
            let mut each: Vec<String> = files
                .iter()
                .filter_map(|f| state.file(*f))
                .map(|f| {
                    let what = f.file.evidence.as_ref().map_or(String::new(), |e| {
                        let steps: Vec<String> = e.steps.iter().map(Step::describe).collect();
                        format!(", of {} ({})", e.of, steps.join(", "))
                    });
                    format!("{} ({}{what})", f.file.name, f.file.id)
                })
                .collect();
            // The report names what was there when it was made; the builder may remove a file
            // before its reviewer reads it.
            let gone = files.len() - each.len();
            if gone > 0 {
                each.push(format!("{gone} removed since it was reported"));
            }
            format!("\nEvidence: {}", each.join("; "))
        }
        Shown::Missing { pages, why } => format!(
            "\nNo evidence: it changed {} and has no recording, because: {why}",
            pages.join(", ")
        ),
    }
}

fn format_evidence(state: &ProjectState, item: &x100_core::evidence::EvidenceItem) -> String {
    format!("- {}", evidence_words(state, item))
}

/// A piece of evidence by its summary and id, and the file it holds by name and id, so the reader
/// can pass the file on as its own evidence or attachment.
fn evidence_words(state: &ProjectState, item: &x100_core::evidence::EvidenceItem) -> String {
    format!(
        "{} ({}){}",
        item.summary,
        item.id,
        file_words(state, item.file)
    )
}

fn file_words(state: &ProjectState, file: Option<FileId>) -> String {
    file.map_or(String::new(), |f| {
        format!(" [file: {}]", file_named(state, f))
    })
}

/// A file as `name (fil_…)`, or its id alone when the log has no record of it.
pub(crate) fn file_named(state: &ProjectState, file: FileId) -> String {
    match state.file(file) {
        Some(rec) => format!("{} ({file})", rec.file.name),
        None => file.to_string(),
    }
}

/// A message's or a task's files, one line each with the id first, as in `Task: tsk_… (title)`:
/// the id is what `delegate`, `message` and `comment` take, and a name alone gave the agent
/// nothing to pass on.
pub(crate) fn attachments(state: &ProjectState, files: &[FileId]) -> String {
    files
        .iter()
        .map(|f| match state.file(*f) {
            Some(rec) => format!("\nAttached: {f} ({})", rec.file.name),
            None => format!("\nAttached: {f}"),
        })
        .collect()
}

/// What a builder's message did and did not give the agents: the paths its `@`s granted, and the
/// paths it writes plainly that no grant covers, which the chief may ask for with
/// `request_access` if the work needs them.
fn paths_named(state: &ProjectState, message: x100_core::id::MessageId, body: &str) -> String {
    use x100_core::access::{Access, expand, spotted};
    let mut out = String::new();
    for g in state.granted_by(message) {
        out.push_str(&format!(
            "\nGranted by the @ in this message: {} is at the same path, {}, in every sandbox of \
             the project, yours included.",
            g.grant.path.display(),
            g.grant.access.words()
        ));
    }
    let home = crate::access::home();
    let code = state.project().and_then(|p| p.code_dir.clone());
    let ungranted: Vec<String> = spotted(body)
        .into_iter()
        .filter(|p| {
            let path = expand(p, &home);
            state.granted(&path, Access::Read).is_none()
                && !code.as_ref().is_some_and(|c| path.starts_with(c))
        })
        .collect();
    if !ungranted.is_empty() {
        out.push_str(&format!(
            "\nPaths this message names that no sandbox of the project shows: {}. If the work \
             needs one, ask the builder for it with `request_access`, then `wait`: the \
             decision reaches your inbox.",
            ungranted.join(", ")
        ));
    }
    out
}

/// What others said on `t`'s thread since its last report but one, the round before this: the
/// comments of everyone but `reader`, each once. A woken agent reads only what is new.
fn since_review(state: &ProjectState, reader: AgentId, t: &x100_core::fold::TaskRecord) -> String {
    let reports: Vec<_> = t
        .thread
        .iter()
        .filter(|e| matches!(e.said, Said::Report { .. }))
        .map(|e| e.seq)
        .collect();
    // While changes are requested the round began with the last report; once review is asked
    // again, with the one before it.
    let from = match t.state.review() {
        Some(ReviewState::ChangesRequested(_)) => reports.last().copied(),
        _ => reports.iter().rev().nth(1).copied(),
    };
    let lines: Vec<String> = t
        .thread
        .iter()
        .filter(|e| from.is_none_or(|f| e.seq > f))
        .filter_map(|e| match &e.said {
            Said::Comment(c) if c.by != Party::Agent(reader) => {
                Some(format!("- {}: {}", party(state, c.by), c.body.trim()))
            }
            Said::Check(run) if !run.outcome.passed() => {
                Some(format!("- The check `{}` failed.", run.of.command))
            }
            _ => None,
        })
        .collect();
    if lines.is_empty() {
        return String::new();
    }
    format!("\nNew on its thread:\n{}", lines.join("\n"))
}

/// A report's merge request in a few lines: the commit and what it changes, so its reviewer
/// starts from the work. The whole diff is `read_merge_request`'s.
fn merge_request(change: Option<&x100_core::review::ChangeSummary>) -> String {
    use crate::tools::merge_request::{counts, status};
    let Some(c) = change else {
        return "\nMerge request: none recorded with this report. `read_merge_request` reads its \
                branch as it is."
            .to_owned();
    };
    let short = |id: &x100_core::git::CommitId| id.0.get(..12).unwrap_or(&id.0).to_owned();
    let (commit, base) = (short(&c.commit), short(&c.base));
    let mut out = format!(
        "\nMerge request: {} at {commit}, against main at {base}: {} file{}, +{} -{}.",
        c.branch,
        c.total_files,
        if c.total_files == 1 { "" } else { "s" },
        c.added,
        c.removed
    );
    for f in &c.files {
        out.push_str(&format!(
            "\n  {} {} {}",
            f.path,
            status(f.status),
            counts(f.added, f.removed)
        ));
    }
    let (files, added, removed) = c.left_out();
    if files > 0 {
        out.push_str(&format!(
            "\n  and {files} more file{}, +{added} -{removed}, not listed.",
            if files == 1 { "" } else { "s" }
        ));
    }
    out.push_str(&format!(
        "\nRead it with `read_merge_request`, or in your sandbox with `git diff {base} {commit}`."
    ));
    out
}

/// What the report says each requirement came to, those not met first.
fn coverage(r: &x100_core::task::Report) -> String {
    if r.coverage.is_empty() {
        return if r.outcome == Outcome::Completed {
            "\nCoverage: none given. Hold the work to the ask yourself, and send it back for a \
             coverage of each requirement if you cannot tell it is all there."
                .to_owned()
        } else {
            String::new()
        };
    }
    let unmet = r.coverage.iter().filter(|c| !c.met).count();
    let mut out = match unmet {
        0 => format!("\nCoverage, all {} met:", r.coverage.len()),
        n => format!("\nCoverage, {n} of {} NOT MET:", r.coverage.len()),
    };
    let ordered = r
        .coverage
        .iter()
        .filter(|c| !c.met)
        .chain(r.coverage.iter().filter(|c| c.met));
    for c in ordered {
        let spec = c
            .spec
            .as_deref()
            .map_or(String::new(), |s| format!(" ({s})"));
        let mut shows: Vec<String> = c.evidence.iter().map(ToString::to_string).collect();
        if let Some(ran) = &c.ran {
            shows.push(format!("ran `{}`: {}", ran.command, ran.result));
        }
        let shows = if shows.is_empty() {
            "no evidence".to_owned()
        } else {
            shows.join("; ")
        };
        out.push_str(&format!(
            "\n  {}: {}{spec}. Checked: {}. Shown by: {shows}.",
            if c.met { "met" } else { "NOT MET" },
            c.requirement.trim_end_matches('.'),
            c.how.trim_end_matches('.'),
        ));
    }
    out
}
