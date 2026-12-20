use std::time::Duration;

use super::{Open, ThreadKey, ThreadPane, tv};
use crate::chat::icons;
use crate::zoom::px;
use crate::{theme, widgets};
use gpui::{AnyElement, Context, FocusHandle, KeyDownEvent, Window, div, prelude::*};
use x100_core::fold::ProjectState;
use x100_core::message::ChatTarget;
use x100_core::thread::{Block, ThreadInfo};

fn timer(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    if (60..3600).contains(&seconds) {
        return format!("{}m", seconds / 60);
    }
    crate::words::duration(elapsed)
}

#[test]
fn the_live_timer_uses_whole_minutes_after_the_first_minute() {
    for (seconds, label) in [
        (1, "1s"),
        (59, "59s"),
        (60, "1m"),
        (218, "3m"),
        (3660, "1h 1m"),
    ] {
        assert_eq!(timer(Duration::from_secs(seconds)), label);
    }
}

struct Step {
    label: String,
    detail: String,
    elapsed: Option<String>,
}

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

pub(crate) fn children(
    p: &ProjectState,
    parent: &ThreadKey,
    combined: bool,
    infos: &[ThreadInfo],
) -> Vec<Child> {
    let child_run = parent
        .is_child()
        .then(|| infos.iter().find(|info| info.key == *parent)?.run)
        .flatten()
        .filter(|run| *run != parent.run);
    if parent.is_child() && child_run.is_none() {
        return Vec::new();
    }
    let worker = !p.is_lead(parent.agent) && tv::is_work(p, parent);
    let belongs = |key: &ThreadKey| {
        if let Some(id) = child_run {
            key.run == id
        } else if combined || worker {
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
            active: tv::is_active(p, &ThreadKey::run(r.run.agent, r.run.id), None),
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
            active: tv::is_active(p, &i.key, Some(i)),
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

    fn awaiting_answer(&self, cx: &gpui::App) -> bool {
        let Some(chat) = &self.chat else {
            return false;
        };
        let target = *chat.conversation.read(cx);
        self.session
            .read(cx)
            .project(self.project, |p, _| {
                x100_client::questions::awaiting_answer(p, target)
            })
            .unwrap_or(false)
    }

    fn current_step(&self, key: &ThreadKey, cx: &gpui::App) -> Option<Step> {
        use x100_core::run::LeaseState;
        use x100_core::thread::ThreadState;
        let info = self.controller.info(key);
        let (mut since, state) = self.session.read(cx).project(self.project, |p, _| {
            if self.chat.as_ref().is_some_and(|chat| {
                *chat.conversation.read(cx) != ChatTarget::from(p.agent_thread(key.agent))
            }) || !tv::is_active(p, key, info)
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
                if tv::is_parked(tool) {
                    return Some(Step {
                        label: tv::parked_words(self.awaiting_answer(cx)).into(),
                        detail: String::new(),
                        elapsed: None,
                    });
                }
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
        let elapsed = Some(timer(crate::words::now().since(since)));
        Some(Step {
            label,
            detail,
            elapsed,
        })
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
        let waiting = current.is_none() && blocked.is_some();
        if children.is_empty() {
            self.menu = None;
        }
        if current.is_none() {
            self.detail = None;
            self.tick = None;
            if children.is_empty() && !waiting {
                return None;
            }
        } else if self.tick.is_none() && current.as_ref().is_some_and(|step| step.elapsed.is_some())
        {
            self.tick = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(1)).await;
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
        let group = self
            .drawn
            .iter()
            .rev()
            .find(|row| !row.in_fold)
            .filter(|row| row.in_activity && !self.raw_on)
            .and_then(|row| match &row.shown.item {
                tv::Item::Group(g) => Some((g.command_count(), vec![row.shown.key.clone()])),
                tv::Item::Fold(fold) => Some((fold.commands, fold.flip.clone())),
                _ => None,
            });
        let mut expanded = None;
        let status = current.map(|step| {
            let Step {
                label,
                detail,
                elapsed,
            } = step;
            let running = elapsed.is_some();
            let expandable = group.is_some() || !detail.trim().is_empty();
            let open = group.is_none() && expandable && self.detail.as_ref() == Some(&label);
            let commands = group.as_ref().map_or(0, |(commands, _)| *commands);
            if open {
                expanded = Some(
                    div()
                        .id("current-detail")
                        .debug_selector(|| "current-detail".into())
                        .max_h(px(120.).min(window.viewport_size().height * 0.2))
                        .overflow_y_scroll()
                        .font_family(theme::MONO)
                        .text_size(px(theme::TINY))
                        .child(self.context_text("live-step".into(), &detail, cx)),
                );
            }
            let select = label.clone();
            let words = label.clone();
            div()
                .id("current-step")
                .debug_selector(|| "current-step".into())
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(7.))
                .py(px(3.))
                .child(icons::drawn(icons::BRAIN, 17.))
                .when(commands > 0, |d| {
                    d.child(
                        div()
                            .debug_selector(move || format!("live-commands-{commands}"))
                            .flex_none()
                            .whitespace_nowrap()
                            .child(if commands == 1 {
                                "Ran 1 command".into()
                            } else {
                                format!("Ran {commands} commands")
                            }),
                    )
                    .child("·")
                })
                .child(
                    div()
                        .debug_selector(move || format!("current-step: {words}"))
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(super::draw::shine("shine-step".into(), label, running, cx)),
                )
                .children(elapsed.map(|elapsed| {
                    div()
                        .debug_selector(|| "working-time".into())
                        .flex_none()
                        .whitespace_nowrap()
                        .text_size(px(theme::TINY))
                        .child(elapsed)
                }))
                .when(expandable, |d| {
                    d.cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some((_, keys)) = &group {
                                this.toggle_all(keys, cx);
                                this.follow_newest(cx);
                            } else {
                                this.detail = (!open).then(|| select.clone());
                                cx.notify();
                            }
                        }))
                })
                .into_any_element()
        });
        let row = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(status.unwrap_or_else(|| {
                div()
                    .flex_1()
                    .min_w_0()
                    .when_some(blocked, |d, reason| {
                        d.debug_selector(|| "queued-reason".into())
                            .child(format!("Queued · {reason}"))
                    })
                    .into_any_element()
            }))
            .when(count > 0, |d| {
                d.child(
                    div().relative().flex_none().child(button).children(
                        self.menu
                            .as_ref()
                            .map(|menu| self.child_menu(menu, children, window, cx)),
                    ),
                )
            });
        Some(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .px(px(14.))
                .py(px(4.))
                .gap(px(4.))
                .text_size(px(theme::SMALL))
                .text_color(theme::muted())
                .child(row)
                .children(expanded)
                .into_any_element(),
        )
    }
}
