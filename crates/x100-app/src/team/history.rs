//! The Team tab's History: every change to the team, newest first, with when it was made, by
//! whom, in which round, what it did and the signals behind it, and Revert where the team has not
//! moved on from it. A revert says beside itself what the daemon answered.

use std::collections::HashMap;

use gpui::{Context, Entity, FontWeight, Subscription, Window, div, prelude::*, px};
use x100_client::Change;
use x100_client::history::{self, HistoryLine};
use x100_core::event::Seq;
use x100_core::fold::ProjectPart;
use x100_core::id::ProjectId;

use crate::glass;
use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::theme;

pub struct TeamHistory {
    session: Entity<Session>,
    project: ProjectId,
    lines: Vec<HistoryLine>,
    /// What came back from each Revert, until the history shows it.
    said: HashMap<Seq, Outcome>,
    _subscription: Subscription,
}

impl TeamHistory {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            let ours = match event {
                SessionEvent::Changed(Change::Project { project, changes }) => {
                    *project == this.project && changes.parts.contains(&ProjectPart::Team)
                }
                SessionEvent::Changed(Change::Reset) => true,
                _ => false,
            };
            if ours {
                this.refresh(cx);
            }
        });
        let mut view = Self {
            session,
            project,
            lines: Vec::new(),
            said: HashMap::new(),
            _subscription: subscription,
        };
        view.refresh(cx);
        view
    }

    /// The history as the tab shows it, newest first.
    pub fn lines(&self) -> &[HistoryLine] {
        &self.lines
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let lines = self
            .session
            .read(cx)
            .project(self.project, |p, _| history::lines(p))
            .unwrap_or_default();
        if lines != self.lines {
            self.lines = lines;
            cx.notify();
        }
    }

    pub fn revert(&mut self, change: Seq, cx: &mut Context<Self>) {
        let client = self.session.read(cx).client().clone();
        let project = self.project;
        self.said.insert(change, Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move { client.revert_team_change(project, change).await },
            move |this, result, cx| {
                match result {
                    // The revert shows as a change of its own once the daemon has it.
                    Ok(()) => this.said.remove(&change),
                    Err(o) => this.said.insert(change, o),
                };
                cx.notify();
            },
        );
    }

    fn entry(&self, line: &HistoryLine, cx: &mut Context<Self>) -> impl IntoElement {
        let seq = line.seq;
        let mut head = format!("{} \u{b7} {}", line.when, line.by);
        if let Some(round) = line.round {
            head.push_str(&format!(" \u{b7} round {round}"));
        }
        let small = |text: String| {
            div()
                .text_size(px(theme::SMALL))
                .text_color(theme::muted())
                .child(text)
        };
        let control = match &line.revert {
            Ok(()) => glass::primary(("revert", seq.0), "Revert")
                .selector(format!("revert-{}", seq.0))
                .on_click(cx.listener(move |this, _, _, cx| this.revert(seq, cx)))
                .into_any_element(),
            Err(why) => div()
                .max_w(px(260.))
                .text_size(px(theme::TINY))
                .text_color(theme::dim())
                .child(why.clone())
                .into_any_element(),
        };
        div()
            .debug_selector(move || format!("team-change-{}", seq.0))
            .w_full()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(16.))
            .py(px(12.))
            .border_b_1()
            .border_color(theme::line())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(theme::TINY))
                            .text_color(theme::dim())
                            .child(head),
                    )
                    .child(
                        div()
                            .text_size(px(theme::TEXT))
                            .font_weight(FontWeight::MEDIUM)
                            .child(capital(&line.what)),
                    )
                    .when(!line.why.is_empty(), |d| {
                        d.child(small(format!("Why: {}", line.why)))
                    })
                    .children(line.signals.iter().map(|s| small(format!("Signal {s}")))),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(6.))
                    .child(control)
                    .children(self.said.get(&seq).map(notice::line)),
            )
    }
}

fn capital(s: &str) -> String {
    let mut chars = s.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

impl Render for TeamHistory {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lines = self.lines.clone();
        div()
            .id("team-history")
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .px(px(16.))
            .py(px(14.))
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .max_w(px(720.))
                    .flex()
                    .flex_col()
                    .child(small_intro())
                    .children(lines.iter().map(|l| self.entry(l, cx).into_any_element()))
                    .when(lines.is_empty(), |d| {
                        d.child(
                            div()
                                .py(px(24.))
                                .text_size(px(theme::TEXT))
                                .text_color(theme::dim())
                                .child("The chief has not formed a team yet."),
                        )
                    }),
            )
    }
}

fn small_intro() -> impl IntoElement {
    div()
        .pb(px(8.))
        .text_size(px(theme::SMALL))
        .text_color(theme::muted())
        .child(
            "Every change to the team, newest first. A revert puts the team back as the change \
             found it, and shows here as a change of its own.",
        )
}
