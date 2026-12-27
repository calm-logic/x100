use std::collections::{BTreeMap, BTreeSet, HashMap};

use x100_core::control::StopTarget;
use x100_core::event::Seq;
use x100_core::fold::{Act, DaemonState, Key, ProjectState, Stuck, Waiting, WaitingKind};
use x100_core::harness::{Blocked, HarnessKind};
use x100_core::id::ProjectId;
use x100_core::need::{How, Settled};
use x100_core::party::Actor;
use x100_core::task::TaskFailure;

mod press;

pub use press::{Go, go, press};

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

pub fn open(project: &ProjectState, daemon: &DaemonState) -> Vec<Waiting> {
    let mut open = project.waiting();
    open.extend(daemon.waiting([project]));
    Waiting::sort_oldest_first(&mut open, |w| ((), w));
    open
}

pub async fn inbox(
    client: &crate::Client,
) -> Result<Vec<(ProjectId, Waiting)>, crate::ClientError> {
    let projects: Vec<ProjectId> = client.with_state(|s| s.projects.keys().copied().collect());
    let mut open = Vec::new();
    for project in projects {
        let stored = client.request(x100_proto::OpenNeeds { project }).await?;
        open.extend(stored.needs.into_iter().filter_map(|row| match row.body {
            x100_core::thread::ItemBody::Need { need } => Some((project, need.waiting)),
            _ => None,
        }));
        let dock = client.with_state(|s| s.projects.get(&project).map(ProjectState::waiting));
        open.extend(
            dock.into_iter()
                .flatten()
                .filter(|w| !x100_core::need::is_card(&w.kind))
                .map(|w| (project, w)),
        );
    }
    Waiting::sort_oldest_first(&mut open, |(p, w)| (*p, w));
    Ok(open)
}

#[derive(Debug, Default)]
pub struct Open {
    per_project: BTreeMap<ProjectId, (Option<Seq>, Vec<Waiting>)>,
    counts: BTreeMap<ProjectId, usize>,
    seen: Option<BTreeSet<NoticeKey>>,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum NoticeKey {
    Project(ProjectId, Key),
    Harness(ProjectId, Seq),
}

impl Open {
    pub fn update(
        &mut self,
        projects: &BTreeMap<ProjectId, ProjectState>,
        daemon: &DaemonState,
    ) -> Vec<(ProjectId, Waiting)> {
        self.update_visible(projects, daemon, |_, _| true).0
    }

    pub fn invalidate(&mut self) {
        self.per_project.clear();
    }

    pub fn update_visible(
        &mut self,
        projects: &BTreeMap<ProjectId, ProjectState>,
        daemon: &DaemonState,
        visible: impl Fn(ProjectId, &WaitingKind) -> bool,
    ) -> (Vec<(ProjectId, Waiting)>, bool) {
        self.per_project.retain(|id, _| projects.contains_key(id));
        let mut counts = BTreeMap::new();
        let mut now = Vec::new();
        for (id, state) in projects {
            let fresh = self
                .per_project
                .get(id)
                .is_some_and(|(seq, _)| *seq == state.seq());
            if !fresh {
                self.per_project.insert(*id, (state.seq(), state.waiting()));
            }
            let own = &self.per_project[id].1;
            let daemon_wide = daemon.waiting([state]);
            let start = now.len();
            now.extend(
                own.iter()
                    .chain(&daemon_wide)
                    .filter(|w| visible(*id, &w.kind))
                    .map(|w| (*id, w.clone())),
            );
            counts.insert(*id, now.len() - start);
        }
        let key = |p, w: &Waiting| match w.kind.harness_occurrence() {
            Some(seq) => NoticeKey::Harness(p, seq),
            None => NoticeKey::Project(p, w.key()),
        };
        let mut keys: BTreeSet<_> = now.iter().map(|(p, w)| key(*p, w)).collect();
        let added = match &self.seen {
            None => Vec::new(),
            Some(seen) => now
                .into_iter()
                .filter(|(p, w)| !seen.contains(&key(*p, w)))
                .collect(),
        };
        if let Some(seen) = self.seen.take() {
            let active: BTreeSet<_> = daemon.blocked().map(|(_, b)| b.occurrence).collect();
            keys.extend(seen.into_iter().filter(|key| match key {
                NoticeKey::Harness(p, seq) => projects.contains_key(p) && active.contains(seq),
                NoticeKey::Project(..) => false,
            }));
        }
        self.seen = Some(keys);
        let changed = self.counts != counts;
        self.counts = counts;
        (added, changed)
    }

    pub fn count(&self, project: ProjectId) -> usize {
        self.counts.get(&project).copied().unwrap_or(0)
    }
}

pub fn label(w: &Waiting) -> &'static str {
    match &w.kind {
        WaitingKind::Held { .. } => "Held action",
        WaitingKind::Merge { .. } => "Merge to review",
        WaitingKind::Check { .. } => "Check could not run",
        WaitingKind::Question { .. } => "Question",
        WaitingKind::Budget { .. } => "Usage limit reached",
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
            let checked = crate::review::check_passed(project, *task);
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
        WaitingKind::Budget { .. } => {
            "New work waits until you raise the project's usage limit".into()
        }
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
                "{} could not finish {}. {}",
                n.agent(*agent),
                n.task(*task),
                reason.trim()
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
                "{} cannot see the work it reviews on {}: {}. {}Fix it and have it look again, or \
                 review the task yourself",
                n.agent(*agent),
                n.task(*task),
                wording::snippet(what),
                match project.reviewed_by_x100(*task) {
                    Some(_) => "The work is delivered, and only its review waits. ",
                    None => "",
                }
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
        WaitingKind::Harness { harness, why, .. } => {
            let name = words::harness(daemon, *harness);
            let h = daemon.harness(*harness);
            let login = h.and_then(|h| h.login.as_ref());
            let on_token = h.is_some_and(x100_core::harness::Harness::is_on_token);
            let sign_in = match h.map(|h| &h.kind) {
                _ if on_token => {
                    "run `claude setup-token` in a terminal and replace the token in Credentials"
                }
                Some(HarnessKind::ClaudeCode | HarnessKind::ClaudeCodeTerminal) => {
                    "sign in again with `/login` in Claude Code"
                }
                _ => "sign in again with its program",
            };
            let what = match (why, login.is_some()) {
                (Blocked::KeyRefused, _) if on_token => format!(
                    "the provider still refuses its token after the daemon's tries: {sign_in}"
                ),
                (Blocked::KeyRefused, false) => {
                    "the provider still refuses its key after the daemon's tries: replace the \
                     key in Credentials"
                        .to_owned()
                }
                (Blocked::KeyRefused, true) => format!(
                    "the provider still refuses its login after the daemon's tries: {sign_in}"
                ),
                (Blocked::PaymentRefused, _) => {
                    let (account, action) = match login {
                        Some(login) => (
                            format!("the login at {}", login.0),
                            format!("Add credit or {sign_in} on an account with credit."),
                        ),
                        None if on_token => (
                            "the account of its token".into(),
                            format!("Add credit, or {sign_in}, made on an account with credit."),
                        ),
                        None => (
                            "the provider account".into(),
                            "Add credit or replace its key in Credentials.".into(),
                        ),
                    };
                    let interval = words::duration(x100_core::harness::PAYMENT_REFUSED_WAIT);
                    return format!(
                        "{name}: {account} was refused for payment (out of credit or HTTP 402). \
                         {action} The daemon tries it again every {interval}. Agents can use other \
                         working connections if the project allows any."
                    );
                }
                (Blocked::LoginNeeded, _) => format!("it has no login to run on: {sign_in}"),
                (Blocked::ProgramMissing, _) => {
                    "its program could not be started: put it back where it was found".to_owned()
                }
            };
            format!(
                "{name} cannot be used: {what}. The daemon keeps trying it and clears this once a try \
                 works, or stop allowing it in the projects that do"
            )
        }
        WaitingKind::AfterMerge { commit, outcome } => format!(
            "The after-merge command on main at {} {}",
            words::short_commit(commit),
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
        Act::RaiseBudget => "Allow as much again",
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

pub fn notification(project: &ProjectState, daemon: &DaemonState, w: &Waiting) -> (String, String) {
    (
        format!("{} \u{b7} {}", place(Some(project)), label(w)),
        title(Some(project), daemon, w),
    )
}

pub fn settled(project: &ProjectState, daemon: &DaemonState, s: &Settled) -> String {
    let how = match s.how {
        How::Approved => "Approved",
        How::Cancelled => "Cancelled",
        How::SentBack => "Sent back",
        How::CheckedAgain => "Checked again",
        How::LookedAgain => "Looked at again",
        How::StartedAgain => "Started again",
        How::Resumed => "Resumed",
        How::RanAgain => "Run again",
        How::BudgetRaised => "Usage limit raised",
        How::Answered => "Answered",
        How::Cleared => "Cleared",
    };
    let files = HashMap::new();
    let n = Names {
        project,
        daemon,
        files: &files,
    };
    let by = match s.by {
        Actor::Builder => "you".to_owned(),
        Actor::Agent(a) => n.agent(a),
        Actor::Daemon => "x100".to_owned(),
    };
    let when = words::when(s.at, words::now(), &words::local_zone());
    format!("{how} by {by} · {when}")
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use x100_core::testing::LogBuilder;

    use super::question_answered;

    #[test]
    fn a_refused_token_says_how_to_make_a_new_one_and_a_refused_login_to_sign_in() {
        use x100_core::event::{DaemonEvent, Envelope, Seq};
        use x100_core::fold::{DaemonState, Waiting, WaitingKind};
        use x100_core::harness::{Blocked, Harness, HarnessKind, Login};
        use x100_core::id::CredentialRef;
        use x100_core::party::Actor;
        use x100_core::testing::{CLAUDE, daemon_log};
        use x100_core::time::Timestamp;

        let start = Timestamp::from_millis(0);
        let mut daemon = DaemonState::fold(&daemon_log(start)).unwrap();
        let mut said = |login: Option<&str>, credential, why| {
            let on = Harness {
                kind: HarnessKind::ClaudeCodeTerminal,
                login: login.map(|dir| Login(dir.into())),
                credential,
                ..daemon.harness(CLAUDE).unwrap().clone()
            };
            let changed = Envelope {
                seq: Seq(daemon.seq().unwrap().0 + 1),
                at: Timestamp::from_millis(9_000_000),
                by: Actor::Daemon,
                event: DaemonEvent::HarnessUpdated(on),
            };
            daemon.apply(&changed).unwrap();
            let kind = WaitingKind::Harness {
                harness: CLAUDE,
                why,
                occurrence: changed.seq,
            };
            let since = changed.at;
            super::title(None, &daemon, &Waiting { kind, since })
        };
        let token = Some(CredentialRef::from_u128(1));
        for why in [
            Blocked::KeyRefused,
            Blocked::PaymentRefused,
            Blocked::LoginNeeded,
        ] {
            let on_login = said(Some("/home/builder/.claude"), None, why);
            assert!(
                on_login.contains("sign in again with `/login`"),
                "{on_login}"
            );
            let on_token = said(None, token, why);
            assert!(on_token.contains("run `claude setup-token`"), "{on_token}");
            assert!(!on_token.contains("/login"), "{on_token}");
        }
    }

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
            let q = b.lead_asks(project_lead, "And the colour?", ["Green", "Blue"]);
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
