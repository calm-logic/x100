use crate::chat::icons;
use crate::zoom::px;
use gpui::{
    AnyElement, Context, FontWeight, SharedString, StyleRefinement, Window, div, prelude::*,
    relative,
};
use x100_client::thread_view::{
    self as tv, Item, Part, Separator, SubState, call_input, call_line, call_output, first_line,
};

use super::notices::notice;
use super::{Host, RawState, ThreadPane};
use crate::status::Status;
use crate::tabs::{Open, opens_refs};
use crate::{select, theme, widgets};

impl ThreadPane {
    pub(super) fn place(&self) -> &'static str {
        match self.host {
            Host::Chat => "chat",
            Host::Tab => "run",
        }
    }

    fn title(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let chat = self.host == Host::Chat;
        let key = self.shown_key(cx);
        let header = self.header(cx);
        if !chat && header.is_none() {
            return None;
        }
        let raw = !chat && key.as_ref().is_some_and(|k| !k.is_child()) && self.has_terminal(cx);
        let raw_on = self.raw_on;
        let part = |text: String| {
            div()
                .flex_initial()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .text_color(theme::muted())
                .child(select::label(text))
        };
        let partial = header.as_ref().and_then(|h| h.partial.clone());
        let title = if chat {
            self.session.read(cx).thread_title(self.project)
        } else if key.as_ref().is_some_and(|k| k.is_child()) {
            header.as_ref()?.title.clone()
        } else {
            let session = self.session.read(cx);
            session
                .project(self.project, |p, _| {
                    (!p.is_lead(self.agent())).then(|| p.name_of(self.agent()))
                })?
                .unwrap_or_else(|| session.thread_title(self.project))
        };
        let orb =
            chat.then(|| Status::lead_orb(self.session.read(cx), self.project, header.as_ref()));
        let merged = self
            .chat
            .as_ref()
            .and_then(|chat| chat.main.upgrade())
            .filter(|main| main.read(cx).strip().shown().is_none());
        let row = div()
            .debug_selector(|| "thread-header".into())
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(16.))
            .py(px(8.))
            .border_b_1()
            .border_color(theme::line())
            .text_size(px(theme::SMALL))
            .whitespace_nowrap()
            .when_some(key.filter(|k| k.is_child()), |row, child| {
                row.child(
                    widgets::reachable(widgets::icon_button(
                        "parent-thread",
                        "Open parent thread",
                        false,
                    ))
                    .debug_selector(|| "thread-crumb-0".into())
                    .child(icons::drawn(icons::UP, 14.))
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Open::Run(child.parent())))),
                )
            })
            .child(
                div()
                    .debug_selector(|| "thread-title".into())
                    .flex_initial()
                    .min_w(px(40.))
                    .max_w(relative(0.6))
                    .overflow_hidden()
                    .text_ellipsis()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text())
                    .child(select::label(title)),
            )
            .when_some(
                header.as_ref().filter(|h| !chat && !h.model.is_empty()),
                |d, header| {
                    d.child(
                        div()
                            .debug_selector(|| "thread-model".into())
                            .flex_initial()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_color(theme::muted())
                            .child(select::label(header.model.clone())),
                    )
                },
            )
            .children(
                header
                    .filter(|_| !chat)
                    .map(|h| part(h.status).debug_selector(|| "thread-status".into())),
            )
            .when(merged.is_none(), |row| row.child(div().flex_1()))
            .children(orb)
            .when_some(merged, |row, bar| {
                row.py(px(4.)).child(div().flex_1().min_w_0().child(bar))
            })
            .when(raw, |d| {
                d.child(
                    widgets::reachable(widgets::icon_button(
                        "raw-terminal",
                        "Raw terminal",
                        raw_on,
                    ))
                    .debug_selector(|| "raw-terminal".into())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let on = !this.raw_on;
                        this.set_raw(on, cx);
                    }))
                    .child(crate::chat::icons::drawn(icons::TERMINAL, 15.)),
                )
            });
        Some(
            div()
                .flex_none()
                .w_full()
                .flex()
                .flex_col()
                .when(!chat || !crate::shell::compact(window), |d| d.child(row))
                .children(partial.map(|why| {
                    div()
                        .debug_selector(|| "thread-partial".into())
                        .px(px(16.))
                        .py(px(4.))
                        .text_size(px(theme::TINY))
                        .text_color(theme::muted())
                        .child(select::label(why))
                }))
                .into_any_element(),
        )
    }

    fn task_strip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let key = self.shown_key(cx)?;
        let (task, code, title) = self.session.read(cx).project(self.project, |p, _| {
            let run = p.run(key.run)?;
            let task = if key.is_child() {
                self.controller.info(&key)?.task.or(run.run.task)?
            } else if let Some(task) = run.run.task {
                task
            } else {
                let agent = p.agent(key.agent)?;
                let lease = p.lease(run.latest()?)?;
                if !lease.state.is_live() {
                    return None;
                }
                lease
                    .task
                    .filter(|task| agent.open_tasks.contains(task))
                    .or_else(|| agent.open_tasks.last().copied())?
            };
            let title = p.task(task)?.task.title.clone();
            let code =
                x100_client::roadmap::task_code(*x100_client::roadmap::task_numbers(p).get(&task)?);
            Some((task, code, title))
        })??;
        let place = self.place();
        Some(
            widgets::reachable(widgets::tipped(
                widgets::clickable("thread-task"),
                format!("{code} · {title}").into(),
            ))
            .debug_selector(move || format!("thread-task-{place}"))
            .flex_none()
            .flex()
            .w_full()
            .items_center()
            .gap(px(8.))
            .px(px(16.))
            .py(px(5.))
            .bg(theme::raised())
            .text_size(px(theme::SMALL))
            .whitespace_nowrap()
            .child(div().flex_none().text_color(theme::link()).child(code))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_ellipsis()
                    .overflow_hidden()
                    .child(title),
            )
            .child(icons::drawn(icons::OPEN, 13.))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Open::Task(task))))
            .into_any_element(),
        )
    }

    fn item(&mut self, i: usize, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if i == 0 {
            self.read_older(cx);
        }
        let Some((shown, in_fold, in_activity)) = self
            .drawn
            .get(i)
            .map(|d| (d.shown.clone(), d.in_fold, d.in_activity))
        else {
            return div().into_any_element();
        };

        let open = self.controller.is_open(&shown.key);
        let key = shown.key.clone();
        let place = format!("{}-{i}", self.place());
        let body = match shown.item {
            Item::Posted(post) => {
                if let Some(link) = self.fork_link(&key, cx) {
                    return link;
                }
                let id: SharedString = key.clone().into();
                let from = post.from;
                let parsed = crate::refs::parse(&self.session, self.project, from, &post.text, cx);
                let md = parsed.render_with_refs(&id, opens_refs(cx));
                let on_ref = opens_refs(cx);
                let previews = crate::chat::thumbs::strip(
                    &self.session,
                    self.project,
                    &key,
                    &parsed,
                    &post.files,
                    on_ref,
                    cx,
                );
                let answers = self
                    .session
                    .read(cx)
                    .project(self.project, |p, _| {
                        let question = super::question_answered(p, &key)?;
                        Some(tv::first_line(&question.message.body))
                    })
                    .flatten();
                let message = div()
                    .debug_selector({
                        let key = key.clone();
                        move || format!("post-{key}")
                    })
                    .child(md);
                let message = if let Some((id, chat)) = post.question.zip(self.chat.as_ref()) {
                    let composer = chat.composer.clone();
                    let button: SharedString = format!("answer-{key}").into();
                    let reply = widgets::reachable(widgets::icon_button(
                        button,
                        "Answer this question",
                        false,
                    ))
                    .debug_selector(move || format!("answer-{id}"))
                    .child(icons::drawn(icons::REPLY, 17.))
                    .on_click(move |_, window, cx| {
                        composer.update(cx, |c, cx| c.answer(id, window, cx))
                    });
                    div()
                        .flex()
                        .items_start()
                        .gap(px(6.))
                        .child(message.min_w_0())
                        .child(reply)
                } else {
                    message
                };
                let block = crate::thread::message_block(post.builder())
                    .children(answers.map(|question| {
                        let words = format!("Re: {question}");
                        let selector = format!("answers: {question}");
                        div()
                            .debug_selector(move || selector.clone())
                            .max_w_full()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_size(px(theme::TINY))
                            .text_color(theme::muted())
                            .child(select::label(words))
                    }))
                    .children(post.label().map(|label| {
                        div()
                            .text_size(px(theme::TINY))
                            .text_color(theme::dim())
                            .when(key.starts_with("report:"), |d| {
                                d.debug_selector(|| "report-card".into())
                            })
                            .child(label.to_owned())
                    }))
                    .child(message)
                    .children(previews)
                    .children(post.answered.is_some().then(|| {
                        div()
                            .debug_selector(|| "answered".into())
                            .text_size(px(theme::SMALL))
                            .text_color(theme::muted())
                            .child(select::text("Answered"))
                    }));
                let hover = crate::thread::Hover {
                    id: format!("{i}").into(),
                    builder: post.builder(),
                    at: post.at,
                    source: post.text.clone(),
                    fork: if post.builder() {
                        None
                    } else {
                        self.fork(i, &key, shown.after, None, cx)
                    },
                };
                crate::thread::hovered(block, hover, &self.copied, cx)
            }
            Item::Message { at, text, from } => {
                let id: SharedString = format!("message-{key}").into();
                let on_ref = opens_refs(cx);
                let parsed = self.markdown(&key, &text, from, cx).clone();
                let md = parsed.render_with_refs(&id, on_ref.clone());
                let thumbs = crate::chat::thumbs::strip(
                    &self.session,
                    self.project,
                    &key,
                    &parsed,
                    &[],
                    on_ref,
                    cx,
                );
                let hover = crate::thread::Hover {
                    id: format!("{i}").into(),
                    builder: false,
                    at,
                    fork: self.fork(i, &key, shown.after, Some(text.clone()), cx),
                    source: text,
                };
                crate::thread::hovered(
                    crate::thread::message_block(false)
                        .child(md)
                        .children(thumbs),
                    hover,
                    &self.copied,
                    cx,
                )
            }
            Item::Input { kind, text, .. } => {
                let k = key.clone();
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        row(format!("input-{i}").into(), open)
                            .debug_selector(move || format!("input-{i}"))
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&k, cx)))
                            .child(glyph("\u{21b3}"))
                            .child(line(x100_client::thread_view::input_words(kind, &text))),
                    )
                    .when(open, |d| {
                        d.child(self.text_block(
                            format!("input-{i}-body"),
                            &text,
                            theme::body(),
                            cx,
                        ))
                    })
                    .into_any_element()
            }
            Item::Group(group) => {
                let mut block = div().w_full().flex().flex_col();
                if !in_fold && !in_activity {
                    let k = key.clone();
                    block = block.child(
                        row(format!("work-{i}").into(), open)
                            .debug_selector(move || format!("work-{i}"))
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&k, cx)))
                            .child(command_icon())
                            .child(shine(
                                format!("shine-work-{i}"),
                                group.summary(),
                                group.running() && self.busy(cx),
                                cx,
                            )),
                    );
                }
                if !in_fold {
                    block = block
                        .children(self.read_previews(&place, &key, group.file_reads(), cx))
                        .when(open, |d| d.children(self.changes(&key, group.edits(), cx)));
                }
                if in_fold || open {
                    for (n, part) in group.parts.iter().enumerate() {
                        if matches!(part, Part::Outcome(a) if matches!(a.standing(), x100_core::thread::Step::CarriedOut))
                        {
                            continue;
                        }
                        block = block.child(self.part(i, n, &key, part, cx));
                    }
                }
                block.into_any_element()
            }
            Item::Fold(fold) => {
                let flip = fold.flip.clone();
                let previews = self.read_previews(&place, &key, fold.file_reads, cx);
                let summary = row(format!("fold-{i}").into(), fold.open)
                    .debug_selector(move || format!("fold-{i}"))
                    .when(fold.failed, |d| {
                        d.text_color(theme::error())
                            .debug_selector(move || format!("fold-failed-{i}"))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_all(&flip, cx)))
                    .child(command_icon())
                    .child(shine(
                        format!("shine-fold-{i}"),
                        fold.summary,
                        fold.running && self.busy(cx),
                        cx,
                    ));
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .when(!in_activity, |d| d.child(summary))
                    .children(previews)
                    .when(fold.open, |d| {
                        d.children(self.changes(&key, fold.edits, cx))
                    })
                    .into_any_element()
            }
            Item::Delegated(t, None) => div()
                .w_full()
                .child(
                    row(format!("delegated-{i}").into(), open)
                        .child(glyph("\u{2197}"))
                        .child(line(format!("Delegated {}", call_line(&t))))
                        .children(t.result.as_ref().map(|_| {
                            div()
                                .flex_none()
                                .text_color(theme::dim())
                                .child("summary only")
                                .debug_selector(|| "summary-only".into())
                        })),
                )
                .into_any_element(),
            Item::Delegated(t, Some(run)) => {
                let card = self
                    .session
                    .read(cx)
                    .project(self.project, |p, d| {
                        let r = p.run(run.run)?;
                        let lease = r.latest().and_then(|l| p.lease(l));
                        let detail = r
                            .run
                            .task
                            .and_then(|id| p.task(id))
                            .map(|task| task.task.title.clone())
                            .unwrap_or_else(|| call_line(&t));
                        let provider = lease.and_then(|l| {
                            Some(crate::chat::ProviderGroup::for_model(
                                &l.grant.model,
                                &d.harness(l.grant.harness)?.kind,
                            ))
                        });
                        let state = if r.is_open() {
                            if super::subagents::active(p, &run, None) {
                                "Running"
                            } else if lease.is_some() {
                                "Idle"
                            } else {
                                "Queued"
                            }
                        } else {
                            "Finished"
                        };
                        Some(RunCard {
                            title: p.name_of(run.agent),
                            detail,
                            state,
                            provider,
                            elapsed: crate::words::duration(
                                r.closed.unwrap_or_else(crate::words::now).since(r.opened),
                            ),
                        })
                    })
                    .flatten();
                widgets::reachable(widgets::clickable(format!("delegated-{i}")))
                    .debug_selector(move || format!("delegated-{place}"))
                    .w_full()
                    .children(card.map(|c| c.draw(i, cx)))
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Open::Run(run.clone()))))
                    .into_any_element()
            }
            Item::Subagent(sub) => {
                let child = self.controller.child_key(&key, &sub.call, &self.runs(cx));
                let active = child.as_ref().is_some_and(|k| {
                    self.session
                        .read(cx)
                        .project(self.project, |p, _| {
                            super::subagents::active(p, k, self.controller.info(k))
                        })
                        .unwrap_or(false)
                });
                let state = tv::sub_state(&sub, active);
                let info = self
                    .controller
                    .loaded_key()
                    .and_then(|k| self.controller.info(k));
                let model = sub
                    .model
                    .clone()
                    .or_else(|| info.and_then(|i| i.model.clone()))
                    .unwrap_or_default();
                let provider = self
                    .session
                    .read(cx)
                    .project(self.project, |_, d| {
                        let h = d.harness(info?.harness?)?;
                        Some(crate::chat::ProviderGroup::for_model(
                            &x100_core::harness::ModelName(model.clone()),
                            &h.kind,
                        ))
                    })
                    .flatten();
                let mut detail = [sub.kind.clone(), Some(model)]
                    .into_iter()
                    .flatten()
                    .filter(|v| !v.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                if !sub.partial.is_empty() {
                    detail.push_str(&format!(" · Partial: {}", tv::partial_words(&sub.partial)));
                }
                let card = RunCard {
                    title: tv::sub_title(&sub),
                    detail,
                    provider,
                    state: if state == SubState::Working {
                        "Running"
                    } else {
                        state.word()
                    },
                    elapsed: tv::sub_elapsed(&sub, crate::words::now()),
                };
                widgets::reachable(widgets::clickable(format!("subagent-{i}")))
                    .debug_selector(move || format!("subagent-{i}"))
                    .w_full()
                    .child(card.draw(i, cx))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.open_child_from(i, &sub.call, cx)),
                    )
                    .into_any_element()
            }
            Item::Action(a) => {
                let held =
                    self.chat.is_none() && matches!(a.standing(), x100_core::thread::Step::Held);
                let (session, project, action) = (self.session.clone(), self.project, a.action);
                div()
                    .w_full()
                    .child(
                        row(format!("action-{i}").into(), open)
                            .debug_selector(move || format!("action-{i}"))
                            .child(command_icon())
                            .child(line(
                                if matches!(a.standing(), x100_core::thread::Step::CarriedOut) {
                                    a.brief.text.clone()
                                } else {
                                    tv::action_line(&a)
                                },
                            ))
                            .when(held, |d| {
                                d.child(
                                    widgets::clickable(format!("open-in-chat-{i}"))
                                        .debug_selector(move || format!("open-in-chat-{i}"))
                                        .flex_none()
                                        .text_color(theme::link())
                                        .on_click(move |_, _, cx| {
                                            session.update(cx, |s, cx| {
                                                s.show_in_stack(
                                                    project,
                                                    x100_core::fold::Key::Action(action),
                                                    cx,
                                                )
                                            })
                                        })
                                        .child("Open in chat"),
                                )
                            }),
                    )
                    .into_any_element()
            }
            Item::Need(need) => self.card(&key, &need, cx),
            Item::Notices(notices) => self.notices(i, &key, &notices, open, cx),
            Item::RunBoundary { title, .. } => notice(&place, title, theme::dim()),
            Item::Separator(at, what) => {
                let colour = match &what {
                    Separator::TurnFailed(_) | Separator::Error(_) => theme::error(),
                    _ => theme::dim(),
                };
                notice(&place, what.words(at.turn), colour)
            }
            Item::Pack(_, chars) => notice(&place, tv::pack_words(chars), theme::dim()),
        };
        div().w_full().px(px(10.)).child(body).into_any_element()
    }

    fn changes(&self, key: &str, edits: Vec<tv::Edit>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        use x100_core::review::LineKind;
        edits
            .into_iter()
            .enumerate()
            .map(|(n, edit)| {
                let id = format!("{key}:diff:{n}");
                let open = self.controller.is_open(&id);
                let lines = edit.diff.lines().count();
                let shown = if open { lines } else { lines.min(8) };
                let path = edit.path.clone();
                div()
                    .w_full()
                    .my(px(4.))
                    .rounded(px(8.))
                    .overflow_hidden()
                    .bg(theme::raised())
                    .child(
                        row(id.clone().into(), open)
                            .debug_selector(move || format!("edit-{path}"))
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&id, cx)))
                            .child(line(edit.path.clone()))
                            .when(lines > 8, |d| d.child(format!("{} lines", lines))),
                    )
                    .when(lines == 0, |d| {
                        d.child(
                            div()
                                .px(px(10.))
                                .text_color(theme::dim())
                                .child("No diff supplied"),
                        )
                    })
                    .children(edit.diff.lines().take(shown).map(|l| {
                        let kind = match l.as_bytes().first() {
                            Some(b'+') => LineKind::Added,
                            Some(b'-') => LineKind::Removed,
                            _ => LineKind::Context,
                        };
                        div()
                            .w_full()
                            .px(px(10.))
                            .bg(crate::diff::tint(kind))
                            .font_family(theme::MONO)
                            .text_size(px(theme::TINY))
                            .child(select::text(l.to_owned()))
                    }))
                    .into_any_element()
            })
            .collect()
    }

    pub(super) fn busy(&self, cx: &gpui::App) -> bool {
        self.shown_key(cx).is_some_and(|key| {
            self.session
                .read(cx)
                .project(self.project, |p, _| {
                    super::subagents::active(p, &key, self.controller.info(&key))
                        && self.chat.as_ref().is_none_or(|chat| {
                            *chat.conversation.read(cx)
                                == x100_core::message::ChatTarget::from(p.agent_thread(key.agent))
                        })
                })
                .unwrap_or(false)
        })
    }

    fn part(
        &self,
        i: usize,
        n: usize,
        key: &str,
        part: &Part,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let part_key = format!("{key}:{}", part.key());
        let open = self.controller.is_open(&part_key);
        let failed = part.failed();
        let k = part_key.clone();
        let toggle = cx.listener(move |this, _, _, cx| this.toggle(&k, cx));
        let colour = theme::muted();
        let body = match part {
            Part::Thinking { text, .. } => div()
                .w_full()
                .flex()
                .flex_col()
                .child(
                    row(format!("thinking-{i}-{n}").into(), open)
                        .debug_selector(move || format!("thinking-{i}-{n}"))
                        .on_click(toggle)
                        .child(icons::drawn(icons::BRAIN, 17.))
                        .child(line(if open {
                            "Thought".into()
                        } else {
                            first_line(text)
                        })),
                )
                .when(open, |d| {
                    d.child(self.text_block(format!("thought-{i}-{n}"), text, theme::muted(), cx))
                }),
            Part::Call { tool, outcome } => div()
                .w_full()
                .flex()
                .flex_col()
                .child(
                    row(format!("call-{i}-{n}").into(), open)
                        .debug_selector(move || format!("call-{i}-{n}"))
                        .on_click(toggle)
                        .child(command_icon())
                        .child(shine(
                            format!("shine-call-{i}-{n}"),
                            if tool.result.is_none() {
                                tv::activity_label(tool)
                            } else {
                                call_line(tool)
                            },
                            tool.result.is_none() && self.busy(cx),
                            cx,
                        ))
                        .when(failed, |d| {
                            d.child(div().flex_none().text_color(theme::muted()).child("failed"))
                        }),
                )
                .children(
                    outcome
                        .as_ref()
                        .filter(|a| {
                            (open || failed)
                                && !matches!(a.standing(), x100_core::thread::Step::CarriedOut)
                        })
                        .map(|a| outcome_row(i, n, tv::outcome_line(a), 24., colour)),
                )
                .when(open, |d| {
                    d.child(self.text_block(
                        format!("args-{i}-{n}"),
                        &call_input(tool),
                        theme::body(),
                        cx,
                    ))
                    .children(call_output(tool).map(|(out, _)| {
                        self.text_block(
                            format!("output-{i}-{n}"),
                            &tv::display_output(tool, out),
                            theme::muted(),
                            cx,
                        )
                    }))
                }),
            Part::Outcome(a) => {
                div()
                    .w_full()
                    .child(outcome_row(i, n, tv::action_line(a), 6., colour))
            }
        };
        body.when(!self.drawn[i].in_fold && !self.drawn[i].in_activity, |d| {
            d.pl(px(18.))
        })
        .into_any_element()
    }

    fn thread_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.controller.loaded_key().is_none() && self.drawn.is_empty() {
            return div()
                .p(px(14.))
                .text_size(px(theme::SMALL))
                .text_color(theme::dim())
                .child("No connection has worked for this agent yet.")
                .into_any_element();
        }
        let behind = !self.list.is_following_tail();
        let notice = self.follow_notice();
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .children(notice.map(|why| {
                div()
                    .debug_selector(|| "thread-retry".into())
                    .flex_none()
                    .px(px(16.))
                    .py(px(5.))
                    .text_size(px(theme::SMALL))
                    .text_color(theme::ask())
                    .child(select::label(format!(
                        "This thread cannot be followed now ({why}). Trying again."
                    )))
            }))
            .child(
                div()
                    .debug_selector(|| "thread-list".into())
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(crate::thread::thread_list(
                        self.place(),
                        self.list.clone(),
                        cx.processor(Self::item),
                    )),
            )
            .when(behind, |d| {
                d.child(
                    div().absolute().bottom(px(12.)).right(px(16.)).child(
                        widgets::round_button("latest-output", "\u{2193}")
                            .occlude()
                            .debug_selector(|| "latest-output".into())
                            .bg(theme::raised())
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.follow_newest(cx)
                            })),
                    ),
                )
            })
            .into_any_element()
    }

    fn raw_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(raw) = &self.raw else {
            return div()
                .debug_selector(|| "raw-none".into())
                .p(px(14.))
                .text_size(px(theme::SMALL))
                .text_color(theme::dim())
                .child("This run has no terminal to show.")
                .into_any_element();
        };
        let view = raw.view.clone();
        let notice = match &raw.state {
            RawState::Refused(why) => Some(why.clone()),
            _ => None,
        };
        let height = view.update(cx, |v, _| v.height(window));
        div()
            .debug_selector(|| "raw-terminal-pane".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .bg(gpui::rgb(crate::term::BACKGROUND))
            .children(notice.map(|why| {
                div()
                    .flex_none()
                    .p(px(10.))
                    .text_size(px(theme::SMALL))
                    .text_color(theme::dim())
                    .child(why)
            }))
            .child(
                div()
                    .id("raw-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.raw_scroll)
                    .child(
                        div()
                            .debug_selector(|| "raw-screen".into())
                            .w_full()
                            .h(height)
                            .child(view.cached(StyleRefinement::default().w_full().h(height))),
                    ),
            )
            .into_any_element()
    }
}

fn row(id: SharedString, open: bool) -> gpui::Stateful<gpui::Div> {
    widgets::clickable_active(id, open)
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(6.))
        .py(px(4.))
        .rounded(px(6.))
        .text_size(px(theme::SMALL))
        .text_color(theme::muted())
}

fn command_icon() -> impl IntoElement {
    icons::drawn(r#"<path d="m4 5 6 6-6 6m9 1h7"/>"#, 17.)
}

fn glyph(g: &'static str) -> gpui::Div {
    div()
        .flex_none()
        .w(px(18.))
        .flex()
        .justify_center()
        .child(g)
}

pub(super) fn shine(id: String, text: String, active: bool, cx: &gpui::App) -> AnyElement {
    use gpui::AnimationExt;
    if !active || cx.reduce_motion() {
        return line(text).into_any_element();
    }
    let animation = gpui::Animation::new(std::time::Duration::from_millis(2800))
        .repeat_synced()
        .with_max_fps(12.);
    let len = text.chars().count().max(1) as f32;
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .with_animation(SharedString::from(id), animation, move |d, phase| {
            let center = phase * 2.8 / 1.35 * 1.6 - 0.3;
            let spans = text.char_indices().enumerate().filter_map(|(n, (i, ch))| {
                let alpha = 1. - ((n as f32 / len - center) / 0.3).abs();
                if alpha <= 0. {
                    return None;
                }
                let color = theme::muted().blend(gpui::Rgba {
                    a: alpha,
                    ..theme::text()
                });
                Some((
                    i..i + ch.len_utf8(),
                    gpui::HighlightStyle {
                        color: Some(color.into()),
                        ..Default::default()
                    },
                ))
            });
            d.child(select::styled(text.clone(), spans).inherit_cursor())
        })
        .into_any_element()
}

fn line(text: String) -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(select::label(text))
}

struct RunCard {
    title: String,
    detail: String,
    state: &'static str,
    elapsed: String,
    provider: Option<crate::chat::ProviderGroup>,
}

impl RunCard {
    fn draw(self, i: usize, cx: &gpui::App) -> gpui::Div {
        let icon = self
            .provider
            .map(|p| crate::chat::model_picker::provider_icon(&p, 21.))
            .unwrap_or_else(|| icons::drawn(icons::BRAIN, 21.).into_any_element());
        div()
            .w_full()
            .py(px(8.))
            .px(px(6.))
            .flex()
            .items_center()
            .gap(px(9.))
            .text_size(px(theme::SMALL))
            .text_color(theme::muted())
            .child(
                div().relative().flex_none().child(icon).child(
                    div()
                        .absolute()
                        .right(px(-2.))
                        .bottom(px(-2.))
                        .size(px(9.))
                        .rounded_full()
                        .bg(if self.state == "Running" {
                            theme::link()
                        } else {
                            theme::dim()
                        }),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .overflow_hidden()
                            .text_color(theme::text())
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.title),
                    )
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .overflow_hidden()
                            .child(shine(
                                format!("shine-agent-{i}"),
                                self.detail,
                                self.state == "Running",
                                cx,
                            )),
                    ),
            )
            .when(self.state != "Running", |d| d.child(self.state))
            .child(self.elapsed)
    }
}

fn outcome_row(i: usize, n: usize, text: String, indent: f32, colour: gpui::Rgba) -> AnyElement {
    div()
        .debug_selector(move || format!("outcome-{i}-{n}"))
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.))
        .pl(px(indent))
        .py(px(2.))
        .text_size(px(theme::TINY))
        .text_color(colour)
        .child(command_icon())
        .child(line(text))
        .into_any_element()
}

impl ThreadPane {
    pub(super) fn context_text(&self, id: String, text: &str, cx: &Context<Self>) -> AnyElement {
        use crate::markdown::{self, Ref};
        let project = self.project;
        let session = self.session.clone();
        let shell = id.starts_with("args-") || id == "live-step";
        let open = opens_refs(cx);
        let on_ref: markdown::OnRef = std::rc::Rc::new(move |found, window, cx| {
            if let Ref::Message(id) = found
                && let Some(target) = session
                    .read(cx)
                    .project(project, |p, _| {
                        p.chat()
                            .iter()
                            .any(
                                |e| matches!(e.item,x100_core::fold::ChatItem::Message(m) if m==id),
                            )
                            .then(|| p.message_target(id))
                    })
                    .flatten()
            {
                session.update(cx, |s, cx| {
                    s.jump_to(project, target, format!("message:{id}"), cx)
                });
                return;
            }
            open(found, window, cx);
        });
        self.session
            .read(cx)
            .project(project, |p, _| {
                markdown::context_text(
                    shell,
                    id.into(),
                    text,
                    &|found| {
                        let mut named = crate::refs::named(p, found)?;
                        if let Ref::Message(id) = found
                            && p.chat().iter().any(
                                |e| matches!(e.item,x100_core::fold::ChatItem::Message(m) if m==id),
                            )
                            && !p.removed_conversation(p.message_target(id))
                        {
                            named.link = true;
                            named.name = p
                                .message(id)?
                                .message
                                .body
                                .lines()
                                .find(|s| !s.trim().is_empty())
                                .map(|s| s.trim().chars().take(48).collect())
                                .unwrap_or(named.name);
                        }
                        if !named.link {
                            return None;
                        }
                        named.color = theme::link().into();
                        Some(named)
                    },
                    on_ref,
                )
            })
            .unwrap_or_else(|| select::text(text.to_owned()).into_any_element())
    }
    fn text_block(
        &self,
        id: String,
        text: &str,
        colour: gpui::Rgba,
        cx: &Context<Self>,
    ) -> AnyElement {
        div()
            .w_full()
            .pl(px(24.))
            .child(
                div()
                    .w_full()
                    .my(px(2.))
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(8.))
                    .bg(theme::raised())
                    .font_family(theme::MONO)
                    .text_size(px(theme::TINY))
                    .text_color(colour)
                    .child(self.context_text(id, text, cx)),
            )
            .into_any_element()
    }
}

impl Render for ThreadPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        if let Some(chat) = &self.chat {
            select::region_of(cx.entity_id(), chat.conversation.entity_id(), window, cx);
        }
        self.rebuild(cx);
        self.reveal(cx);
        let body = if self.raw_on {
            self.raw_body(window, cx)
        } else {
            self.thread_body(cx)
        };
        div()
            .debug_selector(|| "chat-thread".into())
            .relative()
            .w_full()
            .flex_1()
            .flex()
            .flex_col()
            .bg(theme::bg())
            .children(self.title(window, cx))
            .children(
                self.controller
                    .history_error()
                    .map(|error| div().child(format!("Could not load earlier turns: {error}"))),
            )
            .children(self.task_strip(cx))
            .children(self.forking.as_ref().map(crate::notice::line))
            .child(body)
            .children(self.activity(window, cx))
    }
}
