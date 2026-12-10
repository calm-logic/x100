use std::collections::{BTreeMap, BTreeSet, HashMap};

use x100_core::control::StopTarget;
use x100_core::event::Seq;
use x100_core::fold::{Act, DaemonState, Key, ProjectState, Stuck, Waiting, WaitingKind};
use x100_core::harness::{Blocked, HarnessKind};
use x100_core::id::ProjectId;
use x100_core::task::TaskFailure;

use crate::wording::{self, Names};
use crate::words;

pub fn question_answered(
    p: &ProjectState,
    replying_to: Option<x100_core::id::MessageId>,
) -> Option<&x100_core::fold::MessageRecord> {
    let mut open = p.open_questions();
    match replying_to {
        Some(id) => open.find(|m| m.message.id == id),
        None => open.next(),
    }
}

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

#[derive(Debug, Default)]
pub struct Across {
    per_project: BTreeMap<ProjectId, (Option<Seq>, Vec<Waiting>)>,
}

impl Across {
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

#[derive(Debug, Default)]
pub struct Watch {
    seen: Option<BTreeSet<(Option<ProjectId>, Key)>>,
}

impl Watch {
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
            format!("{} wants to {}", n.agent(*agent), n.action(*action))
        }
        WaitingKind::Merge { task, .. } => {
            let into = into(project, &n, *task);
            let checked = project
                .task_merge(*task)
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
            "The project lead asks: {}",
            project
                .message(*message)
                .map_or_else(String::new, |m| wording::snippet(&m.message.body))
        ),
        WaitingKind::Budget { spent, limit } => format!(
            "The project has spent {} of its {} budget",
            words::money(*spent),
            words::money(*limit)
        ),
        WaitingKind::Stuck { agent, why } => match why {
            Stuck::NoRoom(reasons) => {
                let why: Vec<String> = reasons
                    .iter()
                    .map(|r| wording::incompatible(&n, r))
                    .collect();
                format!(
                    "{} waits for a connection: {}",
                    n.agent(*agent),
                    why.join("; ")
                )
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
            Stuck::CannotSee { task, what, .. } => format!(
                "{} cannot see the work it reviews on {}: {}. Fix it and have it look again, or \
                 review the task yourself",
                n.agent(*agent),
                n.task(*task),
                wording::snippet(what)
            ),
            Stuck::Unanswered { messages } => format!(
                "The project lead stopped without answering {} of your messages",
                messages.len()
            ),
            Stuck::WaitedTooLong { why } => {
                let why: Vec<String> = why.iter().map(|r| wording::incompatible(&n, r)).collect();
                format!(
                    "{} has waited too long for a connection: {}. Its work stays with it and starts \
                     by itself once a connection can be found",
                    n.agent(*agent),
                    why.join("; ")
                )
            }
            Stuck::ConnectionsFailed {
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
                    "{}'s connections failed {failures} times running{on}, the last with: {}. Its \
                     work stays with it{retry}",
                    n.agent(*agent),
                    exact(last)
                )
            }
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
                (Blocked::PaymentRefused, _) => {
                    let login = h
                        .and_then(|h| h.login.as_ref())
                        .map_or_else(String::new, |l| format!(" at {}", l.0));
                    format!(
                        "its login{login} was refused for payment (402 Payment Required, or out \
                         of credit), so every agent passes it over: add credit to the account, \
                         or {sign_in} on an account that has credit"
                    )
                }
                (Blocked::LoginNeeded, _) => format!("it has no login to run on: {sign_in}"),
                (Blocked::ProgramMissing, _) => {
                    "its program could not be started: put it back where it was found".to_owned()
                }
            };
            let tries = match why {
                Blocked::PaymentRefused => format!(
                    "tries it again every {}",
                    words::duration(x100_core::harness::PAYMENT_REFUSED_WAIT)
                ),
                _ => "keeps trying it".to_owned(),
            };
            format!(
                "{name} cannot be used: {what}. The daemon {tries} and clears this once a try \
                 works, or stop allowing it in the projects that do"
            )
        }
        WaitingKind::AfterMerge { commit, outcome } => format!(
            "The after-merge command on main at {} {}",
            &commit.0[..commit.0.len().min(10)],
            words::after_merge_outcome(outcome)
        ),
    }
}

fn exact(f: &x100_core::run::Failure) -> String {
    use x100_core::run::Failure;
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
        TaskFailure::ConnectionFailures(f) => {
            format!("its connections failed {} times running", f.len())
        }
        TaskFailure::NoProgress { turns } => {
            format!("{turns} turns went by without a report or a wait")
        }
    }
}

fn into(_project: &ProjectState, _n: &Names, _task: x100_core::id::TaskId) -> String {
    "into main".to_owned()
}

const DETAIL_LINES: usize = 6;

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
            let project = project?;
            let run = project.task_merge(*task)?.checked?;
            let lines: Vec<&str> = run.output.lines().collect();
            let end = lines[lines.len().saturating_sub(DETAIL_LINES)..].join("\n");
            (!end.trim().is_empty()).then_some(end)
        }
        _ => None,
    }
}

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
        Act::LookAgain => "Look again",
    }
}

pub fn place(project: Option<&ProjectState>) -> String {
    match project {
        Some(p) => words::project_name(Some(p)),
        None => "Every project".to_owned(),
    }
}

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

    use super::question_answered;

    #[test]
    fn a_message_answers_the_question_it_replies_to_or_else_the_leads_oldest() {
        let f = x100_core::testing::fernleaf();
        let mut b = LogBuilder::after(f.log.clone());
        let project_lead = b
            .state()
            .live_leases()
            .find(|d| d.run.agent == f.lead)
            .expect("the project lead has a live connection")
            .lease;
        b.advance(Duration::from_secs(60));
        let mut newer = None;
        b.turn(project_lead, 1_000, |b| {
            let q = b.post_lead(project_lead, "And the colour?", None);
            b.wait(project_lead, f.brief, "Two questions open.", 60);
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
