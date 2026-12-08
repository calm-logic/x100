mod guide;
mod history;
mod items;
mod why;

use std::fmt::Write as _;
use std::path::Path;

use x100_core::agent::Position;
use x100_core::fold::{ProjectState, TaskRecord};
use x100_core::harness::{ModelName, Tier};
use x100_core::id::{AgentId, DriverId, TaskId};
use x100_core::job::{JobState, ProjectJob};
use x100_core::message::Route;
use x100_core::party::Party;
use x100_core::run::StartReason;
use x100_core::task::{Phase, TaskState};
use x100_core::task_search::TaskStatus;
use x100_core::thread::{InputKind, ItemBody, ThreadItem};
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
    pub why: StartReason,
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

fn always(position: guide::Position) -> &'static [&'static str] {
    match position {
        guide::Position::Ceo => &[x100_skills::EXECUTIVE_SUMMARY],
        guide::Position::Lead | guide::Position::Worker => &[],
    }
}

fn hidden(position: guide::Position) -> &'static [&'static str] {
    match position {
        guide::Position::Ceo => &[],
        guide::Position::Lead | guide::Position::Worker => &[x100_skills::EXECUTIVE_SUMMARY],
    }
}

fn skills_section(
    data_dir: Option<&Path>,
    project_dir: Option<&Path>,
    position: guide::Position,
) -> String {
    let always = always(position);
    let hidden = hidden(position);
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
        let team = &project.team;
        let (position, place) = match team.position(agent) {
            Some(Position::Ceo { .. }) => (
                guide::Position::Ceo,
                "You are the project lead, and you answer to the builder.".to_owned(),
            ),
            Some(Position::Lead { budget, .. }) => (
                guide::Position::Lead,
                format!(
                    "You are {}, a lead under the project lead, with a budget of {} micro-dollars.",
                    a.role,
                    budget.micros()
                ),
            ),
            Some(Position::Worker {
                parent,
                manager: true,
                budget,
                ..
            }) => (
                guide::Position::Lead,
                match budget {
                    Some(b) => format!(
                        "You are {}, a manager worker under {}, with a budget of {} micro-dollars.",
                        a.role,
                        who(state, Party::Agent(*parent)),
                        b.micros()
                    ),
                    None => format!(
                        "You are {}, a manager worker under {}.",
                        a.role,
                        who(state, Party::Agent(*parent))
                    ),
                },
            ),
            Some(Position::Worker { parent, .. }) => (
                guide::Position::Worker,
                format!(
                    "You are {}, a worker under {}.",
                    a.role,
                    who(state, Party::Agent(*parent))
                ),
            ),
            None => (
                guide::Position::Worker,
                format!("You are {}, no longer on the team.", a.role),
            ),
        };
        let _ = write!(sys, "\nHOW YOU WORK:\n{}", guide::guide(position));
        let _ = write!(sys, "\nYOUR WORKING DIRECTORY:\n{}\n", for_.workspace);
        if position == guide::Position::Ceo
            && let Some(objective) = crate::rounds::standing(state)
        {
            let _ = write!(sys, "\nOBJECTIVE:\n{objective}\n");
        }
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
        let skills = skills_section(data_dir, project_dir, position);
        if !skills.is_empty() {
            let _ = write!(sys, "\n{skills}");
        }

        let _ = writeln!(sys, "\nROLE: {}", a.role);
        let _ = writeln!(sys, "Your id: {agent}");
        let _ = write!(sys, "\nYOU:\n{place}\n");
        if let Some(range) = team.effort(agent) {
            let _ = writeln!(
                sys,
                "Your effort range: {:?} to {:?}.",
                range.min(),
                range.max()
            );
        }
        let _ = write!(sys, "\nCHARTER:\n{}\n", a.charter);
        let children = state.children(agent);
        let chief = position == guide::Position::Ceo;
        if chief && children.is_empty() {
            sys.push_str(
                "\nYOUR LEADS: none yet. You hand work only to leads, so form at least one with \
                 `form_team`, named for an area of the work, before you hand any out.\n",
            );
        } else if chief && !children.is_empty() {
            sys.push_str("\nYOUR LEADS (delegate your work to them):\n");
            for c in children {
                sys.push_str(&member(state, c));
            }
        }
        let leads: Vec<_> = team
            .members()
            .filter(|(id, pos)| {
                *id != agent && matches!(pos, Position::Lead { .. }) && !team.is_retired(*id)
            })
            .map(|(id, _)| id)
            .collect();
        if matches!(team.position(agent), Some(Position::Lead { .. })) && !leads.is_empty() {
            sys.push_str("\nTHE OTHER MANAGERS (coordinate via task comments and @mentions):\n");
            for l in leads {
                sys.push_str(&member(state, l));
            }
        }
    } else {
        let _ = writeln!(sys, "ROLE: {}", a.role);
        let _ = writeln!(sys, "Your id: {agent}");
    }

    if let Some(project) = state.project()
        && matches!(project.team.position(agent), Some(Position::Ceo { .. }))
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
    let is_chief = state.project().is_some_and(|p| p.ceo == agent);
    let is_manager = state.project().is_some_and(|p| p.team.is_manager(agent));
    if is_manager {
        if let Some((model, tier)) = &for_.connection_model {
            if let Some(tier) = tier {
                let leaf = x100_router::leaf_tier(*tier);
                let _ = writeln!(
                    init,
                    "\nYour connection uses `{}` on the {} tier. Aim for your tier or a nearby tier \
                     for child managers. The automatic target for your leaf workers is {}.",
                    model.0,
                    tier.name(),
                    leaf.name(),
                );
            } else {
                let _ = writeln!(
                    init,
                    "\nYour connection uses `{}`. Its tier is unavailable.",
                    model.0
                );
            }
        }
        init.push_str(
            "\nUse an explicit `delegate.models` list to choose stronger models for hard \
             architecture, security, concurrency or merge work. Follow the builder's model \
             instructions for that work. For example, specify Opus on every subtask if the \
             builder asks for Opus for all subworkers. If asked for Opus for managers and \
             Sonnet for leaves, put the corresponding model first on each task's list. Pass \
             the instruction down to each manager. Include compatible entries on other allowed \
             harnesses so the task can fail over.",
        );
    }
    let specs_overview = specs_summary(state);
    if !specs_overview.is_empty() {
        let _ = write!(
            init,
            "\nPROJECT SPECS (living documents about the project; use `read_spec` for full text):\n{specs_overview}"
        );
    }
    if is_manager && !for_.allowed_models.trim().is_empty() {
        let _ = write!(
            init,
            "\nALLOWED HARNESSES & MODELS (for `models` on `delegate`, the ordered model and \
             effort pairs a task runs on; leave it out for the daemon to choose):\n{}\n",
            for_.allowed_models.trim_end()
        );
    }
    if !is_chief && is_manager {
        let children = state.children(agent);
        if !children.is_empty() {
            init.push_str(
                "\nYOUR WORKERS (prefer reusing an existing worker with `delegate` `to: { child }` \
                 for continuity; start a `new_worker` only for a new enduring role, parallel work, \
                 or a specialist):\n",
            );
            for c in children {
                init.push_str(&member_detail(state, c));
            }
        }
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
        init.push_str(&place(state, t.task.id));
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
            Some(r.reflection.task) != current && state.project().is_some_and(|p| p.ceo == agent)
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
        init.push_str("\nYOUR OTHER OPEN TASKS (`read_task` gives one in full):\n");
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
            "\nYOUR QUEUE (tasks given to you that start, in this order, as your slots free; \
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
    if state.project().is_some_and(|p| p.ceo == agent) {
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
        why::reason(state, agent, &for_.why, history)
    );
    (sys, init)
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

fn place(state: &ProjectState, task: TaskId) -> String {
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
    let links: Vec<x100_core::spec::SpecPart> = ancestry
        .iter()
        .find_map(|t| {
            let l = state.task(*t)?.spec_links();
            (!l.is_empty()).then_some(l)
        })
        .unwrap_or_default();
    for part in links {
        let gone = state
            .spec(part.spec)
            .is_some_and(|latest| !part.found_in(&latest.spec));
        let note = if gone {
            if part.item.is_some() {
                " (a line item the spec's latest revision no longer has)"
            } else {
                " (a section the spec's latest revision no longer has)"
            }
        } else {
            ""
        };
        let _ = writeln!(out, "Serves: {part}{note}");
    }
    out
}

fn specs_summary(state: &ProjectState) -> String {
    use x100_core::spec::{SpecKind, SpecStatus};
    const MAX_CHARS: usize = 3_500;
    const MAX_ITEMS_PER_SPEC: usize = 12;
    let mut out = String::new();
    for kind in [SpecKind::Brd, SpecKind::Prd, SpecKind::Add] {
        let Some(rec) = state.spec(kind) else {
            continue;
        };
        let s = &rec.spec;
        let label = match kind {
            SpecKind::Brd => "BRD",
            SpecKind::Prd => "PRD",
            SpecKind::Add => "ADD",
        };
        let status = match s.status {
            SpecStatus::Draft => "Draft",
            SpecStatus::Approved => "Approved",
            SpecStatus::Withdrawn => "Withdrawn",
        };
        let headings = s.headings();
        let heading_list = if headings.is_empty() {
            String::new()
        } else {
            format!("; sections: {}", headings.join(", "))
        };
        let _ = writeln!(
            out,
            "- {label} (rev {}, {status}){heading_list}",
            s.revision
        );
        let items = s.items();
        for item in items.iter().take(MAX_ITEMS_PER_SPEC) {
            let sec = item.section.map(|h| format!("[{h}] ")).unwrap_or_default();
            let text = match item.text.char_indices().nth(100) {
                Some((end, _)) => format!("{}…", item.text[..end].trim_end()),
                None => item.text.to_owned(),
            };
            let line = format!("  * {sec}{text}\n");
            if out.len() + line.len() > MAX_CHARS {
                out.push_str("  * [truncated; call `read_spec` for full list]\n");
                return out;
            }
            out.push_str(&line);
        }
        if items.len() > MAX_ITEMS_PER_SPEC {
            let _ = writeln!(
                out,
                "  * ... and {} more items (call `read_spec` for full list)",
                items.len() - MAX_ITEMS_PER_SPEC
            );
        }
    }
    out
}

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
                "  Recovery: call `start_task` on {} to resume it, or `report` to submit a new \
                 report directly.",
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
        let links = t.spec_links();
        let serves = if links.is_empty() {
            String::new()
        } else {
            format!(
                ", serves {}",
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
                Route::BuilderToCeo => "The builder",
                Route::CeoToBuilder => "You",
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

fn member(state: &ProjectState, agent: AgentId) -> String {
    let role = state.agent(agent).map_or("", |a| a.role.as_str());
    match state.project().and_then(|p| p.team.position(agent)) {
        Some(Position::Ceo { .. }) => format!("Project lead: {agent}\n"),
        Some(Position::Lead { .. }) => format!("Team lead {role}: {agent}\n"),
        _ => format!("Worker {role}: {agent}\n"),
    }
}

fn member_detail(state: &ProjectState, agent: AgentId) -> String {
    let mut out = member(state, agent);
    if let Some(a) = state.agent(agent) {
        let mut line = format!("  status: {:?}", a.state);
        if !state.manages(agent)
            && let Some(slots) = state.slots(agent)
        {
            let _ = write!(line, "; tasks: {}", slots.words());
        }
        let clipped = one_line(&a.charter, 160);
        if !clipped.is_empty() {
            let _ = write!(line, "; charter: {clipped}");
        }
        let _ = writeln!(out, "{line}");
    }
    out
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
            ProjectJob::Delegate { to, title, .. } => {
                format!("delegates \"{title}\" to {}", who(state, Party::Agent(*to)))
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
                "  Reported failed: {}. It stays open until you `review` it: send it back, \
                 discard it, or accept it as failed.",
                items::failure(f)
            );
        }
    }
    let chief = state.project().is_some_and(|p| p.ceo == agent);
    for m in state.open_questions().filter(|_| chief) {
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

pub(crate) fn recorded(store: &ProjectStore, lease: DriverId) -> Option<String> {
    let agent = store
        .log
        .with_state(|s| s.lease(lease).map(|d| d.lease.agent))?;
    let mut after = None;
    loop {
        let page = store
            .threads
            .read_agent(agent, after, TRANSCRIPT_ENTRIES as usize)
            .ok()?;
        let (last, _) = page.last()?;
        after = Some(*last);
        let found = page.into_iter().find_map(|(_, item)| match item.body {
            ItemBody::Input {
                kind: InputKind::StartPack,
                text,
                ..
            } if item.driver_id == Some(lease) => Some(text),
            _ => None,
        });
        if found.is_some() {
            return found;
        }
    }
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
        ItemBody::DriverStarted { model, .. } => {
            format!(
                "[connection {} on {model}]",
                entry.driver_id.map(|d| d.to_string()).unwrap_or_default()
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
