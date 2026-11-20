//! Settings, The project's sandboxes (R12): the host paths every sandbox of the project shows
//! read-only, such as a toolchain and its package cache, the variables every command there is
//! given, and the disk each agent's build may take. Only the builder sets them, and the daemon
//! refuses a path that would show credentials.

use gpui::{Context, Entity, FontWeight, Subscription, Window, div, prelude::*, px};
use x100_client::{Change, words};
use x100_core::fold::ProjectPart;
use x100_core::id::ProjectId;
use x100_core::project::SettingChange;
use x100_core::sandbox::SandboxSetup;

use crate::input::{InputEvent, TextInput};
use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::{glass, theme, widgets};

pub struct SandboxesPart {
    session: Entity<Session>,
    project: ProjectId,
    setup: SandboxSetup,
    show: Entity<TextInput>,
    env: Entity<TextInput>,
    room: Entity<TextInput>,
    outcome: Option<Outcome>,
    _subscriptions: Vec<Subscription>,
}

impl SandboxesPart {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let show =
            cx.new(|cx| TextInput::new("~/.cargo/bin:~/.cargo/registry:~/.rustup", false, cx));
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
        for field in [&show, &env, &room] {
            subscriptions.push(cx.subscribe(field, |this, _, InputEvent::Submit, cx| this.set(cx)));
        }
        let mut part = Self {
            session,
            project,
            setup: SandboxSetup::default(),
            show,
            env,
            room,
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

    /// The three fields: paths, variables and build room.
    pub fn inputs(&self) -> [&Entity<TextInput>; 3] {
        [&self.show, &self.env, &self.room]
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
        let show = s
            .show
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(":");
        let env = s
            .env
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(" ");
        let room = s
            .build_room
            .map_or_else(|| "none".to_owned(), |r| format!("{}G", r.0 >> 30));
        self.show.update(cx, |f, cx| f.set_text(show, cx));
        self.env.update(cx, |f, cx| f.set_text(env, cx));
        self.room.update(cx, |f, cx| f.set_text(room, cx));
    }

    /// Sends what the fields hold. A field the app cannot read is said beside the button; the
    /// daemon says what else is wrong.
    pub fn set(&mut self, cx: &mut Context<Self>) {
        let parsed = words::parse_sandbox_setup(
            self.show.read(cx).text(),
            self.env.read(cx).text(),
            self.room.read(cx).text(),
        );
        let setup = match parsed {
            Ok(s) => s,
            Err(why) => {
                self.outcome = Some(Outcome::Failed(why));
                cx.notify();
                return;
            }
        };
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
                this.outcome = result.err();
                cx.notify();
            },
        );
    }
}

impl Render for SandboxesPart {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        div()
            .flex()
            .flex_col()
            .pt(px(14.))
            .child(
                div()
                    .text_size(px(theme::SMALL))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("The project's sandboxes"),
            )
            .child(widgets::row(
                "Shown read-only",
                Some("Host paths separated by :, such as a toolchain; never a folder that holds credentials".into()),
                field("sandbox-show", 360., &self.show),
            ))
            .child(widgets::row(
                "Variables",
                Some("NAME=value separated by spaces, given to every command, the check's too".into()),
                field("sandbox-env", 360., &self.env),
            ))
            .child(widgets::row(
                "Disk for each build",
                Some("Such as 40G, or none; kept free for each agent of the project that runs".into()),
                field("sandbox-room", 190., &self.room),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(10.))
                    .py(px(12.))
                    .children(self.outcome.as_ref().map(notice::line))
                    .child(
                        glass::primary("sandbox-set", "Set")
                            .selector("sandbox-set")
                            .on_click(cx.listener(|this, _, _, cx| this.set(cx))),
                    ),
            )
            .child(div().border_b_1().border_color(theme::line()))
    }
}
