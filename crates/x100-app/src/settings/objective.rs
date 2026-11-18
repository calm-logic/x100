//! Settings, Objective: the command the daemon runs at the end of each round and reads a score
//! from, where it runs, which way is better, the eval's time limit, a round's budget and time, and
//! whether the eval's sandbox has the network. Set (or Change) sends it; Clear clears it. The
//! fields start from the objective in force, and what the daemon says back shows beside the
//! buttons.

use gpui::{Context, Entity, FontWeight, Subscription, Window, div, prelude::*, px};
use x100_client::Change;
use x100_client::objective::{self, Form};
use x100_core::fold::{ObjectiveRecord, ProjectPart};
use x100_core::id::ProjectId;
use x100_core::objective::Direction;

use crate::input::{InputEvent, TextInput};
use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::{glass, theme, widgets};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ObjectiveModel {
    /// The chief has set the project up, so it has a main branch to score.
    pub set_up: bool,
    pub record: Option<ObjectiveRecord>,
}

/// The text fields, in the order they are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Command,
    Dir,
    EvalLimit,
    RoundBudget,
    RoundTime,
}

const FIELDS: [Field; 5] = [
    Field::Command,
    Field::Dir,
    Field::EvalLimit,
    Field::RoundBudget,
    Field::RoundTime,
];

impl Field {
    fn selector(self) -> &'static str {
        match self {
            Field::Command => "objective-command",
            Field::Dir => "objective-dir",
            Field::EvalLimit => "objective-eval",
            Field::RoundBudget => "objective-budget",
            Field::RoundTime => "objective-time",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Field::Command => "Command",
            Field::Dir => "Directory",
            Field::EvalLimit => "Eval's time limit",
            Field::RoundBudget => "Round's budget",
            Field::RoundTime => "Round's time limit",
        }
    }

    fn detail(self) -> &'static str {
        match self {
            Field::Command => "Run by /bin/sh -c; its last line is the score",
            Field::Dir => "Relative to the project's root; empty for the root",
            Field::EvalLimit => "Such as 10m or 90s",
            Field::RoundBudget => "In dollars, inside the project's budget",
            Field::RoundTime => "Such as 2h; empty for no limit",
        }
    }

    fn placeholder(self) -> &'static str {
        match self {
            Field::Command => "./score.sh",
            Field::Dir => "The project's root",
            Field::EvalLimit => "10m",
            Field::RoundBudget => "5",
            Field::RoundTime => "No limit",
        }
    }

    fn of(self, form: &mut Form) -> &mut String {
        match self {
            Field::Command => &mut form.command,
            Field::Dir => &mut form.dir,
            Field::EvalLimit => &mut form.eval_limit,
            Field::RoundBudget => &mut form.round_budget,
            Field::RoundTime => &mut form.round_time,
        }
    }
}

pub struct ObjectivePart {
    session: Entity<Session>,
    project: ProjectId,
    model: ObjectiveModel,
    fields: Vec<(Entity<TextInput>, Subscription)>,
    direction: Direction,
    network: bool,
    outcome: Option<Outcome>,
    _subscription: Subscription,
}

impl ObjectivePart {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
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
        });
        let fields = FIELDS
            .iter()
            .map(|f| {
                let field = cx.new(|cx| TextInput::new(f.placeholder(), false, cx));
                let submit = cx.subscribe(&field, |this, _, InputEvent::Submit, cx| this.set(cx));
                (field, submit)
            })
            .collect();
        let mut part = Self {
            session,
            project,
            model: ObjectiveModel::default(),
            fields,
            direction: Direction::Higher,
            network: false,
            outcome: None,
            _subscription: subscription,
        };
        part.refresh(cx);
        part.fill(cx);
        part
    }

    pub fn shown(&self) -> &ObjectiveModel {
        &self.model
    }

    pub fn outcome(&self) -> Option<&Outcome> {
        self.outcome.as_ref()
    }

    fn client(&self, cx: &Context<Self>) -> x100_client::Client {
        self.session.read(cx).client().clone()
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let project = self.project;
        let now = self.client(cx).with_state(|s| {
            let p = s.projects.get(&project)?.project()?;
            Some(ObjectiveModel {
                set_up: p.is_set_up() && p.code_dir.is_some(),
                record: p.objective.clone(),
            })
        });
        let now = now.unwrap_or_default();
        if now == self.model {
            return;
        }
        let changed = now.record != self.model.record;
        self.model = now;
        if changed {
            self.fill(cx);
        }
        cx.notify();
    }

    /// The fields hold the objective in force, or a new one's defaults, when it changes.
    fn fill(&mut self, cx: &mut Context<Self>) {
        let mut form = self
            .model
            .record
            .as_ref()
            .map_or_else(Form::default, |r| Form::of(&r.objective));
        self.direction = form.direction;
        self.network = form.network;
        for (f, (field, _)) in FIELDS.iter().zip(&self.fields) {
            let text = std::mem::take(f.of(&mut form));
            field.update(cx, |field, cx| field.set_text(text, cx));
        }
    }

    pub fn set_direction(&mut self, direction: Direction, cx: &mut Context<Self>) {
        self.direction = direction;
        cx.notify();
    }

    /// Whether the objective Set or Change sends gives the eval's sandbox the network.
    pub fn network(&self) -> bool {
        self.network
    }

    pub fn set_network(&mut self, on: bool, cx: &mut Context<Self>) {
        self.network = on;
        cx.notify();
    }

    /// Sends what the fields hold. A field the app cannot read is said beside the buttons
    /// without asking the daemon.
    pub fn set(&mut self, cx: &mut Context<Self>) {
        let mut form = Form {
            direction: self.direction,
            network: self.network,
            ..Form::default()
        };
        for (f, (field, _)) in FIELDS.iter().zip(&self.fields) {
            *f.of(&mut form) = field.read(cx).text().to_owned();
        }
        let objective = match form.read() {
            Ok(o) => o,
            Err(why) => {
                self.outcome = Some(Outcome::Failed(why));
                cx.notify();
                return;
            }
        };
        self.send(Some(objective), cx);
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.send(None, cx);
    }

    fn send(&mut self, objective: Option<x100_core::objective::Objective>, cx: &mut Context<Self>) {
        let (client, project) = (self.client(cx), self.project);
        self.outcome = Some(Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move { client.set_objective(project, objective).await },
            |this, result, cx| {
                this.outcome = result.err();
                cx.notify();
            },
        );
    }
}

impl Render for ObjectivePart {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let m = &self.model;
        let set = m.record.is_some();
        let now = match &m.record {
            Some(r) => format!(
                "Now \u{201c}{}\u{201d}, {}.",
                r.objective.command,
                objective::limits(&r.objective).to_lowercase()
            ),
            None if m.set_up => "None. Set one, and the daemon scores main at the end of each \
                                 round so the team can climb a number."
                .into(),
            None => "None. An objective scores the project's main branch, so it can be set once \
                     the chief has set the project up."
                .into(),
        };
        let fields = FIELDS.iter().zip(&self.fields).map(|(f, (field, _))| {
            let selector = f.selector();
            widgets::row(
                f.label(),
                Some(f.detail().into()),
                div()
                    .debug_selector(move || selector.into())
                    .w(px(if *f == Field::Command { 360. } else { 190. }))
                    .px(px(10.))
                    .py(px(5.))
                    .rounded_full()
                    .border_1()
                    .border_color(theme::line())
                    .child(field.clone()),
            )
        });
        let (direction, network) = (self.direction, self.network);
        let directions = [Direction::Higher, Direction::Lower].map(|d| {
            let (key, label) = match d {
                Direction::Higher => ("objective-higher", "Higher is better"),
                Direction::Lower => ("objective-lower", "Lower is better"),
            };
            widgets::segment(key, label, d == direction)
                .debug_selector(move || key.into())
                .on_click(cx.listener(move |this, _, _, cx| this.set_direction(d, cx)))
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
                    .child("Objective"),
            )
            .child(
                div()
                    .debug_selector(|| "objective-now".into())
                    .pt(px(6.))
                    .text_size(px(theme::SMALL))
                    .text_color(theme::muted())
                    .child(now),
            )
            .children(fields)
            .child(widgets::row(
                "Direction",
                None,
                widgets::segments(
                    "objective-direction",
                    Some(usize::from(direction == Direction::Lower)),
                    directions,
                ),
            ))
            .child(widgets::row(
                objective::NETWORK,
                Some(objective::NETWORK_DETAIL.into()),
                widgets::segments(
                    "objective-network-switch",
                    network.then_some(0),
                    [widgets::segment(
                        "objective-network",
                        if network { "On" } else { "Off" },
                        network,
                    )
                    .debug_selector(|| "objective-network".into())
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
                            widgets::button("objective-clear", "Clear")
                                .debug_selector(|| "objective-clear".into())
                                .on_click(cx.listener(|this, _, _, cx| this.clear(cx))),
                        )
                    })
                    .child(
                        glass::primary("objective-set", if set { "Change" } else { "Set" })
                            .selector("objective-set")
                            .on_click(cx.listener(|this, _, _, cx| this.set(cx))),
                    ),
            )
            .child(
                div()
                    .debug_selector(|| "objective-hidden".into())
                    .text_size(px(theme::SMALL))
                    .text_color(theme::body())
                    .child(objective::hidden_line(m.record.as_ref().map(|r| &r.hidden))),
            )
            .child(
                div()
                    .pt(px(4.))
                    .pb(px(6.))
                    .text_size(px(theme::TINY))
                    .text_color(theme::dim())
                    .child(objective::ABOUT),
            )
            .child(div().border_b_1().border_color(theme::line()))
    }
}
