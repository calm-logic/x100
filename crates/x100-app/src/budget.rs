//! The Budget tab: spend against the project's budget, the objective's rounds where the project has
//! one, then capacity, then each lead's spend against its own, spend per agent, tokens used, the
//! lab's line, and which lines are stopped at their budget. Capacity is each login's usage
//! windows, the work queued for capacity with why and when it is expected to start, and the
//! machine's free memory and disk against the daemon's floors, which the tab asks the daemon for
//! every few seconds while it is open.

use std::collections::BTreeSet;
use std::time::Duration;

use gpui::{
    AnyElement, Context, ElementId, Entity, FontWeight, Subscription, Task, Window, div,
    prelude::*, px, relative,
};
use x100_client::Change;
use x100_client::capacity::CapacityView;
use x100_client::objective::{self, Rounds};
use x100_core::fold::DaemonPart;
use x100_core::fold::{BudgetLine, BudgetView, CacheSummary, ProjectPart, ProjectState};
use x100_core::id::{AgentId, ProjectId};
use x100_core::money::Money;
use x100_proto::MachineRoom;

use crate::chat::icons;
use crate::select;
use crate::session::{Session, SessionEvent};
use crate::{face, widgets};
use crate::{theme, words};
use x100_core::appearance::Appearance;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetModel {
    pub view: BudgetView,
    /// Every agent by name and look, the CEO first and then in the order they joined.
    pub agents: Vec<(AgentId, String, Appearance)>,
    pub ceo: AgentId,
    pub capacity: CapacityView,
    /// The objective's rounds, if the project has an objective.
    pub rounds: Option<Rounds>,
}

/// How often the open tab asks for the machine's room.
const ROOM_EVERY: Duration = Duration::from_secs(5);

impl BudgetModel {
    pub fn read(
        p: &ProjectState,
        daemon: &x100_core::fold::DaemonState,
        room: Option<&MachineRoom>,
    ) -> Option<BudgetModel> {
        let view = p.budget()?;
        let mut agents: Vec<_> = p.agents().collect();
        let ceo = p.project()?.ceo;
        agents.sort_by_key(|a| (a.id != ceo, a.joined, a.role.clone()));
        Some(BudgetModel {
            ceo,
            capacity: CapacityView::read(p, daemon, room),
            view,
            rounds: Rounds::read(p),
            agents: agents
                .into_iter()
                .map(|a| (a.id, a.role.clone(), a.appearance))
                .collect(),
        })
    }
}

pub struct BudgetTab {
    session: Entity<Session>,
    project: ProjectId,
    model: Option<BudgetModel>,
    room: Option<MachineRoom>,
    /// The rows opened for their details, by key.
    open: BTreeSet<String>,
    _subscription: Subscription,
    _poll: Task<()>,
}

impl BudgetTab {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            let ours = match event {
                SessionEvent::Changed(Change::Project { project, changes }) => {
                    *project == this.project
                        && (changes.parts.contains(&ProjectPart::Budget)
                            || changes.parts.contains(&ProjectPart::Looks))
                }
                SessionEvent::Changed(Change::Reset) => true,
                SessionEvent::Changed(Change::Daemon(changes)) => {
                    changes.parts.contains(&DaemonPart::Usage)
                        || changes.parts.contains(&DaemonPart::Settings)
                        || changes.parts.contains(&DaemonPart::Machines)
                }
                _ => false,
            };
            if ours {
                this.refresh(cx);
            }
        });
        let poll = cx.spawn(async move |this, cx| {
            loop {
                let Ok(client) = this.update(cx, |v, cx| v.session.read(cx).client().clone())
                else {
                    return;
                };
                let room = client.machine_room().await.ok();
                if this
                    .update(cx, |v, cx| {
                        v.room = room;
                        v.refresh(cx);
                    })
                    .is_err()
                {
                    return;
                }
                cx.background_executor().timer(ROOM_EVERY).await;
            }
        });
        let mut view = Self {
            session,
            project,
            model: None,
            room: None,
            open: BTreeSet::new(),
            _subscription: subscription,
            _poll: poll,
        };
        view.refresh(cx);
        view
    }

    pub fn shown(&self) -> Option<&BudgetModel> {
        self.model.as_ref()
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let now = self
            .session
            .read(cx)
            .project(self.project, |p, d| {
                BudgetModel::read(p, d, self.room.as_ref())
            })
            .flatten();
        if now != self.model {
            self.model = now;
            cx.notify();
        }
    }
}

fn share(spent: Money, of: Money) -> u8 {
    if of.micros() == 0 {
        return if spent.micros() > 0 { 100 } else { 0 };
    }
    (u128::from(spent.micros()) * 100 / u128::from(of.micros())).min(100) as u8
}

fn section(title: &'static str) -> impl IntoElement {
    div()
        .mt(px(10.))
        .text_size(px(theme::TINY))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::dim())
        .child(select::text(title.to_uppercase()))
}

/// A name, a meter, and what the line has spent, with a note when it is stopped.
/// A line's face is its agent's, and the lab and a round, which are no agent, have none.
fn line(
    name: String,
    look: Option<Appearance>,
    meter: u8,
    amount: String,
    stopped: Option<&'static str>,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .py(px(6.))
        .text_size(px(theme::TEXT))
        .child(look.map_or_else(|| face::blank(22.), |l| face::face(22., l)))
        .child(
            div()
                .flex_none()
                .w(px(96.))
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(select::text(name)),
        )
        .child(div().flex_1().min_w(px(48.)).child(widgets::meter(meter)))
        .children(stopped.map(|note| {
            div()
                .flex_none()
                .text_size(px(theme::TINY))
                .text_color(theme::error())
                .child(select::text(note))
        }))
        .child(
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_size(px(theme::SMALL))
                .text_color(theme::body())
                .child(select::text(amount)),
        )
}

const CLOCK: &str = r#"<circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/>"#;
const OPEN: &str = r#"<path d="M6 9l6 6 6-6"/>"#;
const SHUT: &str = r#"<path d="M9 6l6 6-6 6"/>"#;

/// A row of the tab: a name, a meter, a short value on the right, and details shown under it
/// once the row is clicked open, so the long words never crowd the meter.
struct Row {
    key: String,
    name: String,
    meter: u8,
    value: String,
    /// When it clears, beside a clock: shown on the row only when it holds work back.
    when: Option<String>,
    /// In the error colour: it holds work back.
    warn: bool,
    details: Vec<String>,
}

impl Row {
    fn new(key: impl Into<String>, name: impl Into<String>, meter: u8, value: String) -> Self {
        Row {
            key: key.into(),
            name: name.into(),
            meter,
            value,
            when: None,
            warn: false,
            details: Vec::new(),
        }
    }

    fn details(mut self, details: impl IntoIterator<Item = String>) -> Self {
        self.details.extend(details);
        self
    }

    fn render(self, open: &BTreeSet<String>, cx: &mut Context<BudgetTab>) -> impl IntoElement {
        let shown = open.contains(&self.key);
        let has = !self.details.is_empty();
        let key = self.key.clone();
        let colour = if self.warn {
            theme::error()
        } else {
            theme::body()
        };
        div()
            .id(ElementId::Name(self.key.into()))
            .flex()
            .flex_col()
            .when(has, |d| {
                d.cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.open.remove(&key) {
                            this.open.insert(key.clone());
                        }
                        cx.notify();
                    }))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .py(px(4.))
                    .text_size(px(theme::TEXT))
                    .child(
                        div()
                            .flex_none()
                            .w(px(96.))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(self.name),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(48.))
                            .child(widgets::meter(self.meter)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .whitespace_nowrap()
                            .text_size(px(theme::SMALL))
                            .text_color(colour)
                            .child(self.value)
                            .children(self.when.map(|when| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(3.))
                                    .ml(px(4.))
                                    .child(icons::drawn(CLOCK, 12.))
                                    .child(when)
                            })),
                    )
                    .child(
                        div().flex_none().w(px(12.)).children(
                            has.then(|| icons::drawn(if shown { OPEN } else { SHUT }, 12.)),
                        ),
                    ),
            )
            .when(shown, |d| {
                d.children(self.details.into_iter().map(|t| {
                    div()
                        .pl(px(106.))
                        .pb(px(2.))
                        .text_size(px(theme::TINY))
                        .text_color(theme::dim())
                        .child(select::text(t))
                }))
            })
    }
}

/// A moment without its seconds: "2 Dec 19:05".
fn short_moment(at: x100_core::time::Timestamp) -> String {
    let full = words::moment(at);
    full.rsplit_once(':')
        .map_or(full.clone(), |(rest, _)| rest.to_owned())
}

/// A login's name without how it signs in or where: "Claude Code".
fn short_login(name: &str) -> &str {
    name.split([',', '(']).next().unwrap_or(name).trim()
}

fn note(text: String) -> impl IntoElement {
    div()
        .text_size(px(theme::SMALL))
        .text_color(theme::dim())
        .child(select::text(text))
}

/// Prompt cache hit rate, session reuse and per-role breakdown.
fn prompt_cache(
    c: &CacheSummary,
    open: &BTreeSet<String>,
    cx: &mut Context<BudgetTab>,
) -> impl IntoElement {
    let mut out = div().flex().flex_col().child(section("Prompt cache"));
    let all = match c.hit_rate {
        Some(rate) => Row::new(
            "cache-all",
            "All",
            rate.value(),
            format!("{}%", rate.value()),
        )
        .details([
            format!("{}% of input tokens read from cache", rate.value()),
            format!("{} of {} turns warm", c.warm_turns, c.turns),
            format!(
                "{} cold starts, {} resumed",
                c.cold_starts, c.resumed_starts
            ),
        ]),
        None => Row::new("cache-all", "All", 0, "none yet".into())
            .details(["No input tokens yet.".to_owned()]),
    };
    out = out.child(all.render(open, cx));
    for r in &c.by_role {
        if r.drivers == 0 && r.usage.all_input() == 0 {
            continue;
        }
        let pct = r.hit_rate.map_or(0, |p| p.value());
        let value = r
            .hit_rate
            .map_or_else(|| "none".into(), |p| format!("{}%", p.value()));
        let drivers = if r.resumed > 0 {
            format!("{} drivers, {} resumed", r.drivers, r.resumed)
        } else {
            format!("{} drivers", r.drivers)
        };
        let row = Row::new(
            format!("cache-{}", r.role.label()),
            r.role.label(),
            pct,
            value,
        )
        .details([
            format!("{} of {} turns warm", r.warm_turns, r.turns),
            drivers,
        ]);
        out = out.child(row.render(open, cx));
    }
    out
}

/// Usage windows by login, the queue, and the machine's room.
fn capacity(
    c: &CapacityView,
    open: &BTreeSet<String>,
    cx: &mut Context<BudgetTab>,
) -> impl IntoElement {
    let mut out = div().flex().flex_col().child(section("Usage windows"));
    for a in &c.allowances {
        out = out.child(
            div()
                .pt(px(4.))
                .text_size(px(theme::SMALL))
                .text_color(theme::muted())
                .child(short_login(&a.name).to_owned()),
        );
        if a.windows.is_empty() {
            out = out.child(note("Reports no windows.".into()));
        }
        for w in &a.windows {
            let value = if w.used >= 100 {
                "spent".to_owned()
            } else {
                format!("{}%", w.used)
            };
            let mut row = Row::new(
                format!("window-{}-{}", a.name, w.name),
                w.name.clone(),
                w.used,
                value,
            )
            .details([format!("{}: {}", a.name, w.summary())])
            .details(w.limit.as_ref().map(|said| format!("It said: {said}")));
            row.warn = w.holding;
            if w.holding {
                row.when = w.resets_at.map(short_moment);
            }
            out = out.child(row.render(open, cx));
        }
    }
    if !c.queue.is_empty() {
        out = out.child(section("Queued"));
    }
    for q in &c.queue {
        out = out.child(
            div()
                .flex()
                .flex_col()
                .py(px(4.))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .text_size(px(theme::TEXT))
                        .child(q.agent.clone())
                        .child(
                            div()
                                .text_color(theme::muted())
                                .child(q.task.clone().unwrap_or_default()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .justify_end()
                                .text_size(px(theme::SMALL))
                                .text_color(theme::ask())
                                .child(q.expected()),
                        ),
                )
                .child(note(q.why.clone())),
        );
    }
    if let Some(m) = &c.machine {
        let drivers = if m.cap == 0 {
            0
        } else {
            (u64::from(m.live) * 100 / u64::from(m.cap)).min(100) as u8
        };
        let free = |r: Option<String>| r.unwrap_or_else(|| "not measured".into());
        let mut memory = Row::new(
            "machine-memory",
            "Memory",
            m.memory_used(),
            free(m.room.map(|r| format!("{} free", r.memory_free))),
        )
        .details([m.memory()]);
        memory.warn = m.memory_low();
        let mut disk = Row::new(
            "machine-disk",
            "Disk",
            m.disk_used(),
            free(m.room.map(|r| format!("{} free", r.disk_free))),
        )
        .details([m.disk()]);
        disk.warn = m.disk_low();
        out = out
            .child(section("Machine"))
            .child(
                Row::new(
                    "machine-drivers",
                    "Drivers",
                    drivers,
                    format!("{}/{}", m.live, m.cap),
                )
                .details([format!("{}: {} of {} drivers live", m.name, m.live, m.cap)])
                .render(open, cx),
            )
            .child(memory.render(open, cx))
            .child(disk.render(open, cx));
    }
    out
}

const AT_BUDGET: &str = "stopped";

/// The objective's section: the best score so far, the round under way against its budget, the
/// curve of the best score against spend, and the rounds, newest first.
pub fn rounds(r: &Rounds) -> AnyElement {
    let dim = |text: String| {
        div()
            .text_size(px(theme::SMALL))
            .text_color(theme::muted())
            .child(text)
    };
    let headline = match &r.best {
        Some(b) => div()
            .flex()
            .items_end()
            .gap(px(8.))
            .child(div().text_size(px(24.)).child(words::score(b.score)))
            .child(div().pb(px(4.)).child(dim(format!(
                "best so far, {}, {}",
                b.detail(),
                words::direction(r.direction)
            )))),
        None => dim(format!("No score yet, {}", words::direction(r.direction))),
    };
    div()
        .debug_selector(|| "objective-rounds".into())
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(section("Objective"))
        .child(headline)
        .children(r.current.map(|now| {
            div()
                .flex()
                .flex_col()
                .when(now.scoring, |d| d.child(dim(now.line())))
                .child(line(
                    format!("Round {}", now.round),
                    None,
                    now.percent(),
                    format!(
                        "{} of {}",
                        words::money(now.spent),
                        words::money(now.budget)
                    ),
                    now.stopped_note(),
                ))
        }))
        .child(curve(r))
        .child(table(r))
        .into_any_element()
}

const CURVE_HEIGHT: f32 = 170.;
/// Room inside the plot's box, so a line at the top or bottom is not drawn on its rim.
const INSET: f32 = 10.;

/// The best score so far as a step line against what was spent, with each round's own score as a
/// dot. The arithmetic is the client's, the same as the terminal's.
fn curve(r: &Rounds) -> AnyElement {
    let Some(plot) = r.plot(1.0, 1.0) else {
        return div()
            .py(px(8.))
            .text_size(px(theme::SMALL))
            .text_color(theme::dim())
            .child("No round has been scored yet.")
            .into_any_element();
    };
    const STROKE: f32 = 2.;
    let segments = plot.steps.windows(2).filter_map(|w| {
        let ((x0, y0), (x1, y1)) = (w[0], w[1]);
        let seg = div().absolute().bg(theme::text());
        if (y0 - y1).abs() < 1e-9 && (x1 - x0).abs() > 1e-9 {
            Some(
                seg.left(relative(x0.min(x1) as f32))
                    .top(relative(y0 as f32))
                    .w(relative((x1 - x0).abs() as f32))
                    .h(px(STROKE))
                    .mt(px(-STROKE / 2.)),
            )
        } else if (x0 - x1).abs() < 1e-9 && (y1 - y0).abs() > 1e-9 {
            Some(
                seg.left(relative(x0 as f32))
                    .top(relative(y0.min(y1) as f32))
                    .h(relative((y1 - y0).abs() as f32))
                    .w(px(STROKE))
                    .ml(px(-STROKE / 2.)),
            )
        } else {
            None
        }
    });
    let segments = segments.enumerate().map(|(i, seg)| {
        let selector = format!("curve-step-{i}");
        seg.debug_selector(move || selector.clone())
    });
    const DOT: f32 = 9.;
    let marks = plot.marks.iter().map(|(round, x, y)| {
        let selector = format!("curve-mark-{round}");
        div()
            .debug_selector(move || selector.clone())
            .absolute()
            .left(relative(*x as f32))
            .top(relative(*y as f32))
            .ml(px(-DOT / 2.))
            .mt(px(-DOT / 2.))
            .size(px(DOT))
            .rounded_full()
            .bg(theme::live())
    });
    let axis = |text: String| {
        div()
            .text_size(px(theme::TINY))
            .text_color(theme::dim())
            .child(text)
    };
    div()
        .debug_selector(|| "objective-curve".into())
        .flex()
        .gap(px(8.))
        .py(px(8.))
        .child(
            div()
                .flex_none()
                .w(px(44.))
                .h(px(CURVE_HEIGHT))
                .flex()
                .flex_col()
                .justify_between()
                .items_end()
                .py(px(INSET - 7.))
                .child(axis(objective::axis(plot.high)))
                .child(axis(objective::axis(plot.low))),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .relative()
                        .h(px(CURVE_HEIGHT))
                        .rounded(px(8.))
                        .bg(theme::raised())
                        .child(
                            div()
                                .absolute()
                                .top(px(INSET))
                                .bottom(px(INSET))
                                .left(px(INSET))
                                .right(px(INSET))
                                .children(segments)
                                .children(marks),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .child(axis("$0".into()))
                        .child(axis(format!("{} spent", words::money(plot.right)))),
                ),
        )
        .into_any_element()
}

/// Column widths of the rounds' table; the summary takes what is left.
const COLUMNS: [(&str, f32); 7] = [
    ("Round", 56.),
    ("Ended", 160.),
    ("Score", 130.),
    ("Best", 64.),
    ("Spent", 76.),
    ("In all", 76.),
    ("Eval", 56.),
];

fn table(r: &Rounds) -> impl IntoElement {
    let cells = |values: [String; 7], colour| {
        div().flex().gap(px(8.)).children(
            values
                .into_iter()
                .zip(COLUMNS)
                .map(move |(v, (_, w))| div().flex_none().w(px(w)).text_color(colour).child(v)),
        )
    };
    let header = div()
        .flex()
        .gap(px(8.))
        .py(px(4.))
        .text_size(px(theme::TINY))
        .text_color(theme::dim())
        .child(cells(
            COLUMNS.map(|(name, _)| name.to_uppercase()),
            theme::dim(),
        ))
        .child(div().flex_1().child("SUMMARY"));
    let rows = r.rows.iter().map(|row| {
        let selector = format!("round-row-{}", row.round);
        div()
            .debug_selector(move || selector.clone())
            .flex()
            .gap(px(8.))
            .py(px(6.))
            .text_size(px(theme::SMALL))
            .child(cells(
                [
                    row.round.to_string(),
                    row.ended.clone(),
                    row.score.clone(),
                    row.best.clone(),
                    row.spent.clone(),
                    row.total.clone(),
                    row.took.clone(),
                ],
                theme::body(),
            ))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .text_color(theme::muted())
                    .children(row.summary.iter().cloned()),
            )
    });
    div()
        .flex()
        .flex_col()
        .pt(px(4.))
        .child(header)
        .children(rows)
}

fn of(line: &BudgetLine) -> String {
    format!(
        "{} / {}",
        words::money(line.spent),
        words::money(line.budget)
    )
}

impl Render for BudgetTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = div()
            .id("budget")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(16.));
        let Some(m) = self.model.clone() else {
            return page;
        };
        let open = self.open.clone();
        let v = &m.view;
        let max = v
            .agents
            .values()
            .map(|s| s.cost.micros())
            .max()
            .unwrap_or(0)
            .max(1);
        let name = |id: AgentId| {
            m.agents
                .iter()
                .find(|(a, ..)| *a == id)
                .map_or_else(|| "An agent".into(), |(_, n, _)| n.clone())
        };
        let look = |id: AgentId| m.agents.iter().find(|(a, ..)| *a == id).map(|(.., l)| *l);
        let u = &v.usage;
        let tokens = format!(
            "{} tokens: {} in, {} out, {} read from cache, {} written to cache",
            words::tokens(u.all_input() + u.output),
            words::tokens(u.input),
            words::tokens(u.output),
            words::tokens(u.cache_read),
            words::tokens(u.cache_write_short + u.cache_write_long),
        );
        let total = Row::new(
            "total",
            "Budget",
            share(v.project.spent, v.project.budget),
            format!(
                "{} / {}",
                words::money(v.project.spent),
                words::money(v.project.budget)
            ),
        )
        .details([
            tokens,
            "The most the team may spend on models for this whole project.".to_owned(),
        ]);
        page.child(
            div()
                .text_size(px(30.))
                .child(select::text(words::money(v.project.spent))),
        )
        .child(total.render(&open, cx))
        .when(v.project.stopped, |d| {
            d.child(
                div()
                    .text_size(px(theme::SMALL))
                    .text_color(theme::error())
                    .child(select::text(
                        "The project has reached its budget. No new turns start until it is raised.",
                    )),
            )
        })
        .children(m.rounds.as_ref().map(rounds))
        .child(prompt_cache(&v.cache, &open, cx))
        .child(capacity(&m.capacity, &open, cx))
        .child(section("Leads"))
        .children(v.leads.iter().map(|(id, l)| {
            line(
                name(*id),
                look(*id),
                share(l.spent, l.budget),
                of(l),
                l.stopped.then_some(AT_BUDGET),
            )
        }))
        .when(v.leads.is_empty(), |d| {
            d.child(
                div()
                    .text_size(px(theme::SMALL))
                    .text_color(theme::dim())
                    .child("No leads yet."),
            )
        })
        .child(section("Lab"))
        .child(line(
            "Lab".into(),
            None,
            share(v.lab.spent, v.lab.budget),
            of(&v.lab),
            v.lab.stopped.then_some(AT_BUDGET),
        ))
        .child(section("Spend by agent"))
        .children(m.agents.iter().map(|(id, role, look)| {
            let spent = v.agents.get(id).map_or(Money::ZERO, |s| s.cost);
            line(
                role.clone(),
                Some(*look),
                (u128::from(spent.micros()) * 100 / u128::from(max)) as u8,
                words::money(spent),
                None,
            )
        }))
    }
}
