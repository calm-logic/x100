use crate::zoom::px;
use gpui::{
    AnyElement, Context, FontWeight, SharedString, StyleRefinement, Window, div, prelude::*,
    relative,
};
use x100_client::thread_view::{
    self as tv, Group, Item, Part, Separator, SubState, call_input, call_line, call_output,
    first_line,
};

use super::{Host, OPEN_CHARS, RawState, ThreadPane};
use crate::status::Status;
use crate::tabs::{Open, opens_refs};
use crate::{select, theme, widgets};

const TERMINAL: &str = r#"<rect x="3" y="4.5" width="18" height="15" rx="2"/><path d="M7 9.5l3 2.5-3 2.5M12.5 15h4.5"/>"#;

impl ThreadPane {
    fn place(&self) -> &'static str {
        match self.host {
            Host::Chat => "chat",
            Host::Agents => "agent",
            Host::Tab => "run",
        }
    }

    fn dismiss(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        (self.host == Host::Agents).then(|| {
            widgets::icon_button("run-dismiss", "Back to every run", false)
                .debug_selector(|| "run-dismiss".into())
                .size(px(20.))
                .on_click(cx.listener(|_, _, _, cx| cx.emit(crate::agents::Dismiss)))
                .child("\u{2715}")
                .into_any_element()
        })
    }

    fn untitled(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dismiss = self.dismiss(cx)?;
        Some(
            div()
                .flex_none()
                .flex()
                .justify_end()
                .px(px(16.))
                .py(px(8.))
                .child(dismiss)
                .into_any_element(),
        )
    }

    fn title(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let chat = self.host == Host::Chat;
        let key = self.shown_key(cx);
        let header = key.as_ref().and_then(|key| {
            let info = self.controller.info(key)?;
            self.session.read(cx).project(self.project, |p, d| {
                tv::header(p, d, info, self.controller.view_of(key))
            })
        });
        if !chat && header.is_none() {
            return None;
        }
        let raw = !chat && key.is_some_and(|k| !k.is_child()) && self.has_terminal(cx);
        let place = self.place();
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
            "Lead".to_owned()
        } else {
            header.as_ref()?.title.clone()
        };
        let orb = chat.then(|| self.lead_orb(header.as_ref(), cx));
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
            .children(
                header
                    .as_ref()
                    .filter(|_| !chat)
                    .and_then(|h| h.task.clone())
                    .map(|(task, code)| {
                        widgets::clickable("thread-task")
                            .debug_selector(move || format!("thread-task-{place}"))
                            .flex_none()
                            .text_color(theme::link())
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(Open::Task(task));
                            }))
                            .child(code)
                    }),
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
            .child(div().flex_1())
            .children(orb)
            .when(raw, |d| {
                d.child(
                    widgets::icon_button("raw-terminal", "Raw terminal", raw_on)
                        .debug_selector(|| "raw-terminal".into())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let on = !this.raw_on;
                            this.set_raw(on, cx);
                        }))
                        .child(crate::chat::icons::drawn(TERMINAL, 15.)),
                )
            })
            .children(self.dismiss(cx));
        Some(
            div()
                .flex_none()
                .w_full()
                .flex()
                .flex_col()
                .child(row)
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

    fn lead_orb(&self, header: Option<&tv::Header>, cx: &gpui::App) -> gpui::Stateful<gpui::Div> {
        use x100_core::agent::AgentState;
        let lead = self.agent();
        let session = self.session.read(cx);
        let status = session
            .project(self.project, |p, d| {
                let waiting = x100_client::waiting::open(p, d).iter().any(|w| {
                    w.agent().is_none_or(|a| a == lead)
                        && session
                            .acknowledgements
                            .needs_attention(self.project, &w.kind)
                });
                let working = p
                    .agent(lead)
                    .is_some_and(|a| a.state == AgentState::Working);
                Status::of(waiting, working)
            })
            .unwrap_or(Status::Inactive);
        let details = header.map_or(["", ""], |h| [h.model.as_str(), h.status.as_str()]);
        status
            .orb(
                "lead-status",
                &details,
                format!("lead-status-{}", status.label()),
                false,
            )
            .debug_selector(|| "lead-orb".into())
    }

    fn crumbs(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.controller.child()?;
        let trail = self.trail(cx);
        let names: Vec<String> = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                trail
                    .iter()
                    .map(|k| match self.controller.info(k) {
                        Some(i) if k.is_child() => {
                            let what = tv::one_line(
                                i.description
                                    .as_deref()
                                    .or(i.kind.as_deref())
                                    .unwrap_or("Subagent"),
                                60,
                            );
                            format!("Subagent · {what}")
                        }
                        Some(i) => {
                            format!("Run {}", tv::number(p, &i.key, self.controller.infos()))
                        }
                        None => "Thread".into(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let last = names.len() - 1;
        Some(
            div()
                .debug_selector(|| "thread-crumbs".into())
                .flex_none()
                .w_full()
                .flex()
                .items_center()
                .gap(px(4.))
                .px(px(12.))
                .py(px(6.))
                .text_size(px(theme::SMALL))
                .text_color(theme::dim())
                .children(names.into_iter().zip(trail).enumerate().flat_map(
                    move |(i, (name, key))| {
                        let sep = (i > 0).then(|| div().child("\u{203a}").into_any_element());
                        let crumb = if i == last {
                            div()
                                .px(px(6.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text())
                                .child(select::label(name))
                                .into_any_element()
                        } else {
                            widgets::clickable(("thread-crumb", i))
                                .debug_selector(move || format!("thread-crumb-{i}"))
                                .px(px(6.))
                                .py(px(3.))
                                .rounded(px(6.))
                                .text_color(theme::link())
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(Open::Run(key.clone()));
                                }))
                                .child(select::label(name))
                                .into_any_element()
                        };
                        sep.into_iter().chain(Some(crumb))
                    },
                ))
                .into_any_element(),
        )
    }

    fn item(&mut self, i: usize, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if i == 0 {
            self.read_older(cx);
        }
        let Some(shown) = self.drawn.get(i).map(|d| d.shown.clone()) else {
            return div().into_any_element();
        };
        let live = self
            .controller
            .loaded_key()
            .and_then(|k| self.controller.info(k))
            .is_some_and(tv::live);
        let open = self.controller.is_open(&shown.key);
        let key = shown.key.clone();
        let place = format!("{}-{i}", self.place());
        let body = match shown.item {
            Item::Posted(post) => {
                let id: SharedString = key.clone().into();
                let from = self.file_from(cx);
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
                    .child(
                        div()
                            .debug_selector({
                                let key = key.clone();
                                move || format!("post-{key}")
                            })
                            .child(md),
                    )
                    .children(previews)
                    .children(post.answered.is_some().then(|| {
                        div()
                            .debug_selector(|| "answered".into())
                            .text_size(px(theme::SMALL))
                            .text_color(theme::muted())
                            .child(select::text("Answered"))
                    }))
                    .when_some(
                        post.question.zip(self.chat.as_ref()),
                        |d, (id, composer)| {
                            let composer = composer.clone();
                            let button: SharedString = format!("answer-{key}").into();
                            d.child(
                                div().self_start().child(
                                    crate::glass::primary(button, "Answer")
                                        .selector(format!("answer-{id}"))
                                        .on_click(move |_, window, cx| {
                                            composer.update(cx, |c, cx| c.answer(id, window, cx))
                                        }),
                                ),
                            )
                        },
                    );
                let hover = crate::thread::Hover {
                    id: format!("{i}").into(),
                    at: post.at,
                    source: post.text.clone(),
                    builder: post.builder(),
                };
                crate::thread::hovered(block, hover, &self.copied, cx)
            }
            Item::Message { at, text } => {
                let id: SharedString = format!("message-{key}").into();
                let on_ref = opens_refs(cx);
                let parsed = self.markdown(&key, &text, cx).clone();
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
                    at,
                    source: text,
                    builder: false,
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
            Item::Input { text, .. } => {
                let k = key.clone();
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        row(format!("input-{i}").into(), open)
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&k, cx)))
                            .child(glyph("\u{21b3}"))
                            .child(line(format!("Input · {}", first_line(&text))))
                            .child(chevron(open)),
                    )
                    .when(open, |d| d.child(text_block(&text, theme::body())))
                    .into_any_element()
            }
            Item::Group(group) => self.group(i, &key, &group, open, cx),
            Item::Fold(fold) => {
                let flip = fold.flip.clone();
                row(format!("fold-{i}").into(), fold.open)
                    .debug_selector(move || format!("fold-{i}"))
                    .when(fold.failed, |d| {
                        d.text_color(theme::error())
                            .debug_selector(move || format!("fold-failed-{i}"))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_all(&flip, cx)))
                    .child(glyph("\u{2261}"))
                    .child(line(fold.summary))
                    .child(chevron(fold.open))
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
                let named = self
                    .session
                    .read(cx)
                    .project(self.project, |p, _| {
                        x100_client::team_view::run_label(p, run.run)
                    })
                    .flatten()
                    .unwrap_or_else(|| call_line(&t));
                div()
                    .w_full()
                    .child(
                        row(format!("delegated-{i}").into(), false)
                            .debug_selector({
                                let at = place.clone();
                                move || format!("delegated-{at}")
                            })
                            .child(glyph("\u{2197}"))
                            .child(line(format!("Delegated {named}")))
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(theme::link())
                                    .child("\u{203a}"),
                            )
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(Open::Run(run.clone()));
                            })),
                    )
                    .into_any_element()
            }
            Item::Subagent(sub) => {
                let state = tv::sub_state(&sub, live);
                let dot = match state {
                    SubState::Working => theme::live(),
                    SubState::Failed => theme::ask(),
                    SubState::Done | SubState::Unfinished => theme::dim(),
                };
                let call = sub.call.clone();
                let model = [sub.kind.clone(), sub.model.clone()]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · ");
                let elapsed = tv::sub_elapsed(&sub, crate::words::now());
                let partial = (!sub.partial.is_empty()).then(|| tv::partial_words(&sub.partial));
                div()
                    .w_full()
                    .px(px(6.))
                    .py(px(4.))
                    .child(
                        widgets::clickable_active(format!("subagent-{i}"), true)
                            .debug_selector(move || format!("subagent-{i}"))
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .px(px(12.))
                            .py(px(9.))
                            .rounded(px(10.))
                            .border_1()
                            .border_color(theme::line())
                            .on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.open_child_from(i, &call, cx)
                                }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(widgets::dot(8., dot))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .text_size(px(theme::TEXT))
                                            .child(select::label(tv::sub_title(&sub))),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_size(px(theme::SMALL))
                                            .text_color(dot)
                                            .child(state.word()),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_size(px(theme::SMALL))
                                            .text_color(theme::muted())
                                            .child(elapsed),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_color(theme::muted())
                                            .child("\u{203a}"),
                                    ),
                            )
                            .when(!model.is_empty(), |d| {
                                d.child(
                                    div()
                                        .pl(px(16.))
                                        .text_size(px(theme::SMALL))
                                        .text_color(theme::muted())
                                        .child(select::label(model)),
                                )
                            })
                            .children(partial.map(|why| {
                                div()
                                    .pl(px(16.))
                                    .text_size(px(theme::TINY))
                                    .text_color(theme::muted())
                                    .child(select::label(format!("Partial: {why}")))
                            })),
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
                            .child(glyph("\u{25c6}"))
                            .child(line(tv::action_line(&a)))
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
            Item::RunBoundary { title: text, .. } => separator(place, text, theme::dim()),
            Item::Separator(at, what) => {
                let colour = match &what {
                    Separator::TurnFailed(_) | Separator::Error(_) => theme::error(),
                    _ => theme::dim(),
                };
                separator(place, what.words(at.turn), colour)
            }
            Item::Pack(_, chars) => separator(
                place,
                format!("Started from a start pack of {chars} characters"),
                theme::dim(),
            ),
        };
        div().w_full().px(px(10.)).child(body).into_any_element()
    }

    fn group(
        &self,
        i: usize,
        key: &str,
        group: &Group,
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let failures = group.failures();
        let mut parts: Vec<AnyElement> = Vec::new();
        if open {
            for (n, part) in group.parts.iter().enumerate() {
                parts.push(self.part(i, n, key, part, cx));
            }
        }
        let k = key.to_owned();
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(
                row(format!("work-{i}").into(), open)
                    .debug_selector(move || format!("work-{i}"))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(&k, cx)))
                    .child(glyph(if group.changes() {
                        "\u{270e}"
                    } else {
                        "\u{203a}_"
                    }))
                    .child(line(group.summary()))
                    .when(failures > 0, |d| d.text_color(theme::error()))
                    .when(group.running(), |d| {
                        d.child(div().flex_none().text_color(theme::live()).child("running"))
                    })
                    .child(chevron(open)),
            )
            .children(parts)
            .into_any_element()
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
        let colour = if failed {
            theme::error()
        } else {
            theme::muted()
        };
        let body = match part {
            Part::Thinking { text, .. } => div()
                .w_full()
                .flex()
                .flex_col()
                .child(
                    row(format!("thinking-{i}-{n}").into(), open)
                        .debug_selector(move || format!("thinking-{i}-{n}"))
                        .on_click(toggle)
                        .child(glyph("\u{25cc}"))
                        .child(line(first_line(text)))
                        .child(chevron(open)),
                )
                .when(open, |d| d.child(text_block(text, theme::muted()))),
            Part::Call { tool, outcome } => div()
                .w_full()
                .flex()
                .flex_col()
                .child(
                    row(format!("call-{i}-{n}").into(), open)
                        .debug_selector(move || format!("call-{i}-{n}"))
                        .on_click(toggle)
                        .child(glyph(if tv::kind(&tool.name) == tv::Kind::Command {
                            "\u{203a}_"
                        } else {
                            "\u{2022}"
                        }))
                        .child(line(call_line(tool)))
                        .when(failed, |d| {
                            d.child(div().flex_none().text_color(theme::error()).child("failed"))
                        })
                        .when(tool.result.is_none(), |d| {
                            d.child(div().flex_none().text_color(theme::live()).child("running"))
                        })
                        .child(chevron(open)),
                )
                .children(
                    outcome
                        .as_ref()
                        .filter(|_| open || failed)
                        .map(|a| outcome_row(i, n, tv::outcome_line(a), 24., colour)),
                )
                .when(open, |d| {
                    d.child(text_block(&call_input(tool), theme::body()))
                        .children(call_output(tool).map(|(out, error)| {
                            text_block(
                                &tv::clip_chars(out, OPEN_CHARS),
                                if error {
                                    theme::error()
                                } else {
                                    theme::muted()
                                },
                            )
                        }))
                }),
            Part::Outcome(a) => {
                div()
                    .w_full()
                    .child(outcome_row(i, n, tv::action_line(a), 6., colour))
            }
        };
        div().w_full().pl(px(18.)).child(body).into_any_element()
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
                            .debug_selector(|| "latest-output".into())
                            .bg(theme::raised())
                            .on_click(cx.listener(|this, _, _, cx| this.follow_newest(cx))),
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

fn chevron(open: bool) -> gpui::Div {
    div()
        .flex_none()
        .text_size(px(theme::TINY))
        .child(if open { "\u{25b4}" } else { "\u{25be}" })
}

fn glyph(g: &'static str) -> gpui::Div {
    div()
        .flex_none()
        .w(px(18.))
        .flex()
        .justify_center()
        .child(g)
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
        .child(glyph("\u{25c6}"))
        .child(line(text))
        .into_any_element()
}

fn separator(place: String, text: String, colour: gpui::Rgba) -> AnyElement {
    let rule = |side: &'static str| {
        let place = place.clone();
        div()
            .debug_selector(move || format!("separator-{side}-{place}"))
            .flex_1()
            .min_w(px(16.))
            .h(px(1.))
            .bg(theme::line())
    };
    div()
        .debug_selector({
            let place = place.clone();
            move || format!("separator-{place}")
        })
        .w_full()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(6.))
        .py(px(8.))
        .text_size(px(theme::TINY))
        .text_color(colour)
        .child(rule("left"))
        .child(
            div()
                .debug_selector({
                    let place = place.clone();
                    move || format!("separator-text-{place}")
                })
                .flex_initial()
                .min_w_0()
                .text_center()
                .child(select::label(text)),
        )
        .child(rule("right"))
        .into_any_element()
}

fn text_block(text: &str, colour: gpui::Rgba) -> AnyElement {
    div()
        .w_full()
        .ml(px(24.))
        .my(px(2.))
        .px(px(10.))
        .py(px(7.))
        .rounded(px(8.))
        .bg(theme::raised())
        .font_family(theme::MONO)
        .text_size(px(theme::TINY))
        .text_color(colour)
        .child(select::text(tv::clip_chars(text, OPEN_CHARS)))
        .into_any_element()
}

impl Render for ThreadPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        self.rebuild(cx);
        self.reveal(cx);
        let body = if self.raw_on {
            self.raw_body(window, cx)
        } else {
            self.thread_body(cx)
        };
        div()
            .relative()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(theme::bg())
            .overflow_hidden()
            .children(self.title(cx).or_else(|| self.untitled(cx)))
            .children(
                self.controller
                    .history_error()
                    .map(|error| div().child(format!("Could not load earlier turns: {error}"))),
            )
            .children(self.crumbs(cx))
            .child(body)
    }
}
