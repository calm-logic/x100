mod guide;
mod history;
mod items;
mod why;

use std::fmt::Write as _;
use std::path::Path;

use x100_core::fold::{ProjectState, TaskRecord};
use x100_core::harness::{ModelName, Tier};
use x100_core::id::{AgentId, TaskId};
use x100_core::job::{JobState, ProjectJob};
use x100_core::message::Route;
use x100_core::party::Party;
use x100_core::run::{LeaseStart, RunPurpose};
use x100_core::task::{Phase, TaskState};
use x100_core::task_search::TaskStatus;
use x100_core::thread::{ItemBody, ThreadItem};
use x100_store::{Git, ProjectStore};

pub use items::{describe, turn_input, turn_input_within};
pub(crate) use why::{last_turn, moved_on};

use items::party;

use crate::branches;
use crate::tools::who;

const CHARS_PER_TOKEN: u64 = 4;
const TURN_SHARE_PERCENT: u64 = 25;
const TURN_CHARS: usize = 60_000;

pub(crate) fn turn_budget(window_tokens: u64, cap: Option<usize>) -> usize {
    let budget = window_tokens.saturating_mul(TURN_SHARE_PERCENT) / 100 * CHARS_PER_TOKEN;
    usize::try_from(budget)
        .unwrap_or(usize::MAX)
        .min(TURN_CHARS)
        .min(cap.unwrap_or(usize::MAX))
}
const PACK_CHARS: usize = 100_000;
const TAIL_CHARS: usize = 20_000;
const CALLS_SHARE_PERCENT: usize = 10;
const RECENT_CALLS: usize = 20;
const CALL_ARG_CHARS: usize = 300;
const CALL_RESULT_CHARS: usize = 300;
const TRANSCRIPT_ENTRIES: u64 = 400;
const RESULT_CHARS: usize = 400;
const TEXT_CHARS: usize = 4_000;
const RECENT_TASKS: usize = 5;
const CHAT_MESSAGES: usize = 20;
const CHAT_CHARS: usize = 2_000;
const EPICS: usize = 10;
const THREAD: usize = 10;
const OTHER_NOTE_CHARS: usize = 160;

pub(crate) struct Pack {
    pub why: LeaseStart,
    pub workspace: String,
    pub window_tokens: u64,
    pub share_percent: u8,
    pub connection_model: Option<(ModelName, Option<Tier>)>,
    pub allowed_models: String,
    pub cap: Option<usize>,
    pub task: Option<TaskId>,
}

impl Pack {
    fn task<'s>(&self, state: &'s ProjectState, agent: AgentId) -> Option<&'s TaskRecord> {
        match self.task {
            Some(t) => state.task(t),
            None => state.current_task(agent),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Split {
    pub system: String,
    pub initial: String,
}

impl Split {
    pub(crate) fn full(&self) -> String {
        if self.initial.is_empty() {
            self.system.clone()
        } else {
            format!("{}\n{}", self.system, self.initial)
        }
    }
}

pub(crate) fn build_split(
    store: &ProjectStore,
    data_dir: Option<&Path>,
    git: Option<&Git>,
    agent: AgentId,
    for_: &Pack,
) -> Split {
    let (window_tokens, share_percent) = (for_.window_tokens, for_.share_percent);
    let state = store.log.state();
    let task = for_.task(&state, agent).map(|t| t.task.id);
    let history = task
        .map(|t| history::history(store, agent, t))
        .unwrap_or_default();
    let (system, mut initial) = head_split(
        &state,
        agent,
        for_,
        data_dir,
        Some(store.dir.as_path()),
        git,
        &history,
    );
    let running = state.agent(agent).map(|a| &a.processes);
    if let Some(running) = running.filter(|r| !r.is_empty()) {
        initial.push_str(
            "\nPROCESSES RUNNING IN YOUR SANDBOX (started with start_process, still serving; \
             stop one with stop_process):\n",
        );
        for (name, p) in running {
            let _ = write!(initial, "- {}: {}", name.0, p.command);
            if let Some(exposed) = p.exposed {
                let _ = write!(
                    initial,
                    " (port {} is at {} for the builder)",
                    exposed.port,
                    exposed.url()
                );
            }
            initial.push('\n');
        }
    }
    let budget = window_tokens.saturating_mul(u64::from(share_percent)) / 100 * CHARS_PER_TOKEN;
    let budget = usize::try_from(budget)
        .unwrap_or(usize::MAX)
        .min(PACK_CHARS);
    let budget = match for_.cap {
        Some(cap) => budget.min(system.len().saturating_add(cap)),
        None => budget,
    };
    assemble(system, initial, &history.calls, budget, |room| {
        transcript_tail(store, agent, room)
    })
}

fn assemble(
    system: String,
    mut initial: String,
    calls: &[history::Call],
    budget: usize,
    tail: impl FnOnce(usize) -> String,
) -> Split {
    let share = |percent: usize| budget / 100 * percent;
    let calls = calls_section(calls, share(CALLS_SHARE_PERCENT));
    if !calls.is_empty() {
        initial
            .push_str("\nDAEMON TOOL CALLS IN THIS TASK (each took effect; do not repeat them):\n");
        initial.push_str(&calls);
    }
    let room = budget
        .saturating_sub(system.len() + initial.len())
        .min(TAIL_CHARS);
    let tail = tail(room);
    if !tail.is_empty() {
        let _ = write!(initial, "\nYOUR TRANSCRIPT, LATEST LAST:\n{tail}");
    }
    let ceiling = budget.saturating_sub(system.len());
    if initial.len() > ceiling {
        const NOTE: &str = "\n[cut: this start pack is over its budget]\n";
        let kept = cut(&initial, ceiling.saturating_sub(NOTE.len())).len();
        initial.truncate(kept);
        if ceiling >= NOTE.len() {
            initial.push_str(NOTE);
        }
    }
    Split { system, initial }
}

fn calls_section(calls: &[history::Call], max: usize) -> String {
    let mut shown = calls.len().min(RECENT_CALLS);
    loop {
        let (older, recent) = calls.split_at(calls.len() - shown);
        let mut out = String::new();
        if !older.is_empty() {
            let mut counts: Vec<(&str, usize)> = Vec::new();
            for c in older {
                match counts.iter_mut().find(|(n, _)| *n == c.name()) {
                    Some((_, n)) => *n += 1,
                    None => counts.push((c.name(), 1)),
                }
            }
            counts.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
            let by_tool: Vec<String> = counts.iter().map(|(n, c)| format!("{c} {n}")).collect();
            let _ = writeln!(
                out,
                "and {} earlier calls: {}",
                older.len(),
                by_tool.join(", ")
            );
        }
        for call in recent {
            out.push_str(&call.line(CALL_ARG_CHARS, CALL_RESULT_CHARS));
            out.push('\n');
        }
        if out.len() <= max || shown == 0 {
            return out;
        }
        shown -= 1;
    }
}

fn always(lead: bool) -> &'static [&'static str] {
    match lead {
        true => &[x100_skills::EXECUTIVE_SUMMARY],
        false => &[],
    }
}

fn hidden(lead: bool) -> &'static [&'static str] {
    match lead {
        true => &[],
        false => &[x100_skills::EXECUTIVE_SUMMARY],
    }
}

fn skills_section(data_dir: Option<&Path>, project_dir: Option<&Path>, lead: bool) -> String {
    let always = always(lead);
    let hidden = hidden(lead);
    let Some(data_dir) = data_dir else {
        return x100_skills::builtin_section(always, hidden);
    };
    let repo = match project_dir {
        Some(dir) => x100_skills::Skills::for_project(data_dir, dir),
        None => x100_skills::Skills::library(data_dir),
    };
    repo.skills_section(always, hidden).unwrap_or_else(|e| {
        eprintln!("x100: could not read skills for start pack: {e}");
        x100_skills::builtin_section(always, hidden)
    })
}

const RULES_MAX: usize = 16 * 1024;

fn repository_rules(git: &Git) -> Option<String> {
    let text = git.committed_text("HEAD", RULES_FILE).ok()??;
    if text.trim().is_empty() {
        return None;
    }
    let mut kept = text.as_str();
    let cut = kept.len() > RULES_MAX;
    if cut {
        let mut end = RULES_MAX;
        while !kept.is_char_boundary(end) {
            end -= 1;
        }
        kept = &kept[..end];
    }
    let mut out = format!(
        "\nTHE REPOSITORY'S RULES ({RULES_FILE} on main; follow them in all your work here):\n{}\n",
        kept.trim_end()
    );
    if cut {
        let _ = writeln!(
            out,
            "[cut at {} KiB: read the rest in {RULES_FILE} in your working directory]",
            RULES_MAX / 1024
        );
    }
    Some(out)
}

const RULES_FILE: &str = "AGENTS.md";

const LEAD_FIRST_SPEC: &str = " You may write a spec file in your checkout and commit it on your \
     branch first, then raise the task that links it; the spec lands on main with that task's merge.";

fn specs_section(
    state: &ProjectState,
    agent: AgentId,
    task: Option<x100_core::id::TaskId>,
    git: &Git,
) -> Option<String> {
    let project = state.project()?;
    let overview = crate::specs::summary(git, &project.settings, SPECS_CHARS)?;
    if !overview.is_empty() {
        return Some(format!(
            "\nPROJECT SPECS (the Markdown files under the spec folder on main, each heading \
             linked as `path#anchor`; read a file in your working directory):\n{overview}"
        ));
    }
    let run = task
        .and_then(|t| state.task_run(agent, t))
        .and_then(|r| r.run.branched());
    let branch = crate::specs::caller_branch(git, agent, run);
    let on_branch =
        crate::specs::on_record(git, &branch, &project.settings.spec_dir).unwrap_or_default();
    if !on_branch.is_empty() {
        let named: Vec<String> = on_branch.iter().map(|f| format!("`{}`", f.path)).collect();
        return Some(format!(
            "\nPROJECT SPECS: none on main yet. Your branch {branch} has {}, so a task at the top \
             of the tree links one of their headings.\n",
            named.join(", ")
        ));
    }
    let lead = if project.lead == agent {
        LEAD_FIRST_SPEC
    } else {
        ""
    };
    Some(format!(
        "\nPROJECT SPECS: none yet. Until the project has a spec file, a task at the top of the \
         tree needs no spec link.{lead}\n"
    ))
}

fn head_split(
    state: &ProjectState,
    agent: AgentId,
    for_: &Pack,
    data_dir: Option<&Path>,
    project_dir: Option<&Path>,
    git: Option<&Git>,
    history: &history::History,
) -> (String, String) {
    let Some(a) = state.agent(agent) else {
        return (String::new(), String::new());
    };
    let mut sys = String::new();
    let mut init = String::new();
    if let Some(project) = state.project() {
        {
            let identity = &project.identity;
            let _ = writeln!(sys, "PROJECT: {}\n{}", identity.name, identity.intent);
        }
        let lead = state.is_lead(agent);
        let purpose = state.purpose_of(agent, for_.task);
        let place = match state.parent_of(agent) {
            _ if purpose == RunPurpose::Review => reviews(state, agent),
            _ if lead => "You are the project lead, and you answer to the builder.".to_owned(),
            Some(parent) => format!(
                "You were started by {} for one piece of its work.",
                who(state, Party::Agent(parent))
            ),
            None => "You are no longer on the project.".to_owned(),
        };
        let specs = state.specs_on();
        let how = match purpose {
            RunPurpose::Review => guide::review_guide(specs),
            RunPurpose::Work | RunPurpose::Lead => guide::guide(lead, specs),
        };
        let _ = write!(sys, "\nHOW YOU WORK:\n{how}");
        let _ = write!(sys, "\nYOUR WORKING DIRECTORY:\n{}\n", for_.workspace);
        if let Some(check) = state
            .project()
            .and_then(|p| p.settings.review.check.as_ref())
        {
            let dir = if check.dir.as_os_str().is_empty() {
                "the root of the project".to_owned()
            } else {
                check.dir.display().to_string()
            };
            let _ = write!(
                sys,
                "\nCHECK BEFORE MERGE:\nThe project's check command must pass on the files \
                 the merge into main would make before it lands; a failing one sends the work back to its \
                 assignee with the end of its output. It runs in {dir}, with no credentials{}:\n\
                 {}\nRun it on your work before you report.\n",
                if check.network { "" } else { " and no network" },
                check.command
            );
        }
        if let Some(rules) = git.and_then(repository_rules) {
            sys.push_str(&rules);
        }
        let skills = skills_section(data_dir, project_dir, lead);
        if !skills.is_empty() {
            let _ = write!(sys, "\n{skills}");
        }

        let _ = writeln!(sys, "\nNAME: {}", a.name);
        let _ = writeln!(sys, "PURPOSE: {}", purpose_word(purpose));
        let _ = writeln!(sys, "Your id: {agent}");
        let _ = write!(sys, "\nYOU:\n{place}\n");
        let range = project.settings.effort;
        let _ = writeln!(
            sys,
            "The project's effort range: {:?} to {:?}.",
            range.min(),
            range.max()
        );
    } else {
        let _ = writeln!(sys, "NAME: {}", a.name);
        let _ = writeln!(sys, "Your id: {agent}");
    }

    if let Some(project) = state.project()
        && project.lead == agent
    {
        match (&project.preview, &project.preview_command) {
            (Some(url), _) => {
                let _ = writeln!(
                    init,
                    "PREVIEW: live at {url} (shown in the builder's Preview tab).\n"
                );
            }
            (None, Some(cmd)) => {
                let _ = writeln!(
                    init,
                    "PREVIEW: configured (`{}` on port {}), not running right now; x100 starts it \
                     automatically when the builder opens the Preview tab.\n",
                    cmd.command, cmd.port
                );
            }
            (None, None) => {
                init.push_str("PREVIEW: none yet.\n\n");
            }
        }
    }
    match &for_.connection_model {
        Some((model, Some(tier))) => {
            let _ = writeln!(
                init,
                "\nYour connection uses `{}` on the {} tier. The automatic target for the \
                 agents you delegate to is {}.",
                model.0,
                tier.name(),
                x100_router::child_tier(*tier).name(),
            );
        }
        Some((model, None)) => {
            let _ = writeln!(
                init,
                "\nYour connection uses `{}`. Its tier is unavailable.",
                model.0
            );
        }
        None => {}
    }
    init.push_str(
        "\nUse an explicit `delegate.models` list to choose stronger models for hard \
         architecture, security, concurrency or merge work. Follow the builder's model \
         instructions for that work. For example, specify Opus on every subtask if the \
         builder asks for Opus for every agent. If asked for Opus for agents that \
         delegate and Sonnet for the rest, put the corresponding model first on each task's \
         list. Pass the instruction down to each agent you delegate to. Include compatible \
         entries on other allowed harnesses so the task can fail over.",
    );
    let task = for_.task(state, agent).map(|t| t.task.id);
    if let Some(section) = git.and_then(|git| specs_section(state, agent, task, git)) {
        init.push_str(&section);
    }
    if !for_.allowed_models.trim().is_empty() {
        let _ = write!(
            init,
            "\nALLOWED HARNESSES & MODELS (for `models` on `delegate`, the ordered model and \
             effort pairs a task runs on; leave it out for the daemon to choose):\n{}\n",
            for_.allowed_models.trim_end()
        );
    }
    if let Some(t) = for_.task(state, agent) {
        let _ = write!(
            init,
            "\nCURRENT TASK:\nTask: {} ({})\n",
            t.task.id, t.task.title
        );
        if let Some(a) = t.state.assignment() {
            let _ = writeln!(init, "Delegated by: {}", party(state, a.delegator));
            let _ = writeln!(init, "Effort: {:?}", a.effort);
        }
        let _ = writeln!(
            init,
            "Priority: {}. Size: {}.",
            t.priority.name(),
            t.size.map_or("not set".to_owned(), |s| s.words()),
        );
        init.push_str(&place(state, t.task.id, git));
        let _ = writeln!(
            init,
            "{}{}",
            t.task.ask,
            items::attachments(state, &t.task.attachments)
        );
        match history.progress.as_ref().or(t.progress.as_ref()) {
            Some(pr) => {
                let done = pr
                    .done
                    .map(|d| format!(" ({}% done)", d.value()))
                    .unwrap_or_default();
                let _ = writeln!(init, "Progress note{done}: {}", pr.note);
            }
            None => init.push_str("No progress note yet.\n"),
        }
        if !t.thread.is_empty() {
            let _ = writeln!(
                init,
                "Its thread, latest last:\n{}",
                items::thread_lines(state, &t.thread, THREAD)
            );
        }
        if let Some(into) = git.and_then(|g| branches::merge_target(g, state, agent, t.task.id)) {
            let _ = writeln!(
                init,
                "Your work on it lands on `{into}` as one commit when accepted. In your working directory, \
                 `git diff --stat {into}...HEAD` lists what you changed and \
                 `git diff {into}...HEAD -- <path>` shows one file."
            );
        }
    }
    let current = for_.task(state, agent).map(|t| t.task.id);
    let reflecting = state
        .open_reflection()
        .filter(|r| {
            Some(r.reflection.task) != current && state.project().is_some_and(|p| p.lead == agent)
        })
        .and_then(|r| state.task(r.reflection.task));
    if let Some(t) = reflecting {
        let _ = write!(
            init,
            "\nYOUR REFLECTION, BESIDE YOUR OTHER WORK (task {}):\n{}\n",
            t.task.id, t.task.ask
        );
    }
    let others: Vec<_> = a.open_tasks.iter().rev().skip(1).collect();
    if !others.is_empty() {
        init.push_str("\nYOUR OTHER OPEN TASKS (`task` with `read` gives one in full):\n");
        for t in others.into_iter().filter_map(|t| state.task(*t)) {
            let note = t.progress.as_ref().map_or("no note".to_owned(), |p| {
                one_line(&p.note, OTHER_NOTE_CHARS)
            });
            let _ = writeln!(
                init,
                "- {}: {}{} ({note})",
                t.task.id,
                t.task.title,
                marked(t)
            );
        }
    }
    let queue = state.queue_words(agent);
    if !queue.is_empty() {
        init.push_str(
            "\nYOUR QUEUE (tasks given to you that start, in this order, after the one you are on; \
             nothing to do on them yet, and no reason to report on them):\n",
        );
        for line in queue {
            let _ = writeln!(init, "- {line}");
        }
    }
    let recent = recent_tasks(state, agent);
    if !recent.is_empty() {
        init.push_str(
            "\nYOUR RECENT TASKS, LATEST LAST (what you reported, and your last note):\n",
        );
        init.push_str(&recent);
    }
    if state.project().is_some_and(|p| p.lead == agent) {
        let chat = chat(state);
        if !chat.is_empty() {
            let _ = write!(init, "\nYOUR CHAT WITH THE BUILDER, LATEST LAST:\n{chat}");
        }
        let epics = epics(state);
        if !epics.is_empty() {
            let _ = write!(
                init,
                "\nTHE EPICS AT THE TOP OF THE TASK TREE, LATEST LAST (new work for one of them goes \
                 under it):\n{epics}"
            );
        }
    }
    let business = open_business(state, agent);
    if !business.is_empty() {
        let _ = write!(init, "\nOPEN BUSINESS:\n{business}");
    }
    if !a.inbox.is_empty() {
        init.push_str("\nYOUR INBOX, NOT YET HANDLED:\n");
        for id in a.inbox.unhandled() {
            if let Some(item) = a.items.get(&id) {
                let _ = writeln!(
                    init,
                    "- {}",
                    describe(state, agent, item).replace('\n', "\n  ")
                );
            }
        }
    }
    let _ = write!(
        init,
        "\nWHY THIS LEASE IS STARTING:\n{}\n",
        why::reason(
            state,
            agent,
            &for_.why,
            state
                .open_run(agent, state.run_task(agent, for_.task))
                .and_then(|r| r.run.continues),
            history
        )
    );
    (sys, init)
}

fn purpose_word(purpose: RunPurpose) -> &'static str {
    match purpose {
        RunPurpose::Work => "work",
        RunPurpose::Review => "review",
        RunPurpose::Lead => "lead",
    }
}

fn reviews(state: &ProjectState, agent: AgentId) -> String {
    let Some(t) = state
        .review_run_of(agent)
        .and_then(|r| r.run.task)
        .and_then(|t| state.task(t))
    else {
        return "Your review is over.".to_owned();
    };
    let a = t.state.assignment();
    let author = a.map_or_else(
        || "its assignee".to_owned(),
        |a| who(state, Party::Agent(a.assignee)),
    );
    let delegator = a.map_or_else(|| "its delegator".to_owned(), |a| who(state, a.delegator));
    let after = if state.reviews_of_latest_report(t.task.id) > 1 {
        " A Review run before you ended its turns on this report with no verdict, and x100 closed \
         it: end your turns with a verdict."
    } else {
        ""
    };
    format!(
        "x100 started you to review task {} ({}), which {delegator} delegated to {author}. You are \
         neither, and your verdict is final.{after}",
        t.task.id, t.task.title
    )
}

#[cfg(test)]
fn head(
    state: &ProjectState,
    agent: AgentId,
    for_: &Pack,
    git: Option<&Git>,
    history: &history::History,
) -> String {
    let (sys, init) = head_split(state, agent, for_, None, None, git, history);
    format!("{sys}\n{init}")
}

fn place(state: &ProjectState, task: TaskId, git: Option<&Git>) -> String {
    let ancestry = state.ancestry(task);
    let mut out = String::new();
    let above: Vec<String> = ancestry
        .iter()
        .skip(1)
        .rev()
        .filter_map(|t| state.task(*t))
        .map(|t| format!("{} ({})", t.task.id, t.task.title))
        .collect();
    if !above.is_empty() {
        let _ = writeln!(out, "Part of: {}", above.join(" > "));
    }
    let links = ancestry
        .iter()
        .filter_map(|t| state.task(*t))
        .map(|t| state.shown_specs(t))
        .find(|l| !l.is_empty());
    for link in links.into_iter().flatten() {
        let note = match git.map(|g| on_main(g, link)) {
            Some(false) => " (main has no such heading)",
            _ => "",
        };
        let _ = writeln!(out, "Spec: {link}{note}");
    }
    out
}

fn on_main(git: &Git, link: &x100_core::spec::SpecLink) -> bool {
    let Ok(main) = branches::main_branch(git) else {
        return true;
    };
    match git.committed_text(&main, link.path()) {
        Ok(Some(text)) => {
            x100_core::spec::find(&x100_core::spec::headings(&text), link.anchor()).is_some()
        }
        Ok(None) => false,
        Err(_) => true,
    }
}

const SPECS_CHARS: usize = 3_500;

fn marked(t: &x100_core::fold::TaskRecord) -> String {
    match t.marks() {
        m if m.is_empty() => String::new(),
        m => format!(" [{m}]"),
    }
}

fn recent_tasks(state: &ProjectState, agent: AgentId) -> String {
    let mut done: Vec<_> = state
        .tasks()
        .filter_map(|t| {
            let (asg, report) = match &t.state {
                TaskState::InReview(a, r, _)
                | TaskState::Done(a, r)
                | TaskState::Cancelled(Some(a), Some(r)) => (a, r),
                _ => return None,
            };
            (asg.assignee == agent).then_some((t, report))
        })
        .collect();
    done.sort_by_key(|(t, _)| t.seq);
    let skip = done.len().saturating_sub(RECENT_TASKS);
    let mut out = String::new();
    for (t, report) in done.into_iter().skip(skip) {
        let outcome = match &report.outcome {
            x100_core::task::Outcome::Completed => "completed".to_owned(),
            x100_core::task::Outcome::Failed(f) => format!("failed: {}", items::failure(f)),
        };
        let _ = writeln!(
            out,
            "- {} \"{}\"{}, {}, {outcome}. Report: {}",
            t.task.id,
            t.task.title,
            marked(t),
            TaskStatus::of(state, t).name(),
            report.summary
        );
        if let Some(note) = &t.progress {
            let _ = writeln!(out, "  Last note: {}", note.note);
        }
        if matches!(
            &t.state,
            TaskState::InReview(a, r, x100_core::task::ReviewState::Requested)
                if a.delegator == Party::Builder
                    && state.reflection_of(t.task.id).is_none()
                    && matches!(r.outcome, x100_core::task::Outcome::Failed(_))
        ) {
            let _ = writeln!(
                out,
                "  Recovery: resume {} with `task` `update` and your progress, or `report` to \
                 submit a new report directly.",
                t.task.id
            );
        }
    }
    out
}

fn epics(state: &ProjectState) -> String {
    let roots: Vec<_> = state
        .roots()
        .into_iter()
        .filter(|t| !matches!(t.state, TaskState::Cancelled(_, None)))
        .collect();
    let skip = roots.len().saturating_sub(EPICS);
    let mut out = String::new();
    for t in &roots[skip..] {
        let phase = match state.rollup(t.task.id).map(|r| r.phase) {
            _ if matches!(t.state, TaskState::Cancelled(..)) => "cancelled",
            Some(Phase::Active) => "in progress",
            Some(Phase::Planned) => "planned",
            _ => "done",
        };
        let links = state.shown_specs(t);
        let serves = if links.is_empty() {
            String::new()
        } else {
            format!(
                ", specs {}",
                links
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let _ = writeln!(
            out,
            "Epic: {} ({}){}, {phase}{serves}",
            t.task.id,
            t.task.title,
            marked(t)
        );
    }
    out
}

fn chat(state: &ProjectState) -> String {
    let lines: Vec<String> = state
        .messages()
        .filter_map(|m| {
            let who = match m.message.route {
                Route::BuilderToLead => "The builder",
                Route::LeadToBuilder => "You",
                _ => return None,
            };
            let mut body: String = m.message.body.chars().take(CHAT_CHARS).collect();
            if body.len() < m.message.body.len() {
                body.push('…');
            }
            let files = match &m.message.attachments[..] {
                [] => String::new(),
                some => {
                    let named: Vec<String> =
                        some.iter().map(|f| items::file_named(state, *f)).collect();
                    format!(" [attached: {}]", named.join(", "))
                }
            };
            Some(format!("- {who}: {}{files}\n", body.replace('\n', "\n  ")))
        })
        .collect();
    let skip = lines.len().saturating_sub(CHAT_MESSAGES);
    lines[skip..].concat()
}

fn open_business(state: &ProjectState, agent: AgentId) -> String {
    let Some(a) = state.agent(agent) else {
        return String::new();
    };
    let mut b = String::new();
    for w in a.waits.values() {
        let _ = writeln!(
            b,
            "- Waiting on inbox ({}), until {}",
            w.id,
            w.deadline.as_millis()
        );
    }
    for j in state.jobs_of(agent) {
        let due = match j.state {
            JobState::Scheduled { due, .. } => due.as_millis(),
            _ => continue,
        };
        let what = match &j.job.does {
            ProjectJob::Wake {
                agent: to, note, ..
            } => {
                format!("wakes {} with \"{note}\"", who(state, Party::Agent(*to)))
            }
            ProjectJob::Delegate { name, title, .. } => {
                format!("delegates \"{title}\" to a new agent, {name}")
            }
            ProjectJob::Routine(_) => continue,
        };
        let _ = writeln!(b, "- Job {} {what}, next at {due}", j.job.id);
    }
    for t in state.tasks() {
        let Some(asg) = t.state.assignment() else {
            continue;
        };
        let me = Party::Agent(agent);
        if !asg.delegated_by(me) || t.state.is_finished() {
            continue;
        }
        let given = asg.chain().find(|a| a.delegator == me).unwrap_or(asg);
        let below = if given.assignee == asg.assignee {
            String::new()
        } else {
            format!(
                ", who handed it on to {}",
                who(state, Party::Agent(asg.assignee))
            )
        };
        let _ = writeln!(
            b,
            "- Task {} \"{}\"{} delegated to {}{below}: {}",
            t.task.id,
            t.task.title,
            marked(t),
            who(state, Party::Agent(given.assignee)),
            TaskStatus::of(state, t).name()
        );
        if let Some(note) = t.handed_notes.get(&agent) {
            let _ = writeln!(b, "  Your note on it: {}", note.note);
        }
        if let TaskState::InReview(a, r, x100_core::task::ReviewState::Requested) = &t.state
            && a.delegator == me
            && let x100_core::task::Outcome::Failed(f) = &r.outcome
        {
            let _ = writeln!(
                b,
                "  Reported failed: {}. Its Review run decides: send it back, discard it, or \
                 accept it as failed, and you hear the verdict.",
                items::failure(f)
            );
        }
    }
    let project_lead = state.project().is_some_and(|p| p.lead == agent);
    for m in state.open_questions().filter(|_| project_lead) {
        let _ = writeln!(
            b,
            "- Message {} awaits a reply: {}",
            m.message.id, m.message.body
        );
    }
    for h in state.held_actions().filter(|h| h.action.agent == agent) {
        let why = h.classification.as_ref().map_or("", |c| c.why.as_str());
        let _ = writeln!(
            b,
            "- Action {} is held for the builder's decision: {why}",
            h.action.id
        );
    }
    b
}

fn transcript_tail(store: &ProjectStore, agent: AgentId, room: usize) -> String {
    let wanted = TRANSCRIPT_ENTRIES as usize;
    let Ok(mut entries) = store.threads.read_agent_tail(agent, wanted + 1) else {
        return String::new();
    };
    let earlier = (entries.len() > wanted).then(|| entries.remove(0));
    if entries.is_empty() {
        return String::new();
    }
    let (mut out, stopped) = lines_back(&entries, room.saturating_sub(EARLIER.len() + 120));
    if let Some(from) = stopped.or(earlier.as_ref()) {
        if !out.is_empty() {
            out.push('\n');
        }
        let _ = write!(
            out,
            "{EARLIER}thread = {}, before = {}]",
            from.thread,
            from.position.0 + 1
        );
    }
    out
}

const EARLIER: &str = "[earlier entries: read them with `thread`, ";

fn lines_back(entries: &[ThreadItem], room: usize) -> (String, Option<&ThreadItem>) {
    let mut lines: Vec<String> = Vec::new();
    let mut used = 0;
    let mut stopped = None;
    for entry in entries.iter().rev() {
        let Some(line) = entry_line(entry) else {
            continue;
        };
        if used + line.len() + 1 > room {
            stopped = Some(entry);
            break;
        }
        used += line.len() + 1;
        lines.push(line);
    }
    lines.reverse();
    (lines.join("\n"), stopped)
}

fn one_line(s: &str, max: usize) -> String {
    let line = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line,
    }
}

pub(super) fn cut(s: &str, max: usize) -> &str {
    let mut end = max.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn entry_line(entry: &ThreadItem) -> Option<String> {
    let clip = |s: &str, max: usize| {
        let kept = cut(s, max);
        if kept.len() < s.len() {
            format!("{kept}…")
        } else {
            s.to_owned()
        }
    };
    Some(match &entry.body {
        ItemBody::TurnStarted => "[turn]".to_owned(),
        ItemBody::Text { text } => clip(text, TEXT_CHARS),
        ItemBody::ToolCall { name, input, .. } => {
            format!("> {name} {}", clip(&input.to_string(), RESULT_CHARS))
        }
        ItemBody::ToolResult {
            output, is_error, ..
        } => {
            let mark = if *is_error { "< error: " } else { "< " };
            format!("{mark}{}", clip(output, RESULT_CHARS))
        }
        ItemBody::Command {
            command,
            output,
            is_error,
            ..
        } => {
            let mark = if *is_error { "< error: " } else { "> " };
            let detail = output.as_deref().unwrap_or(command);
            format!("{mark}{}", clip(detail, RESULT_CHARS))
        }
        ItemBody::TurnEnded { how } => format!("[turn ended: {how:?}]"),
        ItemBody::ConnectionStarted { model, .. } => {
            format!(
                "[connection {} on {model}]",
                entry.lease.map(|d| d.to_string()).unwrap_or_default()
            )
        }
        ItemBody::ModelChange { model, .. } => format!("[model changed to {model}]"),
        ItemBody::Input { .. }
        | ItemBody::FileChange { .. }
        | ItemBody::Usage { .. }
        | ItemBody::Thinking { .. }
        | ItemBody::SubagentStart { .. }
        | ItemBody::SubagentEnd { .. }
        | ItemBody::Action { .. }
        | ItemBody::Compaction { .. }
        | ItemBody::Warning { .. }
        | ItemBody::Error { .. }
        | ItemBody::CaptureGap { .. }
        | ItemBody::Post { .. }
        | ItemBody::LeadMessage { .. }
        | ItemBody::LeadReport { .. }
        | ItemBody::CannotSee { .. }
        | ItemBody::Need { .. }
        | ItemBody::TaskOpened { .. }
        | ItemBody::Report { .. }
        | ItemBody::Review { .. }
        | ItemBody::Progress { .. }
        | ItemBody::Evidence { .. }
        | ItemBody::TaskNote { .. } => return None,
    })
}

#[cfg(test)]
mod bounds_tests;
#[cfg(test)]
mod tests;
