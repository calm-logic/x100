//! The box the builder writes in, for every message to the CEO. It carries attachments, and
//! answers the CEO's open question unless told not to. For a new project it also creates the
//! project as the first message is sent: files chosen before then are uploaded once it exists.

use std::path::PathBuf;

use gpui::{
    AnyElement, BoxShadow, Context, DispatchPhase, Entity, ExternalPaths, Focusable, Modifiers,
    MouseButton, MouseMoveEvent, PlatformInput, Subscription, Window, canvas, div, hsla, point,
    prelude::*, px,
};
use x100_core::file::FileRef;
use x100_core::id::{MessageId, ProjectId};

use super::attach;
use super::pick::{PickEvent, Picker};
use crate::glass;
use crate::input::{InputEvent, TextInput};
use crate::session::Session;
use crate::{theme, widgets};

/// Which question a message answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reply {
    /// The CEO's latest open question, if there is one.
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
    sending: bool,
    error: Option<String>,
    adding: Adding,
    /// The `@` picker, while it is open.
    picking: Option<(Entity<Picker>, Subscription)>,
    /// How long the text was when it was last looked at, so an `@` just typed opens the picker.
    seen: usize,
    _subscriptions: [Subscription; 2],
}

impl Composer {
    pub fn new(session: Entity<Session>, target: Target, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new("Write to the chief", true, cx));
        let subscription = cx.subscribe(&input, |this, _, InputEvent::Submit, cx| this.send(cx));
        // An `@` typed at the end of the box, as a word of its own, opens the picker.
        let typed = cx.observe(&input, |this, input, cx| {
            let text = input.read(cx).text().to_owned();
            let grew = text.len() > this.seen;
            this.seen = text.len();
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
            sending: false,
            error: None,
            adding: Adding::Idle,
            picking: None,
            seen: 0,
            _subscriptions: [subscription, typed],
        }
    }

    pub fn input_text(&self, cx: &gpui::App) -> String {
        self.input.read(cx).text().to_owned()
    }

    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.input.update(cx, |i, cx| i.set_text(text, cx));
        self.seen = text.len();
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

    /// "@": the picker, or closes it again.
    pub fn pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picking.take().is_none() {
            let picker = self.open_picker(cx);
            picker.update(cx, |p, cx| p.focus(window, cx));
        }
        cx.notify();
    }

    pub fn picker(&self) -> Option<&Entity<Picker>> {
        self.picking.as_ref().map(|(p, _)| p)
    }

    fn open_picker(&mut self, cx: &mut Context<Self>) -> Entity<Picker> {
        let (session, project) = (self.session.clone(), self.project());
        let picker = cx.new(|cx| Picker::new(session, project, cx));
        let events = cx.subscribe(&picker, |this, _, event, cx| {
            if let PickEvent::Chosen(path) = event {
                this.name(path, cx);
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
        let submit = cx.subscribe(&field, |this, field, InputEvent::Submit, cx| {
            let path = crate::platform::expand_home(field.read(cx).text().trim());
            if !path.is_empty() {
                this.adding = Adding::Idle;
                this.attach(vec![PathBuf::from(path)], cx);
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
                let mut open: Vec<_> = p.open_questions().collect();
                open.sort_by_key(|m| m.at);
                let question = match reply {
                    Reply::Nothing => None,
                    Reply::Latest => open.last(),
                    Reply::To(id) => open.iter().find(|m| m.message.id == id),
                }?;
                Some((question.message.id, question.message.body.clone()))
            })
            .flatten()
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

    pub fn send(&mut self, cx: &mut Context<Self>) {
        let body = self.input.read(cx).text().trim().to_owned();
        let empty = self.attachments.is_empty() && self.pending.is_empty();
        if self.sending || (body.is_empty() && empty) {
            return;
        }
        if self.uploading > 0 {
            self.error = Some("Wait for the files to finish uploading.".into());
            cx.notify();
            return;
        }
        let client = self.session.read(cx).client().clone();
        let mut files: Vec<_> = self.attachments.iter().map(|f| f.id).collect();
        let reply = self.answering(cx).map(|(id, _)| id);
        let target = self.target.clone();
        let pending = std::mem::take(&mut self.pending);
        self.sending = true;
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
            let sent = client.send_chat(project, body, files, reply).await;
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
        let answering = self.answering(cx);
        let attachments = self.render_attachments(cx);
        div()
            .id("composer")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(12.))
            .py(px(10.))
            .rounded(px(12.))
            .border_1()
            .border_color(gpui::rgba(0xffffff60))
            // Opaque, so the first message's glow stays outside it.
            .bg(gpui::rgb(0x18181a))
            .when(first, |d| {
                // As on the mock.
                d.border_color(gpui::rgba(0xffffffbf))
                    .shadow(vec![BoxShadow {
                        color: hsla(0., 0., 1., 0.25),
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(28.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
            })
            .drag_over::<ExternalPaths>(|style, _, _, _| {
                style.border_color(theme::live()).bg(gpui::rgb(0x14241b))
            })
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.attach(paths.paths().to_vec(), cx)
            }))
            .when_some(answering, |d, (_, question)| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(theme::TINY))
                        .text_color(theme::ask())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(format!("Answering: {question}")),
                        )
                        .child(
                            div()
                                .id("no-answer")
                                .cursor_pointer()
                                .text_color(theme::muted())
                                .hover(|s| s.text_color(theme::text()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.reply = Reply::Nothing;
                                    cx.notify();
                                }))
                                .child("×"),
                        ),
                )
            })
            .child(
                div()
                    .id("composer-input")
                    .debug_selector(|| "composer-input".into())
                    .when(first, |d| d.min_h(px(72.)))
                    .cursor_text()
                    // The box is taller than its first line: a click anywhere in it writes there.
                    .on_click(cx.listener(|this, _, window, cx| this.focus(window, cx)))
                    .child(self.input.clone()),
            )
            .when_some(self.picker().cloned(), |d, picker| d.child(picker))
            .child(attachments)
            // The app starts no drags of its own, so any drag is files from the desktop.
            .when(cx.has_active_drag(), |d| {
                d.child(
                    div()
                        .debug_selector(|| "drop-files".into())
                        .text_size(px(theme::TINY))
                        .text_color(theme::live())
                        .child("Drop files here to attach them"),
                )
                .child(pointing_while_dragging())
            })
            .when_some(self.error.clone(), |d, e| {
                d.child(
                    div()
                        .debug_selector(|| "composer-error".into())
                        .text_size(px(theme::TINY))
                        .text_color(theme::error())
                        .child(e),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        widgets::round_button("add-files", "+")
                            .debug_selector(|| "add-files".into())
                            .on_click(
                                cx.listener(|this, _, window, cx| this.add_files(window, cx)),
                            ),
                    )
                    .child(
                        widgets::round_button("name-path", "@")
                            .debug_selector(|| "name-path".into())
                            .on_click(cx.listener(|this, _, window, cx| this.pick(window, cx))),
                    )
                    // What "+" is doing shows beside it.
                    .child(div().flex_1().min_w_0().map(|d| {
                        match &self.adding {
                            Adding::Idle => d,
                            Adding::Choosing => d
                                .debug_selector(|| "choosing-files".into())
                                .text_size(px(theme::TINY))
                                .text_color(theme::muted())
                                .child("Choosing files…"),
                            Adding::ByPath { field, .. } => d.child(
                                div()
                                    .debug_selector(|| "attach-path".into())
                                    .px(px(8.))
                                    .py(px(5.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(theme::line())
                                    .child(field.clone()),
                            ),
                        }
                    }))
                    .child(
                        glass::primary("send", if self.sending { "Sending…" } else { "Send" })
                            .rim_only()
                            .selector("send")
                            .on_click(cx.listener(|this, _, _, cx| this.send(cx))),
                    ),
            )
    }
}
