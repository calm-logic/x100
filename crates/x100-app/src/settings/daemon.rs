use std::collections::HashMap;
use std::path::PathBuf;

use crate::zoom::px;
use gpui::{
    AnyElement, BoxShadow, Context, Entity, FocusHandle, Focusable, FontWeight, KeyDownEvent,
    MouseButton, SharedString, Subscription, Task, WeakEntity, Window, div, point, prelude::*,
    relative,
};
use x100_client::Change;
use x100_client::daemon_settings::{self, Field, Group, Kind, Row};
use x100_core::settings::DaemonSetting;
use x100_proto::{SetDaemonSetting, StopEverything};

use crate::chat::icons;
use crate::input::{InputEvent, TextInput};
use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::settings::ui;
use crate::shell::Shell;
use crate::tabs::Tab;
use crate::theme;

pub struct DaemonSettingsView {
    session: Entity<Session>,
    shell: WeakEntity<Shell>,
    focus: FocusHandle,
    category: Group,
    search: Entity<TextInput>,
    rows: Vec<Row>,
    projects_root: Option<PathBuf>,
    sandbox_programs: Vec<PathBuf>,
    fields: HashMap<Field, Entity<TextInput>>,
    debounces: HashMap<Field, Task<()>>,
    outcomes: HashMap<Field, Outcome>,
    asking: Option<Field>,
    stopping: Stopping,
    _subscriptions: Vec<Subscription>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stopping {
    Idle,
    Confirming,
    Sent(Outcome),
}

impl Focusable for DaemonSettingsView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DaemonSettingsView {
    pub fn new(session: Entity<Session>, shell: WeakEntity<Shell>, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new("Search", false, cx));
        let mut subscriptions = vec![
            cx.subscribe(&session, |this, _, event, cx| {
                if matches!(
                    event,
                    SessionEvent::Changed(Change::Daemon(_) | Change::Reset)
                ) {
                    this.refresh(cx);
                }
            }),
            cx.observe(&search, |_, _, cx| cx.notify()),
        ];
        let (rows, projects_root, sandbox_programs) = read(&session, cx);
        let mut fields = HashMap::new();
        for row in rows
            .iter()
            .filter(|r| !matches!(r.field.kind(), Kind::Switch | Kind::Folder | Kind::Paths))
        {
            let field = row.field;
            let typed = row.typed.clone();
            let input = cx.new(|cx| {
                let mut input = TextInput::new(field.kind().hint(), false, cx);
                input.set_text(typed, cx);
                input
            });
            subscriptions.push(cx.subscribe(&input, move |this, _, event, cx| match event {
                InputEvent::Changed => this.schedule_save(field, cx),
                InputEvent::Submit | InputEvent::Blur => this.set_if_changed(field, cx),
            }));
            fields.insert(field, input);
        }
        Self {
            session,
            shell,
            focus: cx.focus_handle(),
            category: Group::Agents,
            search,
            rows,
            projects_root,
            sandbox_programs,
            fields,
            debounces: HashMap::new(),
            outcomes: HashMap::new(),
            asking: None,
            stopping: Stopping::Idle,
            _subscriptions: subscriptions,
        }
    }

    pub fn shown(&self) -> &[Row] {
        &self.rows
    }

    pub fn category(&self) -> Group {
        self.category
    }

    pub fn select_category(&mut self, group: Group, cx: &mut Context<Self>) {
        self.category = group;
        if !self.search.read(cx).text().is_empty() {
            self.search.update(cx, |s, cx| s.set_text("", cx));
        }
        cx.notify();
    }

    pub fn search_input(&self) -> &Entity<TextInput> {
        &self.search
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.session.update(cx, |s, cx| s.close_settings(cx));
    }

    pub fn outcome(&self, field: Field) -> Option<&Outcome> {
        self.outcomes.get(&field)
    }

    pub fn input(&self, field: Field) -> Option<&Entity<TextInput>> {
        self.fields.get(&field)
    }

    pub fn asking(&self) -> Option<Field> {
        self.asking
    }

    fn row(&self, field: Field) -> Option<&Row> {
        self.rows.iter().find(|r| r.field == field)
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let (now, projects_root, sandbox_programs) = read(&self.session, cx);
        if now == self.rows
            && projects_root == self.projects_root
            && sandbox_programs == self.sandbox_programs
        {
            return;
        }
        let moved: Vec<Field> = now
            .iter()
            .zip(&self.rows)
            .filter(|(new, old)| new.typed != old.typed)
            .map(|(new, _)| new.field)
            .collect();
        self.rows = now;
        self.projects_root = projects_root;
        self.sandbox_programs = sandbox_programs;
        for field in moved {
            self.fill(field, cx);
        }
        cx.notify();
    }

    fn fill(&self, field: Field, cx: &mut Context<Self>) {
        let (Some(input), Some(row)) = (self.fields.get(&field), self.row(field)) else {
            return;
        };
        let typed = row.typed.clone();
        input.update(cx, |f, cx| f.set_text(typed, cx));
    }

    fn schedule_save(&mut self, field: Field, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ui::AUTOSAVE_DEBOUNCE).await;
            let _ = this.update(cx, |this, cx| this.set_if_changed(field, cx));
        });
        self.debounces.insert(field, task);
    }

    fn set_if_changed(&mut self, field: Field, cx: &mut Context<Self>) {
        self.debounces.remove(&field);
        let Some(input) = self.fields.get(&field) else {
            return;
        };
        let text = input.read(cx).text().trim().to_owned();
        if self
            .row(field)
            .is_some_and(|row| row.typed.trim() == text.as_str())
        {
            self.outcomes.remove(&field);
            cx.notify();
            return;
        }
        self.set(field, cx);
    }

    pub fn set(&mut self, field: Field, cx: &mut Context<Self>) {
        self.debounces.remove(&field);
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

    pub fn pick_folder(&mut self, field: Field, cx: &mut Context<Self>) {
        let chosen = crate::platform::choose_folder(cx, field.label());
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update(cx, |view, cx| match chosen {
                Ok(Some(path)) => match field {
                    Field::ProjectsRoot => view.send(field, DaemonSetting::ProjectsRoot(path), cx),
                    Field::BuildSlotsDir => {
                        view.send(field, DaemonSetting::BuildSlotsDir(Some(path)), cx)
                    }
                    _ => {}
                },
                Ok(None) => {}
                Err(e) => {
                    view.outcomes.insert(
                        field,
                        Outcome::Failed(format!("Could not open folder picker: {e}")),
                    );
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn pick_paths(&mut self, field: Field, folder: bool, cx: &mut Context<Self>) {
        if folder {
            let chosen = crate::platform::choose_folder(cx, "Add folder to sandbox");
            cx.spawn(async move |this, cx| {
                let chosen = chosen.await;
                let _ = this.update(cx, |view, cx| match chosen {
                    Ok(Some(path)) => view.add_paths(field, vec![path], cx),
                    Ok(None) => {}
                    Err(e) => {
                        view.outcomes.insert(
                            field,
                            Outcome::Failed(format!("Could not open folder picker: {e}")),
                        );
                        cx.notify();
                    }
                });
            })
            .detach();
        } else {
            let chosen = crate::platform::choose_files_with(cx, "Add files to sandbox");
            cx.spawn(async move |this, cx| {
                let chosen = chosen.await;
                let _ = this.update(cx, |view, cx| match chosen {
                    Ok(Some(paths)) => view.add_paths(field, paths, cx),
                    Ok(None) => {}
                    Err(e) => {
                        view.outcomes.insert(
                            field,
                            Outcome::Failed(format!("Could not open file picker: {e}")),
                        );
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    fn add_paths(&mut self, field: Field, added: Vec<PathBuf>, cx: &mut Context<Self>) {
        if field != Field::SandboxPrograms {
            return;
        }
        let mut next = self.sandbox_programs.clone();
        for p in added {
            if !next.contains(&p) {
                next.push(p);
            }
        }
        if next != self.sandbox_programs {
            self.send(field, DaemonSetting::SandboxPrograms(next), cx);
        }
    }

    fn remove_path(&mut self, field: Field, index: usize, cx: &mut Context<Self>) {
        if field != Field::SandboxPrograms || index >= self.sandbox_programs.len() {
            return;
        }
        let mut next = self.sandbox_programs.clone();
        next.remove(index);
        self.send(field, DaemonSetting::SandboxPrograms(next), cx);
    }

    pub fn reset(&mut self, field: Field, cx: &mut Context<Self>) {
        self.debounces.remove(&field);
        if let Some(setting) = field.reset() {
            self.send(field, setting, cx);
        }
    }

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

    pub fn stopping(&self) -> &Stopping {
        &self.stopping
    }

    pub fn stop_everything(&mut self, cx: &mut Context<Self>) {
        if self.stopping != Stopping::Confirming {
            self.stopping = Stopping::Confirming;
            cx.notify();
            return;
        }
        self.stopping = Stopping::Sent(Outcome::Working);
        cx.notify();
        let client = self.session.read(cx).client().clone();
        notice::run(
            cx,
            async move { client.request(StopEverything {}).await },
            |this, result, cx| {
                this.stopping = match result {
                    Ok(_) => Stopping::Idle,
                    Err(outcome) => Stopping::Sent(outcome),
                };
                cx.notify();
            },
        );
    }

    fn stop_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let label = match self.stopping {
            Stopping::Confirming => "Click again to stop every project",
            _ => "Stop everything",
        };
        let outcome = match &self.stopping {
            Stopping::Sent(o) => Some(div().max_w(px(220.)).child(notice::line(o))),
            _ => None,
        };
        ui::row(
            "daemon-stop-everything",
            "Stop everything",
            Some(SharedString::from(
                "Pauses every project and ends every connection at once. Resuming a project \
                 starts its work again.",
            )),
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.))
                .children(outcome)
                .child(
                    ui::button("stop-everything", label)
                        .debug_selector(|| "stop-everything".into())
                        .text_color(theme::error())
                        .on_click(cx.listener(|this, _, _, cx| this.stop_everything(cx))),
                ),
        )
        .into_any_element()
    }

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
            .map(|o| div().max_w(px(220.)).child(notice::line(o)));
        let cluster = div()
            .debug_selector(move || format!("daemon-{name}-now"))
            .flex_none()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(6.))
            .children(outcome);
        match field.kind() {
            Kind::Switch => {
                let on = row.on == Some(true);
                let danger = field.ask_before_on().is_some();
                cluster
                    .when(on && danger, |d| {
                        d.child(
                            div()
                                .text_size(px(theme::TINY))
                                .text_color(theme::error())
                                .child("Unsafe"),
                        )
                    })
                    .child(
                        ui::toggle(
                            gpui::ElementId::Name(format!("daemon-{name}-switch").into()),
                            on,
                            danger,
                        )
                        .debug_selector(move || format!("daemon-{name}-switch"))
                        .on_click(cx.listener(move |this, _, _, cx| this.switch(field, !on, cx))),
                    )
                    .into_any_element()
            }
            Kind::Folder => {
                let (value, unset) = if field == Field::ProjectsRoot {
                    (
                        self.projects_root.as_ref().map(|p| p.display().to_string()),
                        "Default (~/x100)",
                    )
                } else {
                    (
                        self.row(field)
                            .map(|r| r.typed.clone())
                            .filter(|t| !t.is_empty()),
                        "Default (x100's own)",
                    )
                };
                cluster
                    .child(ui::folder_picker(
                        gpui::ElementId::Name(format!("daemon-{name}-pick").into()),
                        format!("daemon-{name}-pick"),
                        value,
                        unset,
                        220.,
                        cx.listener(move |this, _, _, cx| this.pick_folder(field, cx)),
                        None,
                    ))
                    .into_any_element()
            }
            Kind::Paths => {
                let view = cx.entity();
                let picker = ui::path_list_picker(
                    "daemon-sandbox_programs",
                    &self.sandbox_programs,
                    cx.listener(move |this, _, _, cx| this.pick_paths(field, true, cx)),
                    cx.listener(move |this, _, _, cx| this.pick_paths(field, false, cx)),
                    move |index, _, _, cx| {
                        view.update(cx, |this, cx| this.remove_path(field, index, cx));
                    },
                );
                cluster
                    .child(picker)
                    .when(!row.at_default && field.reset().is_some(), |d| {
                        d.child(
                            ui::button(
                                gpui::ElementId::Name(format!("daemon-{name}-default").into()),
                                "Default",
                            )
                            .debug_selector(move || format!("daemon-{name}-default"))
                            .on_click(cx.listener(move |this, _, _, cx| this.reset(field, cx))),
                        )
                    })
                    .into_any_element()
            }
            _ => {
                let input = self.fields.get(&field).cloned();
                cluster
                    .children(input.map(|input| {
                        ui::input_box(format!("daemon-{name}-field"), Some(110.), input)
                    }))
                    .when(!row.at_default && field.reset().is_some(), |d| {
                        d.child(
                            ui::button(
                                gpui::ElementId::Name(format!("daemon-{name}-default").into()),
                                "Default",
                            )
                            .debug_selector(move || format!("daemon-{name}-default"))
                            .on_click(cx.listener(move |this, _, _, cx| this.reset(field, cx))),
                        )
                    })
                    .into_any_element()
            }
        }
    }

    fn setting_row(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let field = row.field;
        let name = field.name();
        let unsafe_on = row.on == Some(true) && field.ask_before_on().is_some();
        let tip = if row.at_default {
            format!("{} Current: {} (default).", field.about(), row.now)
        } else {
            format!(
                "{} Current: {} (default: {}).",
                field.about(),
                row.now,
                row.default
            )
        };
        let ask = (self.asking == Some(field))
            .then(|| field.ask_before_on())
            .flatten()
            .map(|question| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pb(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(theme::TINY))
                            .text_color(theme::error())
                            .child(question),
                    )
                    .child(
                        ui::danger_button("daemon-unsafe-confirm", "Turn it on")
                            .debug_selector(move || format!("daemon-{name}-confirm"))
                            .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                    )
                    .child(
                        ui::button("daemon-unsafe-keep", "Keep it off")
                            .debug_selector(move || format!("daemon-{name}-keep"))
                            .on_click(cx.listener(|this, _, _, cx| this.keep_off(cx))),
                    )
            });
        div()
            .flex()
            .flex_col()
            .child(ui::row_colored(
                gpui::ElementId::Name(format!("daemon-{name}-help").into()),
                field.label(),
                if unsafe_on {
                    theme::error()
                } else {
                    theme::text()
                },
                Some(SharedString::from(tip)),
                self.control(row, cx),
            ))
            .children(ask)
            .into_any_element()
    }

    fn group_section(
        &self,
        group: Group,
        rows: &[&Row],
        titled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut items: Vec<AnyElement> = rows.iter().map(|row| self.setting_row(row, cx)).collect();
        if group == Group::Agents {
            items.push(self.stop_row(cx));
        }
        if group == Group::Decision {
            let project = connections_project(&self.session, cx);
            items.push(
                ui::row(
                    "daemon-connections-help",
                    "Provider & integration keys",
                    Some(SharedString::from(
                        "Connecting a decision model, Homebox or GitHub takes a key or sign-in \
                         in a project's Settings tab.",
                    )),
                    match project {
                        Some(_) => ui::button("daemon-connections", "Open in project")
                            .debug_selector(|| "daemon-connections".into())
                            .on_click(cx.listener(|this, _, _, cx| this.open_connections(cx)))
                            .into_any_element(),
                        None => {
                            ui::value_text("Open a project first", theme::dim()).into_any_element()
                        }
                    },
                )
                .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_col()
            .when(titled, |d| {
                d.child(ui::section_heading(
                    group_slug(group),
                    group.title(),
                    None,
                    None,
                ))
            })
            .child(ui::card(items))
            .into_any_element()
    }
}

fn group_slug(group: Group) -> &'static str {
    match group {
        Group::Agents => "agents",
        Group::Windows => "windows",
        Group::Room => "room",
        Group::Scheduling => "scheduling",
        Group::Stuck => "stuck",
        Group::Sandbox => "sandbox",
        Group::Decision => "decision",
        Group::App => "app",
    }
}

fn matches_query(row: &Row, query: &str) -> bool {
    let field = row.field;
    field.label().to_ascii_lowercase().contains(query)
        || field.about().to_ascii_lowercase().contains(query)
        || field.name().to_ascii_lowercase().contains(query)
        || field.group().title().to_ascii_lowercase().contains(query)
        || row.now.to_ascii_lowercase().contains(query)
}

fn read(session: &Entity<Session>, cx: &gpui::App) -> (Vec<Row>, Option<PathBuf>, Vec<PathBuf>) {
    session.read(cx).client().with_state(|s| {
        let settings = s.daemon.settings();
        (
            daemon_settings::rows(settings),
            settings.projects_root.clone(),
            settings.sandbox_programs.clone(),
        )
    })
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let compact = viewport.width < px(720.) || viewport.height < px(360.);
        if compact && !self.focus.is_rendered(window) {
            self.search.read(cx).focus_handle(cx).focus(window, cx);
        }
        let query = self.search.read(cx).text().trim().to_ascii_lowercase();
        let searching = !query.is_empty();
        let rows = self.rows.clone();

        let categories = Group::ALL.into_iter().enumerate().map(|(i, group)| {
            let active = !searching && self.category == group;
            let slug = group_slug(group);
            crate::widgets::clickable_active(("daemon-cat", i), active)
                .debug_selector(move || format!("daemon-category-{slug}"))
                .flex()
                .items_center()
                .px(px(9.))
                .py(px(if compact { 3. } else { 6. }))
                .when(compact, |d| d.flex_none().whitespace_nowrap())
                .rounded(px(6.))
                .text_size(px(theme::SMALL))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .when(active, |d| d.bg(theme::selected()))
                .on_click(cx.listener(move |this, _, _, cx| this.select_category(group, cx)))
                .child(group.title())
        });

        let search = div()
            .debug_selector(|| "daemon-settings-search".into())
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .py(px(4.))
            .when(compact, |d| d.flex_1().min_w_0())
            .when(!compact, |d| d.mb(px(8.)))
            .rounded(px(6.))
            .bg(theme::bg())
            .child(div().flex_1().min_w_0().child(self.search.clone()))
            .when(searching, |d| {
                d.child(
                    crate::widgets::icon_button("daemon-search-clear", "Clear the search", false)
                        .debug_selector(|| "daemon-search-clear".into())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.search.update(cx, |s, cx| s.set_text("", cx));
                            cx.notify();
                        }))
                        .child(icons::drawn(icons::CLOSE, 13.)),
                )
            });
        let close = crate::widgets::icon_button("daemon-settings-close", "Close", false)
            .debug_selector(|| "daemon-settings-close".into())
            .child(icons::drawn(icons::CLOSE, 14.))
            .on_click(cx.listener(|this, _, _, cx| this.close(cx)));
        let navigation = div()
            .flex_none()
            .bg(theme::raised())
            .flex()
            .flex_col()
            .p(px(10.));
        let (navigation, close) = if compact {
            (
                navigation
                    .debug_selector(|| "daemon-settings-compact".into())
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(search)
                            .child(close),
                    )
                    .child(div().flex().flex_wrap().gap(px(2.)).children(categories)),
                None,
            )
        } else {
            (
                navigation
                    .debug_selector(|| "daemon-settings-sidebar".into())
                    .w(px(210.))
                    .h_full()
                    .gap(px(2.))
                    .child(search)
                    .children(categories),
                Some(close),
            )
        };

        let mut sections: Vec<AnyElement> = Vec::new();
        if searching {
            for group in Group::ALL {
                let matched: Vec<&Row> = rows
                    .iter()
                    .filter(|r| r.field.group() == group && matches_query(r, &query))
                    .collect();
                if !matched.is_empty() {
                    sections.push(self.group_section(group, &matched, true, cx));
                }
            }
        } else {
            let matched: Vec<&Row> = rows
                .iter()
                .filter(|r| r.field.group() == self.category)
                .collect();
            sections.push(self.group_section(self.category, &matched, false, cx));
        }

        let heading_label = if searching {
            "Search"
        } else {
            self.category.title()
        };

        let header = div()
            .flex_none()
            .h(px(42.))
            .px(px(18.))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(theme::SMALL))
                    .child(div().text_color(theme::muted()).child("Settings"))
                    .child(div().text_color(theme::dim()).child("/"))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text())
                            .child(heading_label),
                    ),
            )
            .children(close);

        let content = div()
            .id("daemon-settings")
            .debug_selector(|| "daemon-settings-page".into())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(if compact { 12. } else { 18. }))
            .pb(px(18.))
            .flex()
            .flex_col()
            .children(sections)
            .when(
                searching && rows.iter().all(|r| !matches_query(r, &query)),
                |d| {
                    d.child(
                        div()
                            .pt(px(24.))
                            .text_size(px(theme::SMALL))
                            .text_color(theme::muted())
                            .child("No matching settings."),
                    )
                },
            );

        let modal = div()
            .id("daemon-settings-modal")
            .debug_selector(|| "daemon-settings-modal".into())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(compact, |d| d.size_full().flex_col())
            .when(!compact, |d| {
                d.w(relative(0.88))
                    .max_w(px(940.))
                    .h(relative(0.84))
                    .max_h(px(680.))
            })
            .rounded(px(12.))
            .bg(theme::bg())
            .overflow_hidden()
            .flex()
            .shadow(vec![BoxShadow {
                color: gpui::hsla(0., 0., 0., 0.72),
                offset: point(px(0.), px(16.)),
                blur_radius: px(40.),
                spread_radius: px(0.),
                inset: false,
            }])
            .child(navigation)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .when(!compact, |d| d.h_full())
                    .flex()
                    .flex_col()
                    .when(!compact, |d| d.child(header))
                    .child(content),
            );

        div()
            .id("daemon-settings-backdrop")
            .debug_selector(|| "daemon-settings-backdrop".into())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    this.close(cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close(cx)),
            )
            .occlude()
            .absolute()
            .inset_0()
            .bg(gpui::rgba(0x00000099))
            .flex()
            .items_center()
            .justify_center()
            .p(px(if compact { 8. } else { 24. }))
            .child(modal)
    }
}
