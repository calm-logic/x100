//! Settings, Reflection: automatic reflection triggers and schedule,
//! whether the chief reshapes the team itself, and Reflect now.

use gpui::{Context, Entity, SharedString, Subscription, Window, div, prelude::*, px};
use x100_client::Change;
use x100_core::fold::ProjectPart;
use x100_core::id::{ProjectId, TaskId};
use x100_core::project::SettingChange;
use x100_core::signal::{AutoTrigger, ReflectEvery, ReflectionSettings};

use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::settings::ui;
use crate::theme;

/// What Reflect now answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reflected {
    Said(Outcome),
    /// The daemon opened this task for the CEO.
    Opened(TaskId),
}

pub struct ReflectionPart {
    session: Entity<Session>,
    project: ProjectId,
    /// When the chief reflects by itself, `None` until the client holds the project.
    triggers: Option<ReflectionSettings>,
    /// What came back from changing one of them.
    triggers_said: Option<Outcome>,
    reflected: Option<Reflected>,
    schedule_open: bool,
    _subscription: Subscription,
}

impl ReflectionPart {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            let ours = match event {
                SessionEvent::Changed(Change::Project { project, changes }) => {
                    *project == this.project
                        && (changes.parts.contains(&ProjectPart::Settings)
                            || changes.parts.contains(&ProjectPart::Tasks))
                }
                SessionEvent::Changed(Change::Reset) => true,
                _ => false,
            };
            if ours {
                this.refresh(cx);
            }
        });
        let mut part = Self {
            session,
            project,
            triggers: None,
            triggers_said: None,
            reflected: None,
            schedule_open: false,
            _subscription: subscription,
        };
        part.refresh(cx);
        part
    }

    /// When the chief reflects by itself, as the tab shows it.
    pub fn triggers(&self) -> Option<ReflectionSettings> {
        self.triggers
    }

    /// What came back beside Reflect now.
    pub fn reflected(&self) -> Option<&Reflected> {
        self.reflected.as_ref()
    }

    fn client(&self, cx: &Context<Self>) -> x100_client::Client {
        self.session.read(cx).client().clone()
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let now = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                p.project().map(|p| p.settings.reflection)
            })
            .flatten();
        self.triggers = now;
        cx.notify();
    }

    /// Changes when the chief reflects by itself.
    pub fn change_trigger(&mut self, change: SettingChange, cx: &mut Context<Self>) {
        self.schedule_open = false;
        let (client, project) = (self.client(cx), self.project);
        self.triggers_said = Some(Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move { client.change_setting(project, change).await },
            |this, result, cx| {
                this.triggers_said = result.err();
                cx.notify();
            },
        );
    }

    pub fn reflect(&mut self, cx: &mut Context<Self>) {
        let (client, project) = (self.client(cx), self.project);
        self.reflected = Some(Reflected::Said(Outcome::Working));
        cx.notify();
        notice::run(
            cx,
            async move { client.reflect(project).await },
            |this, result, cx| {
                this.reflected = Some(result.map_or_else(Reflected::Said, Reflected::Opened));
                cx.notify();
            },
        );
    }

    /// The line beside Reflect now once a task was opened, with its title once the client holds
    /// it.
    pub fn opened_line(&self, task: TaskId, cx: &gpui::App) -> String {
        let title = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                p.task(task).map(|t| t.task.title.clone())
            })
            .flatten();
        match title {
            Some(title) => format!("Opened \u{201c}{title}\u{201d} for the project lead."),
            None => "Opened a reflection task for the project lead.".into(),
        }
    }
}

fn every_label(every: ReflectEvery) -> &'static str {
    match every {
        ReflectEvery::Off => "Off",
        ReflectEvery::SixHours => "Every 6 hours",
        ReflectEvery::Daily => "Daily",
    }
}

impl Render for ReflectionPart {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.triggers.unwrap_or_default();
        let reflected = match &self.reflected {
            Some(Reflected::Said(o)) => Some(notice::line(o)),
            Some(Reflected::Opened(task)) => Some(
                div()
                    .text_size(px(theme::TINY))
                    .text_color(theme::muted())
                    .child(self.opened_line(*task, cx)),
            ),
            None => None,
        };

        let trigger_toggle = |when: AutoTrigger, key: &'static str, cx: &mut Context<Self>| {
            let on = settings.on(when);
            ui::toggle(key, on, false)
                .debug_selector(move || key.to_owned())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_trigger(SettingChange::Reflect { when, on: !on }, cx)
                }))
        };

        let schedule_dropdown = ui::dropdown(
            "reflect-every-trigger",
            "reflect-every".into(),
            every_label(settings.every),
            135.,
            self.schedule_open,
            cx.listener(|this, _, _, cx| {
                this.schedule_open = true;
                cx.notify();
            }),
            cx.listener(|this, _, _, cx| {
                this.schedule_open = false;
                cx.notify();
            }),
            ReflectEvery::ALL
                .into_iter()
                .enumerate()
                .map(|(i, every)| {
                    ui::dropdown_option(
                        ("reflect-every", i),
                        format!("reflect-every-{i}"),
                        every_label(every),
                        settings.every == every,
                        cx.listener(move |this, _, _, cx| {
                            this.change_trigger(SettingChange::ReflectEvery(every), cx)
                        }),
                    )
                })
                .collect(),
        );

        let reshape = settings.reshape_team;
        let rows = vec![
            ui::row(
                "help-reflect-round-end",
                "At the end of each round",
                Some(SharedString::from(
                    "Once the objective's score for the round is in.",
                )),
                trigger_toggle(AutoTrigger::RoundEnd, "reflect-round-end", cx),
            )
            .into_any_element(),
            ui::row(
                "help-reflect-stalled",
                "When the score stalls",
                Some(SharedString::from(
                    "The best score has not improved over two scored rounds.",
                )),
                trigger_toggle(AutoTrigger::Stalled, "reflect-stalled", cx),
            )
            .into_any_element(),
            ui::row(
                "help-reflect-accepted",
                "After your task is accepted",
                Some(SharedString::from(
                    "When the project lead's report on your request is merged.",
                )),
                trigger_toggle(AutoTrigger::Accepted, "reflect-accepted", cx),
            )
            .into_any_element(),
            ui::row(
                "help-reflect-schedule",
                "On a schedule",
                Some(SharedString::from(
                    "How often the project lead reflects on a recurring schedule.",
                )),
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(6.))
                    .children(self.triggers_said.as_ref().map(notice::line))
                    .child(schedule_dropdown),
            )
            .into_any_element(),
            ui::row(
                "help-reshape-team",
                "Project lead reshapes the team",
                Some(SharedString::from(
                    "When on, a reflection's team change is applied immediately; Team > History \
                     can revert it.",
                )),
                ui::toggle("reshape-team", reshape, false)
                    .debug_selector(|| "reshape-team".to_owned())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change_trigger(SettingChange::ReshapeTeam(!reshape), cx)
                    })),
            )
            .into_any_element(),
            ui::row(
                "help-reflect-now",
                "Reflect now",
                Some(SharedString::from(
                    "The project lead looks back on the work since it last reflected.",
                )),
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(6.))
                    .children(reflected)
                    .child(
                        ui::primary_button("reflect-now", "Reflect now")
                            .debug_selector(|| "reflect-now".into())
                            .on_click(cx.listener(|this, _, _, cx| this.reflect(cx))),
                    ),
            )
            .into_any_element(),
        ];

        div()
            .flex()
            .flex_col()
            .child(
                ui::section_heading(
                    "reflection",
                    "Reflection",
                    Some(SharedString::from(
                        "The project lead reflects by itself at enabled moments when something was \
                         signalled since it last reflected: work sent back or failed, a denied \
                         action, your corrections, or a score that fell or stalled.",
                    )),
                    None,
                )
                .debug_selector(|| "reflect-triggers-meaning".to_owned()),
            )
            .child(ui::card(rows))
    }
}
