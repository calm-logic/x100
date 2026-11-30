//! What a reflection is given: its title, why it started, and the signals since the last one,
//! grouped so a model can act on them. It is the task's ask, so the log keeps exactly what the
//! chief was given, and a warm driver reads it in its turn as a new one reads it in its pack.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use x100_core::event::Seq;
use x100_core::fold::ProjectState;
use x100_core::memory::SkillScope;
use x100_core::party::Party;
use x100_core::signal::{Signal, Trigger};
use x100_core::task::{Outcome, TaskState};

use crate::tools::who;

/// The most characters the signals take in a reflection's ask. Past it the weakest and oldest are
/// left to `read_log`.
const SIGNALS_CHARS: usize = 6_000;

/// How many tasks that ended accepted a reflection lists for a trial to replay.
const ACCEPTED: usize = 20;

pub(crate) fn title(s: &ProjectState, trigger: Trigger) -> String {
    match trigger {
        Trigger::Builder => "Reflect on the last piece of work".into(),
        Trigger::RoundEnd { round } => format!("Reflect on round {round}"),
        Trigger::Stalled { round } => format!("Reflect: the score stalled at round {round}"),
        Trigger::Accepted { task } => match s.task(task) {
            Some(t) => format!("Reflect on \u{201c}{}\u{201d}", t.task.title),
            None => "Reflect on the builder's last task".into(),
        },
        Trigger::Schedule => "Reflect on the work since the last reflection".into(),
    }
}

fn why(s: &ProjectState, trigger: Trigger) -> String {
    match trigger {
        Trigger::Builder => "the builder asked for it with Reflect now.".into(),
        Trigger::RoundEnd { round } => format!("round {round} of the objective was scored."),
        Trigger::Stalled { round } => {
            let rounds = s
                .signals()
                .iter()
                .rev()
                .find_map(|g| g.stall.filter(|_| g.round == Some(round)))
                .map_or(x100_core::signal::STALL_ROUNDS, |st| st.rounds);
            let stall = s
                .signals()
                .iter()
                .rev()
                .find(|g| g.stall.is_some() && g.round == Some(round))
                .map_or(String::new(), |g| format!("\nStall signal: #{}", g.seq.0));
            format!(
                "round {round} was scored and the best score has not improved for {rounds} \
                 scored rounds. When a score stalls the fix is usually a different team: a new \
                 role, a different split of the work, or a corrected measurement. Propose a team \
                 change if the signals show where.{stall}"
            )
        }
        Trigger::Accepted { .. } => "your report on the builder's task was accepted.".into(),
        Trigger::Schedule => "the builder's schedule for reflection came round.".into(),
    }
}

pub(crate) fn ask(s: &ProjectState, trigger: Trigger, title: &str, from: Seq, to: Seq) -> String {
    let signals: Vec<&Signal> = s.new_signals().collect();
    let trials = s.project().is_some_and(|p| p.settings.trial_before_commit);
    let setting = if trials {
        "on: each skill change or compaction you propose is tried in the lab, on past tasks or \
         probe questions, with and without it, and committed only if it helps"
    } else {
        "off: each skill change or compaction you propose is committed at once, as a commit the \
         builder can see and revert"
    };
    let team = if s
        .project()
        .is_some_and(|p| p.settings.reflection.reshape_team)
    {
        "The project lets you change the team yourself: one team change from this reflection \
         that cites its signals is applied at once, when you propose it, and the builder sees it \
         in the team's history and can revert it. A new lead's budget must come from money no \
         lead holds."
    } else {
        "The builder decides it."
    };
    let accepted = accepted(s);
    let accepted = if accepted.is_empty() {
        "No task has ended accepted yet, so there is nothing to replay.\n".to_owned()
    } else {
        format!("Tasks that ended accepted, newest first, which a trial can replay:\n{accepted}")
    };
    format!(
        "{title}\n\nWhy now: {}\n\n{}\n\
         Read the log of the work, events {} to {}, with `read_log`, and what your agents \
         remember, with `read_memories`: it shows each agent's long-term notes and, apart from \
         them, its scratchpad. The log is the ground truth. Then:\n\
         - Check each note against the log. Correct a note the log shows to be wrong with \
         `propose_change` (a correction), citing the events that show it. Corrections are never \
         put on trial.\n\
         - Go through each scratchpad. An entry the log bears out that a later task will need \
         is a discovery worth keeping: `promote` it into a note of its agent (with `prune` to \
         take it out), which records where it came from. An entry the log shows false or \
         done with: `scratch_prune` it. `promote` only adds a note from an entry; every other \
         change to long-term notes is a `propose_change`.\n\
         - Compact a memory that has grown, keeping what is used: `propose_change` (a trial of \
         compact_memory), with probe questions whose answers are in the notes now.\n\
         - Improve a skill that would have helped, or write a new one: `propose_change` (a trial \
         of edit_skill or new_skill), with past tasks that ended accepted and checks to run on \
         them.\n\
         - Propose a change to the team only with the telemetry that shows the need: \
         `propose_change` (team): add a lead, fold one into another, promote a worker, retire \
         one, or rewrite a charter. {team}\n\
         Each proposal names in `signals` the events of the signals above that prompted it, so \
         the builder can see why. The project's \"trial before commit\" setting is {setting}. \
         Quote decisions and terms word for word rather than summarise them.\n\
         This reflection runs beside your other work and never comes before the builder: a \
         message or a task from the builder is answered first. You change notes and skills and \
         propose team changes; the project's work stays with your leads. Report this task when \
         you are done, saying what you changed and which signals prompted it.\n\n{accepted}",
        why(s, trigger),
        signals_text(s, &signals),
        from.0,
        to.0,
    )
}

/// The signals, strongest and newest first, grouped by agent with each one's event and words,
/// then by skill, by model and effort, and by kind. Cut at [`SIGNALS_CHARS`].
pub(crate) fn signals_text(s: &ProjectState, signals: &[&Signal]) -> String {
    if signals.is_empty() {
        return "SIGNALS SINCE THE LAST REFLECTION: none. Nothing was sent back, failed, denied, \
                corrected or scored since then."
            .into();
    }
    let mut order: Vec<&Signal> = signals.to_vec();
    order.sort_by_key(|g| std::cmp::Reverse((g.strength, g.seq)));
    let good = order.iter().filter(|g| g.kind.good()).count();
    let mut out = format!(
        "SIGNALS SINCE THE LAST REFLECTION: {} in all, {} that went badly and {good} that went \
         well, strongest and newest first. x100 records no kind of task, so an agent's role \
         stands for one. Cite a signal by its event number.\n",
        order.len(),
        order.len() - good,
    );
    let mut by_agent: BTreeMap<String, Vec<&Signal>> = BTreeMap::new();
    let mut agents: Vec<String> = Vec::new();
    for g in &order {
        let name = g.agent.map_or_else(
            || "the project".to_owned(),
            |a| format!("{} ({a})", who(s, Party::Agent(a))),
        );
        if !by_agent.contains_key(&name) {
            agents.push(name.clone());
        }
        by_agent.entry(name).or_default().push(g);
    }
    out.push_str("\nBy agent:\n");
    let mut left_out = 0;
    for name in &agents {
        let mine = &by_agent[name];
        let _ = writeln!(out, "- {name}: {}", counts(mine));
        for g in mine {
            let line = format!("  - {}\n", line(s, g));
            if out.len() + line.len() > SIGNALS_CHARS {
                left_out += 1;
            } else {
                out.push_str(&line);
            }
        }
    }
    if left_out > 0 {
        let _ = writeln!(
            out,
            "({left_out} weaker or older signals are left out here: read them with read_log.)"
        );
    }
    let mut by_skill: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    let mut by_model: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    let mut by_kind: BTreeMap<&str, usize> = BTreeMap::new();
    for g in &order {
        for skill in &g.skills {
            let scope = match skill.scope {
                SkillScope::Shared => "shared".to_owned(),
                SkillScope::Agent(a) => format!("{}'s own", who(s, Party::Agent(a))),
            };
            by_skill
                .entry(format!("{} ({scope})", skill.name.0))
                .or_default()
                .push(g.seq.0);
        }
        if let Some(m) = &g.model {
            by_model
                .entry(format!("{} at {:?} effort", m.model.0, m.effort))
                .or_default()
                .push(g.seq.0);
        }
        *by_kind.entry(g.kind.words()).or_default() += 1;
    }
    let mut groups = String::new();
    if !by_skill.is_empty() {
        groups.push_str("\nBy skill loaded during the work (events):\n");
        for (skill, seqs) in &by_skill {
            let _ = writeln!(groups, "- {skill}: {}", events(seqs));
        }
    }
    if !by_model.is_empty() {
        groups.push_str("\nBy model and effort (events):\n");
        for (model, seqs) in &by_model {
            let _ = writeln!(groups, "- {model}: {}", events(seqs));
        }
    }
    groups.push_str("\nBy kind: ");
    let kinds: Vec<String> = by_kind.iter().map(|(k, n)| format!("{k} {n}")).collect();
    groups.push_str(&kinds.join(", "));
    groups.push('\n');
    if out.len() + groups.len() <= SIGNALS_CHARS + 2_000 {
        out.push_str(&groups);
    }
    out
}

fn counts(mine: &[&Signal]) -> String {
    let good = mine.iter().filter(|g| g.kind.good()).count();
    format!("{} went badly, {good} went well", mine.len() - good)
}

fn line(s: &ProjectState, g: &Signal) -> String {
    let mut text = format!("#{} {} ({:?})", g.seq.0, g.kind.words(), g.strength);
    if let Some(t) = g.task.and_then(|t| s.task(t)) {
        let _ = write!(text, " on {} \u{201c}{}\u{201d}", t.task.id, t.task.title);
    }
    if let Some(r) = g.round {
        let _ = write!(text, " in round {r}");
    }
    if !g.words.is_empty() {
        let _ = write!(text, ": {}", g.words);
    }
    text
}

fn events(seqs: &[u64]) -> String {
    let mut seqs = seqs.to_vec();
    seqs.sort_unstable();
    seqs.iter()
        .map(|q| format!("#{q}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The newest tasks that ended in an accepted result, reflections aside, as lines a trial's eval
/// set can name them by.
fn accepted(state: &ProjectState) -> String {
    let mut done: Vec<_> = state
        .tasks()
        .filter(|t| {
            matches!(&t.state, TaskState::Done(_, r) if r.outcome == Outcome::Completed)
                && state.reflection_of(t.task.id).is_none()
        })
        .collect();
    done.sort_by_key(|t| std::cmp::Reverse(t.seq));
    done.iter()
        .take(ACCEPTED)
        .map(|t| format!("Accepted: {} ({})\n", t.task.id, t.task.title))
        .collect()
}
