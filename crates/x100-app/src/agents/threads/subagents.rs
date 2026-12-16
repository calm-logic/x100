use super::{Open, ThreadKey, ThreadPane, tv};
use crate::chat::icons;
use crate::zoom::px;
use crate::{theme, widgets};
use gpui::{AnyElement, Context, FocusHandle, KeyDownEvent, Window, div, prelude::*};
use x100_core::fold::ProjectState;
use x100_core::thread::{Block, ThreadInfo};

const AGENT: &str = r#"<rect x="3" y="6" width="18" height="14" rx="4"/><path d="M12 3v3M9 12v2m6-2v2M1 11v4m22-4v4"/>"#;

struct Child {
    key: ThreadKey,
    name: String,
    detail: String,
    active: bool,
}

pub(super) struct Menu {
    focus: FocusHandle,
    previous: Option<FocusHandle>,
    more: bool,
}

fn children(
    p: &ProjectState,
    parent: &ThreadKey,
    combined: bool,
    infos: &[ThreadInfo],
) -> Vec<Child> {
    if parent.is_child() {
        return Vec::new();
    }
    let belongs = |key: &ThreadKey| {
        if combined {
            key.agent == parent.agent && tv::is_work(p, key)
        } else {
            key == parent
        }
    };
    let mut runs: Vec<_> = p
        .runs()
        .filter(|r| {
            r.run
                .parent
                .and_then(|id| p.run(id))
                .is_some_and(|owner| belongs(&ThreadKey::run(owner.run.agent, owner.run.id)))
        })
        .collect();
    runs.sort_by_key(|r| std::cmp::Reverse(r.opened_at));
    let managed = runs.into_iter().map(|r| {
        let task = r.run.task.and_then(|id| p.task(id));
        let title = task.map_or("", |t| t.task.title.as_str());
        Child {
            key: ThreadKey::run(r.run.agent, r.run.id),
            name: p.name_of(r.run.agent),
            detail: x100_client::team_view::label(p, &r.run, title),
            active: r.is_open(),
        }
    });
    let native = infos
        .iter()
        .rev()
        .filter(|i| i.key.is_child() && belongs(&i.key.parent()))
        .map(|i| Child {
            key: i.key.clone(),
            name: i
                .description
                .clone()
                .or_else(|| i.kind.clone())
                .unwrap_or_else(|| "Subagent".into()),
            detail: i.model.clone().unwrap_or_default(),
            active: tv::live(i)
                && infos
                    .iter()
                    .any(|owner| owner.key == i.key.parent() && tv::live(owner)),
        });
    managed.chain(native).collect()
}

impl ThreadPane {
    fn dismiss_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.menu.take() {
            if menu.focus.contains_focused(window, cx)
                && let Some(previous) = menu.previous
            {
                window.focus(&previous, cx);
            }
            cx.notify();
        }
    }

    fn child_row(&self, child: Child, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let key = child.key;
        let id = format!("open-subagent-{key}");
        let name = if child.detail.is_empty() || child.detail == child.name {
            child.name
        } else {
            format!("{} · {}", child.name, child.detail)
        };
        let open = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.dismiss_menu(window, cx);
            cx.emit(Open::Run(key.clone()));
        };
        let press = open.clone();
        widgets::reachable(widgets::tipped(
            widgets::clickable(id.clone()),
            name.clone().into(),
        ))
        .debug_selector(move || id.clone())
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(8.))
        .py(px(6.))
        .rounded(px(6.))
        .child(widgets::dot(
            6.,
            if child.active {
                theme::live()
            } else {
                theme::dim()
            },
        ))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(name),
        )
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                press(this, window, cx);
            }),
        )
        .on_click(cx.listener(move |this, event, window, cx| {
            if !matches!(event, gpui::ClickEvent::Mouse(_)) {
                open(this, window, cx);
            }
        }))
    }

    fn child_menu(
        &self,
        menu: &Menu,
        children: Vec<Child>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let inactive = children.iter().filter(|c| !c.active).count();
        let (active, earlier): (Vec<_>, _) = children.into_iter().partition(|c| c.active);
        let panel = widgets::confined(div(), &menu.focus)
            .id("subagents-menu")
            .debug_selector(|| "subagents-menu".into())
            .w(px(272.).min(window.viewport_size().width - px(20.)))
            .max_h(px(326.).min(window.viewport_size().height * 0.6))
            .overflow_y_scroll()
            .p(px(5.))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::line())
            .rounded(px(10.))
            .text_size(px(theme::SMALL))
            .text_color(theme::text())
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.dismiss_menu(window, cx);
                }
            }))
            .when(active.is_empty(), |d| {
                d.child(
                    div()
                        .p(px(8.))
                        .text_color(theme::muted())
                        .child("No active subagents"),
                )
            })
            .children(active.into_iter().map(|child| self.child_row(child, cx)))
            .when(inactive > 0, |d| {
                d.child(
                    widgets::reachable(widgets::button(
                        "subagents-more",
                        if menu.more {
                            "Show less".into()
                        } else {
                            format!("See more ({inactive})")
                        },
                    ))
                    .debug_selector(|| "subagents-more".into())
                    .text_color(theme::muted())
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(menu) = this.menu.as_mut() {
                            menu.more = !menu.more;
                            cx.notify();
                        }
                    })),
                )
            })
            .when(menu.more, |d| {
                d.children(earlier.into_iter().map(|child| self.child_row(child, cx)))
            });
        crate::chat::popover(
            crate::chat::Side::Above,
            panel,
            cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                if !this.indicator.get().contains(&event.position) {
                    this.dismiss_menu(window, cx);
                }
            }),
        )
        .into_any_element()
    }

    fn current_step(&self) -> Option<String> {
        let key = self.controller.loaded_key()?;
        if !self.controller.info(key).is_some_and(tv::live) {
            return None;
        }
        for block in self.controller.view()?.blocks.iter().rev() {
            match block {
                Block::TurnEnded(..) => return None,
                Block::TurnStarted(_) | Block::Thinking(..) => return Some("Thinking".into()),
                Block::Tool(tool) if tool.result.is_none() => return Some(tv::call_line(tool)),
                Block::Text { .. } => return Some("Writing".into()),
                _ => {}
            }
        }
        None
    }

    pub(super) fn activity(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let parent = self.shown_key(cx)?;
        let children = self.session.read(cx).project(self.project, |p, _| {
            children(p, &parent, self.chat.is_some(), self.controller.infos())
        })?;
        if children.is_empty() {
            self.menu = None;
            return None;
        }
        let active = children.iter().filter(|c| c.active).count();
        let count = children.len();
        let tip = format!("{active} active · {} inactive subagents", count - active);
        let bounds = self.indicator.clone();
        let selector = format!("subagents-{}", self.place());
        let button = widgets::clickable_active("subagents", self.menu.is_some());
        let button = if self.menu.is_some() {
            button
                .role(gpui::Role::Button)
                .aria_label("Close subagent list")
        } else {
            widgets::tipped(button, tip.into())
        };
        let button = widgets::reachable(button)
            .debug_selector(move || selector.clone())
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(5.))
            .rounded(px(6.))
            .px(px(7.))
            .py(px(3.))
            .child(count.to_string())
            .child(icons::drawn(AGENT, 16.))
            .child(
                gpui::canvas(|_, _, _| (), move |b, (), _, _| bounds.set(b))
                    .absolute()
                    .inset_0(),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                if this.menu.is_some() {
                    return this.dismiss_menu(window, cx);
                }
                let focus = cx.focus_handle();
                let previous = window.focused(cx);
                window.focus(&focus, cx);
                this.menu = Some(Menu {
                    focus,
                    previous,
                    more: false,
                });
                cx.notify();
            }));
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .px(px(14.))
                .gap(px(8.))
                .text_size(px(theme::SMALL))
                .text_color(theme::muted())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .children(self.current_step()),
                )
                .child(
                    div().relative().flex_none().child(button).children(
                        self.menu
                            .as_ref()
                            .map(|menu| self.child_menu(menu, children, window, cx)),
                    ),
                )
                .into_any_element(),
        )
    }
}
