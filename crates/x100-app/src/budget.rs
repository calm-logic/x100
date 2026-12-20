use std::collections::BTreeSet;
use std::time::Duration;

use crate::zoom::px;
use gpui::{
    Context, ElementId, Entity, EventEmitter, FontWeight, Subscription, Task, Window, div,
    prelude::*,
};
use x100_client::Change;
use x100_client::capacity::CapacityView;
use x100_core::fold::DaemonPart;
use x100_core::fold::{AgentGroup, BudgetView, CacheSummary, ProjectPart, ProjectState};
use x100_core::id::{AgentId, ProjectId};
use x100_proto::MachineRoom;

use crate::chat::icons;
use crate::select;
use crate::session::{Session, SessionEvent};
use crate::tabs::Open;
use crate::tool_usage::ToolUsageView;
use crate::widgets;
use crate::{theme, words};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetModel {
    pub view: BudgetView,
    pub agents: Vec<(AgentId, String)>,
    pub lead: AgentId,
    pub capacity: CapacityView,
}

const ROOM_EVERY: Duration = Duration::from_secs(5);

impl BudgetModel {
    pub fn read(
        p: &ProjectState,
        daemon: &x100_core::fold::DaemonState,
        room: Option<&MachineRoom>,
    ) -> Option<BudgetModel> {
        let view = p.budget()?;
        let mut agents: Vec<_> = p.agents().collect();
        let lead = p.project()?.lead;
        agents.sort_by_key(|a| (a.id != lead, a.joined, a.name.clone()));
        Some(BudgetModel {
            lead,
            capacity: CapacityView::read(p, daemon, room),
            view,
            agents: agents.into_iter().map(|a| (a.id, a.name.clone())).collect(),
        })
    }
}

pub struct BudgetTab {
    session: Entity<Session>,
    project: ProjectId,
    model: Option<BudgetModel>,
    room: Option<MachineRoom>,
    open: BTreeSet<String>,
    tools: Entity<ToolUsageView>,
    _subscription: Subscription,
    _forward: Subscription,
    _poll: Task<()>,
}

impl EventEmitter<Open> for BudgetTab {}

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
        let tools = cx.new(|cx| ToolUsageView::new(session.clone(), project, None, cx));
        let forward = cx.subscribe(&tools, |_, _, open: &Open, cx| cx.emit(open.clone()));
        let mut view = Self {
            session,
            project,
            model: None,
            room: None,
            open: BTreeSet::new(),
            tools,
            _subscription: subscription,
            _forward: forward,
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

fn share(tokens: u64, of: u64) -> u8 {
    (u128::from(tokens) * 100 / u128::from(of.max(1))).min(100) as u8
}

fn section(title: &'static str) -> impl IntoElement {
    div()
        .mt(px(10.))
        .text_size(px(theme::TINY))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::dim())
        .child(select::text(title.to_uppercase()))
}

fn line(name: String, meter: u8, amount: String) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .py(px(6.))
        .text_size(px(theme::TEXT))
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

struct Row {
    key: String,
    name: String,
    meter: u8,
    value: String,
    when: Option<String>,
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

pub(crate) fn short_moment(at: x100_core::time::Timestamp) -> String {
    let full = words::moment(at);
    full.rsplit_once(':')
        .map_or(full.clone(), |(rest, _)| rest.to_owned())
}

fn short_login(name: &str) -> &str {
    name.split([',', '(']).next().unwrap_or(name).trim()
}

fn note(text: String) -> impl IntoElement {
    div()
        .text_size(px(theme::SMALL))
        .text_color(theme::dim())
        .child(select::text(text))
}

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
    for r in &c.by_group {
        if r.leases == 0 && r.usage.all_input() == 0 {
            continue;
        }
        let pct = r.hit_rate.map_or(0, |p| p.value());
        let value = r
            .hit_rate
            .map_or_else(|| "none".into(), |p| format!("{}%", p.value()));
        let leases = if r.resumed > 0 {
            format!("{} connections, {} resumed", r.leases, r.resumed)
        } else {
            format!("{} connections", r.leases)
        };
        let row = Row::new(
            format!("cache-{}", r.group.label()),
            if r.group == AgentGroup::Lead {
                "Project agent"
            } else {
                r.group.label()
            },
            pct,
            value,
        )
        .details([
            format!("{} of {} turns warm", r.warm_turns, r.turns),
            leases,
        ]);
        out = out.child(row.render(open, cx));
    }
    out
}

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
        let leases = if m.cap == 0 {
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
                    "machine-connections",
                    "Connections",
                    leases,
                    format!("{}/{}", m.live, m.cap),
                )
                .details([format!(
                    "{}: {} of {} connections live",
                    m.name, m.live, m.cap
                )])
                .render(open, cx),
            )
            .child(memory.render(open, cx))
            .child(disk.render(open, cx));
    }
    out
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
        let u = &v.usage;
        let tokens = u.total();
        let input = Row::new(
            "input",
            "Input",
            share(u.all_input(), tokens),
            words::tokens(u.all_input()),
        )
        .details([
            format!("{} uncached", words::tokens(u.input)),
            format!("{} read from cache", words::tokens(u.cache_read)),
            format!(
                "{} written to cache",
                words::tokens(u.cache_write_short.saturating_add(u.cache_write_long))
            ),
        ]);
        page.child(
            div()
                .debug_selector(move || format!("usage-total-{tokens}"))
                .text_size(px(30.))
                .child(select::text(format!("{} tokens", words::tokens(tokens)))),
        )
        .child(input.render(&open, cx))
        .child(line(
            "Output".into(),
            share(u.output, tokens),
            words::tokens(u.output),
        ))
        .when(v.project.stopped, |d| {
            d.child(
                div()
                    .text_size(px(theme::SMALL))
                    .text_color(theme::error())
                    .child(select::text(
                        "The project has reached its usage limit. Raise it from the card in chat.",
                    )),
            )
        })
        .child(prompt_cache(&v.cache, &open, cx))
        .child(capacity(&m.capacity, &open, cx))
        .child(section("Tokens by agent"))
        .children(m.agents.iter().map(|(id, name)| {
            let used = v.agents.get(id).map_or(0, |s| s.usage.total());
            line(
                if *id == m.lead {
                    "Project agent".into()
                } else {
                    name.clone()
                },
                share(used, tokens),
                words::tokens(used),
            )
        }))
        .child(self.tools.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use x100_core::money::Usage;

    #[test]
    fn input_and_output_include_each_cached_token_once() {
        let usage = Usage {
            input: 15,
            cache_read: 40,
            cache_write_short: 8,
            cache_write_long: 7,
            output: 30,
        };
        assert_eq!(usage.total(), 100);
        assert_eq!(share(usage.all_input(), usage.total()), 70);
        assert_eq!(share(usage.output, usage.total()), 30);
        assert_eq!(share(0, 0), 0);
    }
}
