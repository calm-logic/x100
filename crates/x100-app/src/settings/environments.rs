//! The builder's HTTP capability editor for existing project environments.

use gpui::{Context, Entity, SharedString, Subscription, Window, div, prelude::*, px};
use x100_client::{Change, Client};
use x100_core::environment::http::HttpCapability;
use x100_core::event::Seq;
use x100_core::fold::ProjectPart;
use x100_core::id::{EnvironmentId, ProjectId};
use x100_proto::SetEnvironmentHttp;

use crate::input::TextInput;
use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::settings::ui;
use crate::theme;

pub(super) struct EnvironmentsPart {
    session: Entity<Session>,
    project: ProjectId,
    input: Entity<TextInput>,
    editing: Option<(EnvironmentId, Option<Seq>)>,
    outcome: Option<Outcome>,
    _subscription: Subscription,
}

impl EnvironmentsPart {
    pub(super) fn new(
        session: Entity<Session>,
        project: ProjectId,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| TextInput::new("HTTP capability JSON", true, cx));
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            if matches!(event, SessionEvent::Changed(Change::Reset))
                || matches!(event, SessionEvent::Changed(Change::Project { project, changes })
                    if *project == this.project && changes.parts.contains(&ProjectPart::Settings))
            {
                cx.notify();
            }
        });
        Self {
            session,
            project,
            input,
            editing: None,
            outcome: None,
            _subscription: subscription,
        }
    }

    fn client(&self, cx: &Context<Self>) -> Client {
        self.session.read(cx).client().clone()
    }

    fn edit(&mut self, id: EnvironmentId, cx: &mut Context<Self>) {
        if let Some(state) = self.client(cx).project(self.project)
            && let Some(env) = state.environment(id)
        {
            let (revision, config) = env.http.as_ref().map_or_else(
                || (None, HttpCapability::default()),
                |http| (Some(http.revision), http.config.clone()),
            );
            let json = if revision.is_some() {
                serde_json::to_string_pretty(&config).expect("HTTP configuration serializes")
            } else {
                "{\n  \"base_url\": \"https://\",\n  \"allowed_paths\": [\"/api\"]\n}".to_owned()
            };
            self.input.update(cx, |input, cx| input.set_text(json, cx));
            self.editing = Some((id, revision));
            self.outcome = None;
            cx.notify();
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some((id, revision)) = self.editing else {
            return;
        };
        match serde_json::from_str::<HttpCapability>(self.input.read(cx).text()) {
            Ok(config) => self.send(id, revision, Some(config), cx),
            Err(_) => {
                self.outcome = Some(Outcome::Failed(
                    "Enter a valid HTTP capability JSON object".into(),
                ));
                cx.notify();
            }
        }
    }

    fn send(
        &mut self,
        id: EnvironmentId,
        revision: Option<Seq>,
        capability: Option<HttpCapability>,
        cx: &mut Context<Self>,
    ) {
        let client = self.client(cx);
        let project = self.project;
        self.outcome = Some(Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move {
                client
                    .request(SetEnvironmentHttp {
                        project,
                        environment: id,
                        expected_revision: revision,
                        capability,
                    })
                    .await
            },
            |this, result, cx| {
                this.outcome = result.err();
                if this.outcome.is_none() {
                    this.editing = None;
                }
                cx.notify();
            },
        );
    }
}

impl Render for EnvironmentsPart {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rows = Vec::new();
        if let Some(state) = self.client(cx).project(self.project) {
            for env in state.environments() {
                let id = env.id;
                let revision = env.http.as_ref().map(|http| http.revision);
                let label = format!("{} · {:?}", env.name, env.purpose);
                let base = env
                    .http
                    .as_ref()
                    .map_or("No HTTP capability", |http| &http.config.base_url);
                let mut controls = div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(ui::value_text(base.to_owned(), theme::muted()))
                    .child(
                        ui::button(
                            format!("http-edit-{id}"),
                            if revision.is_some() {
                                "Edit"
                            } else {
                                "Add HTTP"
                            },
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.edit(id, cx))),
                    );
                if revision.is_some() {
                    controls = controls.child(
                        ui::danger_button(format!("http-remove-{id}"), "Remove").on_click(
                            cx.listener(move |this, _, _, cx| this.send(id, revision, None, cx)),
                        ),
                    );
                }
                rows.push(
                    ui::row(format!("http-env-{id}"), label, None, controls).into_any_element(),
                );
            }
        }
        let editor = self.editing.map(|_| {
            div()
                .py(px(8.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(self.input.clone())
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(
                            ui::primary_button("http-save", "Save")
                                .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                        )
                        .child(ui::button("http-cancel", "Cancel").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.editing = None;
                                this.outcome = None;
                                cx.notify();
                            },
                        ))),
                )
        });
        div()
            .child(ui::section_heading("environment-http", "Environment HTTP", Some(SharedString::from(
                "Capabilities use credential references from the vault. Use {credential} in the daemon's authentication template.",
            )), None))
            .child(ui::card(rows))
            .children(editor)
            .children(self.outcome.as_ref().map(notice::line))
    }
}
