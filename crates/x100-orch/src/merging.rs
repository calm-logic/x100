use std::path::PathBuf;

use x100_core::action::{Action, ActionEvent, ActionState, Decision};
use x100_core::event::ProjectEvent;
use x100_core::file::{ContentHash, FileRef};
use x100_core::fold::{MergeStage, ProjectState};
use x100_core::git::CommitId;
use x100_core::id::{ActionId, FileId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::party::{Actor, Party};
use x100_core::review::MergeKey;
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CheckJob {
    pub key: MergeKey,
    pub commit: CommitId,
    pub tree: String,
    pub command: CheckCommand,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Next {
    Rest,
    Check(CheckJob),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tell {
    InReply,
    Inbox,
}

pub(crate) fn scratch(ctx: &ProjectCtx, key: MergeKey) -> PathBuf {
    ctx.store
        .dir
        .join(SCRATCH)
        .join(crate::command_sandbox::short(key.run))
}

pub(crate) const SCRATCH: &str = "merges";

pub(crate) fn advance(ctx: &ProjectCtx, w: &Writer, key: MergeKey, tell: Tell) -> (Events, Next) {
    let mut appended = Events::new();
    for _ in 0..6 {
        let step = step(ctx, w, key, tell);
        let (events, next) = match step {
            Step::Rest => return (appended, Next::Rest),
            Step::Check(job) => return (appended, Next::Check(job)),
            Step::Append(events) => (events, None),
            Step::Last(events) => (events, Some(Next::Rest)),
        };
        if let Err(e) = w.append(events.clone()) {
            eprintln!("x100: the merge of {key} could not be recorded: {e}");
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
    Append(Events),
    Last(Events),
}

fn step(ctx: &ProjectCtx, w: &Writer, key: MergeKey, tell: Tell) -> Step {
    let clock = w.clock();
    let found = w.read(|s| {
        let view = s.merge_of(key)?;
        Some((
            view.stage(),
            view.candidate.cloned(),
            view.check.cloned(),
            view.action.map(|a| a.action.clone()),
            MergePlan::of(s, key)?,
            s.is_paused(),
            view.approved.map(|a| a.approval.clone()),
        ))
    });
    let Some((stage, candidate, check, action, plan, paused, approved)) = found else {
        return Step::Rest;
    };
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
            match remade(&git, key, commit, approved.as_ref()) {
                Ok(r) if r.carries == Carries::Same => {
                    Step::Append(vec![(Actor::Daemon, ProjectEvent::MergeRemade(r))])
                }
                Ok(r) => {
                    let why = "the target moved since the review, and the merge made again on it \
                               carries another change, so it waits for review again";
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
            let earlier = w.read(|s| s.check_passed(&command, &tree).cloned());
            if let Some(earlier) = earlier {
                let run = CheckRun {
                    run: key.run,
                    task: key.task,
                    commit: commit.clone(),
                    reused: Some(earlier.commit.clone()),
                    took: std::time::Duration::ZERO,
                    ..earlier
                };
                return Step::Append(vec![(Actor::Daemon, ProjectEvent::Checked(Box::new(run)))]);
            }
            Step::Check(CheckJob {
                key,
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
                request: plan.request(),
            };
            let ruling = w.read(|s| gate::rule(s, &merge));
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
                    let (idle, own) = w.read(|s| {
                        let own = !git.run_worktree_path(plan.from, plan.run).exists();
                        let idle = s.agent(plan.from).is_some_and(|a| {
                            a.processes.is_empty()
                                && (!own || a.open_tasks.iter().all(|t| Some(*t) == plan.task))
                        });
                        (idle, own)
                    });
                    let run = (!own).then_some(plan.run);
                    let landed_itself = plan.by == plan.from && !plan.builders;
                    if landed_itself {
                        branches::follow_main(&git, plan.from);
                    } else if idle && let Err(e) = branches::drop_build_output(&git, plan.from, run)
                    {
                        eprintln!("x100: {e}");
                    }
                    let mut events =
                        w.read(|s| tools::merged(s, clock, &plan, action.id, Ok(commit)));
                    events.extend(told(w, &action, "It landed on main.", tell));
                    Step::Last(events)
                }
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

fn remade(
    git: &Git,
    key: MergeKey,
    commit: CommitId,
    approved: Option<&Approval>,
) -> Result<Remade, String> {
    let unread = |e| format!("could not read the merge made ready: {e}");
    let base = git
        .first_parent(&commit)
        .map_err(unread)?
        .ok_or_else(|| "the merge made ready has no parent".to_owned())?;
    let approved = approved.ok_or("the approval records no change it is of")?;
    let change = git.change_id(&base, &commit).map_err(unread)?;
    Ok(Remade {
        run: key.run,
        task: key.task,
        moved: git.moved(&approved.onto, &base).ok(),
        carries: if change == approved.change {
            Carries::Same
        } else {
            Carries::Different
        },
        commit,
    })
}

pub(crate) fn approval(state: &ProjectState, key: MergeKey) -> Result<Option<Approval>, String> {
    let Some(commit) = state.merge_of(key).and_then(|v| v.candidate.cloned()) else {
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

pub(crate) fn current(ctx: &ProjectCtx, job: &CheckJob) -> bool {
    let w = ctx.writer();
    let Some((true, Some(git))) = w.read(|s| {
        let still = s
            .merge_of(job.key)
            .is_some_and(|v| v.candidate == Some(&job.commit));
        Some((still, git_of(s)))
    }) else {
        return false;
    };
    let head = branches::main_head(&git).ok();
    matches!(git.first_parent(&job.commit), Ok(base) if base.is_some() && base == head)
}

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
        plan.run,
        plan.task,
        &message,
        &scratch(ctx, plan.key()),
    );
    match made {
        Ok(Prepared::Ready { commit, .. }) => Step::Append(vec![(
            Actor::Daemon,
            ProjectEvent::MergePrepared {
                run: plan.run,
                task: plan.task,
                commit,
            },
        )]),
        Ok(Prepared::UpToDate { head }) => {
            let merge = match action {
                Some(a) => a.clone(),
                None => {
                    let merge = Action {
                        id: new_id(clock, ActionId::new),
                        agent: plan.by,
                        request: plan.request(),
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
                            "x100: the merge of {} could not be recorded: {e}",
                            plan.key()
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
                events.extend(told(
                    w,
                    &merge,
                    "There was nothing to land: main has it all.",
                    tell,
                ));
            }
            Step::Last(events)
        }
        Ok(Prepared::Conflict { detail, .. }) => Step::Last(w.read(|s| {
            let ready_before = s
                .merge_of(plan.key())
                .is_some_and(|v| v.candidate.is_some());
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
        let Some(task) = plan.task else {
            return Vec::new();
        };
        let assignee = state
            .task(task)
            .and_then(|t| t.state.assignment())
            .map_or(plan.from, |a| a.assignee);
        let mut events = vec![
            (
                Actor::Daemon,
                ProjectEvent::Task {
                    task,
                    event: TaskEvent::MergeFailed {
                        conflict: why.clone(),
                        by,
                    },
                },
            ),
            deliver(clock, assignee, InboxItem::Task { task }),
        ];
        if tell == Tell::Inbox && plan.by != assignee {
            events.push(deliver(clock, plan.by, InboxItem::NotMerged { task, why }));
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
    let view = state.merge_of(run.key())?;
    if view.candidate != Some(&run.commit) || !view.check.is_some_and(|c| c.ran(&run)) {
        return None;
    }
    let plan = MergePlan::of(state, run.key())?;
    let fails = run.outcome.fails_the_work();
    let why = fails.then(|| failed_words(&run));
    let action = view.action.map(|a| a.action.clone());
    let mut events = Vec::new();
    if let Some(whole) = whole
        && let Some(owner) = run.task.and_then(|t| state.task_owner(t))
    {
        let file = FileRef {
            id: new_id(clock, FileId::new),
            name: format!(
                "check-{}-{}.log",
                crate::command_sandbox::short(run.run),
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

pub(crate) fn landing_message(state: &ProjectState, plan: &MergePlan) -> String {
    let Some((task, rec)) = plan.task.and_then(|t| Some((t, state.task(t)?))) else {
        return format!("x100: land {}", plan.key());
    };
    let code = x100_core::task_search::number_of(state, task)
        .map_or_else(|| task.to_string(), x100_core::task::task_code);
    let summary = match &rec.state {
        x100_core::task::TaskState::InReview(_, r, _) | x100_core::task::TaskState::Done(_, r)
            if r.outcome == x100_core::task::Outcome::Completed =>
        {
            r.summary.trim()
        }
        _ => "",
    };
    let name = state.agent(plan.from).map_or("agent", |a| a.name.as_str());
    let mut message = format!("{code}: {}\n\n", rec.task.title.trim());
    if !summary.is_empty() {
        message.push_str(summary);
        message.push_str("\n\n");
    }
    message.push_str(&format!(
        "Closes {code}\n\nCo-authored-by: {name} <{}@x100.localhost>",
        plan.from
    ));
    message
}

pub(crate) fn send_back(
    state: &ProjectState,
    clock: &dyn Clock,
    task: TaskId,
    note: &str,
) -> Result<Events, String> {
    let view = state
        .task_merge(task)
        .ok_or_else(|| format!("task {task} is not waiting to be merged"))?;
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
    let mut reopen: Vec<TaskId> = Vec::new();
    let mut lowest: Vec<(TaskId, Vec<&x100_core::comment::Comment>)> = Vec::new();
    for c in &comments {
        let Some(wrote) = c.at.as_ref().and_then(|l| l.writer.as_ref()) else {
            continue;
        };
        let ancestry = state.ancestry(wrote.task);
        if !ancestry.contains(&task) {
            continue;
        }
        let path: Vec<TaskId> = ancestry.into_iter().take_while(|t| *t != task).collect();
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
    if action.is_none()
        && let Some(plan) = MergePlan::of(state, view.key)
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

pub(crate) fn again(ctx: &ProjectCtx, w: &Writer, key: MergeKey) -> Result<(), String> {
    let found = w.read(|s| {
        let view = s.merge_of(key)?;
        Some((
            view.action.map(|a| a.action.clone()),
            MergePlan::of(s, key)?,
        ))
    });
    let (action, plan) = found.ok_or_else(|| format!("{key} is not waiting to be merged"))?;
    let git = w.read(git_of).ok_or("the project has no code directory")?;
    if let Step::Append(events) | Step::Last(events) =
        prepare(ctx, w, &git, &plan, action.as_ref(), Tell::Inbox)
    {
        w.append(events).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub(crate) fn underway(state: &ProjectState) -> Vec<MergeKey> {
    state
        .promoting()
        .into_iter()
        .filter(|k| k.task.is_none_or(|t| state.reflection_of(t).is_none()))
        .collect()
}
