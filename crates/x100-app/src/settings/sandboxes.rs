//! Settings, The project's sandboxes (R12): the host paths every sandbox of the project shows
//! read-only (chosen with a folder/file picker), the variables every command there is given, and
//! the disk each agent's build may take. Changes save in real time.

use std::path::PathBuf;

use gpui::{Context, Entity, SharedString, Subscription, Task, Window, div, prelude::*};
use x100_client::{Change, words};
use x100_core::fold::ProjectPart;
use x100_core::id::ProjectId;
use x100_core::project::SettingChange;
use x100_core::sandbox::SandboxSetup;

use crate::input::{InputEvent, TextInput};
use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::settings::ui;

pub struct SandboxesPart {
    session: Entity<Session>,
    project: ProjectId,
    setup: SandboxSetup,
    show: Vec<PathBuf>,
    env: Entity<TextInput>,
    room: Entity<TextInput>,
    debounce: Option<Task<()>>,
    outcome: Option<Outcome>,
    _subscriptions: Vec<Subscription>,
}

impl SandboxesPart {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let env = cx.new(|cx| TextInput::new("CARGO_HOME=… RUSTUP_HOME=…", false, cx));
        let room = cx.new(|cx| TextInput::new("none", false, cx));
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
        for field in [&env, &room] {
            subscriptions.push(cx.subscribe(field, |this, _, event, cx| match event {
                InputEvent::Changed => this.schedule_save(cx),
                InputEvent::Submit | InputEvent::Blur => this.save_if_changed(cx),
            }));
        }
        let mut part = Self {
            session,
            project,
            setup: SandboxSetup::default(),
            show: Vec::new(),
            env,
            room,
            debounce: None,
            outcome: None,
            _subscriptions: subscriptions,
        };
        part.refresh(cx);
        part.fill(cx);
        part
    }

    pub fn shown(&self) -> &SandboxSetup {
        &self.setup
    }

    pub fn outcome(&self) -> Option<&Outcome> {
        self.outcome.as_ref()
    }

    /// The host paths currently held in the picker.
    pub fn paths(&self) -> &[PathBuf] {
        &self.show
    }

    /// The two text fields: variables and build room.
    pub fn inputs(&self) -> [&Entity<TextInput>; 2] {
        [&self.env, &self.room]
    }

    fn client(&self, cx: &Context<Self>) -> x100_client::Client {
        self.session.read(cx).client().clone()
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let project = self.project;
        let now = self
            .client(cx)
            .with_state(|s| {
                Some(
                    s.projects
                        .get(&project)?
                        .project()?
                        .settings
                        .sandbox
                        .clone(),
                )
            })
            .unwrap_or_default();
        if now != self.setup {
            self.setup = now;
            self.fill(cx);
            cx.notify();
        }
    }

    fn fill(&mut self, cx: &mut Context<Self>) {
        let s = &self.setup;
        self.show = s.show.clone();
        let env = s
            .env
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(" ");
        let room = s
            .build_room
            .map_or_else(|| "none".to_owned(), |r| format!("{}G", r.0 >> 30));
        self.env.update(cx, |f, cx| f.set_text(env, cx));
        self.room.update(cx, |f, cx| f.set_text(room, cx));
    }

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        self.debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ui::AUTOSAVE_DEBOUNCE).await;
            let _ = this.update(cx, |this, cx| this.save_if_changed(cx));
        }));
    }

    pub fn pick_paths(&mut self, folder: bool, cx: &mut Context<Self>) {
        if folder {
            let chosen = crate::platform::choose_folder(cx, "Show folder read-only in sandboxes");
            cx.spawn(async move |this, cx| {
                let chosen = chosen.await;
                let _ = this.update(cx, |part, cx| match chosen {
                    Ok(Some(path)) => part.add_paths(vec![path], cx),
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
        } else {
            let chosen =
                crate::platform::choose_files_with(cx, "Show files read-only in sandboxes");
            cx.spawn(async move |this, cx| {
                let chosen = chosen.await;
                let _ = this.update(cx, |part, cx| match chosen {
                    Ok(Some(paths)) => part.add_paths(paths, cx),
                    Ok(None) => {}
                    Err(e) => {
                        part.outcome =
                            Some(Outcome::Failed(format!("Could not open file picker: {e}")));
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    pub fn add_paths(&mut self, added: Vec<PathBuf>, cx: &mut Context<Self>) {
        let mut changed = false;
        for path in added {
            if !self.show.contains(&path) {
                self.show.push(path);
                changed = true;
            }
        }
        if changed {
            self.set(cx);
        }
    }

    pub fn remove_path(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.show.len() {
            self.show.remove(index);
            self.set(cx);
        }
    }

    fn save_if_changed(&mut self, cx: &mut Context<Self>) {
        self.debounce = None;
        let show = self
            .show
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(":");
        let parsed =
            words::parse_sandbox_setup(&show, self.env.read(cx).text(), self.room.read(cx).text());
        match parsed {
            Ok(setup) if setup == self.setup => {
                self.outcome = None;
                cx.notify();
            }
            Ok(setup) => self.send(setup, cx),
            Err(why) => {
                self.outcome = Some(Outcome::Failed(why));
                cx.notify();
            }
        }
    }

    /// Sends what the fields hold.
    pub fn set(&mut self, cx: &mut Context<Self>) {
        self.debounce = None;
        let show = self
            .show
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(":");
        let parsed =
            words::parse_sandbox_setup(&show, self.env.read(cx).text(), self.room.read(cx).text());
        let setup = match parsed {
            Ok(s) => s,
            Err(why) => {
                self.outcome = Some(Outcome::Failed(why));
                cx.notify();
                return;
            }
        };
        self.send(setup, cx);
    }

    fn send(&mut self, setup: SandboxSetup, cx: &mut Context<Self>) {
        let (client, project) = (self.client(cx), self.project);
        self.outcome = Some(Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move {
                client
                    .change_setting(project, SettingChange::Sandbox(setup))
                    .await
            },
            |this, result, cx| {
                match result {
                    Ok(()) => this.outcome = None,
                    Err(o) => {
                        // Restore the picker to what the daemon still holds when a path is refused.
                        this.show = this.setup.show.clone();
                        this.outcome = Some(o);
                    }
                }
                cx.notify();
            },
        );
    }
}

impl Render for SandboxesPart {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let show_picker = ui::path_list_picker(
            "sandbox-show",
            &self.show,
            cx.listener(|this, _, _, cx| this.pick_paths(true, cx)),
            cx.listener(|this, _, _, cx| this.pick_paths(false, cx)),
            move |index, _, _, cx| {
                view.update(cx, |this, cx| this.remove_path(index, cx));
            },
        );
        let mut rows = vec![
            ui::row(
                "help-sandbox-show",
                "Shown read-only",
                Some(SharedString::from(
                    "Host folders or files mounted read-only into every sandbox, such as a \
                     toolchain; never a folder that holds credentials.",
                )),
                show_picker,
            )
            .debug_selector(|| "sandbox-show".into())
            .into_any_element(),
            ui::row(
                "help-sandbox-env",
                "Variables",
                Some(SharedString::from(
                    "NAME=value separated by spaces, given to every command, checks included.",
                )),
                ui::input_box("sandbox-env".into(), Some(260.), self.env.clone()),
            )
            .into_any_element(),
            ui::row(
                "help-sandbox-room",
                "Disk per build",
                Some(SharedString::from(
                    "Such as 40G, or none; kept free for each agent of the project that runs.",
                )),
                ui::input_box("sandbox-room".into(), Some(110.), self.room.clone()),
            )
            .into_any_element(),
        ];
        if let Some(outcome) = &self.outcome {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(crate::theme::px(6.))
                    .py(crate::theme::px(7.))
                    .child(notice::line(outcome))
                    .into_any_element(),
            );
        }

        div()
            .flex()
            .flex_col()
            .child(ui::section_heading(
                "sandboxes",
                "Project sandboxes",
                Some(SharedString::from(
                    "Host paths, environment variables and reserved build disk for this project's \
                     sandboxes.",
                )),
                None,
            ))
            .child(ui::card(rows))
    }
}
