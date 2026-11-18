//! The Budget tab: spend against the project's budget, each lead's spend against its own, spend per
//! agent, tokens used, the lab's line, and which lines are stopped at their budget. Beside the
//! money, capacity: each login's usage windows, the work queued for capacity with why and when it
//! is expected to start, and the machine's free memory and disk against the daemon's floors,
//! which the tab asks the daemon for every few seconds while it is open.

use std::time::Duration;

use gpui::{Context, Entity, FontWeight, Subscription, Task, Window, div, prelude::*, px};
use x100_client::Change;
use x100_client::capacity::CapacityView;
use x100_core::fold::DaemonPart;
use x100_core::fold::{BudgetLine, BudgetView, ProjectPart, ProjectState};
use x100_core::id::{AgentId, ProjectId};
use x100_core::money::Money;
use x100_proto::MachineRoom;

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
        .mt(px(10.))
        .text_size(px(theme::TINY))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::dim())
        .child(title.to_uppercase())
}

/// A name, a meter, and what the line has spent, with a note when it is stopped.
/// A line's face is its agent's, and the lab, which is no agent, has none.
fn line(
    name: String,
    look: Option<Appearance>,
    meter: u8,
    amount: String,
    stopped: bool,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .py(px(6.))
        .text_size(px(theme::TEXT))
        .child(look.map_or_else(|| face::blank(22.), |l| face::face(22., l)))
        .child(div().flex_none().w(px(120.)).child(name))
        .child(div().flex_1().child(widgets::meter(meter)))
        .when(stopped, |d| {
            d.child(
                div()
                    .flex_none()
                    .text_size(px(theme::TINY))
                    .text_color(theme::error())
                    .child("Stopped at its budget"),
            )
        })
        .child(
            div()
                .flex_none()
                .w(px(150.))
                .flex()
                .justify_end()
                .text_color(theme::body())
                .child(amount),
        )
}

/// A name, a meter and words beside it, in the error colour when it holds work back.
fn gauge(name: String, meter: u8, words: String, warn: bool) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .py(px(4.))
        .text_size(px(theme::TEXT))
        .child(div().flex_none().w(px(120.)).child(name))
        .child(div().flex_1().child(widgets::meter(meter)))
        .child(
            div()
                .flex_none()
                .w(px(300.))
                .flex()
                .justify_end()
                .text_size(px(theme::SMALL))
                .text_color(if warn { theme::error() } else { theme::body() })
                .child(words),
        )
}

fn note(text: String) -> impl IntoElement {
    div()
        .text_size(px(theme::SMALL))
        .text_color(theme::dim())
        .child(text)
}

/// Usage windows by login, the queue, and the machine's room.
fn capacity(c: &CapacityView) -> impl IntoElement {
    let mut out = div().flex().flex_col().child(section("Usage windows"));
    for a in &c.allowances {
        out = out.child(
            div()
                .pt(px(4.))
                .text_size(px(theme::SMALL))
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
            .gap(px(4.))
            .p(px(16.));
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
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(30.))
                        .child(words::money(v.project.spent)),
                )
                .child(
                    div()
                        .pb(px(5.))
                        .text_size(px(15.))
                        .text_color(theme::muted())
                        .child(format!(
                            "spent of this project's {} budget",
                            words::money(v.project.budget)
                        )),
                ),
        )
        .child(widgets::meter(share(v.project.spent, v.project.budget)).h(px(5.)))
        .when(v.project.stopped, |d| {
            d.child(
                div()
                    .text_size(px(theme::SMALL))
                    .text_color(theme::error())
                    .child("The project has reached its budget. No new turns start until it is raised."),
            )
        })
        .child(
            div()
                .mt(px(6.))
                .text_size(px(theme::TINY))
                .text_color(theme::dim())
                .child(format!(
                    "The budget is the most the team may spend on models for this whole project, a one-off total. {} tokens so far: {} in, {} out, {} read from cache, {} written to cache.",
                    words::tokens(u.all_input() + u.output),
                    words::tokens(u.input),
                    words::tokens(u.output),
                    words::tokens(u.cache_read),
                    words::tokens(u.cache_write_short + u.cache_write_long),
                )),
        )
        .child(capacity(&m.capacity))
        .child(section("Leads"))
        .children(v.leads.iter().map(|(id, l)| {
            line(
                name(*id),
                look(*id),
                share(l.spent, l.budget),
                of(l),
                l.stopped,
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
            v.lab.stopped,
        ))
        .child(section("Spend by agent"))
        .children(m.agents.iter().map(|(id, role, look)| {
            let spent = v.agents.get(id).map_or(Money::ZERO, |s| s.cost);
            line(
                role.clone(),
                Some(*look),
                (u128::from(spent.micros()) * 100 / u128::from(max)) as u8,
                words::money(spent),
                false,
            )
        }))
    }
}
