use std::cell::Cell;
use std::rc::Rc;

use gpui::{App, Bounds, Pixels, Rgba, SharedString, Window, canvas, div, prelude::*};
use x100_client::roadmap::Status;
use x100_core::fold::{DaemonState, ProjectState, RunPhase};
use x100_core::harness::ModelName;
use x100_core::id::{HarnessId, TaskId};
use x100_core::thread::{ThreadInfo, ThreadKey, ThreadState};

use crate::chat::{self, ProviderGroup, Side, icons};
use crate::zoom::px;
use crate::{select, theme, widgets};

const RING: f32 = 1.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskGlyph {
    Open,
    Done,
    Dropped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Symbol {
    Agent(Option<ProviderGroup>),
    Task(TaskGlyph),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    pub symbol: Symbol,
    pub badge: Rgba,
}

impl Face {
    pub fn agent(provider: Option<ProviderGroup>, badge: Rgba) -> Self {
        Self {
            symbol: Symbol::Agent(provider),
            badge,
        }
    }

    pub fn of_run(p: &ProjectState, d: &DaemonState, key: &ThreadKey) -> Option<Self> {
        let run = p.run(key.run)?;
        let lease = run.latest().and_then(|l| p.lease(l));
        let provider = lease.and_then(|l| provider(d, l.grant.harness, &l.grant.model));
        Some(Self::agent(
            provider,
            phase_colour(p.phase_of_run(key.run)?),
        ))
    }

    pub fn of_child(self, d: &DaemonState, info: &ThreadInfo, is_active: bool) -> Self {
        let own = info
            .harness
            .zip(info.model.clone())
            .and_then(|(harness, model)| provider(d, harness, &ModelName(model)));
        let badge = match info.state {
            _ if is_active => RunPhase::Working,
            ThreadState::Failed => RunPhase::Failed,
            _ => RunPhase::Ended,
        };
        Self {
            symbol: own.map_or(self.symbol, |p| Symbol::Agent(Some(p))),
            badge: phase_colour(badge),
        }
    }

    pub fn of_task(p: &ProjectState, task: TaskId) -> Option<Self> {
        let status = Status::of(p, p.task(task)?);
        let glyph = match status {
            Status::Done => TaskGlyph::Done,
            Status::Failed | Status::Cancelled => TaskGlyph::Dropped,
            _ => TaskGlyph::Open,
        };
        Some(Self {
            symbol: Symbol::Task(glyph),
            badge: crate::tasks::status_colour(status),
        })
    }

    pub fn draw(&self, size: f32) -> gpui::Div {
        let icon = match &self.symbol {
            Symbol::Agent(None | Some(ProviderGroup::Custom(_))) => {
                icons::drawn(icons::AGENT, size).into_any_element()
            }
            Symbol::Agent(Some(provider)) => chat::provider_icon(provider, size),
            Symbol::Task(glyph) => {
                let paths = match glyph {
                    TaskGlyph::Open => icons::TASK_OPEN,
                    TaskGlyph::Done => icons::TASK,
                    TaskGlyph::Dropped => icons::TASK_DROPPED,
                };
                icons::drawn(paths, size).into_any_element()
            }
        };
        let badge = (size * 0.42).max(6.) + 2. * RING;
        div().relative().flex_none().child(icon).child(
            widgets::dot(badge, self.badge)
                .border(px(RING))
                .border_color(theme::bg())
                .absolute()
                .right(px(-2. - RING))
                .bottom(px(-2. - RING)),
        )
    }
}

fn provider(d: &DaemonState, harness: HarnessId, model: &ModelName) -> Option<ProviderGroup> {
    Some(ProviderGroup::for_model(model, &d.harness(harness)?.kind))
}

pub(crate) fn phase_colour(phase: RunPhase) -> Rgba {
    match phase {
        RunPhase::Working => theme::link(),
        RunPhase::Failed => theme::error(),
        RunPhase::Waiting | RunPhase::Opened | RunPhase::Warm | RunPhase::Ended => theme::dim(),
    }
}

pub type Facts = Vec<(&'static str, String)>;

#[derive(Default)]
struct Opened {
    is_open: bool,
    at: Rc<Cell<Bounds<Pixels>>>,
}

#[derive(IntoElement)]
pub struct FaceButton {
    id: &'static str,
    face: Face,
    size: f32,
    facts: Facts,
}

impl FaceButton {
    pub fn new(id: &'static str, face: Face, size: f32, facts: Facts) -> Self {
        Self {
            id,
            face,
            size,
            facts,
        }
    }
}

impl RenderOnce for FaceButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            face,
            size,
            facts,
        } = self;
        let opened = window.use_keyed_state(id, cx, |_, _| Opened::default());
        let is_open = opened.read(cx).is_open;
        let at = opened.read(cx).at.clone();
        let seen = at.clone();
        let (toggled, escaped, left) = (opened.clone(), opened.clone(), opened);
        let button = if is_open {
            widgets::clickable_active(id, true)
                .role(gpui::Role::Button)
                .aria_label("Close details")
                .bg(theme::selected())
        } else {
            widgets::tipped(widgets::clickable(id), "Details".into())
        };
        let button = widgets::reachable(button)
            .flex_none()
            .size(px(24.))
            .rounded(px(7.))
            .flex()
            .items_center()
            .justify_center()
            .debug_selector(move || id.into())
            .on_click(move |_, _, cx| {
                toggled.update(cx, |o, cx| {
                    o.is_open = !o.is_open;
                    cx.notify();
                })
            })
            .on_key_down(move |event, _, cx| {
                if event.keystroke.key == "escape" && escaped.read(cx).is_open {
                    cx.stop_propagation();
                    close(&escaped, cx);
                }
            })
            .child(
                canvas(move |bounds, _, _| seen.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .child(face.draw(size));
        div()
            .relative()
            .flex_none()
            .child(button)
            .when(is_open, |d| {
                d.child(chat::popover(
                    Side::Below,
                    panel(id, facts),
                    move |event, _, cx| {
                        if !at.get().contains(&event.position) {
                            close(&left, cx);
                        }
                    },
                ))
            })
    }
}

fn close(opened: &gpui::Entity<Opened>, cx: &mut App) {
    opened.update(cx, |o, cx| {
        o.is_open = false;
        cx.notify();
    });
}

fn panel(id: &'static str, facts: Facts) -> impl IntoElement {
    div()
        .debug_selector(move || format!("{id}-details"))
        .flex()
        .flex_col()
        .gap(px(6.))
        .max_w(px(360.))
        .px(px(12.))
        .py(px(10.))
        .rounded(px(10.))
        .bg(theme::raised())
        .text_size(px(theme::SMALL))
        .children(facts.into_iter().map(|(name, value)| {
            div()
                .flex()
                .gap(px(12.))
                .child(
                    div()
                        .flex_none()
                        .w(px(64.))
                        .text_color(theme::muted())
                        .child(name),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_color(theme::text())
                        .child(select::text(SharedString::from(value))),
                )
        }))
}
