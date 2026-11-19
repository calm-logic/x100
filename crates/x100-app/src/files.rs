//! The Files tab: every file the project holds outside the code, each with a preview, its kind,
//! who added it and its size. Evidence comes first: each recording plays in its card, tagged
//! with the task it shows, from its first frame at once. A file is removed with a confirm, and
//! the removal is logged. Each file opens to its thread of comments, in a panel beside the cards,
//! where the builder leaves one.

use gpui::{
    AnyElement, Context, Entity, FontWeight, ObjectFit, Pixels, Subscription, Window, div, img,
    prelude::*, px,
};
use x100_client::Change;
use x100_core::comment::Target;
use x100_core::fold::{ProjectPart, ProjectState};
use x100_core::id::{FileId, ProjectId, TaskId};
use x100_core::party::Party;

use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::thread::{ThreadEvent, ThreadView};
use crate::{theme, words};

const CARD_WIDTH: f32 = 168.;
const PREVIEW_HEIGHT: f32 = 84.;
/// A recording is read, not glanced at: two cards wide, at the page's own shape.
const EVIDENCE_WIDTH: f32 = 2. * CARD_WIDTH + 12.;
const EVIDENCE_HEIGHT: f32 = (EVIDENCE_WIDTH - 18.) * 640. / 1024.;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileModel {
    pub id: FileId,
    pub name: String,
    pub media_type: String,
    pub kind: String,
    pub by: String,
    pub size: u64,
    /// For a recording, the task it shows.
    pub evidence: Option<Shows>,
    /// Comments in its thread.
    pub comments: usize,
}

/// What a recording shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shows {
    pub task: TaskId,
    pub title: String,
    /// Where it was played from and what was done, in words.
    pub how: String,
}

impl FileModel {
    /// Every file the project holds: recordings first, then the rest, each in the order they were
    /// added.
    pub fn all(p: &ProjectState) -> Vec<FileModel> {
        let mut files: Vec<_> = p.files().collect();
        files.sort_by_key(|f| (f.file.evidence.is_none(), f.added, f.file.id));
        files
            .into_iter()
            .map(|f| FileModel {
                id: f.file.id,
                name: f.file.name.clone(),
                media_type: f.file.media_type.clone(),
                kind: words::kind(&f.file.media_type),
                by: match f.file.added_by {
                    Party::Builder => "You".into(),
                    Party::Agent(a) => p
                        .agent(a)
                        .map_or_else(|| "an agent".into(), |a| a.role.clone()),
                },
                size: f.file.size,
                evidence: f.file.evidence.as_ref().map(|e| Shows {
                    task: e.task,
                    title: p
                        .task(e.task)
                        .map_or_else(|| e.task.to_string(), |t| t.task.title.clone()),
                    how: x100_client::roadmap::recorded(e),
                }),
                comments: f.thread.iter().filter(|e| e.comment().is_some()).count(),
            })
            .collect()
    }
}

pub struct FilesView {
    session: Entity<Session>,
    project: ProjectId,
    files: Vec<FileModel>,
    /// The file the builder is being asked to confirm removing.
    confirming: Option<FileId>,
    outcome: Option<Outcome>,
    /// The thread open beside the cards.
    thread: Option<(Entity<ThreadView>, Subscription)>,
    _subscription: Subscription,
}

impl FilesView {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            let ours = match event {
                SessionEvent::Changed(Change::Project { project, changes }) => {
                    *project == this.project && changes.parts.contains(&ProjectPart::Files)
                }
                SessionEvent::Changed(Change::Reset) => true,
                // A picture has arrived.
                SessionEvent::Preview => {
                    cx.notify();
                    false
                }
                _ => false,
            };
            if ours {
                this.refresh(cx);
            }
        });
        let mut view = Self {
            session,
            project,
            files: Vec::new(),
            confirming: None,
            outcome: None,
            thread: None,
            _subscription: subscription,
        };
        view.refresh(cx);
        view
    }

    /// The files shown, in order.
    pub fn shown(&self) -> &[FileModel] {
        &self.files
    }

    pub fn outcome(&self) -> Option<&Outcome> {
        self.outcome.as_ref()
    }

    /// The thread open beside the cards.
    pub fn thread(&self) -> Option<&Entity<ThreadView>> {
        self.thread.as_ref().map(|(t, _)| t)
    }

    /// Opens a file's thread beside the cards, or closes it when it is the one open.
    pub fn open_thread(&mut self, file: FileId, cx: &mut Context<Self>) {
        if self
            .thread()
            .is_some_and(|t| t.read(cx).on() == Target::File(file))
        {
            self.thread = None;
        } else {
            let (session, project) = (self.session.clone(), self.project);
            let view = cx.new(|cx| ThreadView::new(session, project, Target::File(file), cx));
            let sub = cx.subscribe(&view, |this, _, event, cx| match event {
                ThreadEvent::Close => {
                    this.thread = None;
                    cx.notify();
                }
                ThreadEvent::Open(Target::File(f)) => this.open_thread(*f, cx),
                // A file's thread is no task's, so it has no merge to review.
                ThreadEvent::Open(Target::Task(_)) | ThreadEvent::Review(_) => {}
            });
            self.thread = Some((view, sub));
        }
        cx.notify();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let now = self
            .session
            .read(cx)
            .project(self.project, |p, _| FileModel::all(p))
            .unwrap_or_default();
        if now != self.files {
            if self
                .confirming
                .is_some_and(|c| !now.iter().any(|f| f.id == c))
            {
                self.confirming = None;
            }
            self.files = now;
            cx.notify();
        }
    }

    fn remove(&mut self, file: FileId, cx: &mut Context<Self>) {
        let client = self.session.read(cx).client().clone();
        let project = self.project;
        self.outcome = Some(Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move { client.remove_file(project, file).await },
            |this, result, cx| {
                this.outcome = result.err();
                this.confirming = None;
                cx.notify();
            },
        );
    }

    fn card(&mut self, f: &FileModel, cx: &mut Context<Self>) -> gpui::AnyElement {
        let id = f.id;
        let shows = f.evidence.as_ref();
        let (width, height) = match shows {
            Some(_) => (EVIDENCE_WIDTH, EVIDENCE_HEIGHT),
            None => (CARD_WIDTH, PREVIEW_HEIGHT),
        };
        // A GIF is a recording, the builder's own included: its first frame shows at once.
        let preview = if shows.is_some() || f.media_type == "image/gif" {
            recording(
                &self.session,
                self.project,
                id,
                &f.media_type,
                px(height),
                cx,
            )
        } else {
            {
                let image = self
                    .session
                    .update(cx, |s, cx| s.image(self.project, f.id, &f.media_type, cx));
                let preview = frame(px(height));
                match image {
                    Some(image) => preview.child(
                        img(image)
                            .id(("file-image", id.ulid().0 as u64))
                            .size_full()
                            .object_fit(ObjectFit::Contain),
                    ),
                    None => preview.child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::dim())
                            .child(f.kind.to_uppercase()),
                    ),
                }
                .into_any_element()
            }
        };
        let name = f.name.clone();
        let confirming = self.confirming == Some(id);
        let open = self
            .thread()
            .is_some_and(|t| t.read(cx).on() == Target::File(id));
        div()
            .relative()
            .flex_none()
            .w(px(width))
            .p(px(9.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .rounded(px(12.))
            .border_1()
            .border_color(if open { theme::muted() } else { theme::line() })
            .child(preview)
            .children(shows.map(|s| evidence_lines(f, s)))
            .child(
                div()
                    .text_size(px(theme::TEXT))
                    .font_weight(FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(f.name.clone()),
            )
            .child(
                div()
                    .text_size(px(theme::TINY))
                    .text_color(theme::muted())
                    .child(format!(
                        "{} \u{b7} {} \u{b7} {}",
                        f.kind,
                        f.by,
                        words::size(f.size)
                    )),
            )
            .child({
                let name = name.clone();
                div()
                    .id(("file-comments", id.ulid().0 as u64))
                    .debug_selector(move || format!("file-comments-{name}"))
                    .text_size(px(theme::TINY))
                    .text_color(if open { theme::text() } else { theme::link() })
                    .cursor_pointer()
                    .hover(|s| s.text_color(theme::text()))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_thread(id, cx)))
                    .child(match f.comments {
                        0 => "Comment".to_owned(),
                        1 => "1 comment".to_owned(),
                        n => format!("{n} comments"),
                    })
            })
            .child(if confirming {
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(theme::TINY))
                    .child(
                        div()
                            .id(("remove-yes", id.ulid().0 as u64))
                            .debug_selector({
                                let name = name.clone();
                                move || format!("file-remove-{name}")
                            })
                            .px(px(9.))
                            .py(px(3.))
                            .rounded_full()
                            .border_1()
                            .border_color(theme::error())
                            .text_color(theme::error())
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| this.remove(id, cx)))
                            .child("Remove"),
                    )
                    .child(
                        div()
                            .id(("remove-no", id.ulid().0 as u64))
                            .px(px(9.))
                            .py(px(3.))
                            .rounded_full()
                            .border_1()
                            .border_color(theme::line())
                            .text_color(theme::muted())
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.confirming = None;
                                cx.notify();
                            }))
                            .child("Keep"),
                    )
                    .into_any_element()
            } else {
                div().h(px(0.)).into_any_element()
            })
            .child(
                div()
                    .id(("file-x", id.ulid().0 as u64))
                    .debug_selector(move || format!("file-x-{name}"))
                    .absolute()
                    .top(px(14.))
                    .right(px(14.))
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(gpui::rgba(0x000000b3))
                    .border_1()
                    .border_color(theme::line())
                    .text_size(px(theme::TINY))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::selected()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.confirming = Some(id);
                        this.outcome = None;
                        cx.notify();
                    }))
                    .child("\u{d7}"),
            )
            .into_any_element()
    }
}

fn frame(height: Pixels) -> gpui::Div {
    div()
        .relative()
        .w_full()
        .h(height)
        .rounded(px(8.))
        .overflow_hidden()
        .bg(gpui::rgb(0x0a0a0b))
        .flex()
        .items_center()
        .justify_center()
}

/// A recording as it plays, `height` tall: its first frame, decoded alone, at once, with the GIF
/// over it once GPUI has decoded every frame. Before the file is read it is a dark frame.
pub fn recording<V: 'static>(
    session: &Entity<Session>,
    project: ProjectId,
    file: FileId,
    media_type: &str,
    height: Pixels,
    cx: &mut Context<V>,
) -> AnyElement {
    let image = session.update(cx, |s, cx| s.image(project, file, media_type, cx));
    let still = session.read(cx).still(file);
    frame(height)
        .debug_selector(move || format!("recording-{file}"))
        .children(still.map(|still| {
            img(still)
                .debug_selector(move || format!("first-frame-{file}"))
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Contain)
        }))
        .children(image.map(|image| {
            // An id keeps a GIF's frame between paints, so a recording plays.
            img(image)
                .id(("recording", file.ulid().0 as u64))
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Contain)
        }))
        .into_any_element()
}

/// The tag and the task a recording shows, and how it was made.
fn evidence_lines(f: &FileModel, s: &Shows) -> gpui::AnyElement {
    let name = f.name.clone();
    div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(theme::TINY))
                .child(
                    div()
                        .debug_selector(move || format!("evidence-{name}"))
                        .px(px(7.))
                        .py(px(1.))
                        .rounded_full()
                        .border_1()
                        .border_color(theme::live())
                        .text_color(theme::live())
                        .font_weight(FontWeight::MEDIUM)
                        .child("Evidence"),
                )
                .child(
                    div()
                        .text_color(theme::text())
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(s.title.clone()),
                ),
        )
        .child(
            div()
                .text_size(px(theme::TINY))
                .text_color(theme::dim())
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(s.how.clone()),
        )
        .into_any_element()
}

impl Render for FilesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let files = self.files.clone();
        let total: u64 = files.iter().map(|f| f.size).sum();
        let cards: Vec<_> = files.iter().map(|f| self.card(f, cx)).collect();
        let grid = div()
            .id("files")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(16.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .text_size(px(theme::SMALL))
                    .text_color(theme::muted())
                    .child(format!(
                        "{} \u{b7} {}",
                        if files.len() == 1 {
                            "1 file".to_owned()
                        } else {
                            format!("{} files", files.len())
                        },
                        words::size(total)
                    ))
                    .children(self.outcome.as_ref().map(notice::line)),
            )
            .child(div().flex().flex_wrap().gap(px(12.)).children(cards))
            .when(files.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(theme::TEXT))
                        .text_color(theme::dim())
                        .child("No files yet. Reference images, bug screenshots, recordings of finished work and anything you attach are kept here."),
                )
            });
        div()
            .size_full()
            .flex()
            .child(grid)
            .children(self.thread().map(|t| {
                div()
                    .flex_none()
                    .w(gpui::relative(0.42))
                    .min_w(px(340.))
                    .h_full()
                    .child(t.clone())
            }))
    }
}
