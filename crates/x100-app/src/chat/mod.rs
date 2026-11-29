//! The chat with the CEO. Before the first message it is the whole window beside the sidebar: the
//! CEO and a box to write in ([`start`] for a project not created yet). After it, the
//! conversation: the builder's messages, the CEO's replies in Markdown, live streaming thoughts and
//! tool calls while the chief works, its questions waiting for an answer, and its reports.

pub mod activity;
mod attach;
mod composer;
mod icons;
pub mod model_picker;
pub mod opening;
mod pick;
mod start;

use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, Entity, FontWeight, ScrollHandle, SharedString, Subscription, Task,
    WeakEntity, Window, div, prelude::*, px,
};
use x100_client::Change;
use x100_client::review::{self, Card};
use x100_core::agent::AgentState;
use x100_core::driver::Purpose;
use x100_core::event::Seq;
use x100_core::file::FileRef;
use x100_core::fold::{ChatItem, ProjectPart, ProjectState, Record};
use x100_core::id::{AgentId, MessageId, ProjectId};
use x100_core::message::Route;
use x100_core::task::Outcome;
use x100_core::time::Timestamp;
use x100_core::transcript::Entry;

pub use activity::{ActivityFeed, ActivityStep, TurnActivity};
pub use composer::{Composer, Target};
pub use model_picker::{ModelCatalog, ModelOption, ModelPicker, ModelSelection, ProviderGroup};
pub use pick::{PickEvent, PickFrom, Picker};
pub use start::{Opening, StartView};

use crate::glass;
use crate::held::HeldStrip;
use crate::markdown::{Markdown, Named, Ref};
use crate::select;
use crate::session::{Session, SessionEvent};
use crate::tabs::{MainPanel, Tab};
use crate::theme;

/// Whether the builder has sent the project's first message.
pub fn started(p: &ProjectState) -> bool {
    p.chat().iter().any(|c| match c.item {
        ChatItem::Message(id) => p
            .message(id)
            .is_some_and(|m| m.message.route == Route::BuilderToCeo),
        ChatItem::Report { .. } => false,
    })
}

/// A question from the CEO and where it stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Question {
    No,
    Open(MessageId),
    Answered,
}

/// One line of the chat, read from the state.
enum Line {
    Mine {
        at: Timestamp,
        body: String,
        files: Vec<FileRef>,
    },
    Ceo {
        at: Timestamp,
        seq: Seq,
        body: String,
        files: Vec<FileRef>,
        question: Question,
    },
    Daemon {
        at: Timestamp,
        body: String,
    },
    Report {
        at: Timestamp,
        seq: Seq,
        title: String,
        card: Card,
        summary: String,
    },
}

impl Line {
    fn at(&self) -> Timestamp {
        match self {
            Line::Mine { at, .. }
            | Line::Ceo { at, .. }
            | Line::Daemon { at, .. }
            | Line::Report { at, .. } => *at,
        }
    }
}

pub struct ChatView {
    session: Entity<Session>,
    /// The project's main panel, where a task or agent a message names is opened.
    main: WeakEntity<MainPanel>,
    project: ProjectId,
    composer: Entity<Composer>,
    /// Actions waiting for the builder, above the composer.
    held: Entity<HeldStrip>,
    /// The CEO's replies and reports, parsed once.
    parsed: HashMap<Seq, Markdown>,
    /// Live thoughts and tool calls streamed from the CEO's transcript.
    activity: ActivityFeed,
    followed_ceo: Option<AgentId>,
    _transcript: Option<Task<()>>,
    /// Ticks once a second while the chief is working so the elapsed timer stays live.
    ticker: Option<Task<()>>,
    scroll: ScrollHandle,
    lines: usize,
    _subscription: Subscription,
}

impl ChatView {
    pub fn new(
        session: Entity<Session>,
        project: ProjectId,
        main: WeakEntity<MainPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = cx.new(|cx| Composer::new(session.clone(), Target::Project(project), cx));
        composer.update(cx, |c, cx| c.focus(window, cx));
        let held = cx.new(|cx| HeldStrip::new(session.clone(), project, cx));
        let subscription = cx.subscribe(&session, |this, _, event, cx| match event {
            SessionEvent::Changed(change) => this.changed(change, cx),
            SessionEvent::Preview => cx.notify(),
            SessionEvent::Selected | SessionEvent::Needs | SessionEvent::Waiting => {}
        });
        let mut view = Self {
            session,
            project,
            main,
            composer,
            held,
            parsed: HashMap::new(),
            activity: ActivityFeed::default(),
            followed_ceo: None,
            _transcript: None,
            ticker: None,
            scroll: ScrollHandle::new(),
            lines: 0,
            _subscription: subscription,
        };
        view.ensure_following(cx);
        view.sync_working(cx);
        view
    }

    pub fn composer(&self) -> &Entity<Composer> {
        &self.composer
    }

    pub fn held(&self) -> &Entity<HeldStrip> {
        &self.held
    }

    /// The chief's streamed activity turns, for inspection and tests.
    pub fn activity(&self) -> &ActivityFeed {
        &self.activity
    }

    fn ceo_id(&self, cx: &Context<Self>) -> Option<AgentId> {
        self.session
            .read(cx)
            .project(self.project, |p, _| p.project().map(|pr| pr.ceo))
            .flatten()
    }

    fn ensure_following(&mut self, cx: &mut Context<Self>) {
        let Some(ceo) = self.ceo_id(cx) else {
            return;
        };
        if self.followed_ceo == Some(ceo) {
            return;
        }
        self.followed_ceo = Some(ceo);
        let client = self.session.read(cx).client().clone();
        let project = self.project;
        self._transcript = Some(cx.spawn(async move |this, cx| {
            let Ok(mut stream) = client.follow_transcript(project, ceo, None).await else {
                return;
            };
            while let Some((_, entry)) = stream.next().await {
                if this
                    .update(cx, |chat, cx| chat.on_transcript(entry, cx))
                    .is_err()
                {
                    return;
                }
            }
        }));
    }

    /// Takes one entry of the chief's transcript, as following it does. Public so a test can play
    /// a turn step by step, at the pace it checks the view, rather than racing a driver's.
    pub fn on_transcript(&mut self, entry: Entry, cx: &mut Context<Self>) {
        // Ignore lab drivers if any appear on the CEO's transcript.
        let is_lab = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                p.driver(entry.driver)
                    .is_some_and(|d| d.driver.purpose != Purpose::Work)
            })
            .unwrap_or(false);
        if is_lab {
            return;
        }
        if self.activity.push(&entry) {
            cx.notify();
        }
    }

    fn sync_working(&mut self, cx: &mut Context<Self>) {
        let working = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                p.project()
                    .and_then(|pr| p.agent(pr.ceo))
                    .is_some_and(|a| a.state == AgentState::Working)
            })
            .unwrap_or(false);
        self.activity.set_working(working);
        if working && self.ticker.is_none() {
            self.ticker = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }));
        } else if !working {
            self.ticker = None;
        }
    }

    fn changed(&mut self, change: &Change, cx: &mut Context<Self>) {
        match change {
            Change::Project { project, changes } if *project == self.project => {
                self.ensure_following(cx);
                let ceo = self.ceo_id(cx);
                let ceo_changed =
                    ceo.is_some_and(|ceo| changes.records.contains(&Record::Agent(ceo)));
                if ceo_changed {
                    self.sync_working(cx);
                }
                // A report's card follows its merge, which the tasks and held actions carry.
                let cards = changes.parts.contains(&ProjectPart::Tasks)
                    || changes.parts.contains(&ProjectPart::HeldActions);
                if changes.parts.contains(&ProjectPart::Chat) || ceo_changed || cards {
                    cx.notify();
                }
            }
            Change::Reset => {
                self.ensure_following(cx);
                self.sync_working(cx);
                cx.notify();
            }
            _ => {}
        }
    }

    fn read_lines(&self, cx: &Context<Self>) -> Option<(String, bool, bool, Vec<Line>)> {
        self.session.read(cx).project(self.project, |p, _| {
            let files = |ids: &[x100_core::id::FileId]| -> Vec<FileRef> {
                ids.iter()
                    .filter_map(|id| p.file(*id).map(|f| f.file.clone()))
                    .collect()
            };
            let lines = p
                .chat()
                .iter()
                .filter_map(|entry| match &entry.item {
                    ChatItem::Message(id) => {
                        let m = p.message(*id)?;
                        Some(match m.message.route {
                            Route::BuilderToCeo => Line::Mine {
                                at: entry.at,
                                body: m.message.body.clone(),
                                files: files(&m.message.attachments),
                            },
                            Route::DaemonToBuilder => Line::Daemon {
                                at: entry.at,
                                body: m.message.body.clone(),
                            },
                            _ => Line::Ceo {
                                at: entry.at,
                                seq: entry.seq,
                                body: m.message.body.clone(),
                                files: files(&m.message.attachments),
                                question: match (m.awaited, m.reply) {
                                    (false, _) => Question::No,
                                    (true, None) => Question::Open(m.message.id),
                                    (true, Some(_)) => Question::Answered,
                                },
                            },
                        })
                    }
                    ChatItem::Report { task, report } => Some(Line::Report {
                        at: entry.at,
                        seq: entry.seq,
                        title: p
                            .task(*task)
                            .map_or_else(|| "a task".into(), |t| t.task.title.clone()),
                        card: review::card(
                            p,
                            *task,
                            entry.seq,
                            !matches!(report.outcome, Outcome::Completed),
                        ),
                        summary: report.summary.clone(),
                    }),
                })
                .collect();
            let name = crate::words::project_name(Some(p));
            let working = p
                .project()
                .and_then(|pr| p.agent(pr.ceo))
                .is_some_and(|a| a.state == AgentState::Working);
            (name, started(p), working, lines)
        })
    }

    fn markdown(&mut self, seq: Seq, body: &str, cx: &Context<Self>) -> AnyElement {
        let id: SharedString = format!("md-{}", seq.0).into();
        let session = self.session.read(cx);
        let project = self.project;
        let main = self.main.clone();
        self.parsed
            .entry(seq)
            .or_insert_with(|| {
                session
                    .project(project, |p, _| {
                        Markdown::parse_naming(body, &|r| named(p, r))
                    })
                    .unwrap_or_else(|| Markdown::parse(body))
            })
            .render_with_refs(
                &id,
                Rc::new(move |found, _, cx| {
                    let Some(main) = main.upgrade() else {
                        return;
                    };
                    main.update(cx, |main, cx| match found {
                        Ref::Task(task) => main.open_task(task, cx),
                        Ref::Agent(agent) => {
                            main.open(Tab::Team, cx);
                            main.team().update(cx, |t, cx| t.open(Some(agent), cx));
                        }
                    })
                }),
            )
    }

    fn files(&self, files: &[FileRef], cx: &mut Context<Self>) -> Option<AnyElement> {
        if files.is_empty() {
            return None;
        }
        let project = self.project;
        let previews: Vec<_> = files
            .iter()
            .map(|f| {
                let image = self
                    .session
                    .update(cx, |s, cx| s.image(project, f.id, &f.media_type, cx));
                attach::preview(f, image)
            })
            .collect();
        Some(
            div()
                .mt(px(6.))
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .children(previews)
                .into_any_element(),
        )
    }

    fn turn(
        &self,
        idx: usize,
        turn: &TurnActivity,
        live: Option<activity::WorkSummary>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let toggled = view.clone();
        activity::render_turn(
            idx,
            turn,
            live,
            move |_, _, cx| {
                toggled.update(cx, |this, cx| {
                    this.activity.toggle(idx);
                    cx.notify();
                })
            },
            move |step_idx, _, _, cx| {
                view.update(cx, |this, cx| {
                    this.activity.toggle_step(idx, step_idx);
                    cx.notify();
                });
            },
        )
    }

    fn line(&mut self, i: usize, line: Line, cx: &mut Context<Self>) -> AnyElement {
        let bubble = || {
            div()
                .flex_none()
                .max_w(gpui::relative(0.92))
                .px(px(11.))
                .py(px(8.))
                .rounded(px(14.))
                .text_size(px(theme::TEXT))
                .line_height(px(18.))
        };
        match line {
            Line::Mine { body, files, .. } => {
                let files = self.files(&files, cx);
                bubble()
                    .self_end()
                    .rounded_br(px(4.))
                    .bg(theme::mine())
                    .text_color(theme::text())
                    .child(select::text(body))
                    .children(files)
                    .into_any_element()
            }
            Line::Ceo {
                seq,
                body,
                files,
                question,
                ..
            } => {
                let text = self.markdown(seq, &body, cx);
                let files = self.files(&files, cx);
                let composer = self.composer.clone();
                bubble()
                    .self_start()
                    .rounded_bl(px(4.))
                    .bg(theme::theirs())
                    .text_color(theme::text())
                    .child(text)
                    .children(files)
                    .when_some(
                        match question {
                            Question::Open(id) => Some(id),
                            _ => None,
                        },
                        |d, id| {
                            d.child(
                                div()
                                    .mt(px(8.))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.))
                                    .text_size(px(theme::TINY))
                                    .text_color(theme::ask())
                                    .child(select::text("Waiting for your answer"))
                                    .child(
                                        glass::primary(("answer", i), "Answer")
                                            .selector("answer")
                                            .on_click(move |_, window, cx| {
                                                composer.update(cx, |c, cx| {
                                                    c.answer(id, cx);
                                                    c.focus(window, cx);
                                                })
                                            }),
                                    ),
                            )
                        },
                    )
                    .when(question == Question::Answered, |d| {
                        d.child(
                            div()
                                .mt(px(6.))
                                .text_size(px(theme::TINY))
                                .text_color(theme::dim())
                                .child(select::text("Answered")),
                        )
                    })
                    .into_any_element()
            }
            Line::Daemon { body, .. } => bubble()
                .self_start()
                .bg(theme::raised())
                .text_color(theme::muted())
                .child(select::text(body))
                .into_any_element(),
            Line::Report {
                seq,
                title,
                card,
                summary,
                ..
            } => {
                let text = self.markdown(seq, &summary, cx);
                bubble()
                    .self_start()
                    .rounded_bl(px(4.))
                    .bg(theme::theirs())
                    .text_color(theme::text())
                    // A report that is simply done reads as the chief's answer; one that failed
                    // or asks something says so above it.
                    .when(card != Card::Done, |d| {
                        d.child(
                            div()
                                .mb(px(4.))
                                .text_size(px(theme::TINY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .debug_selector(|| "report-card".into())
                                .text_color(match card {
                                    Card::Failed => theme::error(),
                                    c if c.asks() => theme::ask(),
                                    _ => theme::muted(),
                                })
                                .child(select::text(format!("{} · {title}", card.words()))),
                        )
                    })
                    .child(text)
                    .into_any_element()
            }
        }
    }
}

/// A task by its title and an agent by its role, in its own colour, where a message names them.
fn named(p: &ProjectState, found: Ref) -> Option<Named> {
    match found {
        Ref::Task(task) => p.task(task).map(|t| Named {
            name: t.task.title.clone(),
            color: theme::link().into(),
        }),
        Ref::Agent(agent) => p.agent(agent).map(|a| Named {
            name: a.role.clone(),
            color: theme::hue(a.appearance.hue).into(),
        }),
    }
}

/// Before a project's first message: the box to write in, and anything that goes under it. The work
/// starts here, so there is no mascot over it.
fn first_run(
    composer: AnyElement,
    below: Option<AnyElement>,
    over: Option<AnyElement>,
) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .p(px(20.))
        .child(
            div()
                .relative()
                .w(px(600.))
                .max_w_full()
                .child(composer)
                .children(over),
        )
        .children(below)
        .into_any_element()
}

impl Render for ChatView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some((name, started, working, lines)) = self.read_lines(cx) else {
            return div().into_any_element();
        };
        if !started {
            return first_run(self.composer.clone().into_any_element(), None, None);
        }
        // A new message always brings the chat to its foot. Anything else that grows it, a step
        // of the chief's or a list opened under the last line, keeps it there only while the
        // builder has not scrolled up to read.
        let at_foot = -self.scroll.offset().y >= self.scroll.max_offset().y - px(1.);
        let new_line = lines.len() != self.lines;
        self.lines = lines.len();
        if new_line || at_foot {
            self.scroll.scroll_to_bottom();
        }

        // Interleave completed turns that recorded activity chronologically with chat lines,
        // and render the currently active turn (if any) at the bottom while the chief works.
        let live_idx = self.activity.live_index();
        let completed_turns: Vec<(usize, TurnActivity)> = self
            .activity
            .turns
            .iter()
            .enumerate()
            .filter(|(idx, turn)| Some(*idx) != live_idx && !turn.steps.is_empty())
            .map(|(idx, turn)| (idx, turn.clone()))
            .collect();
        let mut next_turn = 0usize;
        let mut elements: Vec<AnyElement> = Vec::new();
        let mut asked_at = None;
        for (i, line) in lines.into_iter().enumerate() {
            let line_at = line.at();
            while let Some((t_idx, turn)) = completed_turns.get(next_turn) {
                let before = match &line {
                    Line::Mine { .. } => turn.started_at < line_at,
                    _ => turn.started_at <= line_at,
                };
                if !before {
                    break;
                }
                elements.push(self.turn(*t_idx, turn, None, cx));
                next_turn += 1;
            }
            if matches!(line, Line::Mine { .. }) {
                asked_at = Some(line_at);
            }
            elements.push(self.line(i, line, cx));
        }
        for (t_idx, turn) in &completed_turns[next_turn..] {
            elements.push(self.turn(*t_idx, turn, None, cx));
        }

        let summary = || {
            let ceo = self.ceo_id(cx);
            let since = asked_at.unwrap_or(Timestamp::from_millis(0));
            self.session
                .read(cx)
                .project(self.project, |p, _| {
                    activity::WorkSummary::since(p, since, ceo)
                })
                .unwrap_or_default()
        };
        let live_block = if let Some(idx) = live_idx {
            let turn = self.activity.turns[idx].clone();
            let summary = summary();
            Some(self.turn(idx, &turn, Some(summary), cx))
        } else if working {
            let since = self.activity.working_since.unwrap_or_else(Instant::now);
            let view = cx.entity();
            Some(activity::render_starting(
                since,
                summary(),
                move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.activity.toggle_live();
                        cx.notify();
                    })
                },
            ))
        } else {
            None
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .px(px(16.))
                    .py(px(12.))
                    .text_size(px(theme::TEXT))
                    .text_color(theme::muted())
                    .child(
                        div()
                            .flex()
                            .gap(px(4.))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::text())
                                    .child(select::text("Chief")),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "chat-project".into())
                                    .child(select::text(format!("· {name}"))),
                            ),
                    ),
            )
            .child(
                div()
                    .id("messages")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .px(px(16.))
                    .py(px(14.))
                    // Few messages sit at the bottom, by the box, as in any chat.
                    .child(div().flex_1())
                    .children(elements)
                    .children(live_block),
            )
            .child(self.held.clone())
            .child(div().flex_none().p(px(14.)).child(self.composer.clone()))
            .into_any_element()
    }
}
