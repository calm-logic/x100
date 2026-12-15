use std::time::Instant;

use crate::zoom::px;
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, KeyDownEvent, Role, ScrollHandle, Subscription,
    Window, div, prelude::*,
};
use x100_client::project_picker::{Choice, ProjectPicker};

use crate::input::{InputEvent, TextInput};
use crate::session::Session;
use crate::{theme, widgets};

pub struct StartView {
    session: Entity<Session>,
    picker: ProjectPicker,
    root: FocusHandle,
    input: Entity<TextInput>,
    sources_scroll: ScrollHandle,
    _changes: Subscription,
    available: (bool, bool),
    opening: Option<Instant>,
}

impl Focusable for StartView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl StartView {
    pub fn new(session: Entity<Session>, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new("Search...", false, cx));
        let changes = cx.subscribe(&input, |this: &mut Self, input, change, cx| {
            if *change == InputEvent::Changed {
                this.picker.text = input.read(cx).text().to_owned();
                this.picker.selected = 0;
                this.picker.error = None;
                this.sources_scroll.scroll_to_item(0);
                cx.notify();
            }
        });
        let opening = (!cx.reduce_motion()
            && session
                .read(cx)
                .client()
                .with_state(|s| s.projects.is_empty()))
        .then(Instant::now);
        if opening.is_some() {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(super::opening::LENGTH).await;
                let _ = this.update(cx, |view, cx| {
                    view.opening = None;
                    cx.notify();
                });
            })
            .detach();
        }
        Self {
            opening,
            session,
            picker: Default::default(),
            root: cx.focus_handle(),
            input,
            sources_scroll: ScrollHandle::new(),
            _changes: changes,
            available: (false, false),
        }
    }

    pub fn root(&self) -> FocusHandle {
        self.root.clone()
    }

    fn refresh_connections(&mut self, cx: &mut Context<Self>) {
        let client = self.session.read(cx).client().clone();
        cx.spawn(async move |this, cx| {
            let result = client.list_integrations().await;
            let _ = this.update(cx, |view, cx| {
                match result {
                    Ok(found) => view.available = x100_client::project_picker::connected(&found),
                    Err(e) => view.picker.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn sync_input(&self, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            input.set_text(self.picker.text.clone(), cx);
            input.set_placeholder(self.picker.prompt(), cx);
        });
    }

    fn choose(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        self.opening = None;
        let (gh, gl) = self.available;
        self.picker.select(choice, gh, gl);
        self.sources_scroll.scroll_to_item(self.picker.selected);
        self.sync_input(cx);
        self.input.read(cx).focus_handle(cx).focus(window, cx);
        if choice == Choice::Repository {
            self.refresh_connections(cx);
        }
        if choice == Choice::Local {
            let chosen = crate::platform::choose_folder(cx, "Choose project folder");
            cx.spawn_in(window, async move |this, cx| {
                let result = chosen.await;
                let _ = this.update_in(cx, |view, _, cx| {
                    match result {
                        Ok(Some(path)) => {
                            view.picker.text = path.display().to_string();
                            view.submit(cx);
                        }
                        Ok(None) => {
                            view.picker.back();
                            view.sync_input(cx);
                        }
                        Err(e) => view.picker.error = Some(e.to_string()),
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.picker.busy {
            return;
        }
        let source = match self.picker.source() {
            Ok(source) => source,
            Err(e) => {
                self.picker.error = Some(e);
                cx.notify();
                return;
            }
        };
        self.picker.busy = true;
        let client = self.session.read(cx).client().clone();
        cx.spawn(async move |this, cx| {
            let result = client.create_project(source).await;
            let _ = this.update(cx, |view, cx| {
                view.picker.busy = false;
                match result {
                    Ok(id) => view.session.update(cx, |s, cx| s.select(id, cx)),
                    Err(e) => view.picker.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(e.keystroke.key.as_str(), window, cx);
    }

    fn navigate(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.busy && key != "escape" {
            return;
        }
        self.opening = None;
        match key {
            "escape" => self.session.update(cx, |s, cx| s.close_project_picker(cx)),
            "backspace" if self.picker.text.is_empty() => {
                self.picker.back();
                self.sync_input(cx);
            }
            "up" => self.picker.selected = self.picker.selected.saturating_sub(1),
            "down" => {
                self.picker.selected =
                    (self.picker.selected + 1).min(self.picker.rows().len().saturating_sub(1))
            }
            "enter" if self.picker.input.is_some() => self.submit(cx),
            "enter" => {
                if let Some(&choice) = self.picker.rows().get(self.picker.selected) {
                    self.choose(choice, window, cx);
                }
            }
            _ => return,
        }
        self.sources_scroll.scroll_to_item(self.picker.selected);
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for StartView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let compact = viewport.height < px(360.) || viewport.width < px(560.);
        let gap = px(if compact { 6. } else { 8. });
        let background = div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui::rgba(0x00000088))
            .when(compact, |d| d.p(px(8.)))
            .flex()
            .items_center()
            .justify_center();
        let (gh, gl) = self.available;
        let panel = widgets::confined(div(), &self.root)
            .debug_selector(|| "project-picker".into())
            .w(px(560.))
            .max_w_full()
            .max_h_full()
            .bg(theme::raised())
            .rounded_lg()
            .border_1()
            .border_color(theme::line())
            .p(px(if compact { 8. } else { 16. }))
            .flex()
            .flex_col()
            .gap(gap)
            .when(compact, |d| d.text_size(px(theme::TEXT)))
            .capture_key_down(cx.listener(Self::key))
            .capture_action(
                cx.listener(|this, _: &crate::input::Submit, w, cx| this.navigate("enter", w, cx)),
            )
            .capture_action(
                cx.listener(|this, _: &crate::input::Up, w, cx| this.navigate("up", w, cx)),
            )
            .capture_action(
                cx.listener(|this, _: &crate::input::Down, w, cx| this.navigate("down", w, cx)),
            )
            .capture_action(cx.listener(|this, _: &crate::input::Backspace, w, cx| {
                if this.picker.text.is_empty() {
                    this.navigate("backspace", w, cx);
                } else {
                    cx.propagate();
                }
            }))
            .child(
                div()
                    .debug_selector(|| "project-picker-input".into())
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        widgets::clickable("picker-back")
                            .debug_selector(|| "picker-back".into())
                            .role(Role::Button)
                            .aria_label("Back")
                            .child("←")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.picker.back() {
                                    this.session.update(cx, |s, cx| s.close_project_picker(cx));
                                }
                                this.sync_input(cx);
                                this.sources_scroll.scroll_to_item(this.picker.selected);
                                cx.notify();
                            })),
                    )
                    .child(self.input.clone()),
            )
            .child(div().flex_none().child(if self.picker.input.is_some() {
                self.picker.prompt()
            } else if self.picker.providers {
                "Repository"
            } else {
                "Sources"
            }));
        let sources = self.picker.input.is_none().then(|| {
            let rows = self
                .picker
                .rows()
                .into_iter()
                .enumerate()
                .map(|(i, choice)| {
                    let required =
                        choice == Choice::GitHub && !gh || choice == Choice::GitLab && !gl;
                    widgets::clickable(("source", i))
                        .debug_selector(move || format!("project-source-{}", choice.label()))
                        .flex_none()
                        .px(px(8.))
                        .py(px(if compact { 4. } else { 8. }))
                        .rounded_md()
                        .when(i == self.picker.selected, |row| row.bg(theme::line()))
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.choose(choice, window, cx)),
                        )
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(10.))
                                        .child(match choice {
                                            Choice::New => "＋",
                                            Choice::Local => "▱",
                                            Choice::Repository => "⑂",
                                            Choice::GitHub | Choice::GitLab => "↧",
                                        })
                                        .child(choice.label()),
                                )
                                .when(required, |r| {
                                    r.child(
                                        div()
                                            .rounded_md()
                                            .border_1()
                                            .border_color(theme::line())
                                            .px(px(7.))
                                            .text_size(px(theme::TINY))
                                            .text_color(theme::muted())
                                            .child("Setup Required"),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_color(theme::muted())
                                .when(compact, |d| d.text_size(px(theme::SMALL)))
                                .child(choice.description()),
                        )
                });
            div()
                .id("project-picker-sources")
                .debug_selector(|| "project-picker-sources".into())
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.sources_scroll)
                .flex()
                .flex_col()
                .gap(gap)
                .children(rows)
        });
        background
            .child(
                panel
                    .children(sources)
                    .when_some(self.picker.error.clone(), |p, e| {
                        p.child(
                            div()
                                .debug_selector(|| "project-picker-error".into())
                                .flex_none()
                                .text_color(theme::error())
                                .child(e),
                        )
                    })
                    .child(
                        div()
                            .debug_selector(|| "project-picker-shortcuts".into())
                            .flex_none()
                            .when(compact, |d| d.text_size(px(theme::TINY)))
                            .text_color(theme::muted())
                            .child("↑ ↓ Navigate    Enter Select    Backspace Back    Esc Close"),
                    ),
            )
            .when_some(self.opening, |d, since| {
                d.child(super::opening::overlay(since))
            })
    }
}
