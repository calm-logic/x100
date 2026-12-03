//! How the thread pane is drawn: its bar, the way back, the items of the thread, its foot and the
//! raw terminal. What it holds and what it does is in the module above.

use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    AnyElement, Context, FollowMode, FontWeight, SharedString, StyleRefinement, Window, div, list,
    prelude::*, px,
};
use x100_client::thread_view::{
    self as tv, Item, Separator, SubState, call_input, call_line, call_output, first_line,
};
use x100_core::thread::ThreadKey;
use x100_core::time::Timestamp;

use super::{OPEN_CHARS, RawState, ThreadPane};
use crate::{select, theme, widgets};

impl ThreadPane {
    // ---- drawing

    fn now() -> Timestamp {
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        Timestamp::from_millis(ms)
    }

    /// The thread's title, and under it the project, the machine, the branch and what it ran on.
    fn title(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let key = self.shown_key(cx)?;
        let info = self.info(&key)?;
        let header = self
            .session
            .read(cx)
            .project(self.project, |p, d| tv::header(p, d, info))?;
        Some(
            div()
                .debug_selector(|| "thread-header".into())
                .flex_none()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(1.))
                .px(px(16.))
                .pt(px(10.))
                .pb(px(4.))
                .child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(theme::TEXT))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text())
                        .child(select::label(header.title)),
                )
                .child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(theme::TINY))
                        .text_color(theme::muted())
                        .child(select::label(header.meta)),
                )
                .into_any_element(),
        )
    }

    fn bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let runs = self.runs(cx);
        let root = self.root(cx);
        let labels: Vec<(ThreadKey, String, bool)> = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                runs.active
                    .iter()
                    .chain(&runs.earlier)
                    .map(|t| {
                        (
                            t.key.clone(),
                            format!(
                                "Run {} · {} · {}",
                                tv::number(p, &t.key, &self.infos),
                                tv::run_title(p, t),
                                tv::run_state(t)
                            ),
                            tv::live(t),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let active = labels.iter().filter(|(_, _, live)| *live).count();
        let earlier = labels.len() - active;
        let has_terminal = self.has_terminal(cx);
        let raw_on = self.raw_on;
        div()
            .debug_selector(|| "thread-bar".into())
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(12.))
            .py(px(6.))
            .border_b_1()
            .border_color(theme::line())
            .text_size(px(theme::TINY))
            .children(
                labels
                    .iter()
                    .take(active)
                    .enumerate()
                    .map(|(i, (key, label, _))| {
                        let on = root.as_ref() == Some(key);
                        let key = key.clone();
                        widgets::clickable_active(("run", i), on)
                            .debug_selector(move || format!("run-{i}"))
                            .flex_none()
                            .max_w(px(320.))
                            .px(px(9.))
                            .py(px(4.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .when(on, |d| d.bg(theme::selected()))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.pick_run(key.clone(), cx)),
                            )
                            .child(widgets::dot(6., theme::live()))
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(select::label(label.clone())),
                            )
                    }),
            )
            // An earlier run that is the one shown keeps its chip, so which run is on screen is
            // always said, with its number, whichever the list of earlier ones is doing.
            .children(
                labels
                    .iter()
                    .skip(active)
                    .find(|(key, _, _)| root.as_ref() == Some(key))
                    .map(|(_, label, _)| {
                        div()
                            .debug_selector(|| "run-selected".into())
                            .flex_none()
                            .max_w(px(320.))
                            .px(px(9.))
                            .py(px(4.))
                            .rounded_full()
                            .bg(theme::selected())
                            .text_color(theme::text())
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(select::label(label.clone()))
                    }),
            )
            .when(earlier > 0, |d| {
                d.child(
                    widgets::clickable_active("earlier-runs", self.earlier_open)
                        .debug_selector(|| "earlier-runs".into())
                        .flex_none()
                        .px(px(9.))
                        .py(px(4.))
                        .rounded_full()
                        .on_click(cx.listener(|this, _, _, cx| {
                            let open = !this.earlier_open;
                            this.set_earlier_open(open, cx);
                        }))
                        .child(format!(
                            "{} earlier run{} {}",
                            earlier,
                            if earlier == 1 { "" } else { "s" },
                            if self.earlier_open {
                                "\u{25be}"
                            } else {
                                "\u{25b8}"
                            }
                        )),
                )
            })
            .child(div().flex_1())
            .child(
                widgets::clickable_active("raw-terminal", raw_on)
                    .debug_selector(|| "raw-terminal".into())
                    .flex_none()
                    .px(px(9.))
                    .py(px(4.))
                    .rounded_full()
                    .when(raw_on, |d| d.bg(theme::selected()))
                    .when(!has_terminal, |d| d.opacity(0.3))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let on = !this.raw_on;
                        this.set_raw(on, cx);
                    }))
                    .child("Raw terminal"),
            )
            .into_any_element()
    }

    fn earlier(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.earlier_open {
            return None;
        }
        let runs = self.runs(cx);
        let root = self.root(cx);
        let rows: Vec<(ThreadKey, String)> = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                runs.earlier
                    .iter()
                    .map(|t| {
                        (
                            t.key.clone(),
                            format!(
                                "Run {} · {} · {}{}",
                                tv::number(p, &t.key, &self.infos),
                                tv::run_title(p, t),
                                tv::run_state(t),
                                t.started
                                    .map(|at| format!(" · {}", x100_client::words::moment(at)))
                                    .unwrap_or_default()
                            ),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(
            div()
                .debug_selector(|| "earlier-list".into())
                .flex_none()
                .w_full()
                .flex()
                .flex_col()
                .px(px(12.))
                .py(px(4.))
                .border_b_1()
                .border_color(theme::line())
                .text_size(px(theme::TINY))
                .children(rows.into_iter().enumerate().map(|(i, (key, label))| {
                    let on = root.as_ref() == Some(&key);
                    widgets::clickable_active(("earlier", i), on)
                        .debug_selector(move || format!("earlier-{i}"))
                        .px(px(6.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .when(on, |d| d.bg(theme::selected()))
                        .on_click(cx.listener(move |this, _, _, cx| this.pick_run(key.clone(), cx)))
                        .child(select::label(label))
                }))
                .into_any_element(),
        )
    }

    /// The way back from a subagent's thread: each thread above it, then it.
    fn crumbs(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.path.is_empty() {
            return None;
        }
        let trail = self.trail(cx);
        let names: Vec<String> = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                trail
                    .iter()
                    .map(|k| match self.info(k) {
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
                        Some(i) => format!("Run {}", tv::number(p, &i.key, &self.infos)),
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
                .child(
                    widgets::clickable("thread-back")
                        .debug_selector(|| "thread-back".into())
                        .px(px(7.))
                        .py(px(3.))
                        .rounded(px(6.))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.back(cx);
                        }))
                        .child("\u{2190} Back"),
                )
                .children(names.into_iter().enumerate().flat_map(move |(i, name)| {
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
                            .on_click(cx.listener(move |this, _, _, cx| this.go_to(i, cx)))
                            .child(select::label(name))
                            .into_any_element()
                    };
                    sep.into_iter().chain(Some(crumb))
                }))
                .into_any_element(),
        )
    }

    fn foot_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let foot = self.foot(cx)?;
        let waiting = foot.waiting.clone()?;
        Some(
            div()
                .debug_selector(|| "thread-foot".into())
                .flex_none()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .px(px(16.))
                .py(px(8.))
                .text_size(px(theme::SMALL))
                .text_color(theme::muted())
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .debug_selector(|| "thread-waiting".into())
                                .child(select::label(waiting)),
                        )
                        .child(div().flex_1())
                        .child(
                            div()
                                .debug_selector(|| "thread-count".into())
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .px(px(10.))
                                .py(px(3.))
                                .rounded_full()
                                .bg(theme::raised())
                                .text_color(theme::body())
                                .child("\u{263a}")
                                .child(foot.count()),
                        ),
                )
                .children(foot.partial.map(|why| {
                    div()
                        .debug_selector(|| "thread-partial".into())
                        .w_full()
                        .text_size(px(theme::TINY))
                        .text_color(theme::ask())
                        .child(select::label(format!("This capture is partial: {why}.")))
                }))
                .into_any_element(),
        )
    }

    /// One item of the list.
    fn item(&mut self, i: usize, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(shown) = self.drawn.get(i).map(|d| d.shown.clone()) else {
            return div().into_any_element();
        };
        let live = self
            .loaded
            .as_ref()
            .and_then(|l| self.info(&l.key))
            .is_some_and(tv::live);
        let open = self.is_open(&shown.key);
        let key = shown.key.clone();
        let row = |id: SharedString| {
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
        };
        let chevron = |open: bool| {
            div().flex_none().text_size(px(theme::TINY)).child(if open {
                "\u{25b4}"
            } else {
                "\u{25be}"
            })
        };
        let glyph = |g: &'static str| {
            div()
                .flex_none()
                .w(px(18.))
                .flex()
                .justify_center()
                .child(g)
        };
        let line = |text: String| {
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(select::label(text))
        };
        let body = match shown.item {
            Item::Message { text, .. } => {
                let id: SharedString = format!("message-{key}").into();
                let md = self.markdown(&key, &text).render(&id);
                div()
                    .w_full()
                    .px(px(6.))
                    .py(px(6.))
                    .text_size(px(theme::TEXT))
                    .text_color(theme::text())
                    .child(md)
                    .into_any_element()
            }
            Item::Input { text, .. } => {
                let k = key.clone();
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        row(format!("input-{i}").into())
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&k, cx)))
                            .child(glyph("\u{21b3}"))
                            .child(line(format!("Input · {}", first_line(&text))))
                            .child(chevron(open)),
                    )
                    .when(open, |d| d.child(text_block(&text, theme::body())))
                    .into_any_element()
            }
            Item::Thinking { text, .. } => {
                let k = key.clone();
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        row(format!("thinking-{i}").into())
                            .debug_selector(move || format!("thinking-{i}"))
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&k, cx)))
                            .child(glyph("\u{25cc}"))
                            .child(line(first_line(&text)))
                            .child(chevron(open)),
                    )
                    .when(open, |d| d.child(text_block(&text, theme::muted())))
                    .into_any_element()
            }
            Item::Work(work) => {
                let k = key.clone();
                let errors = work.errors();
                let changes = work
                    .tools
                    .iter()
                    .any(|t| tv::kind(&t.name) == tv::Kind::Change);
                let mut calls: Vec<AnyElement> = Vec::new();
                if open {
                    for (n, t) in work.tools.iter().enumerate() {
                        let call_key = format!("call:{}", t.call);
                        let call_open = self.is_open(&call_key);
                        let ck = call_key.clone();
                        let failed = matches!(t.result, Some((_, true)));
                        calls.push(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .pl(px(18.))
                                .child(
                                    row(format!("call-{i}-{n}").into())
                                        .debug_selector(move || format!("call-{i}-{n}"))
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| this.toggle(&ck, cx)),
                                        )
                                        .child(glyph(if tv::kind(&t.name) == tv::Kind::Command {
                                            "\u{203a}_"
                                        } else {
                                            "\u{2022}"
                                        }))
                                        .child(line(call_line(t)))
                                        .when(failed, |d| {
                                            d.child(
                                                div()
                                                    .flex_none()
                                                    .text_color(theme::error())
                                                    .child("failed"),
                                            )
                                        })
                                        .when(t.result.is_none(), |d| {
                                            d.child(
                                                div()
                                                    .flex_none()
                                                    .text_color(theme::live())
                                                    .child("running"),
                                            )
                                        })
                                        .child(chevron(call_open)),
                                )
                                .when(call_open, |d| {
                                    d.child(text_block(&call_input(t), theme::body())).children(
                                        call_output(t).map(|(out, error)| {
                                            text_block(
                                                &tv::clip_chars(out, OPEN_CHARS),
                                                if error {
                                                    theme::error()
                                                } else {
                                                    theme::muted()
                                                },
                                            )
                                        }),
                                    )
                                })
                                .into_any_element(),
                        );
                    }
                }
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        row(format!("work-{i}").into())
                            .debug_selector(move || format!("work-{i}"))
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&k, cx)))
                            .child(glyph(if changes { "\u{270e}" } else { "\u{203a}_" }))
                            .child(line(work.summary()))
                            .when(errors > 0, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .text_color(theme::error())
                                        .child(format!("{errors} failed")),
                                )
                            })
                            .child(chevron(open)),
                    )
                    .children(calls)
                    .into_any_element()
            }
            Item::Delegated(t) => div()
                .w_full()
                .child(
                    row(format!("delegated-{i}").into())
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
            Item::Subagent(sub) => {
                let state = tv::sub_state(&sub, live);
                let dot = match state {
                    SubState::Working => theme::link(),
                    SubState::Done => theme::live(),
                    SubState::Failed => theme::error(),
                    SubState::Unfinished => theme::dim(),
                };
                let call = sub.call.clone();
                let model = [sub.kind.clone(), sub.model.clone()]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · ");
                let elapsed = tv::sub_elapsed(&sub, Self::now());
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
                            .on_click(cx.listener(move |this, _, _, cx| this.open_child(&call, cx)))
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
                                    .text_color(theme::ask())
                                    .child(select::label(format!("Partial: {why}")))
                            })),
                    )
                    .into_any_element()
            }
            Item::Action(a) => div()
                .w_full()
                .child(
                    row(format!("action-{i}").into())
                        .debug_selector(move || format!("action-{i}"))
                        .child(glyph("\u{25c6}"))
                        .child(line(tv::action_line(&a))),
                )
                .into_any_element(),
            Item::Separator(at, what) => {
                let colour = match &what {
                    Separator::TurnEnded(x100_core::transcript::TurnEnd::Failed { .. }) => {
                        theme::error()
                    }
                    _ => theme::dim(),
                };
                separator(what.words(at.turn), colour)
            }
            Item::Pack(_, chars) => separator(
                format!("Started from a start pack of {chars} characters"),
                theme::dim(),
            ),
        };
        div().w_full().px(px(10.)).child(body).into_any_element()
    }

    fn thread_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.loaded.is_none() {
            return div()
                .p(px(14.))
                .text_size(px(theme::SMALL))
                .text_color(theme::dim())
                .child("No driver has worked for this agent yet.")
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
            // A thread that cannot be followed says so, and is opened again.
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
                    .child(list(self.list.clone(), cx.processor(Self::item)).size_full()),
            )
            // Scrolled up, the way back to the newest.
            .when(behind, |d| {
                d.child(
                    div().absolute().bottom(px(12.)).right(px(16.)).child(
                        widgets::round_button("latest-output", "\u{2193}")
                            .debug_selector(|| "latest-output".into())
                            .bg(theme::raised())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.list.set_follow_mode(FollowMode::Tail);
                                cx.notify();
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

/// A thin line with words in the middle: a turn, a driver, a start pack.
fn separator(text: String, colour: gpui::Rgba) -> AnyElement {
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(6.))
        .py(px(8.))
        .text_size(px(theme::TINY))
        .text_color(colour)
        .child(div().flex_1().h(px(1.)).bg(theme::line()))
        .child(div().flex_none().child(select::label(text)))
        .child(div().flex_1().h(px(1.)).bg(theme::line()))
        .into_any_element()
}

/// A call's input or output, or a thought, as a block of its own.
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
        self.rebuild();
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
            .children(self.title(cx))
            .child(self.bar(cx))
            .children(self.earlier(cx))
            .children(self.crumbs(cx))
            .child(body)
            .children(if self.raw_on { None } else { self.foot_row(cx) })
    }
}
