//! An accepted task's landing on main, from the accept to the commit that lands it (R7): the
//! squash merge of the task's merge request. Every accepted task lands its own branch on main as
//! one commit, "T-<n>: <title>", its report's summary and "Closes T-<n>"; there is no branch in
//! between. The squash is made ready off to the side, so the commit it would land exists before
//! anything moves; the project's check command runs on that commit's files when it gates the
//! landing; the landing guard ([`crate::guard`]) and the gate then hold it for the builder's
//! review or let it through, by the project's setting of which merges wait; and it lands by
//! moving main to exactly that commit, one landing at a time. The builder's approval is of the
//! candidate they were shown: one made again on a target that moved lands on it only when it
//! carries the same change, and is held for review again when it does not.
//!
//! Every step is read from the log and git, so [`advance`] carries a merge on from wherever it
//! stands: after the accept, after a check, after the builder's Approve, when a project is
//! attached after a daemon was killed, and when a paused project resumes. Each step is idempotent:
//! a merge that landed before its record was written is found landed and recorded once, and a
//! check whose result was not recorded runs again.

use std::path::PathBuf;

use x100_core::action::{Action, ActionEvent, ActionState, Decision, Request};
use x100_core::event::ProjectEvent;
use x100_core::file::{ContentHash, FileRef};
use x100_core::fold::{MergeStage, ProjectState};
use x100_core::git::CommitId;
use x100_core::id::{ActionId, FileId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::party::{Actor, Party};
use x100_core::review::{
    Approval, Carries, CheckCommand, CheckOutcome, CheckRun, Remade, TOLD_LINES, tail,
};
use x100_core::task::{ChangesBy, TaskEvent};
use x100_core::time::Clock;
use x100_store::Git;
use x100_store::git::{Landed, Prepared};

use crate::branches;
use crate::ctx::{Events, ProjectCtx, Writer, git_of};
use crate::gate;
use crate::ids::new_id;
use crate::settle::deliver;
use crate::tools::{self, MergePlan};

/// A check to run outside the project's lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CheckJob {
    pub task: TaskId,
    /// The merge made ready, whose files it runs on.
    pub commit: CommitId,
    pub tree: String,
    pub command: CheckCommand,
}

/// What a merge waits on once [`advance`] has done what it could.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Next {
    /// Nothing for the daemon to do now: it landed or went back, it waits for the builder, the
    /// project is paused, or the task is not being merged.
    Rest,
    /// Its check is to run.
    Check(CheckJob),
}

/// How the agent whose accept caused the merge hears what came of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tell {
    /// In the reply to the tool call that accepted it, which is still being answered.
    InReply,
    /// In its inbox, since it carried on after the accept.
    Inbox,
}

/// Where scratch worktrees for making `task`'s merge ready go: under the project's store, which no
/// agent's sandbox shows.
pub(crate) fn scratch(ctx: &ProjectCtx, task: TaskId) -> PathBuf {
    ctx.store.dir.join(SCRATCH).join(crate::eval::short(task))
}

/// Where in a project's store merges are made, each in a worktree of its own.
pub(crate) const SCRATCH: &str = "merges";

/// Carries `task`'s merge on as far as it goes without waiting, appending each step as it is
/// made. Returns the events appended and what it waits on.
pub(crate) fn advance(ctx: &ProjectCtx, w: &Writer, task: TaskId, tell: Tell) -> (Events, Next) {
    let mut appended = Events::new();
    // Each pass makes one step; a target that keeps moving under it is met again next time.
    for _ in 0..6 {
        let step = step(ctx, w, task, tell);
        let (events, next) = match step {
            Step::Rest => return (appended, Next::Rest),
            Step::Check(job) => return (appended, Next::Check(job)),
            Step::Append(events) => (events, None),
            Step::Last(events) => (events, Some(Next::Rest)),
        };
        if let Err(e) = w.append(events.clone()) {
            eprintln!("x100: task {task}'s merge could not be recorded: {e}");
            return (appended, Next::Rest);
        }
        appended.extend(events);
        if let Some(next) = next {
            return (appended, next);
        }
    }
    (appended, Next::Rest)
}

enum Step {
    Rest,
    Check(CheckJob),
    /// Append these and look again.
    Append(Events),
    /// Append these and stop.
    Last(Events),
}

/// The next step of `task`'s merge on the state as it is now.
fn step(ctx: &ProjectCtx, w: &Writer, task: TaskId, tell: Tell) -> Step {
    let clock = w.clock();
    let found = w.read(|s| {
        let view = s.merge_of(task)?;
        Some((
            view.stage(),
            view.candidate.cloned(),
            view.check.cloned(),
            view.action.map(|a| a.action.clone()),
            MergePlan::of(s, task)?,
            s.is_paused(),
            view.approved.map(|a| a.approval.clone()),
        ))
    });
    let Some((stage, candidate, check, action, plan, paused, approved)) = found else {
        return Step::Rest;
    };
    // A merge is not started in a pause: it is carried on when the project resumes.
    if paused {
        return Step::Rest;
    }
    let Some(git) = w.read(git_of) else {
        return Step::Last(w.read(|s| {
            back(
                s,
                clock,
                &plan,
                action.as_ref(),
                "the project has no code directory to merge into".into(),
                tell,
                ChangesBy::Conflict,
            )
        }));
    };
    let fresh = |c: &CommitId| -> Result<bool, String> {
        let base = git
            .first_parent(c)
            .map_err(|e| format!("could not read the merge made ready: {e}"))?;
        Ok(base == Some(branches::main_head(&git)?))
    };
    match stage {
        MergeStage::Held | MergeStage::CheckStuck => Step::Rest,
        MergeStage::Preparing => prepare(ctx, w, &git, &plan, action.as_ref(), tell),
        MergeStage::Remade => {
            let (Some(commit), Some(action)) = (candidate, action) else {
                return Step::Rest;
            };
            match remade(&git, task, commit, approved.as_ref()) {
                Ok(r) if r.carries == Carries::Same => {
                    Step::Append(vec![(Actor::Daemon, ProjectEvent::MergeRemade(r))])
                }
                // The approval is spent with its action; the merge is ruled anew, and held as the
                // first candidate was.
                Ok(r) => {
                    let why = match r.carries {
                        Carries::Unrecorded => {
                            "the approval did not record which change it was of, so the merge made \
                             again waits for review again"
                        }
                        _ => {
                            "the target moved since the review, and the merge made again on it \
                             carries another change, so it waits for review again"
                        }
                    };
                    Step::Append(vec![
                        (Actor::Daemon, ProjectEvent::MergeRemade(r)),
                        gate::finished(action.id, Some(why.into())),
                    ])
                }
                Err(why) => Step::Last(w.read(|s| {
                    back(
                        s,
                        clock,
                        &plan,
                        Some(&action),
                        why,
                        tell,
                        ChangesBy::Conflict,
                    )
                })),
            }
        }
        MergeStage::Checking => {
            let (Some(commit), Some(command)) = (candidate, check) else {
                return Step::Rest;
            };
            match fresh(&commit) {
                Ok(true) => {}
                Ok(false) => return prepare(ctx, w, &git, &plan, action.as_ref(), tell),
                Err(why) => {
                    return Step::Last(w.read(|s| {
                        back(
                            s,
                            clock,
                            &plan,
                            action.as_ref(),
                            why,
                            tell,
                            ChangesBy::Conflict,
                        )
                    }));
                }
            }
            let tree = match git.tree_of(&commit) {
                Ok(t) => t,
                Err(e) => {
                    let why = format!("could not read the merge made ready: {e}");
                    return Step::Last(w.read(|s| {
                        back(
                            s,
                            clock,
                            &plan,
                            action.as_ref(),
                            why,
                            tell,
                            ChangesBy::Conflict,
                        )
                    }));
                }
            };
            // The same files passed before, under the same command: the pass counts again.
            let earlier = w.read(|s| s.check_passed(&command, &tree).cloned());
            if let Some(earlier) = earlier {
                let run = CheckRun {
                    task,
                    commit: commit.clone(),
                    reused: Some(earlier.commit.clone()),
                    took: std::time::Duration::ZERO,
                    ..earlier
                };
                return Step::Append(vec![(Actor::Daemon, ProjectEvent::Checked(Box::new(run)))]);
            }
            Step::Check(CheckJob {
                task,
                commit,
                tree,
                command,
            })
        }
        MergeStage::Ruling => {
            let Some(commit) = candidate else {
                return Step::Rest;
            };
            match fresh(&commit) {
                Ok(true) => {}
                Ok(false) => return prepare(ctx, w, &git, &plan, None, tell),
                Err(why) => {
                    return Step::Last(
                        w.read(|s| back(s, clock, &plan, None, why, tell, ChangesBy::Conflict)),
                    );
                }
            }
            let merge = Action {
                id: new_id(clock, ActionId::new),
                agent: plan.by,
                request: Request::Merge { task },
            };
            let ruling = w.read(|s| gate::rule(s, &merge));
            let ruling = match guarded(&git, w, task, &commit, ruling) {
                Ok(r) => r,
                Err(why) => {
                    return Step::Last(
                        w.read(|s| back(s, clock, &plan, None, why, tell, ChangesBy::Conflict)),
                    );
                }
            };
            Step::Append(gate::proposed(&merge, &ruling))
        }
        MergeStage::Landing => {
            let (Some(commit), Some(action)) = (candidate, action) else {
                return Step::Rest;
            };
            let base = match git.first_parent(&commit) {
                Ok(Some(base)) => base,
                Ok(None) | Err(_) => {
                    return prepare(ctx, w, &git, &plan, Some(&action), tell);
                }
            };
            match branches::land(&git, &commit, &base) {
                Ok(Landed::Landed | Landed::Already) => {
                    // Its own worktree only once it holds no other task; its worktree for the
                    // task holds nothing else.
                    let (idle, own) = w.read(|s| {
                        let own = !git.task_worktree_path(plan.from, plan.task).exists();
                        let idle = s.agent(plan.from).is_some_and(|a| {
                            a.processes.is_empty()
                                && (!own || a.open_tasks.iter().all(|t| *t == plan.task))
                        });
                        (idle, own)
                    });
                    let task = (!own).then_some(plan.task);
                    if idle && let Err(e) = branches::drop_build_output(&git, plan.from, task) {
                        eprintln!("x100: {e}");
                    }
                    let mut events =
                        w.read(|s| tools::merged(s, clock, &plan, action.id, Ok(commit)));
                    events.extend(told_held(w, &action, "It landed on main.", tell));
                    Step::Last(events)
                }
                // Made again on the target as it is now; its check runs again on the new files.
                Ok(Landed::Moved { .. }) => prepare(ctx, w, &git, &plan, Some(&action), tell),
                Err(why) => Step::Last(w.read(|s| {
                    back(
                        s,
                        clock,
                        &plan,
                        Some(&action),
                        why,
                        tell,
                        ChangesBy::Conflict,
                    )
                })),
            }
        }
    }
}

/// The approved merge of `task`, made again as `commit`, against the approval: whether it carries
/// the change the builder approved, and how far the target moved since the review.
fn remade(
    git: &Git,
    task: TaskId,
    commit: CommitId,
    approved: Option<&Approval>,
) -> Result<Remade, String> {
    let unread = |e| format!("could not read the merge made ready: {e}");
    let base = git
        .first_parent(&commit)
        .map_err(unread)?
        .ok_or_else(|| "the merge made ready has no parent".to_owned())?;
    let Some(approved) = approved else {
        return Ok(Remade {
            task,
            commit,
            moved: None,
            carries: Carries::Unrecorded,
        });
    };
    let change = git.change_id(&base, &commit).map_err(unread)?;
    Ok(Remade {
        task,
        moved: git.moved(&approved.onto, &base).ok(),
        carries: if change == approved.change {
            Carries::Same
        } else {
            Carries::Different
        },
        commit,
    })
}

/// What the builder's approval of task `task`'s held merge is of: the candidate made ready now,
/// which a held merge never leaves, so it is the one the builder was shown. `None` for a merge an
/// earlier build held, which was never made ready: its approval speaks for no candidate, and the
/// one made next is held for review again.
pub(crate) fn approval(state: &ProjectState, task: TaskId) -> Result<Option<Approval>, String> {
    let Some(commit) = state.merge_of(task).and_then(|v| v.candidate.cloned()) else {
        return Ok(None);
    };
    let git = git_of(state).ok_or("the project has no code directory")?;
    let unread = |e| format!("the change approved could not be read: {e}");
    let onto = git
        .first_parent(&commit)
        .map_err(unread)?
        .ok_or("the merge made ready has no parent")?;
    let change = git.change_id(&onto, &commit).map_err(unread)?;
    Ok(Some(Approval {
        commit,
        onto,
        change,
    }))
}

/// Whether `job` is still worth running: its merge is the one made ready now, on its target as
/// the target is now.
pub(crate) fn current(ctx: &ProjectCtx, job: &CheckJob) -> bool {
    let w = ctx.writer();
    let Some((true, Some(git))) = w.read(|s| {
        let still = s
            .merge_of(job.task)
            .is_some_and(|v| v.candidate == Some(&job.commit));
        Some((still, git_of(s)))
    }) else {
        return false;
    };
    let head = branches::main_head(&git).ok();
    matches!(git.first_parent(&job.commit), Ok(base) if base.is_some() && base == head)
}

/// Makes the merge ready on the target as it is now.
fn prepare(
    ctx: &ProjectCtx,
    w: &Writer,
    git: &Git,
    plan: &MergePlan,
    action: Option<&Action>,
    tell: Tell,
) -> Step {
    let clock = w.clock();
    let message = w.read(|s| landing_message(s, plan));
    let made = branches::prepare(
        git,
        plan.from,
        plan.task,
        &message,
        &scratch(ctx, plan.task),
    );
    match made {
        Ok(Prepared::Ready { commit, .. }) => Step::Append(vec![(
            Actor::Daemon,
            ProjectEvent::MergePrepared {
                task: plan.task,
                commit,
            },
        )]),
        // Nothing to land: main has the work already, as for a parent whose children landed. The
        // gate rules on it for the record, and the review setting holds nothing, as there is
        // nothing to review.
        Ok(Prepared::UpToDate { head }) => {
            let merge = match action {
                Some(a) => a.clone(),
                None => {
                    let merge = Action {
                        id: new_id(clock, ActionId::new),
                        agent: plan.by,
                        request: Request::Merge { task: plan.task },
                    };
                    let ruling = match w.read(|s| gate::rule(s, &merge)) {
                        x100_gate::Ruling::Hold(mut rated) => {
                            rated.why =
                                format!("{} Nothing lands: main has this work already.", rated.why);
                            x100_gate::Ruling::Allow(rated)
                        }
                        allowed => allowed,
                    };
                    let held = ruling.is_held();
                    if let Err(e) = w.append(gate::proposed(&merge, &ruling)) {
                        eprintln!(
                            "x100: task {}'s merge could not be recorded: {e}",
                            plan.task
                        );
                        return Step::Rest;
                    }
                    if held {
                        return Step::Rest;
                    }
                    merge
                }
            };
            let mut events = w.read(|s| tools::merged(s, clock, plan, merge.id, Ok(head)));
            if action.is_some() {
                events.extend(told_held(
                    w,
                    &merge,
                    "There was nothing to land: main has it all.",
                    tell,
                ));
            }
            Step::Last(events)
        }
        // A merge that was ready before and conflicts now was overtaken by main: it needs a
        // rebase. One that never was conflicts with main as the branch stands.
        Ok(Prepared::Conflict { detail, .. }) => Step::Last(w.read(|s| {
            let ready_before = s.task(plan.task).is_some_and(|t| t.candidate.is_some());
            let by = if ready_before {
                ChangesBy::Rebase
            } else {
                ChangesBy::Conflict
            };
            back(s, clock, plan, action, detail, tell, by)
        })),
        Err(why) => {
            Step::Last(w.read(|s| back(s, clock, plan, action, why, tell, ChangesBy::Conflict)))
        }
    }
}

/// The merge failed for `why`: changes are requested of the task's assignee, for `by`, its merge
/// action fails, and whoever it was told to hears of it.
fn back(
    state: &ProjectState,
    clock: &dyn Clock,
    plan: &MergePlan,
    action: Option<&Action>,
    why: String,
    tell: Tell,
    by: ChangesBy,
) -> Events {
    let Some(action) = action else {
        let assignee = state
            .task(plan.task)
            .and_then(|t| t.state.assignment())
            .map_or(plan.from, |a| a.assignee);
        let mut events = vec![
            (
                Actor::Daemon,
                ProjectEvent::Task {
                    task: plan.task,
                    event: TaskEvent::MergeFailed {
                        conflict: why.clone(),
                        by,
                    },
                },
            ),
            deliver(clock, assignee, InboxItem::Task { task: plan.task }),
        ];
        // No action stands for the merge yet, as while its check runs: the agent that accepted
        // it is told here, since its branch now lacks the work it accepted.
        if tell == Tell::Inbox && plan.by != assignee {
            events.push(deliver(
                clock,
                plan.by,
                InboxItem::NotMerged {
                    task: plan.task,
                    why,
                },
            ));
        }
        return events;
    };
    let with = tools::who(state, x100_core::party::Party::Agent(plan.from));
    let result = format!(
        "{with}'s work did not land on main ({why}). It is back with {with} to resolve: its next \
         report comes to you."
    );
    let mut events = tools::merged(state, clock, plan, action.id, Err((by, why)));
    events.extend(told_on(state, clock, action, &result, tell));
    events
}

/// A merge that landed wakes nobody: the agent that accepted it hears only when its landing was
/// held and the builder approved it, as the decision on its held action.
fn told_held(
    w: &Writer,
    action: &Action,
    result: &str,
    tell: Tell,
) -> Option<(Actor, ProjectEvent)> {
    let held = w.read(|s| {
        s.action(action.id)
            .is_some_and(|a| a.state == ActionState::Approved)
    });
    if held {
        told(w, action, result, tell)
    } else {
        None
    }
}

/// The words for the agent whose accept caused the merge, when it hears in its inbox.
fn told(w: &Writer, action: &Action, result: &str, tell: Tell) -> Option<(Actor, ProjectEvent)> {
    w.read(|s| told_on(s, w.clock(), action, result, tell))
}

fn told_on(
    state: &ProjectState,
    clock: &dyn Clock,
    action: &Action,
    result: &str,
    tell: Tell,
) -> Option<(Actor, ProjectEvent)> {
    if tell == Tell::InReply {
        return None;
    }
    let decided = state
        .action(action.id)
        .is_some_and(|a| a.state == ActionState::Approved);
    let item = if decided {
        x100_gate::tell_agent(action.id, Decision::Approved, Some(result.to_owned()))
    } else {
        InboxItem::Finished {
            action: action.id,
            result: result.to_owned(),
        }
    };
    Some(deliver(clock, action.agent, item))
}

/// What a finished check run calls for, in the append that records it: a failing run sends the
/// task back with the end of its output, and anything else is recorded alone. `None` when the
/// merge no longer waits on this run: it went back, or was made again, meanwhile.
/// The whole of a check's output, stored in the project's files and not yet in its log.
pub(crate) struct WholeOutput {
    pub hash: ContentHash,
    pub size: u64,
}

pub(crate) fn checked(
    state: &ProjectState,
    clock: &dyn Clock,
    mut run: CheckRun,
    whole: Option<WholeOutput>,
) -> Option<Events> {
    let view = state.merge_of(run.task)?;
    // The command or which merges it gates may have changed while it ran.
    if view.candidate != Some(&run.commit) || !view.check.is_some_and(|c| c.ran(&run)) {
        return None;
    }
    let plan = MergePlan::of(state, run.task)?;
    let fails = run.outcome.fails_the_work();
    let why = fails.then(|| failed_words(&run));
    let action = view.action.map(|a| a.action.clone());
    let mut events = Vec::new();
    // Credited to the agent whose work it checked, so the builder's comment on a line of it
    // reaches that agent as a comment on its recording does.
    if let Some(whole) = whole
        && let Some(owner) = state.task_owner(run.task)
    {
        let file = FileRef {
            id: new_id(clock, FileId::new),
            name: format!(
                "check-{}-{}.log",
                crate::eval::short(run.task),
                run.commit.0.get(..10).unwrap_or(&run.commit.0)
            ),
            media_type: "text/plain".into(),
            size: whole.size,
            hash: whole.hash,
            added_by: Party::Agent(owner),
            attached_to: None,
            evidence: None,
        };
        run.log = Some(file.id);
        events.push((Actor::Daemon, ProjectEvent::FileAdded(file)));
    }
    events.push((Actor::Daemon, ProjectEvent::Checked(Box::new(run))));
    if let Some(why) = why {
        events.extend(back(
            state,
            clock,
            &plan,
            action.as_ref(),
            why,
            Tell::Inbox,
            ChangesBy::Check,
        ));
    }
    Some(events)
}

/// Why a failing check sent the work back, with the end of its output, for the assignee.
fn failed_words(run: &CheckRun) -> String {
    let exit = match &run.outcome {
        CheckOutcome::Failed { exit: Some(code) } => format!("exit {code}"),
        _ => "ended by a signal".into(),
    };
    let end = tail(&run.output, TOLD_LINES, 4 * 1024);
    format!(
        "the project's check command `{}` failed ({exit}) on the files your work would make once \
         landed on main, so nothing landed. Bring main into your branch with `git merge`, make \
         the check pass there, then report again. The end of its output:\n{end}",
        run.of.command
    )
}

/// The commit message of a task's landing, as a squash merge of its merge request: "T-<n>:
/// <title>", the report's summary, "Closes T-<n>", and its assignee as co-author.
pub(crate) fn landing_message(state: &ProjectState, plan: &MergePlan) -> String {
    let Some(rec) = state.task(plan.task) else {
        return format!("x100: land {}", plan.task);
    };
    let code = x100_core::task_search::number_of(state, plan.task)
        .map_or_else(|| plan.task.to_string(), x100_core::task::task_code);
    let summary = match &rec.state {
        x100_core::task::TaskState::InReview(_, r, _) | x100_core::task::TaskState::Done(_, r) => {
            r.summary.trim()
        }
        _ => "",
    };
    let role = state.agent(plan.from).map_or("agent", |a| a.role.as_str());
    let mut message = format!("{code}: {}\n\n", rec.task.title.trim());
    if !summary.is_empty() {
        message.push_str(summary);
        message.push_str("\n\n");
    }
    message.push_str(&format!(
        "Closes {code}\n\nCo-authored-by: {role} <{}@x100.localhost>",
        plan.from
    ));
    message
}

/// The gate's ruling on a landing, held when the landing guard finds it deletes other tasks'
/// work on main, with what and whose in its reason.
fn guarded(
    git: &Git,
    w: &Writer,
    task: TaskId,
    commit: &CommitId,
    ruling: x100_gate::Ruling,
) -> Result<x100_gate::Ruling, String> {
    let base = git
        .first_parent(commit)
        .map_err(|e| format!("could not read the landing made ready: {e}"))?
        .ok_or("the landing made ready has no parent")?;
    let found = w.read(|s| {
        crate::guard::losses(git, s, task, &base, commit)
            .map(|l| (!l.is_empty()).then(|| crate::guard::words(s, task, &l)))
    })?;
    let Some(why) = found else {
        return Ok(ruling);
    };
    let mut rated = ruling.classification().clone();
    rated.why = format!("{why} [{}]", rated.why);
    Ok(x100_gate::Ruling::Hold(rated))
}

/// The builder's Send back of task `task`'s merge, held for review or stopped by a check that
/// could not run, with the builder's note: the task goes back to its assignee, and each comment
/// the builder left on a line since the work was reported reopens the task its writer did the
/// line in, and every finished task between it and this one, so the change comes up the tree the
/// way the work did. Whoever holds the lowest reopened task on each line is told with the
/// comments on its lines; the leads between hear when its report reaches them.
pub(crate) fn send_back(
    state: &ProjectState,
    clock: &dyn Clock,
    task: TaskId,
    note: &str,
) -> Result<Events, String> {
    let view = state
        .merge_of(task)
        .ok_or_else(|| format!("task {task} is not waiting to be merged"))?;
    // A held merge is denied. One whose check could not run may have been approved already,
    // and made again on a main that moved: that approval ends with it, so the work's next merge
    // is ruled anew.
    let (action, approved) = match view.stage() {
        MergeStage::Held => (view.action.map(|a| a.action.clone()), None),
        MergeStage::CheckStuck => (None, view.action.map(|a| a.action.clone())),
        _ => {
            return Err(format!(
                "task {task}'s merge is not waiting for you: only a merge held for your review, \
                 or one whose check could not run, is sent back"
            ));
        }
    };
    let rec = state.task(task).ok_or_else(|| format!("no task {task}"))?;
    let assignee = rec
        .state
        .assignment()
        .map(|a| a.assignee)
        .ok_or_else(|| format!("task {task} has no assignee"))?;
    // The comments of this review: those since the report it carries.
    let since = rec
        .thread
        .iter()
        .rposition(|e| matches!(e.said, x100_core::comment::Said::Report { .. }))
        .map_or(0, |i| i + 1);
    let comments: Vec<&x100_core::comment::Comment> = rec.thread[since..]
        .iter()
        .filter_map(|e| e.comment())
        .filter(|c| c.by == x100_core::party::Party::Builder)
        .collect();
    let note = note.trim();
    let mut events = Events::new();
    if let Some(a) = &action {
        events.push((
            Actor::Builder,
            ProjectEvent::Action {
                action: a.id,
                event: ActionEvent::Denied,
            },
        ));
    }
    if let Some(a) = &approved {
        events.push(gate::finished(
            a.id,
            Some("the builder sent the merge back".into()),
        ));
    }
    // Who gets which comments: the lowest live task on each line's way up.
    let mut reopen: Vec<TaskId> = Vec::new();
    let mut lowest: Vec<(TaskId, Vec<&x100_core::comment::Comment>)> = Vec::new();
    for c in &comments {
        let Some(wrote) = c.at.as_ref().and_then(|l| l.writer.as_ref()) else {
            continue;
        };
        let ancestry = state.ancestry(wrote.task);
        // A line written in this task itself, or outside it, reopens nothing below it.
        if !ancestry.contains(&task) {
            continue;
        }
        let path: Vec<TaskId> = ancestry.into_iter().take_while(|t| *t != task).collect();
        // The lowest task whose assignee can still work; a retired writer's lead passes it on.
        let live = path.iter().copied().find(|t| {
            state
                .task(*t)
                .and_then(|r| r.state.assignment())
                .and_then(|a| state.agent(a.assignee))
                .is_some_and(|a| a.state != x100_core::agent::AgentState::Retired)
        });
        let Some(live) = live else { continue };
        let up: Vec<TaskId> = state
            .ancestry(live)
            .into_iter()
            .take_while(|t| *t != task)
            .collect();
        for t in up {
            if !reopen.contains(&t) {
                reopen.push(t);
            }
        }
        match lowest.iter_mut().find(|(t, _)| *t == live) {
            Some((_, cs)) => cs.push(c),
            None => lowest.push((live, vec![c])),
        }
    }
    let said = |cs: &[&x100_core::comment::Comment]| {
        cs.iter()
            .map(|c| match &c.at {
                Some(l) => format!(
                    "- {} {} {} (`{}`), comment {}: {}",
                    l.file,
                    if l.removed.is_some() {
                        "removed line"
                    } else {
                        "line"
                    },
                    l.line,
                    l.text.trim(),
                    c.id,
                    c.body
                ),
                None => format!("- comment {}: {}", c.id, c.body),
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let title = &rec.task.title;
    let mut why = String::from("the builder sent the merge back");
    if !note.is_empty() {
        why.push_str(&format!(": {note}"));
    }
    if !comments.is_empty() {
        why.push_str(&format!("\nThe builder's comments:\n{}", said(&comments)));
    }
    if !reopen.is_empty() {
        // Top first: the first is the one the assignee waits on.
        let mut top_first = reopen.clone();
        top_first.sort_by_key(|t| state.ancestry(*t).len());
        let names: Vec<String> = top_first
            .iter()
            .filter_map(|t| {
                let r = state.task(*t)?;
                let a = r.state.assignment()?;
                Some(format!(
                    "{t} ({}) with {}",
                    r.task.title,
                    tools::who(state, x100_core::party::Party::Agent(a.assignee))
                ))
            })
            .collect();
        why.push_str(&format!(
            "\nThe tasks that wrote those lines are open again, and their reports come up to you \
             as the work did: review them, then report this task again.\nReopened: {}",
            names.join("; ")
        ));
    }
    // Lowest first, so each reopened task's parent is still finished when it reopens: the task
    // machine refuses nothing either way, but the log reads as the way back down.
    reopen.sort_by_key(|t| std::cmp::Reverse(state.ancestry(*t).len()));
    for t in &reopen {
        let lines = lowest
            .iter()
            .find(|(l, _)| l == t)
            .map(|(_, cs)| cs.as_slice());
        let words = match lines {
            Some(cs) => format!(
                "The builder sent back the merge of \"{title}\" with comments on lines your work \
                 wrote. Make the change on your branch, answer each comment with `comment` and \
                 `in_reply_to`, then report this task again: your report goes up the tree as \
                 the work did.{}\n{}",
                if note.is_empty() {
                    String::new()
                } else {
                    format!(" The builder's note: {note}")
                },
                said(cs)
            ),
            None => format!(
                "The builder sent back the merge of \"{title}\" with comments on lines written \
                 under this task, and the work under it is open again. Review its report when it \
                 comes, then report this task again."
            ),
        };
        if state
            .task(*t)
            .is_some_and(|r| matches!(r.state, x100_core::task::TaskState::Done(..)))
        {
            events.push((
                Actor::Daemon,
                ProjectEvent::Task {
                    task: *t,
                    event: TaskEvent::Reopened { note: words },
                },
            ));
        }
        if let Some((l, _)) = lowest.iter().find(|(l, _)| l == t)
            && let Some(a) = state.task(*l).and_then(|r| r.state.assignment())
        {
            events.push(deliver(clock, a.assignee, InboxItem::Task { task: *l }));
        }
    }
    events.push((
        Actor::Daemon,
        ProjectEvent::Task {
            task,
            event: TaskEvent::MergeFailed {
                conflict: why.clone(),
                by: ChangesBy::Builder,
            },
        },
    ));
    events.push(deliver(clock, assignee, InboxItem::Task { task }));
    // A merge whose check could not run has no held action whose decision tells the agent that
    // accepted it, so it is told here.
    if action.is_none()
        && let Some(plan) = MergePlan::of(state, task)
        && plan.by != assignee
    {
        events.push(deliver(clock, plan.by, InboxItem::NotMerged { task, why }));
    }
    if let Some(a) = &action {
        events.push(deliver(
            clock,
            a.agent,
            x100_gate::tell_agent(
                a.id,
                Decision::Denied,
                Some(
                    "The merge was not done: the builder sent it back, and the task went back to \
                     its assignee."
                        .into(),
                ),
            ),
        ));
    }
    Ok(events)
}

/// The builder's Check again, for a check that could not run: the merge is made ready anew on
/// what it goes into as it is now, which starts a new check, or ends the merge if it now
/// conflicts or has nothing to merge. The caller carries it on from there.
pub(crate) fn again(ctx: &ProjectCtx, w: &Writer, task: TaskId) -> Result<(), String> {
    let found = w.read(|s| {
        let view = s.merge_of(task)?;
        Some((
            view.action.map(|a| a.action.clone()),
            MergePlan::of(s, task)?,
        ))
    });
    let (action, plan) = found.ok_or_else(|| format!("task {task} is not waiting to be merged"))?;
    let git = w.read(git_of).ok_or("the project has no code directory")?;
    if let Step::Append(events) | Step::Last(events) =
        prepare(ctx, w, &git, &plan, action.as_ref(), Tell::Inbox)
    {
        w.append(events).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Every merge that is underway, carried on: when a project is attached and when it resumes.
pub(crate) fn underway(state: &ProjectState) -> Vec<TaskId> {
    state
        .promoting()
        .into_iter()
        .filter(|t| state.reflection_of(*t).is_none())
        .collect()
}
