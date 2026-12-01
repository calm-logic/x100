//! An agent's memories, skills and trials, as a small view of its own for the Team tab's view of
//! an agent: `Reflection::new(session, project, agent, cx)` makes it, and the Team tab places it
//! beside or under the agent's output. The notes and skills are what the repositories hold, from
//! `memories.list` and `skills.list`, asked again whenever the folded state says one changed; the
//! state's own record of them only says when to ask, and stands in for the notes' names while the
//! answer is on its way. Trials are the lab's, from `trials.list`: the view shows those about the
//! agent, which the state says which of, with each arm's scores and why one was dropped or stopped.

use crate::widgets;
use gpui::{Context, Entity, FontWeight, SharedString, Subscription, Window, div, prelude::*, px};
use x100_client::Change;
use x100_client::memory::{HISTORY_EVENTS, HistoryRow, MemoryView, memory_history, memory_view};
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::{ProjectPart, ProjectState, TrialRecord};
use x100_core::id::{AgentId, ProjectId, TrialId};
use x100_core::memory::{SkillRef, SkillScope};
use x100_core::trial::{Arm, TrialChange, TrialState};
use x100_proto::{Memories, Skills, Trials};

use crate::markdown::Markdown;
use crate::notice::{self, Outcome};
use crate::select;
use crate::session::{Session, SessionEvent};
use crate::{theme, words};

/// What a call has given so far.
enum Fetch<T> {
    Loading,
    Ready(T),
    Said(Outcome),
}

impl<T> Fetch<T> {
    fn note(&self) -> Option<&Outcome> {
        match self {
            Fetch::Said(o) => Some(o),
            _ => None,
        }
    }
}

/// What the memory sections are drawn from: the daemon's two tiers and the newest log events,
/// which each tier's history is read from.
struct MemoryData {
    memories: Memories,
    events: Vec<Envelope<ProjectEvent>>,
    /// Older events were left unread.
    partial: bool,
}

/// What the state holds of the agent's lists, to know when to ask again.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Signature {
    notes: Vec<(String, String)>,
    /// The scratchpad's entries and when each was last touched: a write, an update or a prune
    /// changes it.
    scratch: Vec<(u32, u64)>,
    /// The skills the agent has loaded, and every skill change that reached a main branch.
    skills: Vec<(SkillRef, u32)>,
    committed: Vec<(SkillRef, u32, String)>,
    /// A trial's runs are scored one by one, each a change the view must ask again for.
    trials: Vec<(TrialId, TrialState, usize)>,
    /// How many signals are about the agent's work, which the state alone shows.
    signals: usize,
}

impl Signature {
    fn read(p: &ProjectState, agent: AgentId) -> Option<Signature> {
        let a = p.agent(agent)?;
        Some(Signature {
            notes: a
                .memories
                .iter()
                .map(|(n, c)| (n.0.clone(), c.0.clone()))
                .collect(),
            scratch: a
                .scratchpad
                .entries()
                .iter()
                .map(|e| (e.id.0, e.touched.as_millis()))
                .collect(),
            skills: a
                .skills
                .iter()
                .map(|s| (s.skill.clone(), s.version.0))
                .collect(),
            committed: p
                .skills()
                .iter()
                .map(|s| (s.skill.clone(), s.version.0, s.commit.0.clone()))
                .collect(),
            trials: shown_trials(p, agent)
                .into_iter()
                .map(|t| (t.trial.id, t.state, t.runs.len()))
                .collect(),
            signals: p
                .signals()
                .iter()
                .filter(|s| s.agent == Some(agent))
                .count(),
        })
    }
}

/// The trials an agent's page lists: those about its skills and memory, and on the CEO's page
/// every trial, since the CEO proposes and runs them all. A new shared skill is no agent's until
/// one loads it, so without this its trial would be on no page.
fn shown_trials(p: &ProjectState, agent: AgentId) -> Vec<&TrialRecord> {
    if p.project().is_some_and(|project| project.ceo == agent) {
        p.trials().collect()
    } else {
        p.trials_about(agent).collect()
    }
}

/// The parts of the view, each folded until opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// The agent's curated notes.
    LongTerm,
    /// Its short-term entries, which expire.
    Scratchpad,
    Skills,
    Trials,
    /// What went well and badly in the agent's work, newest first, which reflection reads.
    Signals,
}

impl Section {
    pub const ALL: [Section; 5] = [
        Section::LongTerm,
        Section::Scratchpad,
        Section::Skills,
        Section::Trials,
        Section::Signals,
    ];

    fn title(self) -> &'static str {
        match self {
            Section::LongTerm => "Long-term memory",
            Section::Scratchpad => "Short-term scratchpad",
            Section::Skills => "Skills",
            Section::Trials => "Trials",
            Section::Signals => "Signals",
        }
    }

    /// The name tests find the section's header by.
    fn key(self) -> &'static str {
        match self {
            Section::LongTerm => "long-term",
            Section::Scratchpad => "scratchpad",
            Section::Skills => "skills",
            Section::Trials => "trials",
            Section::Signals => "signals",
        }
    }
}

/// A section's header as tests see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectionShown {
    pub section: Section,
    pub count: usize,
    pub open: bool,
}

pub struct Reflection {
    session: Entity<Session>,
    project: ProjectId,
    agent: AgentId,
    seen: Option<Signature>,
    memories: Fetch<MemoryData>,
    skills: Fetch<Skills>,
    trials: Fetch<Trials>,
    /// Which sections are open, by `Section as usize`. A builder's choice for this agent: data
    /// refreshes leave it alone, and opening another agent makes a new view with all folded.
    open: [bool; 5],
    _subscription: Subscription,
}

impl Reflection {
    pub fn new(
        session: Entity<Session>,
        project: ProjectId,
        agent: AgentId,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            let ours = match event {
                SessionEvent::Changed(Change::Project { project, changes }) => {
                    *project == this.project && changes.parts.contains(&ProjectPart::Team)
                }
                SessionEvent::Changed(Change::Reset) => true,
                _ => false,
            };
            if ours {
                this.refresh(cx);
            }
        });
        let mut view = Self {
            session,
            project,
            agent,
            seen: None,
            memories: Fetch::Loading,
            skills: Fetch::Loading,
            trials: Fetch::Loading,
            open: [false; 5],
            _subscription: subscription,
        };
        view.refresh(cx);
        view
    }

    /// What each call answered: `None` while it is loading, `Some(None)` when it gave its lists
    /// and `Some(Some(outcome))` when it did not. Signals come from the state, never a call.
    pub fn notes(&self) -> [Option<Option<&Outcome>>; 5] {
        fn of<T>(f: &Fetch<T>) -> Option<Option<&Outcome>> {
            match f {
                Fetch::Loading => None,
                Fetch::Ready(_) => Some(None),
                Fetch::Said(o) => Some(Some(o)),
            }
        }
        [
            of(&self.memories),
            of(&self.memories),
            of(&self.skills),
            of(&self.trials),
            Some(None),
        ]
    }

    pub fn is_open(&self, section: Section) -> bool {
        self.open[section as usize]
    }

    /// Opens a folded section and folds an open one.
    pub fn toggle(&mut self, section: Section, cx: &mut Context<Self>) {
        let open = &mut self.open[section as usize];
        *open = !*open;
        cx.notify();
    }

    /// Each section's count and whether it is open.
    pub fn sections(&self, cx: &gpui::App) -> [SectionShown; 5] {
        let listed = self.listed(cx);
        let counts = [
            listed.notes.len(),
            listed.scratchpad.len(),
            listed.skills.len(),
            listed.trials.len(),
            listed.signals.len(),
        ];
        Section::ALL.map(|section| SectionShown {
            section,
            count: counts[section as usize],
            open: self.is_open(section),
        })
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let agent = self.agent;
        let now = self
            .session
            .read(cx)
            .project(self.project, |p, _| Signature::read(p, agent))
            .flatten();
        if now == self.seen {
            return;
        }
        self.seen = now;
        let (client, project) = (self.session.read(cx).client().clone(), self.project);
        let c = client.clone();
        notice::run(
            cx,
            async move {
                let memories = c.list_memories(project, agent).await?;
                let (events, partial) = c.read_recent_events(project, HISTORY_EVENTS).await?;
                Ok(MemoryData {
                    memories,
                    events,
                    partial,
                })
            },
            |this, r, cx| {
                this.memories = r.map_or_else(Fetch::Said, Fetch::Ready);
                cx.notify();
            },
        );
        let c = client.clone();
        notice::run(
            cx,
            async move { c.list_skills(project, None).await },
            |this, r, cx| {
                this.skills = r.map_or_else(Fetch::Said, Fetch::Ready);
                cx.notify();
            },
        );
        notice::run(
            cx,
            async move { client.list_trials(project).await },
            |this, r, cx| {
                this.trials = r.map_or_else(Fetch::Said, Fetch::Ready);
                cx.notify();
            },
        );
        cx.notify();
    }
}

fn card(title: String, subtitle: String, body: Option<AnyBody>) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .p(px(10.))
        .rounded(px(10.))
        .bg(theme::raised())
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(theme::TEXT))
                        .font_weight(FontWeight::MEDIUM)
                        .child(select::text(title)),
                )
                .child(
                    div()
                        .text_size(px(theme::TINY))
                        .text_color(theme::muted())
                        .child(select::text(subtitle)),
                ),
        )
        .children(body.map(|b| {
            div()
                .text_size(px(theme::SMALL))
                .text_color(theme::body())
                .child(b.0)
        }))
}

struct AnyBody(gpui::AnyElement);

fn empty(text: &'static str) -> impl IntoElement {
    div()
        .text_size(px(theme::SMALL))
        .text_color(theme::dim())
        .child(text)
}

/// One arm's runs so far, summed: the checks they passed of all they ran, how many runs, and
/// what they cost.
fn arm_line(t: &TrialRecord, arm: Arm) -> String {
    let runs: Vec<_> = t.runs.iter().filter(|r| r.arm == arm).collect();
    let side = match arm {
        Arm::Baseline => "Without the change",
        Arm::Changed => "With the change",
    };
    if runs.is_empty() {
        return format!("{side}: no runs yet");
    }
    let passed: u32 = runs.iter().map(|r| r.checks_passed).sum();
    let total: u32 = runs.iter().map(|r| r.checks_total).sum();
    let cost = runs
        .iter()
        .fold(x100_core::money::Money::ZERO, |a, r| a + r.cost);
    let count = match runs.len() {
        1 => "1 run".to_owned(),
        n => format!("{n} runs"),
    };
    format!(
        "{side}: {passed} of {total} checks passed over {count}, {}",
        words::money(cost)
    )
}

/// Why a trial ended without its change, where it did.
fn why_line(t: &TrialRecord) -> Option<String> {
    let why = t.why.as_ref()?;
    match t.state {
        TrialState::Discarded => Some(format!("Dropped: {why}")),
        TrialState::Stopped => Some(format!("Stopped: {why}")),
        _ => None,
    }
}

fn trial_change(change: &TrialChange) -> String {
    match change {
        TrialChange::EditSkill { skill, .. } => format!("A change to the skill {}", skill.name.0),
        TrialChange::NewSkill { skill, .. } => format!("A new skill, {}", skill.name.0),
        TrialChange::CompactMemory { .. } => "Compacting its memory".into(),
    }
}

/// One card: a note or a skill as the view lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub name: String,
    pub subtitle: String,
    /// The Markdown shown under it, once the daemon has answered.
    pub body: Option<String>,
}

/// One trial as the view shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrialCard {
    /// What was proposed.
    pub change: String,
    pub state: String,
    /// Each arm's runs and scores, without the change and with it.
    pub without: String,
    pub with: String,
    /// Why it was dropped or stopped.
    pub why: Option<String>,
}

impl TrialCard {
    fn of(t: &TrialRecord) -> TrialCard {
        TrialCard {
            change: trial_change(&t.trial.change),
            state: x100_client::words::trial_state(t.state).into(),
            without: arm_line(t, Arm::Baseline),
            with: arm_line(t, Arm::Changed),
            why: why_line(t),
        }
    }
}

/// What the view lists: the agent's long-term notes and scratchpad, the skills it can load, the trials about it and the
/// signals about its work.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Listed {
    /// The long-term notes.
    pub notes: Vec<Card>,
    /// The scratchpad's entries that have not expired.
    pub scratchpad: Vec<Card>,
    /// What each tier's section says around its cards: its hint, its bounds and its history, from
    /// `x100_client::memory`. Without the daemon's answer, the sections as they are empty.
    pub memory: MemoryView,
    pub skills: Vec<Card>,
    pub trials: Vec<TrialCard>,
    pub signals: Vec<SignalCard>,
}

/// One signal as the view shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignalCard {
    /// What it is, as "sent back".
    pub kind: String,
    pub good: bool,
    /// How strong, the event it came from and the task it is about.
    pub subtitle: String,
    /// What it says: the note it was sent back with, the reason, the builder's words.
    pub words: String,
}

impl SignalCard {
    fn of(p: &ProjectState, s: &x100_core::signal::Signal) -> SignalCard {
        let strength = match s.strength {
            x100_core::signal::Strength::Weak => "weak",
            x100_core::signal::Strength::Medium => "medium",
            x100_core::signal::Strength::Strong => "strong",
        };
        let mut subtitle = format!("{strength} \u{b7} event {}", s.seq.0);
        if let Some(t) = s.task.and_then(|t| p.task(t)) {
            subtitle.push_str(&format!(" \u{b7} {}", t.task.title));
        }
        if let Some(r) = s.round {
            subtitle.push_str(&format!(" \u{b7} round {r}"));
        }
        let mut kind = s.kind.words().to_owned();
        if let Some(first) = kind.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        SignalCard {
            kind,
            good: s.kind.good(),
            subtitle,
            words: s.words.clone(),
        }
    }
}

/// A skill's text without its front matter, which the card's subtitle says the useful part of.
fn without_front_matter(text: &str) -> &str {
    text.strip_prefix("---\n")
        .and_then(|rest| {
            rest.split_once("\n---\n")
                .map(|(_, body)| body.trim_start())
        })
        .unwrap_or(text)
}

impl Reflection {
    /// The cards, from the daemon's answers where it has given them and from the state's record
    /// until then.
    pub fn listed(&self, cx: &gpui::App) -> Listed {
        let agent = self.agent;
        let (names, loaded, about, signals) = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                let a = p.agent(agent);
                (
                    a.map(|a| a.memories.keys().map(|n| n.0.clone()).collect::<Vec<_>>())
                        .unwrap_or_default(),
                    a.map(|a| a.skills.clone()).unwrap_or_default(),
                    shown_trials(p, agent)
                        .into_iter()
                        .cloned()
                        .collect::<Vec<_>>(),
                    p.signals()
                        .iter()
                        .rev()
                        .filter(|s| s.agent == Some(agent))
                        .map(|s| SignalCard::of(p, s))
                        .collect::<Vec<_>>(),
                )
            })
            .unwrap_or_default();
        // The state says which trials are about the agent; the daemon's answer is what is shown.
        let trials = match &self.trials {
            Fetch::Ready(all) => all
                .trials
                .iter()
                .filter(|t| about.iter().any(|a| a.trial.id == t.trial.id))
                .map(TrialCard::of)
                .collect(),
            _ => about.iter().map(TrialCard::of).collect(),
        };
        let cards = |rows: &[x100_client::memory::MemoryRow]| -> Vec<Card> {
            rows.iter()
                .map(|r| Card {
                    name: r.name.clone(),
                    subtitle: r.detail.clone(),
                    body: Some(r.body.clone()),
                })
                .collect()
        };
        let (notes, scratchpad, memory) = match &self.memories {
            Fetch::Ready(m) => {
                let history = self
                    .session
                    .read(cx)
                    .project(self.project, |p, d| {
                        let files = Default::default();
                        let n = x100_client::wording::Names {
                            project: p,
                            daemon: d,
                            files: &files,
                        };
                        memory_history(&m.events, agent, &n, m.partial)
                    })
                    .unwrap_or_default();
                let view = memory_view(&m.memories).with_history(history);
                (
                    cards(&view.long_term.rows),
                    cards(&view.scratchpad.rows),
                    view,
                )
            }
            // Until the daemon answers, the notes the state names, and no scratchpad.
            _ => (
                names
                    .into_iter()
                    .map(|name| Card {
                        name,
                        subtitle: "memory note".into(),
                        body: None,
                    })
                    .collect(),
                Vec::new(),
                MemoryView::default(),
            ),
        };
        let scope = |s: &SkillRef| match s.scope {
            SkillScope::Shared => "shared",
            SkillScope::Agent(_) => "its own",
        };
        let skills = match &self.skills {
            Fetch::Ready(all) => all
                .skills
                .iter()
                .filter(|k| match k.skill.scope {
                    SkillScope::Shared => true,
                    SkillScope::Agent(a) => a == agent,
                })
                .map(|k| {
                    let used = loaded.iter().any(|l| l.skill == k.skill);
                    Card {
                        name: k.skill.name.0.clone(),
                        subtitle: format!(
                            "{} \u{b7} version {}{}",
                            scope(&k.skill),
                            k.version.0,
                            if used { " \u{b7} loaded" } else { "" }
                        ),
                        body: Some(format!(
                            "{}\n\n{}",
                            k.description,
                            without_front_matter(&k.body)
                        )),
                    }
                })
                .collect(),
            _ => loaded
                .iter()
                .map(|l: &x100_core::fold::LoadedSkill| Card {
                    name: l.skill.name.0.clone(),
                    subtitle: format!("{} \u{b7} version {}", scope(&l.skill), l.version.0),
                    body: None,
                })
                .collect(),
        };
        Listed {
            notes,
            scratchpad,
            memory,
            skills,
            trials,
            signals,
        }
    }
}

impl Render for Reflection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let listed = self.listed(cx);

        let card_of = |prefix: &str, i: usize, c: &Card| {
            let body = c.body.as_ref().map(|text| {
                let id: SharedString = format!("{prefix}-{i}").into();
                AnyBody(Markdown::parse(text).render(&id))
            });
            card(c.name.clone(), c.subtitle.clone(), body)
        };
        let memory_cards: Vec<_> = listed
            .notes
            .iter()
            .enumerate()
            .map(|(i, c)| card_of("note", i, c).debug_selector(move || format!("note-{i}")))
            .collect();
        let scratch_cards: Vec<_> = listed
            .scratchpad
            .iter()
            .enumerate()
            .map(|(i, c)| card_of("scratch", i, c).debug_selector(move || format!("scratch-{i}")))
            .collect();
        let skill_cards: Vec<_> = listed
            .skills
            .iter()
            .enumerate()
            .map(|(i, c)| card_of("skill", i, c).debug_selector(move || format!("skill-{i}")))
            .collect();
        let trial_cards: Vec<_> = listed
            .trials
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let lines = [Some(&t.without), Some(&t.with), t.why.as_ref()];
                let body = div()
                    .debug_selector(move || format!("trial-{i}"))
                    .flex()
                    .flex_col()
                    .children(lines.into_iter().flatten().cloned().map(select::text));
                card(
                    t.change.clone(),
                    t.state.clone(),
                    Some(AnyBody(body.into_any_element())),
                )
            })
            .collect();

        let signal_cards: Vec<_> = listed
            .signals
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let colour = if s.good { theme::live() } else { theme::ask() };
                let body = div()
                    .debug_selector(move || format!("signal-{i}"))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_color(colour).child(select::text(s.kind.clone())))
                    .when(!s.words.is_empty(), |d| {
                        d.child(select::text(s.words.clone()))
                    });
                card(
                    s.subtitle.clone(),
                    String::new(),
                    Some(AnyBody(body.into_any_element())),
                )
            })
            .collect();
        // What a memory tier says around its cards: its hint and bounds above, its history below.
        let tier = |s: &x100_client::memory::MemorySection, key: &'static str| {
            let mut above = vec![
                div()
                    .px(px(6.))
                    .text_size(px(theme::SMALL))
                    .text_color(theme::dim())
                    .child(select::text(s.hint.to_owned()))
                    .into_any_element(),
            ];
            if let Some(usage) = &s.usage {
                above.push(
                    div()
                        .px(px(6.))
                        .text_size(px(theme::TINY))
                        .text_color(theme::muted())
                        .debug_selector(move || format!("usage-{key}"))
                        .child(select::text(usage.clone()))
                        .into_any_element(),
                );
            }
            let row = |h: &HistoryRow| {
                select::text(format!("#{} {} {}: {}", h.seq.0, h.at, h.who, h.text))
            };
            let below = div()
                .debug_selector(move || format!("history-{key}"))
                .flex()
                .flex_col()
                .gap(px(2.))
                .px(px(6.))
                .text_size(px(theme::SMALL))
                .text_color(theme::body())
                .child(
                    div()
                        .text_size(px(theme::TINY))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::muted())
                        .child("HISTORY"),
                )
                .children(s.history.iter().map(row))
                .when(s.history.is_empty(), |d| {
                    d.child(div().text_color(theme::dim()).child(s.history_empty))
                })
                .children(listed.memory.history_note().map(|n| {
                    div()
                        .text_size(px(theme::TINY))
                        .text_color(theme::muted())
                        .child(n)
                }))
                .into_any_element();
            (above, vec![below])
        };
        let (long_above, long_below) = tier(&listed.memory.long_term, "long-term");
        let (scratch_above, scratch_below) = tier(&listed.memory.scratchpad, "scratchpad");
        let mut above = [
            long_above,
            scratch_above,
            Vec::new(),
            Vec::new(),
            Vec::new(),
        ];
        let mut below = [
            long_below,
            scratch_below,
            Vec::new(),
            Vec::new(),
            Vec::new(),
        ];
        let notes = [
            self.memories.note(),
            self.memories.note(),
            self.skills.note(),
            self.trials.note(),
            None,
        ];
        let counts = [
            memory_cards.len(),
            scratch_cards.len(),
            skill_cards.len(),
            trial_cards.len(),
            signal_cards.len(),
        ];
        let empties = [
            listed.memory.long_term.empty,
            listed.memory.scratchpad.empty,
            "No skills yet.",
            "No trials about this agent.",
            "Nothing signalled about its work yet.",
        ];
        let mut cards = [
            memory_cards
                .into_iter()
                .map(IntoElement::into_any_element)
                .collect::<Vec<_>>(),
            scratch_cards
                .into_iter()
                .map(IntoElement::into_any_element)
                .collect::<Vec<_>>(),
            skill_cards
                .into_iter()
                .map(IntoElement::into_any_element)
                .collect::<Vec<_>>(),
            trial_cards
                .into_iter()
                .map(IntoElement::into_any_element)
                .collect::<Vec<_>>(),
            signal_cards
                .into_iter()
                .map(IntoElement::into_any_element)
                .collect::<Vec<_>>(),
        ];
        let sections = Section::ALL.map(|section| {
            let i = section as usize;
            let open = self.open[i];
            let name = section.key();
            let head = widgets::disclosure(("section", i), section.title(), counts[i], open)
                .debug_selector(move || format!("section-{name}"))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle(section, cx)))
                .children(notes[i].map(notice::line));
            let body = std::mem::take(&mut cards[i]);
            let (before, after) = (std::mem::take(&mut above[i]), std::mem::take(&mut below[i]));
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(head)
                .when(open, |d| {
                    d.children(before)
                        .children(body)
                        .when(counts[i] == 0, |d| d.child(empty(empties[i])))
                        .children(after)
                })
        });
        div()
            .id("reflection")
            .debug_selector(|| "reflection".into())
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.))
            .children(sections)
    }
}

#[cfg(test)]
mod tests {
    use x100_core::comment::{Comment, Target};
    use x100_core::event::{Envelope, ProjectEvent, Seq};
    use x100_core::id::CommentId;
    use x100_core::party::{Actor, Party};
    use x100_core::signal::SignalKind;

    use super::*;

    /// The builder's comment on an agent's work is a card of its own kind, with the comment's
    /// words under it.
    #[test]
    fn a_steering_comment_is_a_card_in_its_own_words() {
        let f = x100_core::testing::fernleaf();
        let mut p = ProjectState::fold(&f.log).expect("the scenario folds");
        let seq = Seq(p.seq().unwrap().0 + 1);
        p.apply(&Envelope {
            seq,
            at: f.log.last().unwrap().at,
            by: Actor::Builder,
            event: ProjectEvent::Commented(Comment {
                id: CommentId::from_u128(955),
                on: Target::Task(f.site),
                by: Party::Builder,
                body: "The hero image is too tall.".into(),
                in_reply_to: None,
                at: None,
                mentions: vec![],
                evidence: vec![],
                stop: false,
            }),
        })
        .expect("the comment folds");
        let signal = p
            .signals()
            .iter()
            .find(|s| s.kind == SignalKind::SteeringComment)
            .expect("the comment is a signal");
        let card = SignalCard::of(&p, signal);
        assert_eq!(card.kind, "A steering comment from the builder");
        assert!(!card.good);
        assert_eq!(card.words, "The hero image is too tall.");
        assert!(
            card.subtitle
                .starts_with(&format!("weak \u{b7} event {}", seq.0)),
            "{}",
            card.subtitle
        );
    }
}
