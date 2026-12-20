use std::time::{Duration, Instant};

use crate::zoom::px;
use gpui::{
    Context, ElementId, Entity, EventEmitter, FontWeight, Subscription, Task, Window, div,
    prelude::*,
};
use x100_client::Change;
use x100_client::tool_usage::{Column, ESTIMATE, Sort, call_label, share, sorted};
use x100_core::fold::ProjectPart;
use x100_core::id::{AgentId, ProjectId};
use x100_core::thread::ThreadKey;
use x100_core::tool_usage::{CallRow, Row, ToolUsage};
use x100_proto::ReadToolUsage;

use crate::select;
use crate::session::{Session, SessionEvent};
use crate::tabs::Open;
use crate::widgets;
use crate::{theme, words};

const POLL: Duration = Duration::from_secs(5);
const REFRESH: Duration = Duration::from_secs(30);
const COUNT_WIDTH: f32 = 60.;
const NAME_WIDTH: f32 = 120.;

pub struct ToolUsageView {
    session: Entity<Session>,
    project: ProjectId,
    agent: Option<AgentId>,
    usage: Option<ToolUsage>,
    failed: Option<String>,
    sort: Sort,
    stale: bool,
    asked: Option<Instant>,
    _subscription: Subscription,
    _poll: Task<()>,
}

impl EventEmitter<Open> for ToolUsageView {}

impl ToolUsageView {
    pub fn new(
        session: Entity<Session>,
        project: ProjectId,
        agent: Option<AgentId>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe(&session, move |this, _, event, _| {
            let ours = match event {
                SessionEvent::Changed(Change::Project { project, changes }) => {
                    *project == this.project && changes.parts.contains(&ProjectPart::Budget)
                }
                SessionEvent::Changed(Change::Reset) => true,
                _ => false,
            };
            this.stale |= ours;
        });
        let poll = cx.spawn(async move |this, cx| {
            loop {
                if this.update(cx, |this, cx| this.ask(cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(POLL).await;
            }
        });
        Self {
            session,
            project,
            agent,
            usage: None,
            failed: None,
            sort: Sort::default(),
            stale: true,
            asked: None,
            _subscription: subscription,
            _poll: poll,
        }
    }

    pub fn shown(&self) -> Option<&ToolUsage> {
        self.usage.as_ref()
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        let due = self.asked.is_none_or(|at| at.elapsed() >= REFRESH);
        if !self.stale || !due {
            return;
        }
        self.stale = false;
        self.asked = Some(Instant::now());
        let client = self.session.read(cx).client().clone();
        let asked = ReadToolUsage {
            project: self.project,
            agent: self.agent,
        };
        cx.spawn(async move |this, cx| {
            let read = client.request(asked).await.map_err(|e| e.to_string());
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok(usage) => {
                        this.usage = Some(usage);
                        this.failed = None;
                    }
                    Err(why) => this.failed = Some(why),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn agent_name(&self, agent: AgentId, cx: &gpui::App) -> String {
        self.session
            .read(cx)
            .project(self.project, |p, _| {
                if p.project().is_some_and(|project| project.lead == agent) {
                    "Project agent".to_owned()
                } else {
                    p.name_of(agent)
                }
            })
            .unwrap_or_default()
    }
}

fn section(title: &'static str) -> impl IntoElement {
    div()
        .mt(px(10.))
        .text_size(px(theme::TINY))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::dim())
        .child(select::text(title.to_uppercase()))
}

fn count(width: f32, text: String) -> gpui::Div {
    div()
        .flex_none()
        .w(px(width))
        .flex()
        .justify_end()
        .whitespace_nowrap()
        .child(select::text(text))
}

fn name(width: Option<f32>, text: String) -> gpui::Div {
    let cell = div()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(select::text(text));
    match width {
        Some(w) => cell.flex_none().w(px(w)),
        None => cell.flex_1().min_w(px(48.)),
    }
}

impl ToolUsageView {
    fn heading(
        &self,
        id: &'static str,
        first: &'static str,
        piped: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sort = self.sort;
        let press = |column: Column, label: &'static str, width: Option<f32>| {
            let mut cell = widgets::clickable(ElementId::Name(format!("{id}-{label}").into()))
                .text_color(theme::dim())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.sort = this.sort.pressed(column);
                    cx.notify();
                }))
                .child(format!("{label}{}", sort.arrow(column)));
            cell = match width {
                Some(w) => cell.flex_none().w(px(w)).flex().justify_end(),
                None => cell.flex_1().min_w(px(48.)),
            };
            cell
        };
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .pt(px(6.))
            .text_size(px(theme::TINY))
            .child(press(Column::Name, first, None))
            .child(press(Column::Calls, "Calls", Some(COUNT_WIDTH)))
            .child(press(Column::Result, "Result", Some(COUNT_WIDTH)))
            .child(press(Column::Carried, "Carried", Some(COUNT_WIDTH)))
            .child(count(COUNT_WIDTH, "Share".into()).text_color(theme::dim()))
            .child(
                count(
                    COUNT_WIDTH,
                    if piped { "Piped".into() } else { String::new() },
                )
                .text_color(theme::dim()),
            )
    }

    fn table(
        &self,
        id: &'static str,
        first: &'static str,
        rows: &[Row],
        input: u64,
        piped: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .debug_selector(move || id.to_owned())
            .child(self.heading(id, first, piped, cx))
            .children(sorted(rows, self.sort).into_iter().map(|row| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .py(px(3.))
                    .text_size(px(theme::SMALL))
                    .text_color(theme::body())
                    .child(name(None, row.name.clone()))
                    .child(count(COUNT_WIDTH, row.calls.to_string()))
                    .child(count(COUNT_WIDTH, words::tokens(row.result_tokens)))
                    .child(count(COUNT_WIDTH, words::tokens(row.carried_tokens)))
                    .child(count(COUNT_WIDTH, share(row.carried_tokens, input)))
                    .child(count(
                        COUNT_WIDTH,
                        if piped {
                            row.trimmed.to_string()
                        } else {
                            String::new()
                        },
                    ))
            }))
    }

    fn call_heading(&self) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .pt(px(6.))
            .text_size(px(theme::TINY))
            .text_color(theme::dim())
            .when(self.agent.is_none(), |d| {
                d.child(name(Some(NAME_WIDTH), "Agent".into()))
            })
            .child(name(Some(100.), "When".into()))
            .child(name(None, "Call".into()))
            .child(count(COUNT_WIDTH, "Result".into()))
            .child(count(COUNT_WIDTH, "Carried".into()))
    }

    fn call(&self, n: usize, call: &CallRow, cx: &mut Context<Self>) -> impl IntoElement {
        let key = call.thread.parse::<ThreadKey>().ok();
        let who = self.agent_name(call.agent, cx);
        widgets::clickable(ElementId::Name(format!("top-call-{n}").into()))
            .flex()
            .items_center()
            .gap(px(10.))
            .py(px(3.))
            .text_size(px(theme::SMALL))
            .text_color(theme::body())
            .when_some(key, |d, key| {
                let call = call.call.clone();
                d.on_click(cx.listener(move |this, _, _, cx| {
                    this.session.update(cx, |s, _| {
                        s.call_jump = Some((key.clone(), call.clone(), Instant::now()));
                    });
                    cx.emit(Open::Run(key.clone()))
                }))
            })
            .when(self.agent.is_none(), |d| {
                d.child(name(Some(NAME_WIDTH), who))
            })
            .child(name(Some(100.), crate::budget::short_moment(call.at)))
            .child(name(None, call_label(call)))
            .child(count(COUNT_WIDTH, words::tokens(call.result_tokens)))
            .child(count(COUNT_WIDTH, words::tokens(call.carried_tokens)))
    }
}

impl Render for ToolUsageView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = div().flex().flex_col().child(section("Tool calls"));
        if let Some(why) = self.failed.clone() {
            return page.child(note(format!("Could not read tool usage: {why}")));
        }
        let Some(usage) = self.usage.clone() else {
            return page.child(note("Reading tool usage.".into()));
        };
        if usage.total.calls == 0 {
            return page.child(note("No tool calls yet.".into()));
        }
        let input = usage.input_tokens;
        page.child(note(format!(
            "{ESTIMATE} Carried is the result times the later requests that read it."
        )))
        .child(self.table("tools-by-tool", "Tool", &usage.by_tool, input, false, cx))
        .child(section("Shell programs"))
        .child(self.table(
            "tools-by-program",
            "Program",
            &usage.by_program,
            input,
            true,
            cx,
        ))
        .child(section("Top calls"))
        .child(self.call_heading())
        .children(
            usage
                .top_calls
                .iter()
                .enumerate()
                .map(|(n, call)| self.call(n, call, cx).into_any_element())
                .collect::<Vec<_>>(),
        )
    }
}

fn note(text: String) -> impl IntoElement {
    div()
        .py(px(2.))
        .text_size(px(theme::SMALL))
        .text_color(theme::dim())
        .child(select::text(text))
}
