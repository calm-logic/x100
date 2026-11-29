//! Settings, Objective: the command the daemon runs at the end of each round and reads a score
//! from, where it runs (via a folder picker), which way is better, the eval's time limit, a
//! round's budget and time, and whether the eval's sandbox has the network. Changes save in real
//! time once the required fields are filled.

use std::path::PathBuf;

use gpui::{
    AnyElement, Context, Entity, SharedString, Subscription, Task, Window, div, prelude::*,
};
use x100_client::Change;
use x100_client::objective::{self, Form};
use x100_core::fold::{ObjectiveRecord, ProjectPart};
use x100_core::id::ProjectId;
use x100_core::objective::Direction;

use crate::input::{InputEvent, TextInput};
use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::settings::ui;
use crate::theme;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ObjectiveModel {
    /// The chief has set the project up, so it has a main branch to score.
    pub set_up: bool,
    pub code_dir: Option<PathBuf>,
    pub record: Option<ObjectiveRecord>,
}

/// The text fields, in the order they are shown. Directory is a folder picker, not a text box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Command,
    EvalLimit,
    RoundBudget,
    RoundTime,
}

const FIELDS: [Field; 4] = [
    Field::Command,
    Field::EvalLimit,
    Field::RoundBudget,
    Field::RoundTime,
];

impl Field {
    fn selector(self) -> &'static str {
        match self {
            Field::Command => "objective-command",
            Field::EvalLimit => "objective-eval",
            Field::RoundBudget => "objective-budget",
            Field::RoundTime => "objective-time",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Field::Command => "Command",
            Field::EvalLimit => "Eval time limit",
            Field::RoundBudget => "Round budget",
            Field::RoundTime => "Round time limit",
        }
    }

    fn detail(self) -> &'static str {
        match self {
            Field::Command => "Run by /bin/sh -c; its last line is the score.",
            Field::EvalLimit => "Such as 10m or 90s.",
            Field::RoundBudget => "In dollars, inside the project's budget.",
            Field::RoundTime => "Such as 2h; leave empty for no limit.",
        }
    }

    fn placeholder(self) -> &'static str {
        match self {
            Field::Command => "./score.sh",
            Field::EvalLimit => "10m",
            Field::RoundBudget => "5",
            Field::RoundTime => "No limit",
        }
    }

    fn width(self) -> f32 {
        match self {
            Field::Command => 260.,
            _ => 110.,
        }
    }

    fn of(self, form: &mut Form) -> &mut String {
        match self {
            Field::Command => &mut form.command,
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
    dir: String,
    direction: Direction,
    network: bool,
    menu_open: bool,
    debounce: Option<Task<()>>,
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
                let sub = cx.subscribe(&field, |this, _, event, cx| match event {
                    InputEvent::Changed => this.schedule_save(cx),
                    InputEvent::Submit => this.save(true, cx),
                    InputEvent::Blur => this.save(false, cx),
                });
                (field, sub)
            })
            .collect();
        let mut part = Self {
            session,
            project,
            model: ObjectiveModel::default(),
            fields,
            dir: String::new(),
            direction: Direction::Higher,
            network: false,
            menu_open: false,
            debounce: None,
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
                code_dir: p.code_dir.clone(),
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
        self.dir = std::mem::take(&mut form.dir);
        self.direction = form.direction;
        self.network = form.network;
        for (f, (field, _)) in FIELDS.iter().zip(&self.fields) {
            let text = std::mem::take(f.of(&mut form));
            field.update(cx, |field, cx| field.set_text(text, cx));
        }
    }

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        self.debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ui::AUTOSAVE_DEBOUNCE).await;
            let _ = this.update(cx, |this, cx| this.save(false, cx));
        }));
    }

    pub fn set_direction(&mut self, direction: Direction, cx: &mut Context<Self>) {
        self.menu_open = false;
        self.direction = direction;
        self.save(false, cx);
    }

    /// Whether the eval's sandbox is given the network.
    pub fn network(&self) -> bool {
        self.network
    }

    pub fn set_network(&mut self, on: bool, cx: &mut Context<Self>) {
        self.network = on;
        self.save(false, cx);
    }

    pub fn pick_dir(&mut self, cx: &mut Context<Self>) {
        let chosen = crate::platform::choose_folder(cx, "Choose objective directory");
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update(cx, |part, cx| match chosen {
                Ok(Some(path)) => {
                    let rel = match &part.model.code_dir {
                        Some(root) => crate::platform::relative_to(root, &path),
                        None => Ok(path),
                    };
                    match rel {
                        Ok(rel) => {
                            part.dir = rel.display().to_string();
                            part.save(false, cx);
                        }
                        Err(why) => {
                            part.outcome = Some(Outcome::Failed(why));
                            cx.notify();
                        }
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    part.outcome = Some(Outcome::Failed(format!(
                        "Could not open folder picker: {e}"
                    )));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn clear_dir(&mut self, cx: &mut Context<Self>) {
        self.dir.clear();
        self.save(false, cx);
    }

    /// Sends what the fields hold.
    pub fn set(&mut self, cx: &mut Context<Self>) {
        self.save(true, cx);
    }

    fn save(&mut self, explicit: bool, cx: &mut Context<Self>) {
        self.debounce = None;
        let mut form = Form {
            dir: self.dir.clone(),
            direction: self.direction,
            network: self.network,
            ..Form::default()
        };
        for (f, (field, _)) in FIELDS.iter().zip(&self.fields) {
            *f.of(&mut form) = field.read(cx).text().to_owned();
        }
        // When configuring a brand-new objective, wait until both required fields are entered
        // before validating on blur or debounce.
        if !explicit
            && self.model.record.is_none()
            && (form.command.trim().is_empty() || form.round_budget.trim().is_empty())
        {
            self.outcome = None;
            cx.notify();
            return;
        }
        let objective = match form.read() {
            Ok(o) => o,
            Err(why) => {
                self.outcome = Some(Outcome::Failed(why));
                cx.notify();
                return;
            }
        };
        if self.model.record.as_ref().map(|r| &r.objective) == Some(&objective) {
            self.outcome = None;
            cx.notify();
            return;
        }
        self.send(Some(objective), cx);
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.debounce = None;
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
                "Active: \u{201c}{}\u{201d}, {}.",
                r.objective.command,
                objective::limits(&r.objective).to_lowercase()
            ),
            None if m.set_up => {
                "None set. Configure an objective so the daemon scores main at the end of each \
                 round and the team can climb a number."
                    .into()
            }
            None => "None set. Available once the chief has set the project up.".into(),
        };

        let dir_value = (!self.dir.is_empty()).then(|| self.dir.clone());
        let mut rows: Vec<AnyElement> = Vec::new();
        for (f, (field, _)) in FIELDS.iter().zip(&self.fields) {
            let selector = f.selector();
            rows.push(
                ui::row(
                    gpui::ElementId::Name(format!("help-{selector}").into()),
                    f.label(),
                    Some(SharedString::from(f.detail())),
                    ui::input_box(selector.into(), Some(f.width()), field.clone()),
                )
                .into_any_element(),
            );
            if *f == Field::Command {
                rows.push(
                    ui::row(
                        "help-objective-dir",
                        "Directory",
                        Some(SharedString::from(
                            "Subfolder inside the project's root; leave unset for the root.",
                        )),
                        ui::folder_picker(
                            "objective-dir-pick",
                            "objective-dir".into(),
                            dir_value.clone(),
                            "Project root",
                            180.,
                            cx.listener(|this, _, _, cx| this.pick_dir(cx)),
                            Some((
                                "objective-dir-clear".into(),
                                Box::new(cx.listener(|this, _, _, cx| this.clear_dir(cx))),
                            )),
                        ),
                    )
                    .into_any_element(),
                );
            }
        }

        let (direction, network) = (self.direction, self.network);
        let dir_label = match direction {
            Direction::Higher => "Higher is better",
            Direction::Lower => "Lower is better",
        };
        let direction_dropdown = ui::dropdown(
            "objective-direction-trigger",
            "objective-direction".into(),
            dir_label,
            150.,
            self.menu_open,
            cx.listener(|this, _, _, cx| {
                this.menu_open = true;
                cx.notify();
            }),
            cx.listener(|this, _, _, cx| {
                this.menu_open = false;
                cx.notify();
            }),
            [Direction::Higher, Direction::Lower]
                .into_iter()
                .map(|d| {
                    let (key, label) = match d {
                        Direction::Higher => ("objective-higher", "Higher is better"),
                        Direction::Lower => ("objective-lower", "Lower is better"),
                    };
                    ui::dropdown_option(
                        key,
                        key.to_owned(),
                        label,
                        d == direction,
                        cx.listener(move |this, _, _, cx| this.set_direction(d, cx)),
                    )
                })
                .collect(),
        );

        rows.push(
            ui::row(
                "help-objective-direction",
                "Direction",
                Some(SharedString::from(
                    "Whether a higher or lower score represents improvement.",
                )),
                direction_dropdown,
            )
            .into_any_element(),
        );
        rows.push(
            ui::row(
                "help-objective-network",
                objective::NETWORK,
                Some(SharedString::from(objective::NETWORK_DETAIL)),
                ui::toggle("objective-network", network, false)
                    .debug_selector(|| "objective-network".into())
                    .on_click(cx.listener(move |this, _, _, cx| this.set_network(!network, cx))),
            )
            .into_any_element(),
        );
        if let Some(r) = &m.record {
            rows.push(
                ui::row(
                    "help-objective-hidden",
                    "Hidden files",
                    Some(SharedString::from(objective::ABOUT)),
                    ui::value_text(r.hidden.display().to_string(), theme::muted()),
                )
                .debug_selector(|| "objective-hidden".into())
                .into_any_element(),
            );
        }
        if set || self.outcome.is_some() {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(crate::theme::px(6.))
                    .py(crate::theme::px(7.))
                    .children(self.outcome.as_ref().map(notice::line))
                    .when(set, |d| {
                        d.child(
                            ui::button("objective-clear", "Clear")
                                .debug_selector(|| "objective-clear".into())
                                .on_click(cx.listener(|this, _, _, cx| this.clear(cx))),
                        )
                    })
                    .into_any_element(),
            );
        }

        let section_tip = format!("{now} {}", objective::ABOUT);
        div()
            .flex()
            .flex_col()
            .child(
                ui::section_heading(
                    "objective",
                    "Objective",
                    Some(SharedString::from(section_tip)),
                    None,
                )
                .debug_selector(|| "objective-now".into()),
            )
            .child(ui::card(rows))
    }
}
