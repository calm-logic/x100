use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use crate::zoom::px;
use gpui::{
    AnyElement, App, Bounds, BoxShadow, Context, DispatchPhase, Div, Entity, ExternalPaths,
    Focusable, KeyDownEvent, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, PlatformInput, ScrollHandle, SharedString, Stateful, Subscription, WeakEntity, Window,
    canvas, div, hsla, point, prelude::*,
};
use x100_client::ClientError;
use x100_client::questions::{self, Card};
use x100_client::thread_view::first_line;
use x100_core::file::FileRef;
use x100_core::fold::Key;
use x100_core::id::{FileId, MessageId, ProjectId, TaskId};
use x100_core::message::ChatTarget;
use x100_core::thread::ThreadKey;
use x100_proto::ErrorCode;

use super::model_picker::{
    ModelPickEvent, ModelPicker, ModelSelection, read_catalog, trigger_icon, trigger_label,
};
use super::pick::{PickEvent, Picker};
use super::{Press, attach, icons};
use crate::input::{InputEvent, TextInput};
use crate::select;
use crate::session::Session;
use crate::theme;
use crate::widgets::{self, HoverTip};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Aim {
    Answer(MessageId),
    Apart,
}

const LOADING: &str = "The project is still loading. Your draft is kept.";
const KEPT: &str = "This draft goes to the conversation it was started in, not the one open now.";
const ANSWERED: &str = "This question has already been answered, so nothing was sent.";

#[derive(Debug, PartialEq, Eq)]
enum Fault {
    Answered(MessageId),
    Said(String),
}

impl Fault {
    fn words(&self) -> &str {
        match self {
            Self::Answered(_) => ANSWERED,
            Self::Said(words) => words,
        }
    }

    fn of_send(error: &ClientError, target: Option<MessageId>) -> Self {
        match (error, target) {
            (ClientError::Rpc(e), Some(question)) if e.code == ErrorCode::WrongState => {
                Self::Answered(question)
            }
            (ClientError::Rpc(_) | ClientError::NoDaemon(_) | ClientError::Mismatch(_), _) => {
                Self::Said(format!("Not sent: {error}"))
            }
            (
                ClientError::Disconnected
                | ClientError::Closed
                | ClientError::Timeout
                | ClientError::Protocol(_),
                _,
            ) => Self::Said(format!(
                "Not confirmed: {error}. It may have been sent, so check the chat before you send it again."
            )),
        }
    }
}

#[derive(Default)]
struct Sent {
    text: String,
    revision: Option<u64>,
    files: Vec<FileId>,
}

fn name(card: &Card) -> String {
    if card.options.is_empty() {
        format!("\u{201c}{}\u{201d}", first_line(&card.body))
    } else {
        first_line(&card.header)
    }
}

enum Adding {
    Idle,
    Choosing,
    ByPath {
        field: Entity<TextInput>,
        _submit: Subscription,
    },
}

struct LeadDock {
    first_send: Rc<tokio::sync::Mutex<Option<MessageId>>>,
    dock: WeakEntity<crate::dock::Dock>,
    conversation: Entity<ChatTarget>,
    _watching: Subscription,
}

pub struct Composer {
    session: Entity<Session>,
    project: ProjectId,
    run: Option<ThreadKey>,
    task: Option<TaskId>,
    destination_revision: u64,
    input: Entity<TextInput>,
    attachments: Vec<FileRef>,
    uploading: usize,
    aim: Option<Aim>,
    dock: Option<LeadDock>,
    next_dock: Option<WeakEntity<crate::dock::Dock>>,
    sending: bool,
    fault: Option<Fault>,
    adding: Adding,
    picking: Option<(Entity<Picker>, Subscription)>,
    model: ModelSelection,
    daemon_pick: Option<Option<x100_core::message::ChatPick>>,
    model_picker: Option<(Entity<ModelPicker>, Subscription)>,
    seen: usize,
    has_text: bool,
    height: Option<f32>,
    resizing: Rc<Cell<Option<(Pixels, f32)>>>,
    input_bounds: Rc<Cell<Bounds<Pixels>>>,
    draft_scroll: ScrollHandle,
    _subscriptions: [Subscription; 2],
}

const MAXIMIZED: f32 = 420.;
const SHORTEST: f32 = 36.;
const TALLEST: f32 = 720.;

impl Composer {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let draft_scroll = ScrollHandle::new();
        let input = cx.new(|cx| {
            TextInput::new("Write to the project lead", true, cx)
                .with_caret_scroll(draft_scroll.clone())
        });
        let subscription = cx.subscribe(&input, |this, _, event, cx| {
            if *event == InputEvent::Submit {
                this.send(cx);
            }
        });
        let typed = cx.observe(&input, |this, input, cx| {
            let text = input.read(cx).text().to_owned();
            let grew = text.len() > this.seen;
            this.seen = text.len();
            let has_text = !text.trim().is_empty();
            if has_text != this.has_text {
                this.has_text = has_text;
                this.pin(cx);
                cx.notify();
            }
            let at = text
                .strip_suffix('@')
                .is_some_and(|before| before.chars().last().is_none_or(char::is_whitespace));
            if grew && at && this.picking.is_none() {
                this.open_picker(cx);
            }
        });
        Self {
            session,
            project,
            run: None,
            task: None,
            destination_revision: 0,
            input,
            attachments: Vec::new(),
            uploading: 0,
            aim: None,
            dock: None,
            next_dock: None,
            sending: false,
            fault: None,
            adding: Adding::Idle,
            picking: None,
            model: ModelSelection::default(),
            daemon_pick: None,
            model_picker: None,
            seen: 0,
            has_text: false,
            height: None,
            resizing: Rc::default(),
            input_bounds: Rc::default(),
            draft_scroll,
            _subscriptions: [subscription, typed],
        }
    }

    pub(crate) fn for_run(
        session: Entity<Session>,
        project: ProjectId,
        key: ThreadKey,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut composer = Self::new(session, project, cx);
        composer.run = Some(key);
        composer
    }

    fn bind_run(&mut self, cx: &mut Context<Self>) {
        let Some(key) = &self.run else { return };
        let Some((agent, task)) = self.session.read(cx).project(self.project, |p, _| {
            let task = p
                .run(key.run)
                .filter(|_| !key.is_child() && p.is_lead(key.agent))
                .and_then(|r| r.run.task);
            (p.name_of(key.agent), task)
        }) else {
            return;
        };
        if let Some(task) = task {
            self.task = Some(task);
        }
        let placeholder: String = if self.task.is_some() {
            "Comment on this task".into()
        } else if key.is_child() {
            format!("Write to parent agent {agent}")
        } else {
            format!("Write to {agent}")
        };
        self.input
            .update(cx, |input, cx| input.set_placeholder(placeholder, cx));
    }

    pub(crate) fn input(&self) -> &Entity<TextInput> {
        &self.input
    }

    pub fn is_sending(&self) -> bool {
        self.sending
    }

    fn recipient(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let key = self.run.as_ref()?;
        let (task, title, agent) = self.session.read(cx).project(self.project, |p, _| {
            if p.is_lead(key.agent) {
                return None;
            }
            let task = p.run(key.run)?.run.task?;
            Some((task, p.task(task)?.task.title.clone(), p.name_of(key.agent)))
        })??;
        let (label, tip) = if self.task.is_some() {
            (
                "Task",
                format!("Post on the task “{title}”. Click to switch to agent {agent}."),
            )
        } else {
            (
                "Agent",
                format!("Send to agent {agent}. Click to switch to the task “{title}”."),
            )
        };
        let switch = r#"<path d="M4 8h16m-4-4 4 4-4 4M20 16H4m4-4-4 4 4 4"/>"#;
        Some(
            widgets::reachable(widgets::tipped(
                widgets::clickable("message-target"),
                tip.into(),
            ))
            .debug_selector(|| "message-target".into())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(4.))
            .py(px(3.))
            .text_size(px(theme::TINY))
            .child(label)
            .child(icons::drawn(switch, 12.))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.task = this.task.is_none().then_some(task);
                this.destination_revision += 1;
                this.focus(window, cx);
                cx.notify();
            })),
        )
    }

    pub fn height(&self) -> Option<f32> {
        self.height
    }

    pub fn toggle_maximized(&mut self, cx: &mut Context<Self>) {
        self.height = match self.height {
            Some(_) => None,
            None => Some(MAXIMIZED),
        };
        cx.notify();
    }

    fn drag_to(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let Some((from, start)) = self.resizing.get() else {
            return;
        };
        let height = (start + f32::from(from - y) / crate::zoom::level()).clamp(SHORTEST, TALLEST);
        if self.height != Some(height) {
            self.height = Some(height);
            cx.notify();
        }
    }

    pub fn input_text(&self, cx: &gpui::App) -> String {
        self.input.read(cx).text().to_owned()
    }

    pub fn caret_is_visible(&self, cx: &App) -> bool {
        let viewport = self.draft_scroll.bounds();
        self.input.read(cx).painted_caret().is_some_and(|caret| {
            caret.top() >= viewport.top() && caret.bottom() <= viewport.bottom()
        })
    }

    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.input.update(cx, |i, cx| i.set_text(text, cx));
        self.seen = text.len();
        self.has_text = !text.trim().is_empty();
        self.pin(cx);
        cx.notify();
    }

    pub fn error(&self) -> Option<&str> {
        self.fault.as_ref().map(Fault::words)
    }

    pub fn attachments(&self) -> &[FileRef] {
        &self.attachments
    }

    pub fn typing_path(&self) -> bool {
        matches!(self.adding, Adding::ByPath { .. })
    }

    pub fn add_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.adding {
            Adding::Choosing => return,
            Adding::ByPath { .. } => {
                self.adding = Adding::Idle;
                self.pin(cx);
            }
            Adding::Idle => {
                self.adding = Adding::Choosing;
                let chosen = crate::platform::choose_files(cx);
                cx.spawn_in(window, async move |this, cx| {
                    let chosen = chosen.await;
                    let _ = this.update_in(cx, |c, window, cx| {
                        c.adding = Adding::Idle;
                        match chosen {
                            Ok(Some(paths)) => c.attach(paths, cx),
                            Ok(None) => {}
                            Err(e) => {
                                c.show_fault(Fault::Said(format!(
                                    "Could not open a file dialog: {e}"
                                )));
                                c.type_path(window, cx);
                            }
                        }
                        c.pin(cx);
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    pub fn picker(&self) -> Option<&Entity<Picker>> {
        self.picking.as_ref().map(|(p, _)| p)
    }

    pub fn model_selection(&self) -> &ModelSelection {
        &self.model
    }

    fn effective_model(&self, catalog: &super::model_picker::ModelCatalog) -> ModelSelection {
        if self.dock.is_none() && self.run.is_some() {
            return self.model.clone();
        }
        catalog.sanitize(&self.model)
    }

    fn follow_pick(&mut self, cx: &mut Context<Self>) {
        let project = self.project;
        let pick = self
            .session
            .read(cx)
            .project(project, |p, _| {
                let project_pick = p.project()?.chat_pick.as_ref();
                let Some(key) = self.run.as_ref().filter(|_| self.dock.is_none()) else {
                    return project_pick.cloned();
                };
                if let Some(model) = project_pick.and_then(|pick| pick.fixed_model()) {
                    return Some(x100_core::message::ChatPick {
                        model: Some(model.clone()),
                        effort: None,
                        fix_subagents: true,
                    });
                }
                p.agent_pick(key.agent).cloned()
            })
            .unwrap_or_default();
        if self.daemon_pick.as_ref() != Some(&pick) {
            self.model = pick
                .clone()
                .map_or_else(ModelSelection::default, |p| ModelSelection {
                    model: p.model,
                    effort: p.effort,
                    fix_subagents: p.fix_subagents,
                });
            self.daemon_pick = Some(pick);
        }
    }

    pub fn model_picker(&self) -> Option<&Entity<ModelPicker>> {
        self.model_picker.as_ref().map(|(p, _)| p)
    }

    fn toggle_model_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.model_picker.take().is_some() {
            self.focus(window, cx);
            cx.notify();
            return;
        }
        self.picking = None;
        let (session, project, current) =
            (self.session.clone(), Some(self.project), self.model.clone());
        let picker = cx.new(|cx| {
            let mut picker = ModelPicker::new(session, project, current, cx);
            picker.project_wide = self.dock.is_some();
            picker
        });
        picker.update(cx, |p, cx| p.focus_search(window, cx));
        let sub = cx.subscribe_in(&picker, window, |this, _, event, window, cx| {
            match event {
                ModelPickEvent::Changed(sel) => {
                    this.model = sel.clone();
                }
                ModelPickEvent::Close => {
                    this.model_picker = None;
                    this.focus(window, cx);
                }
            }
            cx.notify();
        });
        self.model_picker = Some((picker, sub));
        cx.notify();
    }

    fn open_picker(&mut self, cx: &mut Context<Self>) -> Entity<Picker> {
        let (session, project) = (self.session.clone(), Some(self.project));
        let picker = cx.new(|cx| Picker::new(session, project, cx));
        let events = cx.subscribe(&picker, |this, _, event, cx| {
            if let PickEvent::Chosen(path) = event {
                this.name(&crate::platform::daemon_path(path.clone()), cx);
            }
            this.picking = None;
            cx.notify();
        });
        self.picking = Some((picker.clone(), events));
        cx.notify();
        picker
    }

    pub fn name(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        let Some(mention) = x100_core::access::mention(path) else {
            self.show_fault(Fault::Said(format!(
                "{} cannot be named with @",
                path.display()
            )));
            return;
        };
        self.input.update(cx, |i, cx| {
            let text = i.text();
            let before = text.strip_suffix('@').unwrap_or(text);
            let gap = if before.is_empty() || before.ends_with(char::is_whitespace) {
                ""
            } else {
                " "
            };
            let text = format!("{before}{gap}{mention} ");
            i.set_text(text, cx);
        });
        self.seen = self.input.read(cx).text().len();
    }

    fn type_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| {
            TextInput::new("Path to a file, then Enter", false, cx)
                .with_caret_scroll(self.draft_scroll.clone())
        });
        let submit = cx.subscribe_in(&field, window, |this, field, event, window, cx| {
            if *event == InputEvent::Submit {
                let path = crate::platform::expand_home(field.read(cx).text().trim());
                if !path.is_empty() {
                    this.adding = Adding::Idle;
                    this.focus(window, cx);
                    this.attach(vec![PathBuf::from(path)], cx);
                }
            }
        });
        window.focus(&field.focus_handle(cx), cx);
        self.adding = Adding::ByPath {
            field,
            _submit: submit,
        };
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.input.focus_handle(cx), cx);
    }

    pub fn follow(&mut self, dock: &Entity<crate::dock::Dock>, cx: &mut Context<Self>) {
        let watching = cx.observe(dock, |this, _, cx| {
            this.pin(cx);
            cx.notify();
        });
        self.dock = Some(LeadDock {
            first_send: dock.read(cx).first_send.clone(),
            dock: dock.downgrade(),
            conversation: dock.read(cx).conversation().clone(),
            _watching: watching,
        });
        self.next_dock = None;
        cx.notify();
    }

    pub(crate) fn turn_to(&mut self, dock: &Entity<crate::dock::Dock>, cx: &mut Context<Self>) {
        if self.dock.is_none() {
            return;
        }
        self.next_dock = Some(dock.downgrade());
        self.pin(cx);
        cx.notify();
    }

    fn kept_in(&self, cx: &App) -> Option<String> {
        let target = *self.dock.as_ref()?.conversation.read(cx);
        let session = self.session.read(cx);
        if session.conversation(self.project) == target {
            return None;
        }
        session.project(self.project, |p, _| super::title(p, target))
    }

    fn parent_line(&self, cx: &App) -> AnyElement {
        let kept = self.kept_in(cx);
        let colour = if kept.is_some() {
            theme::ask()
        } else {
            theme::muted()
        };
        let words = match &kept {
            Some(title) => format!("To parent in \u{201c}{title}\u{201d}"),
            None => "To parent".into(),
        };
        let selector = format!("run-destination: {words}");
        div()
            .id("run-destination")
            .debug_selector(move || selector.clone())
            .flex_initial()
            .min_w_0()
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            .text_size(px(theme::TINY))
            .text_color(colour)
            .when(kept.is_some(), |d| {
                d.tooltip(|_, cx| cx.new(|_| HoverTip(KEPT.into())).into())
            })
            .child(words)
            .into_any_element()
    }

    pub(super) fn share_pick(&mut self, other: &Entity<Composer>, cx: &mut Context<Self>) {
        let other = other.read(cx);
        self.model = other.model.clone();
        self.daemon_pick = other.daemon_pick.clone();
        cx.notify();
    }

    fn shown_question(&self, cx: &App) -> Option<Card> {
        let dock = self.dock.as_ref()?.dock.upgrade()?;
        dock.read(cx).shown_question().cloned()
    }

    fn dock_takes_a_digit(&self, cx: &App) -> bool {
        let dock = self.dock.as_ref().and_then(|d| d.dock.upgrade());
        dock.is_some_and(|dock| dock.read(cx).takes_a_digit(cx))
    }

    fn question(&self, id: MessageId, cx: &App) -> Option<(Card, bool)> {
        self.session.read(cx).project(self.project, |p, _| {
            let m = p.message(id).filter(|m| m.message.is_builder_question())?;
            Some((questions::card(m), m.reply.is_none()))
        })?
    }

    fn drafting(&self) -> bool {
        self.has_text || !self.attachments.is_empty() || self.uploading > 0
    }

    fn on_screen(&self, cx: &App) -> Option<Aim> {
        self.session.read(cx).project(self.project, |_, _| ())?;
        let shown = self.shown_question(cx);
        Some(shown.map_or(Aim::Apart, |card| Aim::Answer(card.id)))
    }

    fn said_by_the_target_line(&self) -> bool {
        matches!((&self.fault, self.aim), (Some(Fault::Answered(refused)), Some(Aim::Answer(aim))) if *refused == aim)
    }

    fn pin(&mut self, cx: &mut Context<Self>) {
        if self.drafting() {
            self.aim = self.aim.or_else(|| self.on_screen(cx));
            return;
        }
        if self.said_by_the_target_line() {
            self.fault = None;
        }
        self.aim = None;
        if matches!(self.adding, Adding::Idle)
            && let Some(next) = self.next_dock.take().and_then(|dock| dock.upgrade())
        {
            self.follow(&next, cx);
        }
    }

    pub fn answer(&mut self, question: MessageId, window: &mut Window, cx: &mut Context<Self>) {
        self.focus(window, cx);
        if !self.question(question, cx).is_some_and(|(_, open)| open) {
            return;
        }
        self.aim = self.drafting().then_some(Aim::Answer(question));
        self.fault = None;
        let project = self.project;
        self.session.update(cx, |s, cx| {
            s.show_in_stack(project, Key::Question(question), cx)
        });
        cx.notify();
    }

    fn target_line(&self, short: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let aim = self.aim.or_else(|| self.on_screen(cx))?;
        let red = theme::error();
        let dock = self.dock.as_ref()?.dock.upgrade()?;
        let dock = dock.read(cx);
        let (words, about, colour, instead) = match aim {
            Aim::Answer(question) => {
                let (card, open) = self.question(question, cx)?;
                let refused = self.said_by_the_target_line();
                let name = name(&card);
                if open && !refused {
                    let place = dock.place(question).unwrap_or_default();
                    let words = format!("Answering {name}{place}");
                    (
                        words,
                        card.body,
                        theme::muted(),
                        dock.shown_question().cloned(),
                    )
                } else {
                    let colour = if refused { red } else { theme::ask() };
                    let words = format!("Already answered: {name}");
                    (words, card.body, colour, dock.next_question().cloned())
                }
            }
            Aim::Apart => {
                self.aim?;
                let instead = Some(dock.next_question()?.clone());
                let words = "Separate message, not an answer".into();
                (words, String::new(), theme::muted(), instead)
            }
        };
        let instead = instead
            .filter(|card| aim != Aim::Answer(card.id))
            .map(|card| self.answer_instead(&card, cx));
        let apart = matches!(self.aim, Some(Aim::Answer(_))).then(|| self.send_apart(cx));
        let selector = format!("composer-target: {words}");
        let line = div()
            .id("composer-target")
            .debug_selector(move || selector.clone())
            .min_w_0()
            .max_w_full()
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            .when(!about.is_empty(), |d| {
                d.tooltip(move |_, cx| cx.new(|_| HoverTip(about.clone().into())).into())
            })
            .child(select::text(words));
        Some(
            div()
                .flex_none()
                .flex()
                .when(!short, |d| d.flex_wrap())
                .items_center()
                .gap_x(px(6.))
                .min_h(px(20.))
                .text_size(px(theme::TINY))
                .text_color(colour)
                .when(colour == red, |d| {
                    d.debug_selector(|| "composer-target-red".into())
                })
                .child(line)
                .children(instead)
                .children(apart)
                .into_any_element(),
        )
    }

    fn answer_instead(&self, card: &Card, cx: &mut Context<Self>) -> Stateful<Div> {
        let question = card.id;
        let label = format!("Answer {}", name(card));
        let tip = format!("Send this as the answer to: {}", first_line(&card.body));
        aiming(
            format!("answer-instead-{question}"),
            "answer-instead",
            label,
            tip,
        )
        .on_click(cx.listener(move |this, _, window, cx| this.answer(question, window, cx)))
    }

    fn send_apart(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        aiming(
            "send-apart".into(),
            "send-apart",
            "Send separately".into(),
            "Make this its own message. The question stays open".into(),
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.aim = this.drafting().then_some(Aim::Apart);
            this.fault = None;
            this.focus(window, cx);
            cx.notify();
        }))
    }

    pub fn attach(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let project = self.project;
        if self.task.is_some() {
            return self.refuse(
                Fault::Said("Task comments cannot include files.".into()),
                cx,
            );
        }
        self.uploading += paths.len();
        self.draft_scroll.scroll_to_bottom();
        self.pin(cx);
        let client = self.session.read(cx).client().clone();
        cx.spawn(async move |this, cx| {
            for path in paths {
                let read = cx.background_spawn({
                    let path = path.clone();
                    async move { std::fs::read(path) }
                });
                let uploaded = attach::upload(client.clone(), project, path, read.await).await;
                let alive = this.update(cx, |c, cx| {
                    c.uploading -= 1;
                    match uploaded {
                        Ok(up) => {
                            c.session.update(cx, |s, _| {
                                s.keep_image(up.file.id, &up.file.media_type, &up.bytes)
                            });
                            c.attachments.push(up.file);
                            c.draft_scroll.scroll_to_bottom();
                        }
                        Err(e) => c.show_fault(Fault::Said(e)),
                    }
                    c.pin(cx);
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub fn key(
        &mut self,
        e: &KeyDownEvent,
        press: Press,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let empty = !self.drafting() && self.input.read(cx).text().is_empty();
        if !empty
            || !self.input.focus_handle(cx).is_focused(window)
            || e.keystroke.modifiers.modified()
        {
            return false;
        }
        let Ok(number) = e.keystroke.key.parse::<usize>() else {
            return false;
        };
        if press == Press::Repeated {
            return true;
        }
        let Some(card) = self
            .shown_question(cx)
            .filter(|card| (1..=card.options.len()).contains(&number))
        else {
            return false;
        };
        if self.dock_takes_a_digit(cx) {
            self.choose(card.id, number, cx);
        }
        true
    }

    pub fn choose(&mut self, question: MessageId, number: usize, cx: &mut Context<Self>) {
        self.submit(Some(question), Some(number), Sent::default(), cx);
    }

    pub fn send(&mut self, cx: &mut Context<Self>) {
        if self.input.read(cx).is_composing() {
            return self.refuse(
                Fault::Said("Finish composing the text before sending.".into()),
                cx,
            );
        }
        self.pin(cx);
        if self.sending || !self.drafting() {
            return;
        }
        if self.uploading > 0 {
            let wait = "Wait for the files to finish uploading.";
            return self.refuse(Fault::Said(wait.into()), cx);
        }
        let target = match self.aim {
            Some(Aim::Answer(question)) => Some(question),
            Some(Aim::Apart) => None,
            None => return self.refuse(Fault::Said(LOADING.into()), cx),
        };
        let sent = Sent {
            text: self.input_text(cx),
            revision: Some(self.input.read(cx).revision()),
            files: self.attachments.iter().map(|f| f.id).collect(),
        };
        self.submit(target, None, sent, cx);
    }

    fn refuse(&mut self, why: Fault, cx: &mut Context<Self>) {
        self.show_fault(why);
        cx.notify();
    }

    fn show_fault(&mut self, fault: Fault) {
        self.fault = Some(fault);
        self.draft_scroll.scroll_to_bottom();
    }

    fn submit(
        &mut self,
        target: Option<MessageId>,
        choice: Option<usize>,
        sent: Sent,
        cx: &mut Context<Self>,
    ) {
        if self.sending {
            return;
        }
        if let Some(question) = target
            && self.question(question, cx).is_some_and(|(_, open)| !open)
        {
            return self.refuse(Fault::Answered(question), cx);
        }
        let prepared = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                if let Some(key) = self.run.as_ref().filter(|_| self.dock.is_none()) {
                    let valid = p.run(key.run).is_some_and(|r| {
                        r.run.agent == key.agent
                            && self.task.is_none_or(|task| {
                                r.run.task == Some(task) && p.task(task).is_some()
                            })
                    });
                    if !valid || (p.is_lead(key.agent) && self.task.is_none()) {
                        return Err(
                            "This destination is no longer available. Your draft is kept.".into(),
                        );
                    }
                    if self.task.is_some() && !sent.files.is_empty() {
                        return Err("Remove the files before posting a task comment.".into());
                    }
                    return Ok((None, sent.text.clone()));
                }
                questions::prepare(p, target, choice, sent.text.trim(), !sent.files.is_empty())
            })
            .unwrap_or_else(|| Err(LOADING.into()));
        let (reply, body) = match prepared {
            Ok(prepared) => prepared,
            Err(why) => return self.refuse(Fault::Said(why), cx),
        };
        let client = self.session.read(cx).client().clone();
        let catalog = read_catalog(&self.session, Some(self.project), cx);
        let chosen = self.effective_model(&catalog);
        let pick = x100_core::message::ChatPick {
            model: chosen.model,
            effort: chosen.effort,
            fix_subagents: chosen.fix_subagents,
        };
        let project = self.project;
        let agent = self
            .run
            .as_ref()
            .filter(|_| self.dock.is_none())
            .map(|key| key.agent);
        let changed = !self.model.fix_subagents
            && self
                .daemon_pick
                .as_ref()
                .is_some_and(|old| *old != pick.clone().normalized());
        let destination = self.dock.as_ref().map(|d| d.conversation.clone());
        let conversation = match reply {
            Some(question) => self
                .session
                .read(cx)
                .project(project, |p, _| p.message_target(question)),
            None => destination.as_ref().map(|d| *d.read(cx)),
        }
        .unwrap_or_default();
        let opening = self
            .dock
            .as_ref()
            .filter(|_| conversation == ChatTarget::New)
            .map(|d| d.first_send.clone());
        let task = self.task;
        let destination_revision = self.destination_revision;
        self.sending = true;
        self.model_picker = None;
        if choice.is_none() || !self.said_by_the_target_line() {
            self.fault = None;
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            let mut first = match &opening {
                Some(opening) => Some(opening.lock().await),
                None => None,
            };
            let conversation = first
                .as_deref()
                .copied()
                .flatten()
                .map_or(conversation, ChatTarget::Thread);
            let files = sent.files.clone();
            let result = match (agent, task) {
                (_, Some(task)) => client
                    .comment(project, x100_core::comment::Target::Task(task), body, None)
                    .await
                    .map(|_| None),
                (Some(agent), _) => client
                    .steer_with(project, agent, body, files, changed.then_some(pick))
                    .await
                    .map(|()| None),
                _ => client
                    .send_chat_in(project, body, files, reply, Some(pick), conversation)
                    .await
                    .map(Some),
            };
            if let (Ok(Some(id)), ChatTarget::New, Some(root)) =
                (&result, conversation, first.as_deref_mut())
            {
                *root = Some(*id);
            }
            let _ = this.update(cx, |c, cx| {
                c.sending = false;
                if let (Ok(Some(first)), ChatTarget::New, Some(draft)) =
                    (&result, conversation, &destination)
                {
                    c.begin(draft, *first, cx);
                }
                match result {
                    Ok(_) if destination_revision == c.destination_revision => {
                        c.take_out(&sent, cx)
                    }
                    Ok(_) => {}
                    Err(e) => c.show_fault(Fault::of_send(&e, target)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn begin(&self, draft: &Entity<ChatTarget>, first: MessageId, cx: &mut Context<Self>) {
        let began = draft.update(cx, |target, cx| {
            let is_new = *target == ChatTarget::New;
            if is_new {
                *target = ChatTarget::Thread(first);
                cx.notify();
            }
            is_new
        });
        if began {
            let project = self.project;
            self.session
                .update(cx, |s, cx| s.conversation_begun(project, first, cx));
        }
    }

    fn take_out(&mut self, sent: &Sent, cx: &mut Context<Self>) {
        if sent.revision == Some(self.input.read(cx).revision()) {
            self.input.update(cx, |i, cx| i.set_text("", cx));
            self.has_text = false;
        }
        self.attachments.retain(|f| !sent.files.contains(&f.id));
        self.pin(cx);
    }

    fn render_attachments(&self, cx: &mut Context<Self>) -> AnyElement {
        let project = self.project;
        let previews: Vec<_> = self
            .attachments
            .iter()
            .map(|f| {
                let image = self
                    .session
                    .update(cx, |s, cx| s.image(project, f.id, &f.media_type, cx));
                let id = f.id;
                div()
                    .relative()
                    .min_w_0()
                    .max_w_full()
                    .child(attach::preview(&self.session, project, f, image))
                    .child(
                        widgets::reachable(widgets::icon_button(
                            ("detach", id.ulid().0 as u64),
                            format!("Remove {}", f.name),
                            false,
                        ))
                        .debug_selector(move || format!("detach-{id}"))
                        .absolute()
                        .top_0()
                        .right_0()
                        .bg(theme::raised())
                        .size(px(20.))
                        .child(icons::drawn(icons::CLOSE, 13.))
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.attachments.retain(|file| file.id != id);
                                this.pin(cx);
                                this.focus(window, cx);
                                cx.notify();
                            },
                        )),
                    )
            })
            .collect();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .children(previews)
            .when(self.uploading > 0, |d| {
                d.child(
                    div()
                        .text_size(px(theme::TINY))
                        .text_color(theme::muted())
                        .child("Uploading…"),
                )
            })
            .into_any_element()
    }
}

fn aiming(id: String, selector: &'static str, label: String, tip: String) -> Stateful<Div> {
    let button = widgets::clickable(SharedString::from(id))
        .debug_selector(move || selector.into())
        .min_w_0()
        .max_w_full()
        .whitespace_nowrap()
        .overflow_hidden()
        .text_ellipsis()
        .px(px(6.))
        .py(px(2.))
        .rounded(px(5.))
        .text_color(theme::text())
        .child(label.clone());
    widgets::reachable(widgets::tipped(button, tip.into())).aria_label(label)
}

#[derive(Clone, Copy)]
pub(crate) enum Side {
    Above,
    Below,
}

pub(crate) fn popover(
    side: Side,
    panel: impl IntoElement,
    close: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let (place, anchor) = match side {
        Side::Above => (
            div().bottom_full().right_0().pb(px(8.)),
            gpui::Anchor::BottomRight,
        ),
        Side::Below => (div().top_full().left_0().pt(px(6.)), gpui::Anchor::TopLeft),
    };
    place.absolute().child(gpui::deferred(
        gpui::anchored()
            .anchor(anchor)
            .snap_to_window_with_margin(px(8.))
            .child(
                div()
                    .occlude()
                    .on_mouse_down_out(close)
                    .rounded(px(10.))
                    .shadow(vec![BoxShadow {
                        color: hsla(0., 0., 0., 0.65),
                        offset: point(px(0.), px(6.)),
                        blur_radius: px(24.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .child(panel),
            ),
    ))
}

fn pointing_while_dragging() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |_, _, window, _| {
            window.on_mouse_event(|_: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && window.last_input_was_keyboard() {
                    let position = window.mouse_position();
                    window.defer(cx, move |window, cx| {
                        window.dispatch_event(
                            PlatformInput::MouseMove(MouseMoveEvent {
                                position,
                                pressed_button: Some(MouseButton::Left),
                                modifiers: Modifiers::default(),
                            }),
                            cx,
                        );
                    });
                }
            })
        },
    )
    .absolute()
    .size_0()
}

impl Composer {
    fn resize_edge(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let resizing = self.resizing.clone();
        let bounds = self.input_bounds.clone();
        let entity = cx.entity();
        let dragging = resizing.get().is_some();
        div()
            .id("composer-resize")
            .debug_selector(|| "composer-resize".into())
            .absolute()
            .top(px(-3.))
            .left(px(12.))
            .right(px(12.))
            .h(px(7.))
            .cursor(gpui::CursorStyle::ResizeRow)
            .on_mouse_down(MouseButton::Left, {
                let resizing = resizing.clone();
                move |event, _, cx| {
                    cx.stop_propagation();
                    resizing.set(Some((
                        event.position.y,
                        f32::from(bounds.get().size.height),
                    )));
                }
            })
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, (), window, _| {
                        let (moved, ended) = (resizing.clone(), resizing.clone());
                        let (mover, ender) = (entity.clone(), entity.clone());
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if phase != DispatchPhase::Bubble || moved.get().is_none() {
                                return;
                            }
                            if event.pressed_button == Some(MouseButton::Left) {
                                mover.update(cx, |this, cx| this.drag_to(event.position.y, cx));
                            } else {
                                moved.set(None);
                                mover.update(cx, |_, cx| cx.notify());
                            }
                        });
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble
                                && event.button == MouseButton::Left
                                && ended.take().is_some()
                            {
                                ender.update(cx, |_, cx| cx.notify());
                            }
                        });
                    },
                )
                .size_full(),
            )
            .child(
                div()
                    .mx_auto()
                    .mt(px(2.))
                    .w(px(36.))
                    .h(px(3.))
                    .rounded(px(2.))
                    .when(dragging, |d| d.bg(theme::muted()))
                    .hover(|s| s.bg(gpui::rgba(0xffffff44))),
            )
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let run = self.run.is_some();
        let first = !run
            && !self
                .session
                .read(cx)
                .project(self.project, |p, _| super::started(p))
                .unwrap_or(true);
        let short = super::short_chat(window);
        let gap = px(if short { 4. } else { 8. });
        self.bind_run(cx);
        self.follow_pick(cx);
        let target = self.target_line(short, cx);
        let answers = matches!(self.aim, Some(Aim::Answer(_)));
        let problem = self
            .error()
            .filter(|_| !self.said_by_the_target_line())
            .map(str::to_owned);
        let attachments = self.render_attachments(cx);
        let catalog = read_catalog(&self.session, Some(self.project), cx);
        let active_model = self.effective_model(&catalog);
        let model_label = trigger_label(&active_model, &catalog);
        let locked = self.dock.is_none() && self.model.fix_subagents;
        if locked {
            self.model_picker = None;
        }
        let model_open = self.model_picker.is_some();
        let trigger = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let can_send = !self.input.read(cx).text().trim().is_empty()
            || !self.attachments.is_empty()
            || self.sending;
        let draft = div()
            .id("composer-draft")
            .debug_selector(|| "composer-draft".into())
            .flex_auto()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.draft_scroll)
            .flex()
            .flex_col()
            .gap(gap)
            .cursor_text()
            .on_click(cx.listener(|this, _, window, cx| this.focus(window, cx)))
            .child(
                div()
                    .flex_none()
                    .when(!short, |d| d.pr(px(24.)))
                    .when(first && !short && self.height.is_none(), |d| {
                        d.min_h(px(72.))
                    })
                    .when(run, |d| d.debug_selector(|| "thread-input".into()))
                    .child(self.input.clone()),
            )
            .child(div().flex_none().child(attachments))
            .when(self.task.is_none() && cx.has_active_drag(), |d| {
                d.child(
                    div()
                        .debug_selector(|| "drop-files".into())
                        .text_size(px(theme::TINY))
                        .text_color(theme::live())
                        .child("Drop files here to attach them"),
                )
                .child(pointing_while_dragging())
            })
            .when_some(problem, |d, e| {
                d.child(
                    div()
                        .debug_selector(|| "composer-error".into())
                        .flex_none()
                        .text_size(px(theme::TINY))
                        .text_color(theme::error())
                        .child(select::text(e)),
                )
            })
            .map(|d| match &self.adding {
                Adding::Idle => d,
                Adding::Choosing => d.child(
                    div()
                        .debug_selector(|| "choosing-files".into())
                        .text_size(px(theme::TINY))
                        .text_color(theme::muted())
                        .child("Choosing files…"),
                ),
                Adding::ByPath { field, .. } => d.child(
                    div()
                        .id("attach-path")
                        .debug_selector(|| "attach-path".into())
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .px(px(8.))
                        .py(px(5.))
                        .rounded(px(6.))
                        .bg(theme::bg())
                        .child(field.clone()),
                ),
            });
        let input = div()
            .id("composer-input")
            .debug_selector(move || {
                if run {
                    "run-composer"
                } else {
                    "composer-input"
                }
                .into()
            })
            .relative()
            .min_h_0()
            .flex()
            .flex_col()
            .when_some(self.height.filter(|_| !short), |d, h| d.h(px(h)))
            .child(draft)
            .when(!short, |d| {
                d.child(
                    widgets::reachable(widgets::icon_button(
                        "composer-maximize",
                        if self.height.is_some() {
                            "Make the box small again"
                        } else {
                            "Make the box taller"
                        },
                        false,
                    ))
                    .debug_selector(|| "composer-maximize".into())
                    .absolute()
                    .top(px(-2.))
                    .right(px(-2.))
                    .size(px(20.))
                    .rounded(px(5.))
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.focus(window, cx);
                        this.toggle_maximized(cx)
                    }))
                    .child(if self.height.is_some() {
                        icons::restore(13.).into_any_element()
                    } else {
                        icons::maximize(13.).into_any_element()
                    }),
                )
            })
            .child({
                let bounds = self.input_bounds.clone();
                canvas(|_, _, _| (), move |b, (), _, _| bounds.set(b))
                    .absolute()
                    .inset_0()
            });
        div()
            .id("composer")
            .relative()
            .w_full()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(gap)
            .px(px(12.))
            .py(px(if short { 5. } else { 10. }))
            .rounded(px(12.))
            .bg(gpui::rgb(0x18181a))
            .when(first, |d| {
                d.shadow(vec![BoxShadow {
                    color: hsla(0., 0., 1., 0.25),
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(28.),
                    spread_radius: px(0.),
                    inset: false,
                }])
            })
            .when(self.task.is_none(), |d| {
                d.drag_over::<ExternalPaths>(|style, _, _, _| style.bg(gpui::rgb(0x14241b)))
                    .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                        this.attach(paths.paths().to_vec(), cx)
                    }))
            })
            .when_some(self.picker().cloned(), |d, picker| {
                let width = self.input_bounds.get().size.width + px(24.);
                d.child(popover(
                    Side::Above,
                    div().w(width).min_w(px(300.)).child(picker),
                    cx.listener(|this, _, _, cx| {
                        if this.picking.take().is_some() {
                            cx.notify();
                        }
                    }),
                ))
            })
            .when_some(self.model_picker().cloned(), |d, picker| {
                let trigger = trigger.clone();
                d.child(popover(
                    Side::Above,
                    picker,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        if !trigger.get().contains(&event.position)
                            && this.model_picker.take().is_some()
                        {
                            cx.notify();
                        }
                    }),
                ))
            })
            .children(target)
            .when(!short, |d| d.child(self.resize_edge(cx)))
            .child(input)
            .child(
                div()
                    .debug_selector(move || {
                        if run {
                            "thread-actions"
                        } else {
                            "composer-actions"
                        }
                        .into()
                    })
                    .min_h(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(self.task.is_none(), |d| {
                        d.child(
                            widgets::clickable("add-files")
                                .debug_selector(|| "add-files".into())
                                .flex_none()
                                .size(px(28.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.focus(window, cx);
                                    this.add_files(window, cx)
                                }))
                                .map(|d| {
                                    widgets::reachable(widgets::tipped(d, "Attach files".into()))
                                })
                                .child(icons::plus(16.)),
                        )
                    })
                    .when(
                        self.run.as_ref().is_some_and(|key| key.is_child()) && self.task.is_none(),
                        |d| d.child(self.parent_line(cx)),
                    )
                    .children(self.recipient(cx))
                    .child(div().flex_1())
                    .when(self.task.is_none(), |row| {
                        row.child(
                            super::model_picker::model_button("model-picker", model_open)
                                .debug_selector(move || {
                                    if run {
                                        "run-model-picker"
                                    } else {
                                        "model-picker"
                                    }
                                    .into()
                                })
                                .min_w_0()
                                .max_w(px(210.))
                                .h(px(28.))
                                .px(px(8.))
                                .rounded(px(7.))
                                .when(model_open, |d| {
                                    d.relative().child(
                                        canvas(
                                            |_, _, _| (),
                                            move |bounds, (), _, _| trigger.set(bounds),
                                        )
                                        .absolute()
                                        .inset_0(),
                                    )
                                })
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .when(!locked, |d| {
                                    d.on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_model_picker(window, cx)
                                    }))
                                })
                                .map(|d| {
                                    if locked {
                                        return widgets::tipped(
                                            d.cursor_default(),
                                            format!("{model_label} · Fixed in Lead chat").into(),
                                        );
                                    }
                                    widgets::reachable(widgets::tipped(
                                        d,
                                        model_label.clone().into(),
                                    ))
                                })
                                .child(trigger_icon(&active_model, &catalog))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_size(px(theme::TINY))
                                        .child(model_label),
                                )
                                .when(!locked, |d| {
                                    d.child(div().flex_none().text_size(px(10.)).child("▾"))
                                }),
                        )
                    })
                    .when(can_send, |d| {
                        d.child(widgets::send_button(
                            if run { "thread-send" } else { "send" },
                            if self.task.is_some() {
                                "Comment on this run's task"
                            } else if self.run.as_ref().is_some_and(|key| key.is_child()) {
                                "Send to the parent agent"
                            } else if run {
                                "Send to agent"
                            } else if answers {
                                "Send the answer"
                            } else {
                                "Send"
                            },
                            self.sending,
                            cx.listener(|this, _, window, cx| {
                                this.focus(window, cx);
                                this.send(cx)
                            }),
                        ))
                    }),
            )
    }
}
