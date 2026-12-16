use super::{Open, ThreadKey, ThreadPane, tv};
use crate::chat::icons;
use crate::zoom::px;
use crate::{theme, widgets};
use gpui::{AnyElement, Context, FocusHandle, KeyDownEvent, Window, div, prelude::*};
use x100_core::fold::ProjectState;
use x100_core::message::ChatTarget;
use x100_core::thread::{Block, ThreadInfo};

pub(crate) struct Child {
    pub target: ChatTarget,
    pub key: ThreadKey,
    pub name: String,
    detail: String,
    pub active: bool,
}

pub(super) struct Menu {
    focus: FocusHandle,
    previous: Option<FocusHandle>,
    more: bool,
}

pub(super) fn active(p: &ProjectState, key: &ThreadKey, info: Option<&ThreadInfo>) -> bool {
    let Some(lease) = p.live_lease_of(key.run).and_then(|id| p.lease(id)) else {
        return false;
    };
    if lease.state == x100_core::run::LeaseState::Warm
        || !p.run(key.run).is_some_and(|r| r.is_open())
    {
        return false;
    }
    !key.is_child()
        || info.is_some_and(|i| {
            i.state == x100_core::thread::ThreadState::Running
                && i.started.is_none_or(|start| start >= lease.started)
        })
}

pub(crate) fn children(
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
            target: r
                .run
                .task
                .map(|id| p.task_target(id))
                .unwrap_or_else(|| p.lead_thread_at(r.opened_at).into()),
            key: ThreadKey::run(r.run.agent, r.run.id),
            name: p.name_of(r.run.agent),
            detail: x100_client::team_view::label(p, &r.run, title),
            active: active(p, &ThreadKey::run(r.run.agent, r.run.id), None),
        }
    });
    let native = infos
        .iter()
        .rev()
        .filter(|i| i.key.is_child() && belongs(&i.key.parent()))
        .map(|i| Child {
            target: i
                .task
                .map(|id| p.task_target(id))
                .unwrap_or_else(|| p.agent_thread(parent.agent).into()),
            key: i.key.clone(),
            name: i
                .description
                .clone()
                .or_else(|| i.kind.clone())
                .unwrap_or_else(|| "Subagent".into()),
            detail: i.model.clone().unwrap_or_default(),
            active: active(p, &i.key, Some(i)),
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

    fn current_step(&self, key: &ThreadKey, cx: &gpui::App) -> Option<(String, String, String)> {
        use x100_core::run::LeaseState;
        use x100_core::thread::ThreadState;
        let info = self.controller.info(key);
        let (mut since, state) = self.session.read(cx).project(self.project, |p, _| {
            if self.chat.as_ref().is_some_and(|chat| {
                *chat.conversation.read(cx) != ChatTarget::from(p.agent_thread(key.agent))
            }) || !active(p, key, info)
            {
                return None;
            }
            let lease = p.lease(p.live_lease_of(key.run)?)?;
            Some((lease.started, lease.state.clone()))
        })??;
        if key.is_child() {
            let child = info.filter(|i| i.state == ThreadState::Running)?;
            since = child.started.unwrap_or(since);
        } else if state == LeaseState::Warm {
            return None;
        }
        let mut label = match state {
            LeaseState::Starting => "Starting",
            LeaseState::Compacting => "Compacting context",
            LeaseState::HandingOff(_) => "Handing off",
            _ => "Thinking",
        }
        .to_owned();
        let mut detail = String::new();
        if let Some(view) = self.controller.view_of(key) {
            let start = view
                .blocks
                .iter()
                .rposition(|b| matches!(b, Block::TurnStarted(_) | Block::TurnEnded(..)));
            if let Some(Block::TurnStarted(stamp)) = start.map(|n| &view.blocks[n]) {
                since = stamp.at;
            }
            let recent = &view.blocks[start.map_or(0, |n| n + 1)..];
            if let Some(tool) = recent.iter().rev().find_map(|b| match b {
                Block::Tool(t) if t.result.is_none() => Some(t),
                _ => None,
            }) {
                label = tv::activity_label(tool);
                detail = format!(
                    "{}\n{}",
                    tv::call_input(tool),
                    tv::display_output(tool, &tool.live)
                );
            } else if let Some(last) = recent.last() {
                match last {
                    Block::Text { text, .. } => {
                        label = "Writing".into();
                        detail = text.clone();
                    }
                    Block::Thinking(_, thought) => detail = thought.clone(),
                    Block::Subagent(s) if s.ended.is_none() => {
                        label = "Waiting on a subagent".into();
                        detail = tv::sub_title(s);
                    }
                    Block::Action(a) if matches!(a.standing(), x100_core::thread::Step::Held) => {
                        label = "Waiting for approval".into();
                        detail = a.brief.text.clone();
                    }
                    _ => {}
                }
            }
        }
        let elapsed = crate::words::duration(crate::words::now().since(since));
        Some((label, detail, elapsed))
    }

    pub(super) fn activity(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let blocked = self
            .session
            .read(cx)
            .project(self.project, |p, d| {
                use x100_core::agent::{AgentState, Waiting};
                let a = p.agent(self.agent())?;
                let AgentState::Waiting(Waiting::ForRoom(why)) = &a.state else {
                    return None;
                };
                if let Some(chat) = &self.chat
                    && !a
                        .inbox
                        .waiting()
                        .any(|i| p.input_target(&[i]) == *chat.conversation.read(cx))
                {
                    return None;
                }
                let names = x100_client::wording::Names {
                    project: p,
                    daemon: d,
                    files: &Default::default(),
                };
                Some(
                    why.iter()
                        .map(|r| x100_client::wording::incompatible(&names, r))
                        .collect::<Vec<_>>()
                        .join(" · "),
                )
            })
            .flatten();
        let parent = match self.shown_key(cx) {
            Some(key) => key,
            None => {
                return blocked.map(|reason| {
                    div()
                        .debug_selector(|| "queued-reason".into())
                        .p(px(8.))
                        .text_color(theme::muted())
                        .child(format!("Queued · {reason}"))
                        .into_any_element()
                });
            }
        };
        let children = self.session.read(cx).project(self.project, |p, _| {
            let mut list = children(p, &parent, self.chat.is_some(), self.controller.infos());
            if let Some(chat) = &self.chat {
                let target = *chat.conversation.read(cx);
                list.retain(|child| child.target == target);
            }
            list
        })?;
        let current = self.current_step(&parent, cx);
        let waiting = blocked.is_some();
        let current =
            current.or_else(|| blocked.map(|reason| ("Queued".into(), reason, String::new())));
        if children.is_empty() {
            self.menu = None;
        }
        if current.is_none() {
            self.detail = None;
            self.tick = None;
            if children.is_empty() {
                return None;
            }
        } else if !waiting && self.tick.is_none() {
            self.tick = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                let _ = this.update(cx, |pane, cx| {
                    pane.tick = None;
                    cx.notify();
                });
            }));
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
            .when(active > 0, |d| d.child(active.to_string()))
            .child(icons::drawn(icons::AGENT, 16.))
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
        let status = current.map(|(label, detail, elapsed)| {
            let expandable = !detail.trim().is_empty();
            let open = expandable && self.detail.as_ref() == Some(&label);
            let select = label.clone();
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .debug_selector(|| "working-time".into())
                        .text_size(px(theme::TINY))
                        .child(if waiting {
                            detail.clone()
                        } else {
                            format!("Working for {elapsed}")
                        }),
                )
                .child(
                    div()
                        .id("current-step")
                        .debug_selector(|| "current-step".into())
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .py(px(3.))
                        .child(icons::drawn(icons::BRAIN, 17.))
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(super::draw::shine(
                                    "shine-step".into(),
                                    label,
                                    !waiting,
                                    cx,
                                )),
                        )
                        .when(expandable, |d| {
                            d.cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.detail = (!open).then(|| select.clone());
                                    cx.notify();
                                }))
                        }),
                )
                .when(open, |d| {
                    d.child(
                        div()
                            .id("current-detail")
                            .debug_selector(|| "current-detail".into())
                            .max_h(px(120.).min(window.viewport_size().height * 0.2))
                            .overflow_y_scroll()
                            .font_family(theme::MONO)
                            .text_size(px(theme::TINY))
                            .child(self.context_text("live-step".into(), &detail, cx)),
                    )
                })
        });
        Some(
            div()
                .flex_none()
                .flex()
                .items_end()
                .px(px(14.))
                .py(px(4.))
                .gap(px(8.))
                .text_size(px(theme::SMALL))
                .text_color(theme::muted())
                .child(status.unwrap_or_else(|| div().flex_1()))
                .when(count > 0, |d| {
                    d.child(
                        div().relative().flex_none().child(button).children(
                            self.menu
                                .as_ref()
                                .map(|menu| self.child_menu(menu, children, window, cx)),
                        ),
                    )
                })
                .into_any_element(),
        )
    }
}
