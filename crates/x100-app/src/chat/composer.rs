//! The box the builder writes in, for every message to the CEO. It carries attachments, and
//! answers the CEO's open question unless told not to. For a new project it also creates the
//! project as the first message is sent: files chosen before then are uploaded once it exists.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, BoxShadow, Context, DispatchPhase, Entity, ExternalPaths, Focusable,
    Modifiers, MouseButton, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, PlatformInput,
    Subscription, Window, canvas, div, hsla, point, prelude::*,
};
use x100_core::file::FileRef;
use x100_core::id::{MessageId, ProjectId};

use super::attach;
use super::model_picker::{
    ModelPickEvent, ModelPicker, ModelSelection, read_catalog, trigger_icon, trigger_label,
};
use super::pick::{PickEvent, Picker};
use crate::glass;
use crate::input::{InputEvent, TextInput};
use crate::select;
use crate::session::Session;
use crate::theme;

/// Which question a message answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reply {
    /// The chief's oldest open question, if there is one.
    Latest,
    /// None: the builder dismissed the question for this message.
    Nothing,
    To(MessageId),
}

/// Where "+" is in adding files.
enum Adding {
    Idle,
    /// The desktop's file dialog is open.
    Choosing,
    /// No file dialog could be opened, so a field for a file's path is.
    ByPath {
        field: Entity<TextInput>,
        _submit: Subscription,
    },
}

/// Where a message goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Project(ProjectId),
    /// A project that does not exist yet, on an existing folder if one is named.
    New {
        folder: Option<String>,
    },
}

pub struct Composer {
    session: Entity<Session>,
    target: Target,
    input: Entity<TextInput>,
    attachments: Vec<FileRef>,
    /// Files chosen for a new project, uploaded once the project exists.
    pending: Vec<PathBuf>,
    uploading: usize,
    reply: Reply,
    folded_question: Option<MessageId>,
    sending: bool,
    error: Option<String>,
    adding: Adding,
    /// The `@` picker, while it is open.
    picking: Option<(Entity<Picker>, Subscription)>,
    /// The model and effort picked for the chief (`Auto` when both are `None`), sent with each
    /// message. It starts as the project's pick, which the daemon keeps.
    model: ModelSelection,
    /// The project's pick as this composer last read it, so a change the daemon reports (a send
    /// from this window or any other client) shows in the picker, and a pick made here and not
    /// sent yet is not overwritten until it does.
    daemon_pick: Option<Option<x100_core::message::ChatPick>>,
    /// The three-pane model and effort picker popover, while it is open.
    model_picker: Option<(Entity<ModelPicker>, Subscription)>,
    /// How long the text was when it was last looked at, so an `@` just typed opens the picker.
    seen: usize,
    /// Whether the input had non-whitespace text on the last render, so Send shows and hides live.
    has_text: bool,
    /// The text area's height once the builder has sized it, `None` while it fits its text.
    height: Option<f32>,
    /// While the top edge is dragged: where the pointer started and the height then.
    resizing: Rc<Cell<Option<(Pixels, f32)>>>,
    /// The text area as last drawn, which a drag starts from.
    input_bounds: Rc<Cell<Bounds<Pixels>>>,
    _subscriptions: [Subscription; 2],
}

/// The height the maximize button gives the text area, and the range a drag keeps it in.
const MAXIMIZED: f32 = 420.;
const SHORTEST: f32 = 36.;
const TALLEST: f32 = 720.;

impl Composer {
    pub fn new(session: Entity<Session>, target: Target, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new("Write to the chief", true, cx));
        let subscription = cx.subscribe(&input, |this, _, event, cx| {
            if *event == InputEvent::Submit {
                this.send(cx);
            }
        });
        // An `@` typed at the end of the box, as a word of its own, opens the picker; toggling
        // between empty and non-empty text updates whether the Send button is shown.
        let typed = cx.observe(&input, |this, input, cx| {
            let text = input.read(cx).text().to_owned();
            let grew = text.len() > this.seen;
            this.seen = text.len();
            let has_text = !text.trim().is_empty();
            if has_text != this.has_text {
                this.has_text = has_text;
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
            target,
            input,
            attachments: Vec::new(),
            pending: Vec::new(),
            uploading: 0,
            reply: Reply::Latest,
            folded_question: None,
            sending: false,
            error: None,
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
            _subscriptions: [subscription, typed],
        }
    }

    /// The text area's height once the builder has sized it.
    pub fn height(&self) -> Option<f32> {
        self.height
    }

    /// Maximizes the text area, or brings a sized one back to the size of its text.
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
        // Dragging the top edge up makes the box taller.
        let height = (start + f32::from(from - y)).clamp(SHORTEST, TALLEST);
        if self.height != Some(height) {
            self.height = Some(height);
            cx.notify();
        }
    }

    pub fn input_text(&self, cx: &gpui::App) -> String {
        self.input.read(cx).text().to_owned()
    }

    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.input.update(cx, |i, cx| i.set_text(text, cx));
        self.seen = text.len();
        self.has_text = !text.trim().is_empty();
        cx.notify();
    }

    /// Why the last message was not sent, while that is said.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn attachments(&self) -> &[FileRef] {
        &self.attachments
    }

    /// The files chosen for a new project, not uploaded yet.
    pub fn pending(&self) -> &[PathBuf] {
        &self.pending
    }

    pub fn target(&self) -> &Target {
        &self.target
    }

    /// The existing folder a new project starts on, or none.
    pub fn set_folder(&mut self, folder: Option<String>, cx: &mut Context<Self>) {
        if let Target::New { folder: f } = &mut self.target {
            *f = folder;
            cx.notify();
        }
    }

    fn project(&self) -> Option<ProjectId> {
        match self.target {
            Target::Project(p) => Some(p),
            Target::New { .. } => None,
        }
    }

    /// Whether the field for a file's path is open.
    pub fn typing_path(&self) -> bool {
        matches!(self.adding, Adding::ByPath { .. })
    }

    /// "+": the desktop's file dialog. Where none can be opened, a field for a file's path
    /// instead, which "+" closes again.
    pub fn add_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.adding {
            Adding::Choosing => return,
            Adding::ByPath { .. } => self.adding = Adding::Idle,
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
                                c.error = Some(format!("Could not open a file dialog: {e}"));
                                c.type_path(window, cx);
                            }
                        }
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

    /// Takes the project's pick into the picker whenever the daemon reports it changed: on
    /// opening the project, after a restart, and when any client sends with another pick.
    fn follow_pick(&mut self, cx: &mut Context<Self>) {
        let Some(project) = self.project() else {
            return;
        };
        let pick = self
            .session
            .read(cx)
            .project(project, |p, _| {
                p.project().and_then(|p| p.chat_pick.clone())
            })
            .unwrap_or_default();
        if self.daemon_pick.as_ref() != Some(&pick) {
            self.model = pick
                .clone()
                .map_or_else(ModelSelection::default, |p| ModelSelection {
                    model: p.model,
                    effort: p.effort,
                });
            self.daemon_pick = Some(pick);
        }
    }

    pub fn model_picker(&self) -> Option<&Entity<ModelPicker>> {
        self.model_picker.as_ref().map(|(p, _)| p)
    }

    fn toggle_model_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.model_picker.take().is_some() {
            cx.notify();
            return;
        }
        self.picking = None;
        let (session, project, current) =
            (self.session.clone(), self.project(), self.model.clone());
        let picker = cx.new(|cx| ModelPicker::new(session, project, current, cx));
        picker.update(cx, |p, cx| p.focus_search(window, cx));
        let sub = cx.subscribe(&picker, |this, _, event, cx| {
            match event {
                ModelPickEvent::Changed(sel) => {
                    this.model = sel.clone();
                }
                ModelPickEvent::Close => {
                    this.model_picker = None;
                }
            }
            cx.notify();
        });
        self.model_picker = Some((picker, sub));
        cx.notify();
    }

    fn open_picker(&mut self, cx: &mut Context<Self>) -> Entity<Picker> {
        let (session, project) = (self.session.clone(), self.project());
        let picker = cx.new(|cx| Picker::new(session, project, cx));
        let events = cx.subscribe(&picker, |this, _, event, cx| {
            if let PickEvent::Chosen(path) = event {
                // The picker browses this machine; the mention names the path the daemon grants.
                this.name(&crate::platform::daemon_path(path.clone()), cx);
            }
            this.picking = None;
            cx.notify();
        });
        self.picking = Some((picker.clone(), events));
        cx.notify();
        picker
    }

    /// Puts `path` into the box as a mention that names it and no other, in place of the `@`
    /// that opened the picker.
    pub fn name(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        let Some(mention) = x100_core::access::mention(path) else {
            self.error = Some(format!("{} cannot be named with @", path.display()));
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
        let field = cx.new(|cx| TextInput::new("Path to a file, then Enter", false, cx));
        let submit = cx.subscribe(&field, |this, field, event, cx| {
            if *event == InputEvent::Submit {
                let path = crate::platform::expand_home(field.read(cx).text().trim());
                if !path.is_empty() {
                    this.adding = Adding::Idle;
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

    /// Answer this question with the next message.
    pub fn answer(&mut self, question: MessageId, cx: &mut Context<Self>) {
        self.reply = Reply::To(question);
        cx.notify();
    }

    /// The question the next message answers, with its text.
    fn answering(&self, cx: &Context<Self>) -> Option<(MessageId, String)> {
        let reply = self.reply;
        self.session
            .read(cx)
            .project(self.project()?, |p, _| {
                let question = match reply {
                    Reply::Nothing => None,
                    Reply::Latest => x100_client::waiting::question_answered(p, None),
                    Reply::To(id) => x100_client::waiting::question_answered(p, Some(id)),
                }?;
                Some((question.message.id, question.message.body.clone()))
            })
            .flatten()
    }

    fn card(&self, cx: &Context<Self>) -> Option<(x100_client::questions::Card, usize)> {
        self.session
            .read(cx)
            .project(self.project()?, |p, _| {
                let cards = x100_client::questions::cards(p);
                let count = cards.len();
                cards.into_iter().next().map(|c| (c, count))
            })
            .flatten()
    }

    fn question_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (card, count) = self.card(cx)?;
        let id = card.id;
        let folded = self.folded_question == Some(id);
        let mut panel = div()
            .id("question-card")
            .debug_selector(|| "question-card".into())
            .flex()
            .flex_col()
            .gap(crate::theme::px(8.))
            .p(crate::theme::px(10.))
            .rounded(crate::theme::px(8.))
            .bg(theme::raised())
            .child(
                div()
                    .id("fold-question")
                    .debug_selector(|| "fold-question".into())
                    .cursor_pointer()
                    .child(format!(
                        "{} {} · 1 of {}",
                        if folded { "▸" } else { "▾" },
                        card.header,
                        count
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.folded_question = if folded { None } else { Some(id) };
                        cx.notify();
                    })),
            );
        if !folded {
            panel = panel.child(select::text(card.body));
            for (i, option) in card.options.into_iter().enumerate() {
                panel = panel.child(
                    div()
                        .id(("question-option", i))
                        .debug_selector(move || format!("question-option-{}", i + 1))
                        .cursor_pointer()
                        .p(crate::theme::px(6.))
                        .rounded(crate::theme::px(6.))
                        .hover(|d| d.bg(theme::raised()))
                        .child(format!(
                            "○ {}. {}{}",
                            i + 1,
                            option.label,
                            if option.recommended {
                                " (Recommended)"
                            } else {
                                ""
                            }
                        ))
                        .child(div().text_color(theme::muted()).child(option.description))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.choose(id, i + 1, cx);
                        })),
                );
            }
        }
        Some(panel.into_any_element())
    }

    /// Uploads each file and attaches it once the daemon has it, one after another, so they are
    /// attached in the order they were chosen however long each takes.
    pub fn attach(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(project) = self.project() else {
            self.pending.extend(paths);
            cx.notify();
            return;
        };
        self.uploading += paths.len();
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
                        }
                        Err(e) => c.error = Some(e),
                    }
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

    /// Answer a particular visible option. The id remains explicit even if another client closes it.
    pub fn choose(&mut self, question: MessageId, number: usize, cx: &mut Context<Self>) {
        self.reply = Reply::To(question);
        self.send_answer(Some(number), cx);
    }

    pub fn send(&mut self, cx: &mut Context<Self>) {
        self.send_answer(None, cx);
    }

    fn send_answer(&mut self, choice: Option<usize>, cx: &mut Context<Self>) {
        let mut body = self.input.read(cx).text().trim().to_owned();
        let empty = self.attachments.is_empty() && self.pending.is_empty();
        if self.sending || (choice.is_none() && body.is_empty() && empty) {
            return;
        }
        if self.uploading > 0 {
            self.error = Some("Wait for the files to finish uploading.".into());
            cx.notify();
            return;
        }
        let client = self.session.read(cx).client().clone();
        let mut files: Vec<_> = self.attachments.iter().map(|f| f.id).collect();
        let reply = self.reply;
        let prepared =
            self.project()
                .and_then(|project| {
                    self.session.read(cx).project(project, |p, _| {
                        let target = match reply {
                            Reply::Nothing => None,
                            Reply::Latest => x100_client::waiting::question_answered(p, None)
                                .map(|m| m.message.id),
                            Reply::To(id) => Some(id),
                        };
                        x100_client::questions::prepare(p, target, choice, &body, !empty)
                    })
                })
                .unwrap_or_else(|| {
                    if choice.is_some() {
                        Err("This question has already been answered. Your draft is kept.".into())
                    } else {
                        Ok((None, body.clone()))
                    }
                });
        let (reply, answer) = match prepared {
            Ok(answer) => answer,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        body = answer;
        let catalog = read_catalog(&self.session, self.project(), cx);
        let chosen = catalog.sanitize(&self.model);
        let target = self.target.clone();
        let pending = std::mem::take(&mut self.pending);
        self.sending = true;
        self.model_picker = None;
        self.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            // A new project is made now, and what was chosen for it uploaded to it.
            let project = match target {
                Target::Project(p) => p,
                Target::New { folder } => match client.create_project(folder).await {
                    Ok(p) => p,
                    Err(e) => {
                        let _ = this.update(cx, |c, cx| c.failed(None, pending, e.to_string(), cx));
                        return;
                    }
                },
            };
            for (i, path) in pending.iter().enumerate() {
                let read = cx.background_spawn({
                    let path = path.clone();
                    async move { std::fs::read(path) }
                });
                match attach::upload(client.clone(), project, path.clone(), read.await).await {
                    Ok(up) => files.push(up.file.id),
                    Err(e) => {
                        let rest = pending[i..].to_vec();
                        let _ = this.update(cx, |c, cx| c.failed(Some(project), rest, e, cx));
                        return;
                    }
                }
            }
            let sent = client
                .send_chat_with(
                    project,
                    body,
                    files,
                    reply,
                    Some(x100_core::message::ChatPick {
                        model: chosen.model,
                        effort: chosen.effort,
                    }),
                )
                .await;
            let _ = this.update(cx, |c, cx| match sent {
                Ok(_) => {
                    c.sending = false;
                    c.input.update(cx, |i, cx| i.set_text("", cx));
                    c.attachments.clear();
                    c.reply = Reply::Latest;
                    if c.project().is_none() {
                        // The start is ready for another project; this one is shown.
                        c.target = Target::New { folder: None };
                        c.session.update(cx, |s, cx| s.select(project, cx));
                    }
                    cx.notify();
                }
                Err(e) => c.failed(Some(project), Vec::new(), e.to_string(), cx),
            });
        })
        .detach();
    }

    /// A send that did not go through. A project made on the way is kept, so trying again sends
    /// to it rather than making another.
    fn failed(
        &mut self,
        made: Option<ProjectId>,
        pending: Vec<PathBuf>,
        error: String,
        cx: &mut Context<Self>,
    ) {
        self.sending = false;
        if let Some(project) = made {
            self.target = Target::Project(project);
        }
        self.pending.extend(pending);
        self.error = Some(format!("Not sent: {error}"));
        cx.notify();
    }

    fn render_attachments(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut previews: Vec<_> = match self.project() {
            Some(project) => self
                .attachments
                .iter()
                .map(|f| {
                    let image = self
                        .session
                        .update(cx, |s, cx| s.image(project, f.id, &f.media_type, cx));
                    attach::preview(f, image)
                })
                .collect(),
            None => Vec::new(),
        };
        previews.extend(self.pending.iter().map(|p| attach::pending(p)));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(crate::theme::px(6.))
            .children(previews)
            .when(self.uploading > 0, |d| {
                d.child(
                    div()
                        .text_size(crate::theme::px(theme::TINY))
                        .text_color(theme::muted())
                        .child("Uploading…"),
                )
            })
            .into_any_element()
    }
}

/// GPUI ignores hover while the last input was a key, and counts a drag from the desktop as
/// neither keys nor pointer, so files dragged in straight after typing would never land. A pointer
/// move where the drag already is, sent once the drag moves, ends that.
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

/// A crisp plus icon for attaching files, drawn with strokes on a 16px square.
fn plus_icon() -> impl IntoElement {
    div().size(crate::theme::px(16.)).child(
        canvas(
            |_, _, _| (),
            |bounds: Bounds<Pixels>, (), window, _| {
                let s = f32::from(bounds.size.width.min(bounds.size.height));
                let o = bounds.origin;
                let at = |x: f32, y: f32| {
                    point(o.x + crate::theme::px(x * s), o.y + crate::theme::px(y * s))
                };
                let colour = theme::text();
                let stroke = crate::theme::px(1.6);

                let mut vertical = PathBuilder::stroke(stroke);
                vertical.move_to(at(0.50, 0.18));
                vertical.line_to(at(0.50, 0.82));
                if let Ok(path) = vertical.build() {
                    window.paint_path(path, colour);
                }

                let mut horizontal = PathBuilder::stroke(stroke);
                horizontal.move_to(at(0.18, 0.50));
                horizontal.line_to(at(0.82, 0.50));
                if let Ok(path) = horizontal.build() {
                    window.paint_path(path, colour);
                }
            },
        )
        .size_full(),
    )
}

/// A crisp upward arrow icon for the send button, drawn with strokes on a 14px square.
fn send_arrow_icon(sending: bool) -> impl IntoElement {
    let colour = if sending {
        theme::muted()
    } else {
        theme::text()
    };
    div().size(crate::theme::px(14.)).child(
        canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, (), window, _| {
                let s = f32::from(bounds.size.width.min(bounds.size.height));
                let o = bounds.origin;
                let at = |x: f32, y: f32| {
                    point(o.x + crate::theme::px(x * s), o.y + crate::theme::px(y * s))
                };
                let stroke = crate::theme::px(1.7);

                let mut shaft = PathBuilder::stroke(stroke);
                shaft.move_to(at(0.50, 0.84));
                shaft.line_to(at(0.50, 0.18));
                if let Ok(path) = shaft.build() {
                    window.paint_path(path, colour);
                }

                let mut head = PathBuilder::stroke(stroke);
                head.move_to(at(0.20, 0.46));
                head.line_to(at(0.50, 0.16));
                head.line_to(at(0.80, 0.46));
                if let Ok(path) = head.build() {
                    window.paint_path(path, colour);
                }
            },
        )
        .size_full(),
    )
}

impl Composer {
    /// The strip along the top edge that sizes the text area when dragged.
    fn resize_edge(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let resizing = self.resizing.clone();
        let bounds = self.input_bounds.clone();
        let entity = cx.entity();
        let dragging = resizing.get().is_some();
        div()
            .id("composer-resize")
            .debug_selector(|| "composer-resize".into())
            .absolute()
            .top(crate::theme::px(-3.))
            .left(crate::theme::px(12.))
            .right(crate::theme::px(12.))
            .h(crate::theme::px(7.))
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
                    .mt(crate::theme::px(2.))
                    .w(crate::theme::px(36.))
                    .h(crate::theme::px(3.))
                    .rounded(crate::theme::px(2.))
                    .when(dragging, |d| d.bg(theme::muted()))
                    .hover(|s| s.bg(gpui::rgba(0xffffff44))),
            )
    }
}

impl Render for Composer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Before a project's first message the box draws the eye.
        let first = match self.project() {
            Some(p) => !self
                .session
                .read(cx)
                .project(p, |p, _| super::started(p))
                .unwrap_or(true),
            None => true,
        };
        self.follow_pick(cx);
        let answering = self.answering(cx);
        let attachments = self.render_attachments(cx);
        let catalog = read_catalog(&self.session, self.project(), cx);
        let active_model = catalog.sanitize(&self.model);
        let model_label = trigger_label(&active_model, &catalog);
        let model_open = self.model_picker.is_some();
        let can_send = !self.input.read(cx).text().trim().is_empty()
            || !self.attachments.is_empty()
            || !self.pending.is_empty()
            || self.sending;
        let card = self.question_card(cx);
        div()
            .id("composer")
            .capture_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, _, cx| {
                if this.input.read(cx).text().is_empty()
                    && e.keystroke.modifiers == gpui::Modifiers::none()
                    && let Ok(n) = e.keystroke.key.parse::<usize>()
                    && let Some((card, _)) = this.card(cx)
                    && n > 0
                    && n <= card.options.len()
                {
                    this.choose(card.id, n, cx);
                    cx.stop_propagation();
                }
            }))
            .children(card)
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .gap(crate::theme::px(8.))
            .px(crate::theme::px(12.))
            .py(crate::theme::px(10.))
            .rounded(crate::theme::px(12.))
            // Opaque, so the first message's glow stays outside it.
            .bg(gpui::rgb(0x18181a))
            .when(first, |d| {
                // As on the mock.
                d.shadow(vec![BoxShadow {
                    color: hsla(0., 0., 1., 0.25),
                    offset: point(crate::theme::px(0.), crate::theme::px(0.)),
                    blur_radius: crate::theme::px(28.),
                    spread_radius: crate::theme::px(0.),
                    inset: false,
                }])
            })
            .drag_over::<ExternalPaths>(|style, _, _, _| style.bg(gpui::rgb(0x14241b)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.attach(paths.paths().to_vec(), cx)
            }))
            .when_some(self.picker().cloned(), |d, picker| {
                // Floating menu anchored above the composer so opening it never displaces the
                // input box.
                d.child(
                    div()
                        .absolute()
                        .bottom_full()
                        .left_0()
                        .right_0()
                        .pb(crate::theme::px(8.))
                        .child(gpui::deferred(
                            div()
                                .occlude()
                                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                    if this.picking.take().is_some() {
                                        cx.notify();
                                    }
                                }))
                                .rounded(crate::theme::px(10.))
                                .shadow(vec![BoxShadow {
                                    color: hsla(0., 0., 0., 0.6),
                                    offset: point(crate::theme::px(0.), crate::theme::px(6.)),
                                    blur_radius: crate::theme::px(20.),
                                    spread_radius: crate::theme::px(0.),
                                    inset: false,
                                }])
                                .child(picker),
                        )),
                )
            })
            .when_some(self.model_picker().cloned(), |d, picker| {
                d.child(
                    div()
                        .absolute()
                        .bottom_full()
                        .right_0()
                        .pb(crate::theme::px(8.))
                        .child(gpui::deferred(
                            div()
                                .occlude()
                                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                    if this.model_picker.take().is_some() {
                                        cx.notify();
                                    }
                                }))
                                .rounded(crate::theme::px(10.))
                                .shadow(vec![BoxShadow {
                                    color: hsla(0., 0., 0., 0.65),
                                    offset: point(crate::theme::px(0.), crate::theme::px(6.)),
                                    blur_radius: crate::theme::px(24.),
                                    spread_radius: crate::theme::px(0.),
                                    inset: false,
                                }])
                                .child(picker),
                        )),
                )
            })
            .when_some(answering, |d, (_, question)| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(crate::theme::px(6.))
                        .text_size(crate::theme::px(theme::TINY))
                        .text_color(theme::ask())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(select::text(format!("Answering: {question}"))),
                        )
                        .child(
                            crate::widgets::clickable("no-answer")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.reply = Reply::Nothing;
                                    cx.notify();
                                }))
                                .child("×"),
                        ),
                )
            })
            .child(self.resize_edge(cx))
            .child(
                div()
                    .id("composer-input")
                    .debug_selector(|| "composer-input".into())
                    .relative()
                    .pr(crate::theme::px(24.))
                    .when(first && self.height.is_none(), |d| {
                        d.min_h(crate::theme::px(72.))
                    })
                    .when_some(self.height, |d, h| {
                        d.h(crate::theme::px(h)).overflow_y_scroll()
                    })
                    .cursor_text()
                    // The box is taller than its first line: a click anywhere in it writes there.
                    .on_click(cx.listener(|this, _, window, cx| this.focus(window, cx)))
                    .child(self.input.clone())
                    .child(
                        crate::widgets::clickable("composer-maximize")
                            .debug_selector(|| "composer-maximize".into())
                            .absolute()
                            .top(crate::theme::px(-2.))
                            .right(crate::theme::px(-2.))
                            .size(crate::theme::px(20.))
                            .rounded(crate::theme::px(5.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.toggle_maximized(cx)
                            }))
                            .child(if self.height.is_some() {
                                super::icons::restore(13.).into_any_element()
                            } else {
                                super::icons::maximize(13.).into_any_element()
                            }),
                    )
                    .child({
                        let bounds = self.input_bounds.clone();
                        canvas(|_, _, _| (), move |b, (), _, _| bounds.set(b))
                            .absolute()
                            .inset_0()
                    }),
            )
            .child(attachments)
            // The app starts no drags of its own, so any drag is files from the desktop.
            .when(cx.has_active_drag(), |d| {
                d.child(
                    div()
                        .debug_selector(|| "drop-files".into())
                        .text_size(crate::theme::px(theme::TINY))
                        .text_color(theme::live())
                        .child("Drop files here to attach them"),
                )
                .child(pointing_while_dragging())
            })
            .when_some(self.error.clone(), |d, e| {
                d.child(
                    div()
                        .debug_selector(|| "composer-error".into())
                        .text_size(crate::theme::px(theme::TINY))
                        .text_color(theme::error())
                        .child(select::text(e)),
                )
            })
            .child(
                div()
                    .min_h(crate::theme::px(28.))
                    .flex()
                    .items_center()
                    .gap(crate::theme::px(8.))
                    .child(
                        crate::widgets::clickable("add-files")
                            .debug_selector(|| "add-files".into())
                            .flex_none()
                            .size(crate::theme::px(28.))
                            .rounded(crate::theme::px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(cx.listener(|this, _, window, cx| this.add_files(window, cx)))
                            .child(plus_icon()),
                    )
                    // What attaching is doing shows beside it.
                    .child(div().flex_1().min_w_0().map(|d| {
                        match &self.adding {
                            Adding::Idle => d,
                            Adding::Choosing => d
                                .debug_selector(|| "choosing-files".into())
                                .text_size(crate::theme::px(theme::TINY))
                                .text_color(theme::muted())
                                .child("Choosing files…"),
                            Adding::ByPath { field, .. } => d.child(
                                div()
                                    .debug_selector(|| "attach-path".into())
                                    .px(crate::theme::px(8.))
                                    .py(crate::theme::px(5.))
                                    .rounded(crate::theme::px(6.))
                                    .bg(theme::bg())
                                    .child(field.clone()),
                            ),
                        }
                    }))
                    // Model and effort picker directly to the left of Send.
                    .child(
                        crate::widgets::clickable_active("model-picker", model_open)
                            .debug_selector(|| "model-picker".into())
                            .flex_none()
                            .max_w(crate::theme::px(210.))
                            .h(crate::theme::px(28.))
                            .px(crate::theme::px(8.))
                            .rounded(crate::theme::px(7.))
                            .when(model_open, |d| d.bg(theme::selected()))
                            .flex()
                            .items_center()
                            .gap(crate::theme::px(6.))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_model_picker(window, cx)
                            }))
                            .child(trigger_icon(&active_model, &catalog))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(crate::theme::px(theme::TINY))
                                    .child(model_label),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(crate::theme::px(10.))
                                    .child("▾"),
                            ),
                    )
                    .when(can_send, |d| {
                        d.child(
                            glass::primary_icon("send", send_arrow_icon(self.sending))
                                .rim_only()
                                .selector("send")
                                .on_click(cx.listener(|this, _, _, cx| this.send(cx))),
                        )
                    }),
            )
    }
}
