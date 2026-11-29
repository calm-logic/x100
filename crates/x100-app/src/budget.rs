//! The Budget tab: spend against the project's budget, the objective's rounds where the project has
//! one, then capacity, then each lead's spend against its own, spend per agent, tokens used, the
//! lab's line, and which lines are stopped at their budget. Capacity is each login's usage
//! windows, the work queued for capacity with why and when it is expected to start, and the
//! machine's free memory and disk against the daemon's floors, which the tab asks the daemon for
//! every few seconds while it is open.

use std::time::Duration;

use gpui::{
    AnyElement, Context, Entity, FontWeight, Subscription, Task, Window, div, prelude::*, relative,
};
use x100_client::Change;
use x100_client::capacity::CapacityView;
use x100_client::objective::{self, Rounds};
use x100_core::fold::DaemonPart;
use x100_core::fold::{BudgetLine, BudgetView, CacheSummary, ProjectPart, ProjectState};
use x100_core::id::{AgentId, ProjectId};
use x100_core::money::Money;
use x100_proto::MachineRoom;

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
        .mt(crate::theme::px(10.))
        .text_size(crate::theme::px(theme::TINY))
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
        .gap(crate::theme::px(12.))
        .py(crate::theme::px(6.))
        .text_size(crate::theme::px(theme::TEXT))
        .child(look.map_or_else(|| face::blank(22.), |l| face::face(22., l)))
        .child(
            div()
                .flex_none()
                .w(crate::theme::px(120.))
                .child(select::text(name)),
        )
        .child(div().flex_1().child(widgets::meter(meter)))
        .children(stopped.map(|note| {
            div()
                .flex_none()
                .text_size(crate::theme::px(theme::TINY))
                .text_color(theme::error())
                .child(select::text(note))
        }))
        .child(
            div()
                .flex_none()
                .w(crate::theme::px(150.))
                .flex()
                .justify_end()
                .text_color(theme::body())
                .child(select::text(amount)),
        )
}

/// A name, a meter and words beside it, in the error colour when it holds work back.
fn gauge(name: String, meter: u8, words: String, warn: bool) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(crate::theme::px(12.))
        .py(crate::theme::px(4.))
        .text_size(crate::theme::px(theme::TEXT))
        .child(
            div()
                .flex_none()
                .w(crate::theme::px(120.))
                .child(select::text(name)),
        )
        .child(div().flex_1().child(widgets::meter(meter)))
        .child(
            div()
                .flex_none()
                .w(crate::theme::px(300.))
                .flex()
                .justify_end()
                .text_size(crate::theme::px(theme::SMALL))
                .text_color(if warn { theme::error() } else { theme::body() })
                .child(select::text(words)),
        )
}

fn note(text: String) -> impl IntoElement {
    div()
        .text_size(crate::theme::px(theme::SMALL))
        .text_color(theme::dim())
        .child(select::text(text))
}

/// Prompt cache hit rate, session reuse and per-role breakdown.
fn prompt_cache(c: &CacheSummary) -> impl IntoElement {
    let headline = match c.hit_rate {
        Some(rate) => format!(
            "{}% of input tokens read from cache · {} of {} turns warm · {} cold, {} resumed starts",
            rate.value(),
            c.warm_turns,
            c.turns,
            c.cold_starts,
            c.resumed_starts
        ),
        None => "No input tokens yet.".into(),
    };
    let mut out = div()
        .flex()
        .flex_col()
        .child(section("Prompt cache"))
        .child(note(headline));
    for r in &c.by_role {
        if r.drivers == 0 && r.usage.all_input() == 0 {
            continue;
        }
        let pct = r.hit_rate.map_or(0, |p| p.value());
        let rate = r.hit_rate.map_or_else(
            || "no input".into(),
            |p| format!("{}% cache hit", p.value()),
        );
        let starts = if r.resumed > 0 {
            format!("{} drivers ({} resumed)", r.drivers, r.resumed)
        } else {
            format!("{} drivers", r.drivers)
        };
        let detail = format!(
            "{rate} · {}/{} turns warm · {starts}",
            r.warm_turns, r.turns
        );
        out = out.child(gauge(r.role.label().into(), pct, detail, false));
    }
    out
}

/// Usage windows by login, the queue, and the machine's room.
fn capacity(c: &CapacityView) -> impl IntoElement {
    let mut out = div().flex().flex_col().child(section("Usage windows"));
    for a in &c.allowances {
        out = out.child(
            div()
                .pt(crate::theme::px(4.))
                .text_size(crate::theme::px(theme::SMALL))
                .text_color(theme::muted())
                .child(a.name.clone()),
        );
        if a.windows.is_empty() {
            out = out.child(note(
                "Its harness reports no windows; x100 learns of a limit when a turn stops on one."
                    .into(),
            ));
        }
        for w in &a.windows {
            out = out.child(gauge(w.name.clone(), w.used, w.summary(), w.holding));
            if let Some(said) = &w.limit {
                out = out.child(note(format!("It said: {said}")));
            }
        }
    }
    out = out.child(section("Queued"));
    if c.queue.is_empty() {
        out = out.child(note("Nothing is waiting for capacity.".into()));
    }
    for q in &c.queue {
        out = out.child(
            div()
                .flex()
                .flex_col()
                .py(crate::theme::px(4.))
                .child(
                    div()
                        .flex()
                        .gap(crate::theme::px(8.))
                        .text_size(crate::theme::px(theme::TEXT))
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
                                .text_size(crate::theme::px(theme::SMALL))
                                .text_color(theme::ask())
                                .child(q.expected()),
                        ),
                )
                .child(note(q.why.clone())),
        );
    }
    if let Some(m) = &c.machine {
        out = out
            .child(section("Machine"))
            .child(note(format!(
                "{}: {} of {} drivers live",
                m.name, m.live, m.cap
            )))
            .child(gauge(
                "Memory".into(),
                m.memory_used(),
                m.memory(),
                m.memory_low(),
            ))
            .child(gauge("Disk".into(), m.disk_used(), m.disk(), m.disk_low()));
    }
    out
}

const AT_BUDGET: &str = "Stopped at its budget";

/// The objective's section: the best score so far, the round under way against its budget, the
/// curve of the best score against spend, and the rounds, newest first.
pub fn rounds(r: &Rounds) -> AnyElement {
    let dim = |text: String| {
        div()
            .text_size(crate::theme::px(theme::SMALL))
            .text_color(theme::muted())
            .child(text)
    };
    let headline = match &r.best {
        Some(b) => div()
            .flex()
            .items_end()
            .gap(crate::theme::px(8.))
            .child(
                div()
                    .text_size(crate::theme::px(24.))
                    .child(words::score(b.score)),
            )
            .child(div().pb(crate::theme::px(4.)).child(dim(format!(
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
        .gap(crate::theme::px(4.))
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
            .py(crate::theme::px(8.))
            .text_size(crate::theme::px(theme::SMALL))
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
                    .h(crate::theme::px(STROKE))
                    .mt(crate::theme::px(-STROKE / 2.)),
            )
        } else if (x0 - x1).abs() < 1e-9 && (y1 - y0).abs() > 1e-9 {
            Some(
                seg.left(relative(x0 as f32))
                    .top(relative(y0.min(y1) as f32))
                    .h(relative((y1 - y0).abs() as f32))
                    .w(crate::theme::px(STROKE))
                    .ml(crate::theme::px(-STROKE / 2.)),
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
            .ml(crate::theme::px(-DOT / 2.))
            .mt(crate::theme::px(-DOT / 2.))
            .size(crate::theme::px(DOT))
            .rounded_full()
            .bg(theme::live())
    });
    let axis = |text: String| {
        div()
            .text_size(crate::theme::px(theme::TINY))
            .text_color(theme::dim())
            .child(text)
    };
    div()
        .debug_selector(|| "objective-curve".into())
        .flex()
        .gap(crate::theme::px(8.))
        .py(crate::theme::px(8.))
        .child(
            div()
                .flex_none()
                .w(crate::theme::px(44.))
                .h(crate::theme::px(CURVE_HEIGHT))
                .flex()
                .flex_col()
                .justify_between()
                .items_end()
                .py(crate::theme::px(INSET - 7.))
                .child(axis(objective::axis(plot.high)))
                .child(axis(objective::axis(plot.low))),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap(crate::theme::px(4.))
                .child(
                    div()
                        .relative()
                        .h(crate::theme::px(CURVE_HEIGHT))
                        .rounded(crate::theme::px(8.))
                        .bg(theme::raised())
                        .child(
                            div()
                                .absolute()
                                .top(crate::theme::px(INSET))
                                .bottom(crate::theme::px(INSET))
                                .left(crate::theme::px(INSET))
                                .right(crate::theme::px(INSET))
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
        div()
            .flex()
            .gap(crate::theme::px(8.))
            .children(values.into_iter().zip(COLUMNS).map(move |(v, (_, w))| {
                div()
                    .flex_none()
                    .w(crate::theme::px(w))
                    .text_color(colour)
                    .child(v)
            }))
    };
    let header = div()
        .flex()
        .gap(crate::theme::px(8.))
        .py(crate::theme::px(4.))
        .text_size(crate::theme::px(theme::TINY))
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
            .gap(crate::theme::px(8.))
            .py(crate::theme::px(6.))
            .text_size(crate::theme::px(theme::SMALL))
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
        .pt(crate::theme::px(4.))
        .child(header)
        .children(rows)
}

fn of(line: &BudgetLine) -> String {
    format!(
        "{} of {}",
        words::money(line.spent),
        words::money(line.budget)
    )
}

impl Render for BudgetTab {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let page = div()
            .id("budget")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(crate::theme::px(4.))
            .p(crate::theme::px(16.));
        let Some(m) = self.model.clone() else {
            return page;
        };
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
        page.child(
            div()
                .flex()
                .items_end()
                .gap(crate::theme::px(8.))
                .child(
                    div()
                        .text_size(crate::theme::px(30.))
                        .child(select::text(words::money(v.project.spent))),
                )
                .child(
                    div()
                        .pb(crate::theme::px(5.))
                        .text_size(crate::theme::px(15.))
                        .text_color(theme::muted())
                        .child(select::text(format!(
                            "spent of this project's {} budget",
                            words::money(v.project.budget)
                        ))),
                ),
        )
        .child(widgets::meter(share(v.project.spent, v.project.budget)).h(crate::theme::px(5.)))
        .when(v.project.stopped, |d| {
            d.child(
                div()
                    .text_size(crate::theme::px(theme::SMALL))
                    .text_color(theme::error())
                    .child(select::text(
                        "The project has reached its budget. No new turns start until it is raised.",
                    )),
            )
        })
        .child(
            div()
                .mt(crate::theme::px(6.))
                .text_size(crate::theme::px(theme::TINY))
                .text_color(theme::dim())
                .child(select::text(format!(
                    "The budget is the most the team may spend on models for this whole project, a one-off total. {} tokens so far: {} in, {} out, {} read from cache, {} written to cache.",
                    words::tokens(u.all_input() + u.output),
                    words::tokens(u.input),
                    words::tokens(u.output),
                    words::tokens(u.cache_read),
                    words::tokens(u.cache_write_short + u.cache_write_long),
                ))),
        )
        .children(m.rounds.as_ref().map(rounds))
        .child(prompt_cache(&v.cache))
        .child(capacity(&m.capacity))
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
                    .text_size(crate::theme::px(theme::SMALL))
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
