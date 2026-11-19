//! Settings, Review before merge (R7): which merges wait for the builder's review, and the check
//! command that must pass before a merge, with its directory, time limit, network and which
//! merges it gates.
//! Only the builder sets either. The choice of merges shows what "Ask me about" gives while the
//! builder has not chosen.

use gpui::{Context, Entity, FontWeight, Subscription, Window, div, prelude::*, px};
use x100_client::{Change, words};
use x100_core::fold::ProjectPart;
use x100_core::id::ProjectId;
use x100_core::project::SettingChange;
use x100_core::review::{CheckCommand, CheckGates, DEFAULT_CHECK_LIMIT, MergeReview, Review};

use crate::input::{InputEvent, TextInput};
use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::{glass, theme, widgets};

/// The choices of which merges wait, as the switch shows them.
const CHOICES: [(Option<MergeReview>, &str, &str); 4] = [
    (None, "review-follows", "As Ask me about says"),
    (Some(MergeReview::None), "review-none", "None"),
    (Some(MergeReview::Main), "review-main", "Into main"),
    (Some(MergeReview::All), "review-all", "Every merge"),
];

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReviewModel {
    pub review: Review,
    /// What waits now, the builder's choice or the one "Ask me about" gives.
    pub in_force: Option<MergeReview>,
}

pub struct ReviewPart {
    session: Entity<Session>,
    project: ProjectId,
    model: ReviewModel,
    command: Entity<TextInput>,
    dir: Entity<TextInput>,
    limit: Entity<TextInput>,
    network: bool,
    gates: CheckGates,
    outcome: Option<Outcome>,
    _subscriptions: Vec<Subscription>,
}

impl ReviewPart {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let command = cx.new(|cx| TextInput::new("cargo test --workspace", false, cx));
        let dir = cx.new(|cx| TextInput::new("The project's root", false, cx));
        let limit = cx.new(|cx| TextInput::new("30m", false, cx));
        let mut subscriptions = vec![cx.subscribe(&session, |this, _, event, cx| {
            let ours = match event {
                SessionEvent::Changed(Change::Project { project, changes }) => {
                    *project == this.project && changes.parts.contains(&ProjectPart::Settings)
                }
                SessionEvent::Changed(Change::Reset) => true,
                _ => false,
            };
            if ours {
                this.refresh(cx);
            }
        })];
        for field in [&command, &dir, &limit] {
            subscriptions.push(cx.subscribe(field, |this, _, InputEvent::Submit, cx| this.set(cx)));
        }
        let mut part = Self {
            session,
            project,
            model: ReviewModel::default(),
            command,
            dir,
            limit,
            network: false,
            gates: CheckGates::default(),
            outcome: None,
            _subscriptions: subscriptions,
        };
        part.refresh(cx);
        part.fill(cx);
        part
    }

    pub fn shown(&self) -> &ReviewModel {
        &self.model
    }

    pub fn outcome(&self) -> Option<&Outcome> {
        self.outcome.as_ref()
    }

    pub fn command_input(&self) -> &Entity<TextInput> {
        &self.command
    }

    fn client(&self, cx: &Context<Self>) -> x100_client::Client {
        self.session.read(cx).client().clone()
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let project = self.project;
        let now = self
            .client(cx)
            .with_state(|s| {
                let p = s.projects.get(&project)?.project()?;
                Some(ReviewModel {
                    review: p.settings.review.clone(),
                    in_force: Some(p.settings.merge_review()),
                })
            })
            .unwrap_or_default();
        if now == self.model {
            return;
        }
        let changed = now.review.check != self.model.review.check;
        self.model = now;
        if changed {
            self.fill(cx);
        }
        cx.notify();
    }

    /// The fields hold the check in force, or a new one's defaults.
    fn fill(&mut self, cx: &mut Context<Self>) {
        let check = self.model.review.check.clone();
        self.network = check.as_ref().is_some_and(|c| c.network);
        self.gates = check.as_ref().map(|c| c.gates).unwrap_or_default();
        let (command, dir, limit) = match check {
            Some(c) => (
                c.command,
                c.dir.display().to_string(),
                words::duration(c.limit),
            ),
            None => (
                String::new(),
                String::new(),
                words::duration(DEFAULT_CHECK_LIMIT),
            ),
        };
        self.command.update(cx, |f, cx| f.set_text(command, cx));
        self.dir.update(cx, |f, cx| f.set_text(dir, cx));
        self.limit.update(cx, |f, cx| f.set_text(limit, cx));
    }

    pub fn choose(&mut self, review: Option<MergeReview>, cx: &mut Context<Self>) {
        self.send(SettingChange::MergeReview(review), cx);
    }

    pub fn set_network(&mut self, on: bool, cx: &mut Context<Self>) {
        self.network = on;
        cx.notify();
    }

    pub fn set_gates(&mut self, gates: CheckGates, cx: &mut Context<Self>) {
        self.gates = gates;
        cx.notify();
    }

    /// Sends the check command the fields hold. A time limit the app cannot read is said beside
    /// the buttons without asking the daemon, which says what else is wrong.
    pub fn set(&mut self, cx: &mut Context<Self>) {
        let text = self.limit.read(cx).text().trim().to_owned();
        let Some(limit) = words::parse_duration(&text) else {
            self.outcome = Some(Outcome::Failed(format!(
                "\u{201c}{text}\u{201d} is not a time limit: write it as 30m or 90s"
            )));
            cx.notify();
            return;
        };
        let check = CheckCommand {
            command: self.command.read(cx).text().trim().to_owned(),
            dir: self.dir.read(cx).text().trim().into(),
            limit,
            network: self.network,
            gates: self.gates,
        };
        self.send(SettingChange::Check(Some(check)), cx);
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.send(SettingChange::Check(None), cx);
    }

    fn send(&mut self, change: SettingChange, cx: &mut Context<Self>) {
        let (client, project) = (self.client(cx), self.project);
        self.outcome = Some(Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move { client.change_setting(project, change).await },
            |this, result, cx| {
                this.outcome = result.err();
                cx.notify();
            },
        );
    }
}

impl Render for ReviewPart {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let m = &self.model;
        let chosen = CHOICES
            .iter()
            .position(|(r, ..)| *r == m.review.merges)
            .unwrap_or(0);
        let choices = CHOICES.iter().enumerate().map(|(i, (review, key, label))| {
            let (review, key) = (*review, *key);
            widgets::segment(key, *label, i == chosen)
                .debug_selector(move || key.into())
                .on_click(cx.listener(move |this, _, _, cx| this.choose(review, cx)))
                .into_any_element()
        });
        let waits = format!(
            "Now: {}.",
            match m.in_force {
                Some(MergeReview::None) | None =>
                    "no merge waits for you; each lands once its check passes",
                Some(MergeReview::Main) =>
                    "the chief's report into main waits for your review; merges between agents' branches go through",
                Some(MergeReview::All) =>
                    "every merge waits for your review: a worker's into its lead's branch, a lead's into the chief's, and the chief's into main",
            }
        );
        let set = m.review.check.is_some();
        let now = match &m.review.check {
            Some(c) => format!(
                "Now \u{201c}{}\u{201d} before {}, stopped after {}, {}.",
                c.command,
                match c.gates {
                    CheckGates::Every => "every merge",
                    CheckGates::Main => "the merge into main",
                },
                words::duration(c.limit),
                if c.network {
                    "with this machine's network"
                } else {
                    "with no network"
                }
            ),
            None => "None: merges land without a check.".to_owned(),
        };
        let field = |selector: &'static str, w: f32, input: &Entity<TextInput>| {
            div()
                .debug_selector(move || selector.into())
                .w(px(w))
                .px(px(10.))
                .py(px(5.))
                .rounded_full()
                .border_1()
                .border_color(theme::line())
                .child(input.clone())
        };
        let network = self.network;
        let gates = self.gates;
        let gate_choices = [
            (CheckGates::Every, "check-every", "Every merge"),
            (CheckGates::Main, "check-main", "Into main only"),
        ]
        .into_iter()
        .map(|(g, key, label)| {
            widgets::segment(key, label, g == gates)
                .debug_selector(move || key.into())
                .on_click(cx.listener(move |this, _, _, cx| this.set_gates(g, cx)))
                .into_any_element()
        });
        div()
            .flex()
            .flex_col()
            .pt(px(14.))
            .child(
                div()
                    .text_size(px(theme::SMALL))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Review before merge"),
            )
            .child(widgets::row(
                "Merges that wait for you",
                Some("Only you set this. Until you choose, Ask me about decides".into()),
                widgets::segments("review-switch", Some(chosen), choices),
            ))
            .child(
                div()
                    .debug_selector(|| "review-now".into())
                    .pb(px(6.))
                    .text_size(px(theme::SMALL))
                    .text_color(theme::muted())
                    .child(waits),
            )
            .child(
                div()
                    .pt(px(6.))
                    .text_size(px(theme::SMALL))
                    .text_color(theme::text())
                    .child("Check command"),
            )
            .child(
                div()
                    .debug_selector(|| "check-now".into())
                    .pt(px(4.))
                    .text_size(px(theme::SMALL))
                    .text_color(theme::muted())
                    .child(now),
            )
            .child(widgets::row(
                "Command",
                Some("Run by /bin/sh -c on the files a merge would make; exit 0 passes".into()),
                field("check-command", 360., &self.command),
            ))
            .child(widgets::row(
                "Directory",
                Some("Relative to the project's root; empty for the root".into()),
                field("check-dir", 190., &self.dir),
            ))
            .child(widgets::row(
                "Time limit",
                Some("Such as 30m; past it the check is stopped and you are told".into()),
                field("check-limit", 190., &self.limit),
            ))
            .child(widgets::row(
                "Checks before",
                Some("Into main only unless you choose every merge, which runs it for each worker's merge".into()),
                widgets::segments(
                    "check-gates-switch",
                    Some(usize::from(gates == CheckGates::Main)),
                    gate_choices,
                ),
            ))
            .child(widgets::row(
                "Network",
                Some("On, the check shares this machine's network, to install what it needs".into()),
                widgets::segments(
                    "check-network-switch",
                    network.then_some(0),
                    [widgets::segment("check-network", if network { "On" } else { "Off" }, network)
                        .debug_selector(|| "check-network".into())
                        .on_click(cx.listener(move |this, _, _, cx| this.set_network(!network, cx)))
                        .into_any_element()],
                ),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(10.))
                    .py(px(12.))
                    .children(self.outcome.as_ref().map(notice::line))
                    .when(set, |d| {
                        d.child(
                            widgets::button("check-clear", "Clear")
                                .debug_selector(|| "check-clear".into())
                                .on_click(cx.listener(|this, _, _, cx| this.clear(cx))),
                        )
                    })
                    .child(
                        glass::primary("check-set", if set { "Change" } else { "Set" })
                            .selector("check-set")
                            .on_click(cx.listener(|this, _, _, cx| this.set(cx))),
                    ),
            )
            .child(
                div()
                    .pb(px(6.))
                    .text_size(px(theme::TINY))
                    .text_color(theme::dim())
                    .child("A check that fails sends the work back to its assignee with the end of its output. One that runs past its limit or cannot start waits for you in the list of what needs you. It runs in a sandbox of its own, with no credentials."),
            )
            .child(div().border_b_1().border_color(theme::line()))
    }
}
