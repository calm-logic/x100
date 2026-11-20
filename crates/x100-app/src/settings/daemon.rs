//! Settings for every project: the daemon's own settings, reached from the foot of the sidebar
//! and shown in place of any project, so they are never mistaken for the open project's. Each
//! row says what the setting does, its value and its default; a value typed in its field is read
//! here and sent with `daemon.set_setting`, and what the row then shows is what the daemon holds.
//! A refusal, the app's or the daemon's, shows beside the field. Default puts it back. Running
//! without a sandbox asks before it turns on. The decision model, Homebox and GitHub need a key or
//! a sign-in and have parts of their own in a project's Settings tab, which this page links to.

use std::collections::HashMap;

use gpui::{
    AnyElement, Context, Entity, FontWeight, Subscription, WeakEntity, Window, div, prelude::*, px,
};
use x100_client::Change;
use x100_client::daemon_settings::{self, Field, Group, Kind, Row};
use x100_core::settings::DaemonSetting;
use x100_proto::SetDaemonSetting;

use crate::input::{InputEvent, TextInput};
use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::shell::Shell;
use crate::tabs::Tab;
use crate::{glass, theme, widgets};

pub struct DaemonSettingsView {
    session: Entity<Session>,
    shell: WeakEntity<Shell>,
    rows: Vec<Row>,
    fields: HashMap<Field, Entity<TextInput>>,
    outcomes: HashMap<Field, Outcome>,
    /// A switch unsafe to turn on, waiting for the builder to say so.
    asking: Option<Field>,
    _subscriptions: Vec<Subscription>,
}

impl DaemonSettingsView {
    pub fn new(session: Entity<Session>, shell: WeakEntity<Shell>, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = vec![cx.subscribe(&session, |this, _, event, cx| {
            if matches!(
                event,
                SessionEvent::Changed(Change::Daemon(_) | Change::Reset)
            ) {
                this.refresh(cx);
            }
        })];
        let rows = read(&session, cx);
        let mut fields = HashMap::new();
        for row in rows.iter().filter(|r| r.field.kind() != Kind::Switch) {
            let field = row.field;
            let typed = row.typed.clone();
            let input = cx.new(|cx| {
                let mut input = TextInput::new(field.kind().hint(), false, cx);
                input.set_text(typed, cx);
                input
            });
            subscriptions.push(
                cx.subscribe(&input, move |this, _, InputEvent::Submit, cx| {
                    this.set(field, cx)
                }),
            );
            fields.insert(field, input);
        }
        Self {
            session,
            shell,
            rows,
            fields,
            outcomes: HashMap::new(),
            asking: None,
            _subscriptions: subscriptions,
        }
    }

    /// Every setting as the page shows it, read from the daemon's state.
    pub fn shown(&self) -> &[Row] {
        &self.rows
    }

    pub fn outcome(&self, field: Field) -> Option<&Outcome> {
        self.outcomes.get(&field)
    }

    /// The field a setting's value is typed in; a switch has none.
    pub fn input(&self, field: Field) -> Option<&Entity<TextInput>> {
        self.fields.get(&field)
    }

    /// The switch that waits for the builder to say it may turn on, if one does.
    pub fn asking(&self) -> Option<Field> {
        self.asking
    }

    fn row(&self, field: Field) -> Option<&Row> {
        self.rows.iter().find(|r| r.field == field)
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let now = read(&self.session, cx);
        if now == self.rows {
            return;
        }
        let moved: Vec<Field> = now
            .iter()
            .zip(&self.rows)
            .filter(|(new, old)| new.typed != old.typed)
            .map(|(new, _)| new.field)
            .collect();
        self.rows = now;
        for field in moved {
            self.fill(field, cx);
        }
        cx.notify();
    }

    /// Puts the daemon's value for `field` in its field.
    fn fill(&self, field: Field, cx: &mut Context<Self>) {
        let (Some(input), Some(row)) = (self.fields.get(&field), self.row(field)) else {
            return;
        };
        let typed = row.typed.clone();
        input.update(cx, |f, cx| f.set_text(typed, cx));
    }

    /// Sends what `field`'s field holds. A value the app cannot read is refused beside it and
    /// nothing is sent.
    pub fn set(&mut self, field: Field, cx: &mut Context<Self>) {
        let Some(input) = self.fields.get(&field) else {
            return;
        };
        match field.parse(input.read(cx).text()) {
            Ok(setting) => self.send(field, setting, cx),
            Err(why) => {
                self.outcomes.insert(field, Outcome::Failed(why));
                cx.notify();
            }
        }
    }

    /// Puts `field` back to its default.
    pub fn reset(&mut self, field: Field, cx: &mut Context<Self>) {
        if let Some(setting) = field.reset() {
            self.send(field, setting, cx);
        }
    }

    /// Turns a switch on or off. One unsafe to turn on asks first.
    pub fn switch(&mut self, field: Field, on: bool, cx: &mut Context<Self>) {
        if on && field.ask_before_on().is_some() {
            self.asking = Some(field);
            cx.notify();
            return;
        }
        if let Some(setting) = field.switched(on) {
            self.send(field, setting, cx);
        }
    }

    /// The builder said yes to the switch that asked.
    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        let Some(field) = self.asking.take() else {
            return;
        };
        if let Some(setting) = field.switched(true) {
            self.send(field, setting, cx);
        }
    }

    pub fn keep_off(&mut self, cx: &mut Context<Self>) {
        self.asking = None;
        cx.notify();
    }

    fn send(&mut self, field: Field, setting: DaemonSetting, cx: &mut Context<Self>) {
        let client = self.session.read(cx).client().clone();
        self.outcomes.insert(field, Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move { client.request(SetDaemonSetting { setting }).await.map(drop) },
            move |this, result, cx| {
                match result {
                    // The field shows what the daemon holds now, not what was typed: its own
                    // events may arrive before or after this answer, and each refills it.
                    Ok(()) => {
                        this.outcomes.remove(&field);
                        this.refresh(cx);
                        this.fill(field, cx);
                    }
                    Err(outcome) => {
                        this.outcomes.insert(field, outcome);
                    }
                }
                cx.notify();
            },
        );
    }

    /// Opens a project's Settings tab, where the decision model and the integrations are: the
    /// selected project's, or the first.
    pub fn open_connections(&mut self, cx: &mut Context<Self>) {
        let Some(project) = connections_project(&self.session, cx) else {
            return;
        };
        self.session.update(cx, |s, cx| s.select(project, cx));
        if let Some(shell) = self.shell.upgrade() {
            shell.update(cx, |shell, cx| {
                shell.show(project, Some(Tab::Settings), None, cx)
            });
        }
    }

    fn control(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let field = row.field;
        let name = field.name();
        let outcome = self
            .outcomes
            .get(&field)
            .map(|o| div().max_w(px(280.)).child(notice::line(o)));
        let cluster = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .children(outcome);
        if field.kind() == Kind::Switch {
            let on = row.on == Some(true);
            let unsafe_on = on && field.ask_before_on().is_some();
            return cluster
                .child(widgets::segments(
                    gpui::ElementId::Name(format!("{name}-switch").into()),
                    on.then_some(0),
                    [widgets::segment(
                        gpui::ElementId::Name(format!("{name}-segment").into()),
                        match (on, unsafe_on) {
                            (true, true) => "On, unsafe",
                            (true, false) => "On",
                            (false, _) => "Off",
                        },
                        on,
                    )
                    .when(unsafe_on, |s| s.text_color(theme::error()))
                    .debug_selector(move || format!("daemon-{name}-switch"))
                    .on_click(cx.listener(move |this, _, _, cx| this.switch(field, !on, cx)))
                    .into_any_element()],
                ))
                // Where a field's Default goes, so the switch lines up with each Set.
                .child(div().w(px(80.)))
                .into_any_element();
        }
        let input = self.fields.get(&field).cloned();
        cluster
            .children(input.map(|input| {
                div()
                    .debug_selector(move || format!("daemon-{name}-field"))
                    .w(px(
                        if field.kind() == Kind::Paths || field.kind() == Kind::Folder {
                            300.
                        } else {
                            150.
                        },
                    ))
                    .px(px(10.))
                    .py(px(5.))
                    .rounded_full()
                    .border_1()
                    .border_color(theme::line())
                    .child(input)
            }))
            .child(
                glass::primary(format!("daemon-{name}-set"), "Set")
                    .selector(format!("daemon-{name}-set"))
                    .on_click(cx.listener(move |this, _, _, cx| this.set(field, cx))),
            )
            // The button's place is kept when it is not offered, so Set never moves.
            .child(div().w(px(80.)).flex().justify_end().when(
                !row.at_default && field.reset().is_some(),
                |d| {
                    d.child(
                        widgets::button(
                            gpui::ElementId::Name(format!("daemon-{name}-default").into()),
                            "Default",
                        )
                        .debug_selector(move || format!("daemon-{name}-default"))
                        .on_click(cx.listener(move |this, _, _, cx| this.reset(field, cx))),
                    )
                },
            ))
            .into_any_element()
    }

    fn setting_row(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let field = row.field;
        let name = field.name();
        let unsafe_on = row.on == Some(true) && field.ask_before_on().is_some();
        let state = if row.at_default {
            format!("Now {}, the default", row.now)
        } else {
            format!("Now {} \u{b7} default {}", row.now, row.default)
        };
        let ask = (self.asking == Some(field))
            .then(|| field.ask_before_on())
            .flatten()
            .map(|question| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pb(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(theme::SMALL))
                            .text_color(theme::error())
                            .child(question),
                    )
                    .child(
                        widgets::button("daemon-unsafe-confirm", "Turn it on")
                            .debug_selector(move || format!("daemon-{name}-confirm"))
                            .text_color(theme::error())
                            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                    )
                    .child(
                        widgets::button("daemon-unsafe-keep", "Keep it off")
                            .debug_selector(move || format!("daemon-{name}-keep"))
                            .on_click(cx.listener(|this, _, _, cx| this.keep_off(cx))),
                    )
            });
        div()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(theme::line())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.))
                    .py(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(theme::TEXT))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if unsafe_on {
                                        theme::error()
                                    } else {
                                        theme::text()
                                    })
                                    .child(field.label()),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::TINY))
                                    .text_color(theme::muted())
                                    .child(field.about()),
                            )
                            .child(
                                div()
                                    .debug_selector(move || format!("daemon-{name}-now"))
                                    .text_size(px(theme::TINY))
                                    .text_color(theme::dim())
                                    .child(state),
                            ),
                    )
                    .child(self.control(row, cx)),
            )
            .children(ask)
            .into_any_element()
    }
}

fn read(session: &Entity<Session>, cx: &gpui::App) -> Vec<Row> {
    session
        .read(cx)
        .client()
        .with_state(|s| daemon_settings::rows(s.daemon.settings()))
}

fn connections_project(
    session: &Entity<Session>,
    cx: &gpui::App,
) -> Option<x100_core::id::ProjectId> {
    let session = session.read(cx);
    session.selected().or_else(|| {
        session
            .client()
            .with_state(|s| s.daemon.projects().next().map(|(id, _)| id))
    })
}

impl Render for DaemonSettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.rows.clone();
        let heading = |title: &'static str| {
            div()
                .pt(px(18.))
                .pb(px(2.))
                .text_size(px(theme::SMALL))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title)
        };
        let mut page = div()
            .w_full()
            .max_w(px(1060.))
            .flex()
            .flex_col()
            .child(
                div()
                    .text_size(px(theme::ROW_TEXT))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Settings for every project"),
            )
            .child(
                div()
                    .pt(px(4.))
                    .text_size(px(theme::SMALL))
                    .text_color(theme::muted())
                    .child(
                        "x100's own settings. They hold for every project at once; a project's \
                         own settings are in its Settings tab.",
                    ),
            );
        for group in Group::ALL {
            page = page.child(heading(group.title()));
            for row in rows.iter().filter(|r| r.field.group() == group) {
                page = page.child(self.setting_row(row, cx));
            }
            if group == Group::Decision {
                let project = connections_project(&self.session, cx);
                page = page.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(16.))
                        .py(px(10.))
                        .border_b_1()
                        .border_color(theme::line())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(theme::TINY))
                                .text_color(theme::muted())
                                .child(
                                    "Connecting a decision model, Homebox or GitHub takes a key \
                                     or a sign-in, so each has a part of its own in a project's \
                                     Settings tab, under Decision model and Integrations.",
                                ),
                        )
                        .when_some(project, |d, _| {
                            d.child(
                                widgets::button("daemon-connections", "Open them")
                                    .debug_selector(|| "daemon-connections".into())
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.open_connections(cx)),
                                    ),
                            )
                        }),
                );
            }
        }
        div()
            .id("daemon-settings")
            .debug_selector(|| "daemon-settings-page".into())
            .size_full()
            .overflow_y_scroll()
            .px(px(22.))
            .py(px(18.))
            .child(page)
    }
}
