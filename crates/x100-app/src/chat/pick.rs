//! The `@` picker (R16): chooses a file or a whole folder anywhere on the machine for the builder
//! to name in a message, which grants it to the project's agents as the message arrives. It
//! shows the paths the project has granted already, the folder being looked at with what it
//! holds, and the desktop's own dialog where there is one. A choice is told to the composer,
//! which puts the mention into the box.

use std::path::{Path, PathBuf};

use gpui::{
    Context, Entity, EventEmitter, Focusable, Global, Subscription, Window, div, prelude::*, px,
};
use x100_client::paths::{self, Entry};
use x100_core::id::ProjectId;

use crate::input::{InputEvent, TextInput};
use crate::session::Session;
use crate::{theme, widgets};

/// How many of a folder's entries are drawn.
const SHOWN: usize = 14;

/// Where the picker opens: the builder's home, unless a test names a folder of its own.
#[derive(Debug, Clone)]
pub struct PickFrom(pub PathBuf);

impl Global for PickFrom {}

pub enum PickEvent {
    Chosen(PathBuf),
    Closed,
}

pub struct Picker {
    session: Entity<Session>,
    project: Option<ProjectId>,
    /// The folder being looked at, which a path typed and Enter opens.
    field: Entity<TextInput>,
    dir: PathBuf,
    entries: Result<Vec<Entry>, String>,
    _submit: Subscription,
}

impl EventEmitter<PickEvent> for Picker {}

impl Picker {
    pub fn new(
        session: Entity<Session>,
        project: Option<ProjectId>,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| TextInput::new("A folder or a file, then Enter", false, cx));
        let submit = cx.subscribe(&field, |this, field, InputEvent::Submit, cx| {
            let typed = crate::platform::expand_home(field.read(cx).text().trim());
            this.go(PathBuf::from(typed), cx);
        });
        let start = cx.try_global::<PickFrom>().map_or_else(
            || std::env::home_dir().unwrap_or_else(|| PathBuf::from("/")),
            |from| from.0.clone(),
        );
        let mut picker = Self {
            session,
            project,
            field,
            dir: start.clone(),
            entries: Ok(Vec::new()),
            _submit: submit,
        };
        picker.open(start, cx);
        picker
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.field.focus_handle(cx), cx);
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The folder's entries, as drawn.
    pub fn entries(&self) -> &[Entry] {
        self.entries.as_deref().unwrap_or_default()
    }

    /// A folder opens; anything else is chosen.
    pub fn go(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if path.is_dir() {
            self.open(path, cx);
        } else {
            cx.emit(PickEvent::Chosen(path));
        }
    }

    fn open(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        self.entries = paths::listing(&dir);
        self.field
            .update(cx, |f, cx| f.set_text(dir.display().to_string(), cx));
        self.dir = dir;
        cx.notify();
    }

    /// The folder being looked at, chosen whole.
    pub fn choose_folder(&mut self, cx: &mut Context<Self>) {
        cx.emit(PickEvent::Chosen(self.dir.clone()));
    }

    /// The desktop's own dialog, for a file or a folder.
    fn dialog(&mut self, directories: bool, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: !directories,
            directories,
            multiple: false,
            prompt: Some("Name with @".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |_, cx| cx.emit(PickEvent::Chosen(path)));
            }
        })
        .detach();
    }

    /// The paths the project has granted, newest first.
    fn granted(&self, cx: &Context<Self>) -> Vec<PathBuf> {
        let Some(project) = self.project else {
            return Vec::new();
        };
        self.session
            .read(cx)
            .project(project, |p, _| {
                let mut g: Vec<_> = p.grants().collect();
                g.sort_by_key(|g| std::cmp::Reverse(g.at));
                g.into_iter().map(|g| g.grant.path.clone()).collect()
            })
            .unwrap_or_default()
    }
}

fn entry_row(
    id: impl Into<gpui::ElementId>,
    label: String,
    folder: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(8.))
        .py(px(3.))
        .rounded(px(5.))
        .cursor_pointer()
        .text_size(px(theme::SMALL))
        .text_color(if folder { theme::text() } else { theme::body() })
        .hover(|s| s.bg(theme::hover()))
        .child(
            div()
                .w(px(14.))
                .text_color(theme::muted())
                .child(if folder { "\u{25b8}" } else { "\u{00b7}" }),
        )
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .child(label),
        )
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let granted = self.granted(cx);
        let parent = self.dir.parent().map(Path::to_path_buf);
        let listing = match &self.entries {
            Ok(entries) => {
                let more = entries.len().saturating_sub(SHOWN);
                div()
                    .flex()
                    .flex_col()
                    .children(entries.iter().take(SHOWN).enumerate().map(|(i, e)| {
                        let (path, name) = (e.path.clone(), e.name.clone());
                        let label = if e.folder { format!("{name}/") } else { name };
                        entry_row(("pick-entry", i), label, e.folder)
                            .debug_selector(move || format!("pick-entry-{i}"))
                            .on_click(cx.listener(move |this, _, _, cx| this.go(path.clone(), cx)))
                    }))
                    .when(more > 0, |d| {
                        d.child(
                            div()
                                .px(px(8.))
                                .text_size(px(theme::TINY))
                                .text_color(theme::dim())
                                .child(format!("and {more} more: type a name to narrow")),
                        )
                    })
            }
            Err(e) => div()
                .px(px(8.))
                .text_size(px(theme::TINY))
                .text_color(theme::error())
                .child(e.clone()),
        };
        div()
            .id("picker")
            .debug_selector(|| "picker".into())
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(10.))
            .rounded(px(10.))
            .border_1()
            .border_color(theme::line())
            .bg(theme::raised())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(theme::TINY))
                            .text_color(theme::muted())
                            .child(
                                "Name a file or a folder with @: every agent of the project can \
                                 read and write it once the message is sent",
                            ),
                    )
                    .child(
                        div()
                            .id("picker-close")
                            .debug_selector(|| "picker-close".into())
                            .cursor_pointer()
                            .text_color(theme::muted())
                            .hover(|s| s.text_color(theme::text()))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(PickEvent::Closed)))
                            .child("×"),
                    ),
            )
            .when(!granted.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(theme::TINY))
                                .text_color(theme::dim())
                                .child("Granted"),
                        )
                        .children(granted.into_iter().enumerate().map(|(i, path)| {
                            let label = path.display().to_string();
                            widgets::button(("pick-granted", i), label)
                                .debug_selector(move || format!("pick-granted-{i}"))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(PickEvent::Chosen(path.clone()))
                                }))
                        })),
                )
            })
            .child(
                div()
                    .debug_selector(|| "pick-path".into())
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(theme::line())
                    .child(self.field.clone()),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .when_some(parent, |d, up| {
                        d.child(
                            widgets::button("pick-up", "Up")
                                .debug_selector(|| "pick-up".into())
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.open(up.clone(), cx)),
                                ),
                        )
                    })
                    .child(
                        widgets::button("pick-folder", "Choose this folder")
                            .debug_selector(|| "pick-folder".into())
                            .on_click(cx.listener(|this, _, _, cx| this.choose_folder(cx))),
                    )
                    .when(!crate::platform::under_wsl(), |d| {
                        d.child(
                            widgets::button("pick-dialog-file", "A file from the desktop…")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.dialog(false, window, cx)
                                })),
                        )
                        .child(
                            widgets::button("pick-dialog-folder", "A folder from the desktop…")
                                .on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.dialog(true, window, cx)
                                    }),
                                ),
                        )
                    }),
            )
            .child(listing)
    }
}
