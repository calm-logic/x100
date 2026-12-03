//! What waits for the builder across every project: one list both interfaces show, made from the
//! states the client already holds. The events subscription carries every project's log for the
//! sidebar, so the list needs no request of its own and no project opened, and a project's part
//! of it is worked out again only when that project's log moves. A blocked harness belongs to the
//! daemon, not to one project, and is listed once.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use x100_core::control::StopTarget;
use x100_core::event::Seq;
use x100_core::fold::{Act, DaemonState, Key, ProjectState, Stuck, Waiting, WaitingKind};
use x100_core::harness::{Blocked, HarnessKind};
use x100_core::id::ProjectId;
use x100_core::ledger::BudgetReached;
use x100_core::task::TaskFailure;

use crate::wording::{self, Names};
use crate::words;

/// The open question a message from the builder answers, the same in the app's composer, the
/// terminal and the builder's MCP server (proposed, chief, 2026-11-28): sent as a reply, the
/// question it replies to while that is still open; sent with none, the chief's oldest open
/// question, the one on screen as the builder types. Only the chief asks the builder, so every
/// open question is the chief's.
pub fn question_answered(
    p: &ProjectState,
    replying_to: Option<x100_core::id::MessageId>,
) -> Option<&x100_core::fold::MessageRecord> {
    let mut open = p.open_questions();
    match replying_to {
        Some(id) => open.find(|m| m.message.id == id),
        // The fold's list is in the order the chat has them, which a shared moment cannot
        // tie: the first entry is the oldest card.
        None => open.next(),
    }
}

/// One item of the list, and the project it is in: `None` for the daemon's own, a blocked
/// harness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub project: Option<ProjectId>,
    pub waiting: Waiting,
}

impl Item {
    pub fn key(&self) -> (Option<ProjectId>, Key) {
        (self.project, self.waiting.key())
    }
}

/// The list across projects, oldest first, kept per project by the sequence number it was worked
/// out at, so an idle project costs nothing when another one moves.
#[derive(Debug, Default)]
pub struct Across {
    per_project: BTreeMap<ProjectId, (Option<Seq>, Vec<Waiting>)>,
}

impl Across {
    /// Brings the list up to date with `projects` and the daemon's state, and returns it.
    pub fn update(
        &mut self,
        projects: &BTreeMap<ProjectId, ProjectState>,
        daemon: &DaemonState,
    ) -> Vec<Item> {
        self.per_project.retain(|id, _| projects.contains_key(id));
        for (id, state) in projects {
            let fresh = self
                .per_project
                .get(id)
                .is_some_and(|(seq, _)| *seq == state.seq());
            if !fresh {
                self.per_project.insert(*id, (state.seq(), state.waiting()));
            }
        }
        let mut items: Vec<Item> = self
            .per_project
            .iter()
            .flat_map(|(project, (_, list))| {
                list.iter().map(|w| Item {
                    project: Some(*project),
                    waiting: w.clone(),
                })
            })
            .chain(daemon.waiting(projects.values()).into_iter().map(|w| Item {
                project: None,
                waiting: w,
            }))
            .collect();
        items.sort_by_key(|i| (i.waiting.since, i.key()));
        items
    }
}

/// Which items are new since it last looked, for the desktop's notification and the terminal's
/// mark. Items already waiting when it first looks are not new.
#[derive(Debug, Default)]
pub struct Watch {
    seen: Option<BTreeSet<(Option<ProjectId>, Key)>>,
}

impl Watch {
    /// The items in `items` that were not there the last time, none on the first look. An item
    /// that left and comes back is new again.
    pub fn added<'a>(&mut self, items: &'a [Item]) -> Vec<&'a Item> {
        let now: BTreeSet<_> = items.iter().map(Item::key).collect();
        let added = match &self.seen {
            None => Vec::new(),
            Some(seen) => items.iter().filter(|i| !seen.contains(&i.key())).collect(),
        };
        self.seen = Some(now);
        added
    }
}

/// What kind of item it is, as a short label.
pub fn label(w: &Waiting) -> &'static str {
    match &w.kind {
        WaitingKind::Held { .. } => "Held action",
        WaitingKind::Merge { .. } => "Merge to review",
        WaitingKind::Check { .. } => "Check could not run",
        WaitingKind::Question { .. } => "Question",
        WaitingKind::Budget { .. } => "Budget reached",
        WaitingKind::Stuck { .. } => "Stuck",
        WaitingKind::Stopped { .. } => "Stopped",
        WaitingKind::Paused => "Paused",
        WaitingKind::Harness { .. } => "Harness",
        WaitingKind::AfterMerge { .. } => "After-merge command",
    }
}

/// What waits, in one line. `project` is the item's, `None` for the daemon's own.
pub fn title(project: Option<&ProjectState>, daemon: &DaemonState, w: &Waiting) -> String {
    let files = HashMap::new();
    let none = ProjectState::default();
    let n = Names {
        project: project.unwrap_or(&none),
        daemon,
        files: &files,
    };
    let project = n.project;
    match &w.kind {
        WaitingKind::Held { action, agent } => {
            let what = format!("{} wants to {}", n.agent(*agent), n.action(*action));
            // A change to the team waits for a reason of its own, such as a bound it passed or a
            // pause, which the builder needs to decide it.
            match project
                .action(*action)
                .and_then(|a| a.classification.as_ref())
            {
                Some(c) if c.kind == x100_core::action::ActionKind::TeamChange => {
                    format!("{what}: {}", c.why)
                }
                _ => what,
            }
        }
        WaitingKind::Merge { task, .. } => {
            let into = into(project, &n, *task);
            let checked = project
                .merge_of(*task)
                .and_then(|v| v.checked)
                .filter(|r| r.outcome.passed())
                .map_or("", |_| ", and its check passed");
            match crate::review::again(project, *task) {
                Some(why) => format!(
                    "The work on {} waits for your review again to merge {into}: {why}{checked}",
                    n.task(*task)
                ),
                None => format!(
                    "The work on {} waits for your review to merge {into}{checked}",
                    n.task(*task)
                ),
            }
        }
        WaitingKind::Check { task, outcome, .. } => format!(
            "The check on the merge of {} {} {}; nothing is known of the work yet",
            n.task(*task),
            into(project, &n, *task),
            outcome.words()
        ),
        WaitingKind::Question { message } => format!(
            "The chief asks: {}",
            project
                .message(*message)
                .map_or_else(String::new, |m| wording::snippet(&m.message.body))
        ),
        WaitingKind::Budget {
            budget,
            spent,
            limit,
        } => {
            let whose = match budget {
                BudgetReached::Project => "The project".to_owned(),
                BudgetReached::Lead(lead) => n.agent(*lead),
                BudgetReached::Lab => "The lab".to_owned(),
            };
            format!(
                "{whose} has spent {} of its {} budget",
                words::money(*spent),
                words::money(*limit)
            )
        }
        WaitingKind::Stuck { agent, why } => match why {
            Stuck::NoDriver(reasons) => {
                let why: Vec<String> = reasons
                    .iter()
                    .map(|r| wording::incompatible(&n, r))
                    .collect();
                format!("{} waits for a driver: {}", n.agent(*agent), why.join("; "))
            }
            Stuck::GaveUp {
                task,
                failure: TaskFailure::Assignee { reason },
                ..
            } => format!(
                "{} reported {} failed: {}",
                n.agent(*agent),
                n.task(*task),
                wording::snippet(reason)
            ),
            Stuck::GaveUp { task, failure, .. } => {
                format!(
                    "{} gave up {}: {}",
                    n.agent(*agent),
                    n.task(*task),
                    gave_up(failure)
                )
            }
            Stuck::Unanswered { messages } => format!(
                "The chief stopped without answering {} of your messages",
                messages.len()
            ),
            Stuck::WaitedTooLong { why } => {
                let why: Vec<String> = why.iter().map(|r| wording::incompatible(&n, r)).collect();
                format!(
                    "{} has waited too long for a driver: {}. Its work stays with it and starts \
                     by itself once a driver can be found",
                    n.agent(*agent),
                    why.join("; ")
                )
            }
            Stuck::DriversFailed {
                failures,
                task,
                last,
                retry_at,
            } => {
                let on = task.map_or_else(String::new, |t| format!(" on {}", n.task(t)));
                let retry = retry_at.map_or_else(
                    || ".".to_owned(),
                    |at| format!("; it is tried again at {}.", words::moment(at)),
                );
                format!(
                    "{}'s drivers failed {failures} times running{on}, the last with: {}. Its \
                     work stays with it{retry}",
                    n.agent(*agent),
                    exact(last)
                )
            }
            Stuck::NotInitialized => format!(
                "This project was never initialized, so no lead or worker can join its team: \
                 {} has been asked to call `initialize_project`",
                n.agent(*agent)
            ),
        },
        WaitingKind::Stopped { target } => match target {
            StopTarget::Task(t) => format!("You stopped {}", n.task(*t)),
            StopTarget::Agent(a) => format!("You stopped {} and its work", n.agent(*a)),
        },
        WaitingKind::Paused => "You paused this project".to_owned(),
        WaitingKind::Harness { harness, why } => {
            let name = words::harness(daemon, *harness);
            let h = daemon.harness(*harness);
            let on_login = h.is_some_and(|h| h.login.is_some());
            let sign_in = match h.map(|h| &h.kind) {
                Some(HarnessKind::ClaudeCode | HarnessKind::ClaudeCodeTerminal) => {
                    "sign in again with `/login` in Claude Code"
                }
                _ => "sign in again with its program",
            };
            let what = match (why, on_login) {
                (Blocked::KeyRefused, false) => {
                    "the provider still refuses its key after the daemon's tries: replace the \
                     key in Credentials"
                        .to_owned()
                }
                (Blocked::KeyRefused, true) => format!(
                    "the provider still refuses its login after the daemon's tries: {sign_in}"
                ),
                (Blocked::LoginNeeded, _) => format!("it has no login to run on: {sign_in}"),
                (Blocked::ProgramMissing, _) => {
                    "its program could not be started: put it back where it was found".to_owned()
                }
            };
            format!(
                "{name} cannot be used: {what}. The daemon keeps trying it and clears this once \
                 a try works, or stop allowing it in the projects that do"
            )
        }
        WaitingKind::AfterMerge { commit, outcome } => format!(
            "The after-merge command on main at {} {}",
            &commit.0[..commit.0.len().min(10)],
            words::after_merge_outcome(outcome)
        ),
    }
}

/// A driver failure with the daemon's own words whole, on one line: the list is where the builder
/// reads why work stopped.
fn exact(f: &x100_core::driver::Failure) -> String {
    use x100_core::driver::Failure;
    match f {
        Failure::Error { detail, .. }
        | Failure::Unusable { detail, .. }
        | Failure::PromptTooLong { detail } => {
            detail.split_whitespace().collect::<Vec<_>>().join(" ")
        }
        other => wording::failure(other),
    }
}

fn gave_up(failure: &TaskFailure) -> String {
    match failure {
        TaskFailure::Assignee { reason } => reason.clone(),
        TaskFailure::DriverFailures(f) => format!("its drivers failed {} times running", f.len()),
        TaskFailure::NoProgress { turns } => {
            format!("{turns} turns went by without a report or a wait")
        }
    }
}

/// Where the merge of `task` goes, in words: "into main", whoever accepted it.
fn into(_project: &ProjectState, _n: &Names, _task: x100_core::id::TaskId) -> String {
    "into main".to_owned()
}

/// How many lines of a stuck check's output its item shows.
const DETAIL_LINES: usize = 6;

/// What an item shows under its title, if anything: for a held action, what the action changes;
/// for a check that ran past its limit or could not run, the end of what it printed, which is
/// where a long suite stalled.
pub fn detail(project: Option<&ProjectState>, daemon: &DaemonState, w: &Waiting) -> Option<String> {
    match &w.kind {
        WaitingKind::Held { action, .. } => {
            let p = project?;
            let files = HashMap::new();
            let n = Names {
                project: p,
                daemon,
                files: &files,
            };
            let act = p.action(*action)?;
            let lines = wording::request_details(&n, &act.action.request);
            (!lines.is_empty()).then(|| lines.join("\n"))
        }
        WaitingKind::Check { task, .. } => {
            let run = project?.merge_of(*task)?.checked?;
            let lines: Vec<&str> = run.output.lines().collect();
            let end = lines[lines.len().saturating_sub(DETAIL_LINES)..].join("\n");
            (!end.trim().is_empty()).then_some(end)
        }
        _ => None,
    }
}

/// What the builder can do, as the words on its button or key.
pub fn act(a: Act) -> &'static str {
    match a {
        Act::Review => "Review",
        Act::Approve => "Approve",
        Act::Deny => "Deny",
        Act::SendBack => "Send back",
        Act::CheckAgain => "Check again",
        Act::Answer => "Answer",
        Act::RaiseBudget => "Raise the budget",
        Act::LookAtAgent => "Look at the agent",
        Act::StartAgain => "Start again",
        Act::Resume => "Resume",
        Act::RunAfterMerge => "Run it again",
        Act::Cancel => "Cancel",
    }
}

/// Where an item is: its project's name, or for the daemon's own, "Every project".
pub fn place(project: Option<&ProjectState>) -> String {
    match project {
        Some(p) => words::project_name(Some(p)),
        None => "Every project".to_owned(),
    }
}

/// The line a desktop notification shows for a new item.
pub fn notification(
    project: Option<&ProjectState>,
    daemon: &DaemonState,
    item: &Item,
) -> (String, String) {
    (
        format!("{} \u{b7} {}", place(project), label(&item.waiting)),
        title(project, daemon, &item.waiting),
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use x100_core::testing::LogBuilder;
    use x100_core::tool::Recipient;

    use super::question_answered;

    #[test]
    fn a_message_answers_the_question_it_replies_to_or_else_the_chiefs_oldest() {
        let f = x100_core::testing::fernleaf();
        let mut b = LogBuilder::after(f.log.clone());
        let chief = b
            .state()
            .live_drivers()
            .find(|d| d.driver.agent == f.ceo)
            .expect("the chief has a live driver")
            .driver
            .id;
        b.advance(Duration::from_secs(60));
        let mut newer = None;
        b.turn(chief, 1_000, |b| {
            let q = b.message(chief, Recipient::Builder, "And the colour?", None);
            b.wait(chief, f.brief, "Two questions open.", 60);
            newer = Some(q);
        });
        let (older, newer) = (f.budget_question, newer.unwrap());
        let p = b.state();
        let open: Vec<_> = p.open_questions().map(|m| m.message.id).collect();
        assert_eq!(open.len(), 2, "both are open: {open:?}");
        assert!(open.contains(&older) && open.contains(&newer), "{open:?}");

        let answered = |to| question_answered(p, to).map(|m| m.message.id);
        assert_eq!(answered(None), Some(older), "with no reply, the oldest");
        assert_eq!(
            answered(Some(older)),
            Some(older),
            "a reply, the one it replies to"
        );
        assert_eq!(answered(Some(newer)), Some(newer));
        assert_eq!(
            answered(Some(f.question)),
            None,
            "a question answered already is not answered again"
        );
    }
}
