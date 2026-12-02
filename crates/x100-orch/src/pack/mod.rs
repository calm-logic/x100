//! What a driver is told: the start pack it starts from, and the text of each turn.
//!
//! Every driver starts from a start pack built from the daemon's records, never from a provider's
//! own memory of the work, so a fresh task, a wake after a long wait and a new driver after a
//! failure all start the same way and differ only in what the records hold. A guide to the agent's
//! position and to what its driver may do comes first, since nothing else tells a model how x100
//! works; the sections after it follow ARCHITECTURE "What lives outside a driver". Memory and
//! skills come from `x100-memory`: the agent's index of notes and a list of the skills it can
//! load, each cut to a fixed size however much exists, so they add a bounded amount to the pack.
//! The notes and the skills' texts are read with `read_note` and `load_skill`, not carried.
//!
//! The pack takes at most the daemon's set share of the model's context window. The transcript's
//! older part is what gets cut, which is why the progress note matters; the agent reads it back
//! with `read_transcript`. The pack carries no diff of the agent's work, only the branch it merges
//! into, so the agent asks git for as much of it as it needs.

mod guide;
mod history;
mod items;
mod why;

use std::fmt::Write as _;

use x100_core::agent::Position;
use x100_core::driver::StartReason;
use x100_core::fold::{ProjectState, TaskRecord};
use x100_core::harness::{ModelName, Tier};
use x100_core::id::{AgentId, DriverId, TaskId};
use x100_core::job::{JobState, ProjectJob};
use x100_core::message::Route;
use x100_core::party::Party;
use x100_core::task::{Phase, TaskState};
use x100_core::task_search::TaskStatus;
use x100_core::transcript::{Entry, Item};
use x100_core::wait::WaitOn;
use x100_store::{Git, ProjectStore};

pub use items::{describe, turn_input, turn_input_within};
pub(crate) use why::last_turn;

pub(crate) use items::failure;
use items::party;

use crate::branches;
use crate::tools::who;

/// Roughly how many characters a token is, for keeping the pack inside its share of the window.
const CHARS_PER_TOKEN: u64 = 4;
/// The most of a model's context window one turn's inbox items take. The start pack has its own
/// share, and what is left is for the model's work.
const TURN_SHARE_PERCENT: u64 = 25;
/// The most characters one turn's input takes whatever the window, about 15,000 tokens. A quarter
/// of a million-token window is a million characters, far more than any turn needs, and every one
/// of them stays in the driver's context, which the owner keeps under half the window.
const TURN_CHARS: usize = 60_000;

/// How many characters one turn's input may take on a model with `window_tokens`, at most
/// [`TURN_CHARS`], and no more than `cap` if a model refused a prompt as too long
/// ([`crate::driver::TooLong`]).
pub(crate) fn turn_budget(window_tokens: u64, cap: Option<usize>) -> usize {
    let budget = window_tokens.saturating_mul(TURN_SHARE_PERCENT) / 100 * CHARS_PER_TOKEN;
    usize::try_from(budget)
        .unwrap_or(usize::MAX)
        .min(TURN_CHARS)
        .min(cap.unwrap_or(usize::MAX))
}
/// The most characters a whole start pack takes whatever the window, about 25,000 tokens; the
/// share of the window still applies when it is smaller. The owner keeps a driver's context under
/// half its window, and a pack of 100,000 tokens on a million-token model was already pushing it
/// before the work began. What an agent needs beyond this it reads with its tools.
const PACK_CHARS: usize = 100_000;
/// The most characters the transcript tail takes, a fifth of [`PACK_CHARS`]. The progress note
/// and the thread say where the work stands; the tail is only its latest steps, and the agent
/// pages back with `read_transcript` for more.
const TAIL_CHARS: usize = 20_000;
/// The most of the budget the daemon tool calls take, 10,000 characters of [`PACK_CHARS`]: they
/// only stop the agent repeating a call, which a short line each does as well as the full
/// arguments.
const CALLS_SHARE_PERCENT: usize = 10;
/// How many of the latest tool calls are shown one by one; earlier ones are counted by tool.
const RECENT_CALLS: usize = 20;
const CALL_ARG_CHARS: usize = 300;
const CALL_RESULT_CHARS: usize = 300;
const TRANSCRIPT_ENTRIES: u64 = 400;
const RESULT_CHARS: usize = 400;
/// The most of one text entry the tail and `read_transcript` show, so one long message cannot
/// take the whole tail.
const TEXT_CHARS: usize = 4_000;
/// How many of its finished tasks an agent's pack recalls, with their reports and last notes. A
/// retired driver's context is gone; this and the agent's notes are what the next one has of it.
const RECENT_TASKS: usize = 5;
/// How many of the latest chat messages a CEO's pack recalls, and how much of each.
const CHAT_MESSAGES: usize = 20;
const CHAT_CHARS: usize = 2_000;
/// How many of the latest epics a chief's pack lists.
const EPICS: usize = 10;
/// How many of its task's latest thread entries an agent's pack carries.
const THREAD: usize = 10;
/// How much of each other open task's progress note the pack carries, in characters: enough to
/// say what it is about, since `read_task` gives the rest.
const OTHER_NOTE_CHARS: usize = 160;

/// What a start pack is built for, besides the agent's records.
pub(crate) struct Pack {
    pub why: StartReason,
    /// What the driver may do in its working directory, which depends on its harness.
    pub workspace: String,
    pub window_tokens: u64,
    pub share_percent: u8,
    /// The model on this driver and its tier as offered when it started.
    pub driver_model: Option<(ModelName, Option<Tier>)>,
    /// Allowed harnesses and models that a manager can use in a task's list.
    pub allowed_drivers: String,
    /// The project's clock now, which decides which scratchpad entries have expired.
    pub now: x100_core::time::Timestamp,
    /// The most characters the pack's volatile half may take whatever its window, after a model
    /// refused a prompt as too long ([`crate::driver::TooLong`]).
    pub cap: Option<usize>,
    /// The task the driver is started for, which the pack is about; the agent's current task for
    /// a driver started for none.
    pub task: Option<TaskId>,
}

impl Pack {
    /// The task this pack is about.
    fn task<'s>(&self, state: &'s ProjectState, agent: AgentId) -> Option<&'s TaskRecord> {
        match self.task {
            Some(t) => state.task(t),
            None => state.current_task(agent),
        }
    }
}

/// A driver's start pack split for prompt caching:
/// - `system` goes in the harness's system/developer prompt, ordered from project-wide static
///   sections to agent-static sections so workers share a cached prefix and restarts hit cache.
/// - `initial` holds volatile runtime state (memory index, current task, open business, inbox,
///   handoff reason, running processes, tool calls, transcript tail) and is prepended to
///   the driver's first user turn only, never frozen in the system prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Split {
    pub system: String,
    pub initial: String,
}

impl Split {
    /// Both halves joined, for the transcript record (`Item::StartPack`) shown to the builder.
    pub(crate) fn full(&self) -> String {
        if self.initial.is_empty() {
            self.system.clone()
        } else {
            format!("{}\n{}", self.system, self.initial)
        }
    }
}

/// Builds an agent's start pack split into its static system prompt and volatile initial-turn
/// context. Blocks on the store and git. `git` is the project's code directory, which a project
/// that is not set up may not have.
pub(crate) fn build_split(
    store: &ProjectStore,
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
    let (system, mut initial) = head_split(&state, agent, for_, git, &history);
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
        transcript_tail(store, &state, agent, room)
    })
}

/// Joins the sections after the head and holds the whole pack to `budget`. The calls take at most
/// their share, the transcript tail what is left up to [`TAIL_CHARS`], and the volatile part is
/// cut to what the system prompt leaves, so no section can push the pack past it. The system
/// prompt is never cut: it is the guide, the role and the charter, without which a driver does not
/// know what it is, and each of its sections is bounded.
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

/// The latest calls one by one and the earlier ones counted by tool, within `max` bytes.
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

/// The skills a pack carries in full, not just lists: how the CEO writes to the builder, which
/// applies to everything it sends and so cannot wait to be loaded.
fn always(position: guide::Position) -> &'static [&'static str] {
    match position {
        guide::Position::Ceo => &[x100_memory::EXECUTIVE_SUMMARY],
        guide::Position::Lead | guide::Position::Worker => &[],
    }
}

/// The skills a position is not told of: the CEO's way of writing to the builder is nothing a lead
/// or a worker uses.
fn hidden(position: guide::Position) -> &'static [&'static str] {
    match position {
        guide::Position::Ceo => &[],
        guide::Position::Lead | guide::Position::Worker => &[x100_memory::EXECUTIVE_SUMMARY],
    }
}

/// What `x100-memory` adds to an agent's pack.
#[derive(Default)]
struct Memory {
    /// The agent's index of notes, or nothing if it has none.
    index: String,
    skills: String,
}

/// Reads the agent's index and skills. A project without a code directory has no repositories, so
/// it carries the built-in skills alone. Memory that cannot be read leaves the pack without it
/// and says so, since a pack that cannot be built starts no driver.
fn memory(git: Option<&Git>, agent: AgentId, position: guide::Position) -> Memory {
    let always = always(position);
    let Some(git) = git else {
        return Memory {
            index: String::new(),
            skills: x100_memory::builtin_section(always),
        };
    };
    let mem = x100_memory::Memory::new(git.project_dir());
    let read = || -> x100_memory::Result<Memory> {
        Ok(Memory {
            index: mem.index(agent)?,
            skills: mem.skills_section(agent, always, hidden(position))?,
        })
    };
    read().unwrap_or_else(|e| {
        eprintln!("x100: could not read {agent}'s memory for its start pack: {e}");
        Memory {
            index: String::new(),
            skills: x100_memory::builtin_section(always),
        }
    })
}

/// The skills an agent's pack carries in full, and those it is not told of, by its position.
pub(crate) fn skill_rules(
    state: &ProjectState,
    agent: AgentId,
) -> (&'static [&'static str], &'static [&'static str]) {
    let position = match state.project().and_then(|p| p.team.position(agent)) {
        Some(Position::Ceo { .. }) => guide::Position::Ceo,
        Some(Position::Lead { .. }) => guide::Position::Lead,
        _ => guide::Position::Worker,
    };
    (always(position), hidden(position))
}

/// The most of a repository's `AGENTS.md` a pack carries.
const RULES_MAX: usize = 16 * 1024;

/// The rules the project's own repository gives anyone working on it, in its `AGENTS.md` as
/// committed on main (R12). The harnesses read no instruction file of their own, so that nothing
/// of the builder's own setup reaches an agent; this is the one the repository says is for every
/// agent, and the same for every harness. What an agent changes in its worktree counts only once
/// it is merged.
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

/// The repository's file of rules for agents, which a pack carries.
const RULES_FILE: &str = "AGENTS.md";

/// Everything but the calls and the transcript, split into `(system, initial)`:
/// `system` puts project-wide static sections ahead of agent-static sections so workers on the
/// same project share a cached prefix; `initial` holds volatile runtime state for turn 1 only.
fn head_split(
    state: &ProjectState,
    agent: AgentId,
    for_: &Pack,
    git: Option<&Git>,
    history: &history::History,
) -> (String, String) {
    let Some(a) = state.agent(agent) else {
        return (String::new(), String::new());
    };
    let mut sys = String::new();
    let mut init = String::new();
    let mut mem = Memory::default();
    if let Some(project) = state.project() {
        // 1. Project-wide static sections first: identical across workers of the same role class.
        // A folder that held nothing when x100 opened it is a new project, with no code to read.
        let _ = match (&project.identity, project.imported) {
            (Some(i), _) => write!(sys, "PROJECT: {}\n{}\n", i.name, i.intent),
            (None, true) => writeln!(
                sys,
                "PROJECT: not set up yet (imported from an existing folder). Your working \
                 directory already holds the project's codebase; inspect it (README, docs, code) \
                 before naming the project or writing its specs."
            ),
            (None, false) => writeln!(
                sys,
                "PROJECT: not set up yet. It has no name, no intent and no code."
            ),
        };
        if project.identity.is_some() && !project.is_initialized() {
            let _ = writeln!(
                sys,
                "PROJECT NOT INITIALIZED: no lead or worker can join the team yet. It waits for \
                 the chief's `initialize_project`, once: {}.",
                state.initialization_missing().join("; ")
            );
        }
        let team = &project.team;
        let (position, place) = match team.position(agent) {
            Some(Position::Ceo { .. }) => (
                guide::Position::Ceo,
                "You are the chief, and you answer to the builder.".to_owned(),
            ),
            Some(Position::Lead { budget, .. }) => (
                guide::Position::Lead,
                format!(
                    "You are {}, a lead under the chief, with a budget of {} micro-dollars.",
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
            let which = match check.gates {
                x100_core::review::CheckGates::Every => {
                    "every merge, yours into your delegator's \
                     branch included,"
                }
                x100_core::review::CheckGates::Main => "the merge into main",
            };
            let _ = write!(
                sys,
                "\nCHECK BEFORE MERGE:\nThe project's check command must pass on the files \
                 {which} would make before it lands; a failing one sends the work back to its \
                 assignee with the end of its output. It runs in {dir}, with no credentials{}:\n\
                 {}\nRun it on your work before you report.\n",
                if check.network { "" } else { " and no network" },
                check.command
            );
        }
        if let Some(rules) = git.and_then(repository_rules) {
            sys.push_str(&rules);
        }
        mem = memory(git, agent, position);
        if !mem.skills.is_empty() {
            let _ = write!(sys, "\n{}", mem.skills);
        }

        // 2. Agent-static sections next: stable across turns and restarts of this agent.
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
        if chief && children.is_empty() && project.identity.is_some() {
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

    // 3. Volatile runtime sections: sent once at the top of the driver's first user turn.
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
        if let Some((model, tier)) = &for_.driver_model {
            if let Some(tier) = tier {
                let leaf = x100_router::leaf_tier(*tier);
                let _ = writeln!(
                    init,
                    "\nYour driver uses `{}` on the {} tier. Aim for your tier or a nearby tier \
                     for child managers. The automatic target for your leaf workers is {}.",
                    model.0,
                    tier.name(),
                    leaf.name(),
                );
            } else {
                let _ = writeln!(
                    init,
                    "\nYour driver uses `{}`. Its tier is unavailable.",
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
    if mem.index.trim().is_empty() {
        init.push_str("YOUR MEMORY: no notes yet.\n");
    } else {
        let _ = write!(init, "YOUR MEMORY:\n{}", mem.index);
    }
    // A section of its own, after long-term memory and headed so the two are not mistaken for
    // each other: the scratchpad is short-term and expires, and the notes above are curated.
    let scratch = x100_memory::excerpt(&a.scratchpad, for_.now);
    if scratch.is_empty() {
        init.push_str(
            "\nYOUR SCRATCHPAD (short-term, apart from your memory above; empty: note what the \
             next driver or a related task will want with `scratch_write`)\n",
        );
    } else {
        let _ = write!(
            init,
            "\nYOUR SCRATCHPAD (short-term, apart from your memory above; entries expire; \
             `scratch_update` and `scratch_prune` keep it true):\n{scratch}\n"
        );
    }
    let specs_overview = specs_summary(state);
    if !specs_overview.is_empty() {
        let _ = write!(
            init,
            "\nPROJECT SPECS (living documents about the project; use `read_spec` for full text):\n{specs_overview}"
        );
    }
    if is_manager && !for_.allowed_drivers.trim().is_empty() {
        let _ = write!(
            init,
            "\nALLOWED HARNESSES & MODELS (for `models` on `delegate`, the ordered model and \
             effort pairs a task runs on; leave it out for the daemon to choose):\n{}\n",
            for_.allowed_drivers.trim_end()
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
        match &t.progress {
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
        // The pack carries no diff: one taken from where the task began counts everything the
        // branch has merged since, which reached half a million characters. The merge base with
        // the target is the agent's own work alone.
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
        "\nWHY THIS DRIVER IS STARTING:\n{}\n",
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
    let (sys, init) = head_split(state, agent, for_, git, history);
    format!("{sys}\n{init}")
}

/// Where a task sits in the tree, as labelled lines: the tasks above it, and the spec sections or
/// line items its branch serves. Nothing for a task at the top that names no spec.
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

/// Compact index of the project's living specs (status, revision, headings and linkable line
/// items), bounded in size so it fits comfortably in the volatile initial context.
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

/// A task's marks after its title in a list: ` [urgent, S3]`, its priority when it is not normal
/// and its size, or nothing for a normal task nobody sized.
fn marked(t: &x100_core::fold::TaskRecord) -> String {
    match t.marks() {
        m if m.is_empty() => String::new(),
        m => format!(" [{m}]"),
    }
}

/// The tasks `agent` reported most recently, each with its report and the last progress note.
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

/// The latest tasks at the top of the tree, with how each branch stands and what it serves, so
/// the chief can tell whether the builder's message belongs to work it already has.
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

/// The last of the messages between the builder and the CEO, so a new driver of the CEO knows the
/// conversation, its own earlier answers included, even when its transcript has been cut.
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
            // By id, so the chief can still pass on a file from a message its inbox no longer
            // holds.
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

/// A member of the team as a labelled line: `Lead Tech: agt_...` or `Worker Backend: agt_...`.
fn member(state: &ProjectState, agent: AgentId) -> String {
    let position = match state.project().and_then(|p| p.team.position(agent)) {
        Some(Position::Ceo { .. }) => "Chief",
        Some(Position::Lead { .. }) => "Lead",
        _ => "Worker",
    };
    let role = state.agent(agent).map_or("", |a| a.role.as_str());
    format!("{position} {role}: {agent}\n")
}

/// A child worker in volatile context: its labelled id line followed by its status, how full its
/// slots are when work past them waits in its queue, and a short charter summary so its lead can
/// tell which existing worker to reuse and which has room.
fn member_detail(state: &ProjectState, agent: AgentId) -> String {
    let mut out = member(state, agent);
    if let Some(a) = state.agent(agent) {
        let mut line = format!("  status: {:?}", a.state);
        // Only a worker that manages no one keeps to its room; a manager is started on all of it.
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

/// Waits, jobs it scheduled, tasks it delegated and has not accepted, messages awaiting a reply,
/// and its actions held for the builder.
fn open_business(state: &ProjectState, agent: AgentId) -> String {
    let Some(a) = state.agent(agent) else {
        return String::new();
    };
    let mut b = String::new();
    for w in a.waits.values() {
        let on = match w.on {
            WaitOn::Job(j) => format!("job {j}"),
            WaitOn::Report(t) => format!("the report on task {t}"),
            WaitOn::Reply { message, from } => {
                format!("{}'s reply to message {message}", who(state, from))
            }
            WaitOn::Decision(action) => format!("the decision on action {action}"),
            WaitOn::Merge(t) => format!("task {t} landing on main"),
        };
        let _ = writeln!(
            b,
            "- Waiting ({}) on {on}, until {}",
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
        // Handed on below the agent it went to: say so, since its report comes only once the task
        // is back with that agent.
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
        // A failed report waits for its delegator as any report does, and says so each time.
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
    for m in state.messages() {
        let mine = match m.message.route {
            Route::Between { from, .. } => from == agent,
            Route::CeoToBuilder => {
                m.message.is_builder_question() && state.project().is_some_and(|p| p.ceo == agent)
            }
            _ => false,
        };
        if mine && m.awaited && m.reply.is_none() {
            let _ = writeln!(
                b,
                "- Message {} awaits a reply: {}",
                m.message.id, m.message.body
            );
        }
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

/// The start pack `driver` was given: the first entry it wrote in its agent's transcript.
pub(crate) fn recorded(store: &ProjectStore, driver: DriverId) -> Option<String> {
    let agent = store
        .log
        .with_state(|s| s.driver(driver).map(|d| d.driver.agent))?;
    let mut after = None;
    loop {
        let page = store
            .transcripts
            .read(agent, after, TRANSCRIPT_ENTRIES as usize)
            .ok()?;
        let (last, _) = page.last()?;
        after = Some(*last);
        let found = page.into_iter().find_map(|(_, e)| match e.item {
            Item::StartPack { text } if e.driver == driver => Some(text),
            _ => None,
        });
        if found.is_some() {
            return found;
        }
    }
}

/// As much of the transcript's end as fits in `room` characters, oldest first, and a last line
/// that says how to read what came before. Lab drivers' runs are recorded in the agent's
/// transcript for the builder to see, and left out here: they were trials, not the agent's work.
fn transcript_tail(
    store: &ProjectStore,
    state: &ProjectState,
    agent: AgentId,
    room: usize,
) -> String {
    let Ok(Some(last)) = store.transcripts.last(agent) else {
        return String::new();
    };
    let after = last
        .0
        .checked_sub(TRANSCRIPT_ENTRIES)
        .map(x100_core::transcript::Pos);
    let Ok(entries) = store
        .transcripts
        .read(agent, after, TRANSCRIPT_ENTRIES as usize)
    else {
        return String::new();
    };
    let (mut out, stopped) = lines_back(
        state,
        &entries,
        room.saturating_sub(EARLIER.len() + 20),
        false,
    );
    if let Some(before) = stopped.or(after.map(|a| a.0 + 1)) {
        if !out.is_empty() {
            out.push('\n');
        }
        let _ = write!(out, "{EARLIER}{before}]");
    }
    out
}

/// How the tail and a `read_transcript` page end when entries come before them.
const EARLIER: &str = "[earlier entries: read them with `read_transcript`, before = ";

/// How many entries one `read_transcript` call reads when it is not told, and the most it reads.
pub(crate) const READ_ENTRIES: usize = 50;
pub(crate) const READ_ENTRIES_MAX: usize = 200;

/// `agent`'s own transcript entries before position `before`, or up to its end, at most `limit`
/// and [`TAIL_CHARS`] characters, oldest first and each with its position. Blocks on the store.
pub(crate) fn read_transcript(
    store: &ProjectStore,
    agent: AgentId,
    before: Option<u64>,
    limit: usize,
) -> Result<String, String> {
    let fail = |e: x100_store::Error| format!("your transcript could not be read: {e}");
    let Some(last) = store.transcripts.last(agent).map_err(fail)? else {
        return Ok("Your transcript is empty.".to_owned());
    };
    let end = before.map_or(last.0 + 1, |b| b.min(last.0 + 1));
    if end <= 1 {
        return Ok("Nothing in your transcript comes before its first entry.".to_owned());
    }
    let from = end.saturating_sub(limit as u64).max(1);
    let after = (from > 1).then(|| x100_core::transcript::Pos(from - 1));
    let entries = store
        .transcripts
        .read(agent, after, (end - from) as usize)
        .map_err(fail)?;
    let state = store.log.state();
    let (mut out, stopped) = lines_back(
        &state,
        &entries,
        TAIL_CHARS.saturating_sub(EARLIER.len() + 20),
        true,
    );
    if !out.is_empty() {
        out.push('\n');
    }
    if let Some(before) = stopped.or((from > 1).then_some(from)) {
        let _ = write!(out, "{EARLIER}{before}]");
    } else {
        out.push_str("[this is the start of your transcript]");
    }
    Ok(out)
}

/// As many of `entries` as fit in `room` characters, counting back from the newest, oldest first
/// and with each one's position if `numbered`, and the `before` that reads on from the first one
/// that did not fit. A lab driver's entries, and the kinds [`entry_line`] does not show, are left
/// out, so a transcript of a start pack alone points nowhere.
fn lines_back(
    state: &ProjectState,
    entries: &[(x100_core::transcript::Pos, Entry)],
    room: usize,
    numbered: bool,
) -> (String, Option<u64>) {
    let lab = |d: DriverId| {
        state
            .driver(d)
            .is_some_and(|r| r.driver.purpose != x100_core::driver::Purpose::Work)
    };
    let mut lines: Vec<String> = Vec::new();
    let mut used = 0;
    let mut stopped = None;
    for (pos, entry) in entries.iter().rev() {
        if lab(entry.driver) {
            continue;
        }
        let Some(line) = entry_line(entry) else {
            continue;
        };
        let line = if numbered {
            format!("#{} {line}", pos.0)
        } else {
            line
        };
        if used + line.len() + 1 > room {
            stopped = Some(pos.0 + 1);
            break;
        }
        used += line.len() + 1;
        lines.push(line);
    }
    lines.reverse();
    (lines.join("\n"), stopped)
}

/// `s` on one line, its whitespace collapsed, cut to `max` characters with an ellipsis.
fn one_line(s: &str, max: usize) -> String {
    let line = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line,
    }
}

/// Cuts `s` to at most `max` bytes at a character boundary.
pub(super) fn cut(s: &str, max: usize) -> &str {
    let mut end = max.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn entry_line(entry: &Entry) -> Option<String> {
    let clip = |s: &str, max: usize| {
        let kept = cut(s, max);
        if kept.len() < s.len() {
            format!("{kept}…")
        } else {
            s.to_owned()
        }
    };
    Some(match &entry.item {
        Item::TurnStarted => "[turn]".to_owned(),
        Item::Text { text } => clip(text, TEXT_CHARS),
        Item::ToolCall { name, input, .. } => {
            format!("> {name} {}", clip(&input.to_string(), RESULT_CHARS))
        }
        Item::ToolResult {
            output, is_error, ..
        } => {
            let mark = if *is_error { "< error: " } else { "< " };
            format!("{mark}{}", clip(output, RESULT_CHARS))
        }
        Item::TurnEnded { how } => format!("[turn ended: {how:?}]"),
        Item::DriverChanged { .. } => format!("[driver {}]", entry.driver),
        // A pack the agent was given before is already in what this one says.
        Item::StartPack { .. } | Item::ToolOutput { .. } | Item::Usage { .. } => return None,
    })
}

#[cfg(test)]
mod bounds_tests;
#[cfg(test)]
mod tests;
