use super::*;
use crate::input::{InputEvent, TextInput};
use gpui::Focusable;
use gpui::{FocusHandle, MouseDownEvent, Point};
use x100_core::message::ConversationEdit;
use x100_proto::EditConversation;

enum Page {
    Actions,
    Rename(Entity<TextInput>),
    Remove,
}

pub(super) struct Menu {
    point: Point<Pixels>,
    focus: FocusHandle,
    project: ProjectId,
    target: Option<ChatTarget>,
    name: String,
    page: Page,
    busy: bool,
    error: Option<String>,
}

pub(super) fn open(
    project: ProjectId,
    target: Option<ChatTarget>,
    name: String,
    cx: &Context<Sidebar>,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static {
    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
        cx.stop_propagation();
        if target == Some(ChatTarget::New) || this.menu.as_ref().is_some_and(|m| m.busy) {
            return;
        }
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        this.menu = Some(Menu {
            project,
            target,
            name: name.clone(),
            focus,
            point: event.position,
            page: Page::Actions,
            busy: false,
            error: None,
        });
        cx.notify();
    })
}

impl Sidebar {
    fn dismiss(&mut self, cx: &mut Context<Self>) {
        if self.menu.as_ref().is_some_and(|m| !m.busy) {
            self.menu = None;
            cx.notify();
        }
    }

    fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = &mut self.menu else { return };
        let input = cx.new(|cx| {
            let mut input = TextInput::new("Name", false, cx);
            input.set_text(m.name.clone(), cx);
            input
        });
        window.focus(&input.read(cx).focus_handle(cx), cx);
        cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if *event == InputEvent::Submit {
                this.submit(cx)
            }
        })
        .detach();
        m.page = Page::Rename(input);
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.menu.as_mut().filter(|m| !m.busy) else {
            return;
        };
        let name = match &m.page {
            Page::Actions => return,
            Page::Remove => None,
            Page::Rename(input) => Some(input.read(cx).text().trim().to_owned()),
        };
        if name.as_deref() == Some("") {
            m.error = Some("Enter a name.".into());
            cx.notify();
            return;
        }
        let (target, project) = (m.target, m.project);
        let client = self.session.read(cx).client().clone();
        m.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = match (target, name) {
                (Some(target), name) => client
                    .request(EditConversation {
                        project,
                        target,
                        edit: name.map_or(ConversationEdit::Remove, ConversationEdit::Rename),
                    })
                    .await
                    .map(|_| ()),
                (None, Some(name)) => client.rename_project(project, name).await,
                (None, None) => client.delete_project(project, false, false).await,
            };
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result
                    && let Some(m) = &mut this.menu
                {
                    m.busy = false;
                    m.error = Some(error.to_string());
                } else {
                    this.menu = None;
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Menu {
    pub(super) fn draw(&self, cx: &Context<Sidebar>) -> AnyElement {
        let project = self.project;
        let button = |id: &'static str, title: &'static str| {
            widgets::reachable(widgets::button(id, title))
                .debug_selector(move || id.into())
                .w_full()
                .justify_start()
                .px(px(9.))
                .py(px(5.))
        };
        let panel = widgets::confined(div(), &self.focus)
            .id("sidebar-menu")
            .debug_selector(|| "sidebar-menu".into())
            .occlude()
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(6.))
            .w(px(234.))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::line())
            .rounded(px(9.))
            .text_size(px(theme::SMALL))
            .text_color(theme::text())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.dismiss(cx)))
            .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.dismiss(cx)
                }
            }));
        let thread = self.target.is_some();
        let panel = match &self.page {
            Page::Actions => {
                let rename = if thread {
                    "Rename thread"
                } else {
                    "Rename project"
                };
                let remove = if thread {
                    "Remove thread…"
                } else {
                    "Remove project…"
                };
                panel
                    .when(!thread, |d| {
                        d.child(button("sidebar-new", "New thread").on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.dismiss(cx);
                                let started = this
                                    .session
                                    .read(cx)
                                    .project(project, |p, _| {
                                        p.conversation_root(ChatTarget::Primary).is_some()
                                    })
                                    .unwrap_or(false);
                                if started {
                                    this.open_conversation(project, ChatTarget::New, cx);
                                } else {
                                    this.open_project(project, false, cx);
                                }
                            },
                        )))
                    })
                    .child(
                        button("sidebar-rename", rename)
                            .on_click(cx.listener(|this, _, window, cx| this.rename(window, cx))),
                    )
                    .child(
                        button("sidebar-remove", remove)
                            .text_color(theme::error())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(m) = &mut this.menu {
                                    m.page = Page::Remove;
                                    cx.notify();
                                }
                            })),
                    )
            }
            page => {
                let (panel, action) = if let Page::Rename(input) = page {
                    (
                        panel.child(
                            div()
                                .debug_selector(|| "sidebar-name".into())
                                .p(px(7.))
                                .child(input.clone()),
                        ),
                        "Save",
                    )
                } else {
                    let warning = if thread {
                        "This hides the thread. Shared tasks and project history stay."
                    } else {
                        "Local x100 history and agent worktrees will be deleted. Remote resources stay."
                    };
                    (
                        panel.child(
                            div()
                                .p(px(6.))
                                .child(format!("Remove “{}”? {warning}", self.name)),
                        ),
                        "Remove",
                    )
                };
                panel
                    .children(
                        self.error
                            .clone()
                            .map(|e| div().text_color(theme::error()).child(e)),
                    )
                    .child(
                        button(
                            "sidebar-confirm",
                            if self.busy { "Saving…" } else { action },
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                    )
                    .child(
                        button("sidebar-cancel", "Cancel")
                            .on_click(cx.listener(|this, _, _, cx| this.dismiss(cx))),
                    )
            }
        };
        gpui::deferred(
            gpui::anchored()
                .position(self.point)
                .snap_to_window_with_margin(px(8.))
                .child(panel),
        )
        .with_priority(3)
        .into_any_element()
    }
}
