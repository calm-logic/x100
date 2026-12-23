mod access;
mod connect;
mod credentials;
mod daemon;
mod decision;
mod draw;
mod environments;
mod homebox;
mod integrations;
mod reflection;
mod review;
mod sandbox;
mod sandboxes;
pub(crate) mod ui;

use connect::ConnectForm;

use std::collections::HashMap;

use crate::zoom::px;
use gpui::{AnyElement, Context, Entity, SharedString, Subscription, Task, div, prelude::*};
use x100_client::Change;
use x100_core::fold::{DaemonState, ProjectPart, ProjectState};
use x100_core::harness::Harness;
use x100_core::id::{HarnessId, ProjectId};
use x100_core::project::SettingChange;
use x100_core::time::Timestamp;

pub use access::{AccessPart, GrantLine};
pub use credentials::{CredentialModel, Credentials};
pub use daemon::{DaemonSettingsView, Stopping};
pub use decision::{DecisionPart, DecisionPartModel};
pub use homebox::{HomeboxModel, HomeboxPart};
pub use integrations::{IntegrationsModel, IntegrationsPart};
pub use reflection::{Reflected, ReflectionPart};
pub use review::{ReviewModel, ReviewPart};
pub use sandbox::{SandboxModel, SandboxPart};
pub use sandboxes::SandboxesPart;

use crate::input::{InputEvent, TextInput};
use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::words;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessChoice {
    pub id: HarnessId,
    pub label: String,
    pub detail: String,
    pub allowed: bool,
    pub removable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsModel {
    pub name: Option<String>,
    pub archived: bool,
    pub remote_infra: Option<String>,
    pub remote_repo: Option<String>,
    pub harnesses: Vec<HarnessChoice>,
    pub specs: bool,
    pub spec_dir: String,
    pub code_mode: bool,
}

fn on_token(daemon: &DaemonState, h: &Harness) -> Option<Timestamp> {
    let token = h.credential.filter(|_| h.is_on_token())?;
    let kept = daemon
        .credentials()
        .find(|c| c.credential.reference == token)?;
    Some(kept.replaced.unwrap_or(kept.added))
}

impl SettingsModel {
    pub fn read(p: &ProjectState, daemon: &DaemonState) -> Option<SettingsModel> {
        let project = p.project()?;
        let active_ids: std::collections::BTreeSet<HarnessId> = daemon
            .machines()
            .flat_map(|m| m.harnesses.iter().copied())
            .collect();
        let accounts = &daemon.settings().accounts;
        let harnesses = daemon
            .harnesses()
            .filter(|h| {
                let on_machine = active_ids.is_empty() || active_ids.contains(&h.id);
                on_machine && (h.is_configured() || project.settings.allowed.contains(&h.id))
            })
            .map(|h| {
                let auth_desc = if let Some(login) = &h.login {
                    format!("Local login: {}", login.0)
                } else if let Some(added) = on_token(daemon, h) {
                    let day = words::day(added, &words::local_zone());
                    format!("Token added {day} (stored in vault)")
                } else if h.credential.is_some() {
                    "API key (stored in vault)".to_owned()
                } else {
                    "Configured harness".to_owned()
                };
                let model_names = h
                    .models
                    .iter()
                    .map(|m| m.model.0.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                let detail = if model_names.is_empty() {
                    auth_desc
                } else {
                    format!("{auth_desc}. Models: {model_names}.")
                };
                HarnessChoice {
                    id: h.id,
                    label: words::harness_account(daemon, h),
                    detail,
                    allowed: project.settings.allowed.contains(&h.id),
                    removable: accounts.iter().any(|a| a.id == h.id),
                }
            })
            .collect();

        let remote_infra = project
            .homebox
            .as_ref()
            .map(|h| format!("{} ({})", h.project_name, h.environment));
        let remote_repo = project
            .repository
            .clone()
            .or_else(|| project.homebox.as_ref().map(|h| h.repo_full_name.clone()));

        Some(SettingsModel {
            name: Some(project.name().to_owned()),
            archived: false,
            remote_infra,
            remote_repo,
            harnesses,
            specs: project.settings.specs,
            spec_dir: project.settings.spec_dir.clone(),
            code_mode: project.settings.code_mode,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Control {
    Name,
    Specs,
    CodeMode,
    Harness(HarnessId),
    ConnectHarness,
    Archive,
    Delete,
}

#[derive(Debug, Clone, Default)]
struct DeletePrompt {
    delete_remote_infra: bool,
    delete_remote_repo: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpenMenu {
    ConnectProvider,
    ConnectAuth,
}

pub struct SettingsView {
    session: Entity<Session>,
    project: ProjectId,
    model: Option<SettingsModel>,
    name: Option<(Entity<TextInput>, Subscription)>,
    debounce: Option<Task<()>>,
    outcomes: HashMap<Control, Outcome>,
    open_menu: Option<OpenMenu>,
    connecting: Option<ConnectForm>,
    deleting: Option<DeletePrompt>,
    credentials: Entity<Credentials>,
    sandbox: Entity<SandboxPart>,
    decision: Entity<DecisionPart>,
    integrations: Entity<IntegrationsPart>,
    homebox: Entity<HomeboxPart>,
    reflection: Entity<ReflectionPart>,
    review: Entity<ReviewPart>,
    sandboxes: Entity<SandboxesPart>,
    access: Entity<AccessPart>,
    environments: Entity<environments::EnvironmentsPart>,
    version_tag: SharedString,
    _subscription: Subscription,
}

impl SettingsView {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            let ours = match event {
                SessionEvent::Changed(Change::Project { project, changes }) => {
                    *project == this.project
                        && [ProjectPart::Settings, ProjectPart::Team]
                            .iter()
                            .any(|p| changes.parts.contains(p))
                }
                SessionEvent::Changed(Change::Daemon(_) | Change::Reset) => true,
                _ => false,
            };
            if ours {
                this.refresh(cx);
            }
        });
        let credentials = cx.new(|cx| Credentials::new(session.clone(), project, cx));
        let sandbox = cx.new(|cx| SandboxPart::new(session.clone(), cx));
        let decision = cx.new(|cx| DecisionPart::new(session.clone(), cx));
        let integrations = cx.new(|cx| IntegrationsPart::new(session.clone(), cx));
        let homebox = cx.new(|cx| HomeboxPart::new(session.clone(), project, cx));
        let reflection = cx.new(|cx| ReflectionPart::new(session.clone(), project, cx));
        let review = cx.new(|cx| ReviewPart::new(session.clone(), project, cx));
        let sandboxes = cx.new(|cx| SandboxesPart::new(session.clone(), project, cx));
        let environments =
            cx.new(|cx| environments::EnvironmentsPart::new(session.clone(), project, cx));
        let access = cx.new(|cx| AccessPart::new(session.clone(), project, cx));
        let mut view = Self {
            session,
            project,
            model: None,
            name: None,
            debounce: None,
            outcomes: HashMap::new(),
            open_menu: None,
            connecting: None,
            deleting: None,
            credentials,
            sandbox,
            decision,
            integrations,
            homebox,
            reflection,
            review,
            sandboxes,
            access,
            environments,
            version_tag: words::version_tag().into(),
            _subscription: subscription,
        };
        view.refresh(cx);
        view
    }

    pub fn version_tag(&self) -> &SharedString {
        &self.version_tag
    }

    pub fn shown(&self) -> Option<&SettingsModel> {
        self.model.as_ref()
    }

    pub fn outcome(&self, control: Control) -> Option<&Outcome> {
        self.outcomes.get(&control)
    }

    pub fn credentials(&self) -> &Entity<Credentials> {
        &self.credentials
    }

    pub fn sandbox(&self) -> &Entity<SandboxPart> {
        &self.sandbox
    }

    pub fn sandboxes(&self) -> &Entity<SandboxesPart> {
        &self.sandboxes
    }

    pub fn access(&self) -> &Entity<AccessPart> {
        &self.access
    }

    pub fn decision(&self) -> &Entity<DecisionPart> {
        &self.decision
    }

    pub fn integrations(&self) -> &Entity<IntegrationsPart> {
        &self.integrations
    }

    pub fn homebox(&self) -> &Entity<HomeboxPart> {
        &self.homebox
    }

    pub fn reflection(&self) -> &Entity<ReflectionPart> {
        &self.reflection
    }

    pub fn review(&self) -> &Entity<ReviewPart> {
        &self.review
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let project = self.project;
        let now = self
            .session
            .read(cx)
            .project(project, |p, d| {
                let mut m = SettingsModel::read(p, d)?;
                m.archived = d.project(project).is_some_and(|e| e.archived);
                Some(m)
            })
            .flatten();
        if now != self.model {
            if let (Some(name), Some((field, _))) =
                (now.as_ref().and_then(|m| m.name.as_ref()), &self.name)
                && self.model.as_ref().and_then(|m| m.name.as_ref()) != Some(name)
            {
                field.update(cx, |f, cx| f.set_text(name.clone(), cx));
            }
            self.model = now;
            cx.notify();
        }
    }

    pub fn set_archived(&mut self, archived: bool, cx: &mut Context<Self>) {
        let (client, project) = (self.client(cx), self.project);
        self.send(
            Control::Archive,
            async move { client.archive_project(project, archived).await },
            cx,
        );
    }

    pub fn open_delete(&mut self, cx: &mut Context<Self>) {
        self.outcomes.remove(&Control::Delete);
        if self.deleting.is_some() {
            self.deleting = None;
        } else {
            self.deleting = Some(DeletePrompt::default());
        }
        cx.notify();
    }

    pub fn confirm_delete(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.deleting.as_ref() else {
            return;
        };
        let (infra, repo) = (prompt.delete_remote_infra, prompt.delete_remote_repo);
        let (client, project) = (self.client(cx), self.project);
        self.send(
            Control::Delete,
            async move { client.delete_project(project, infra, repo).await },
            cx,
        );
    }

    fn send(
        &mut self,
        control: Control,
        request: impl std::future::Future<Output = Result<(), x100_client::ClientError>> + 'static,
        cx: &mut Context<Self>,
    ) {
        self.outcomes.insert(control, Outcome::Working);
        cx.notify();
        notice::run(cx, request, move |this, result, cx| {
            match result {
                Ok(()) => {
                    this.outcomes.remove(&control);
                }
                Err(outcome) => {
                    this.outcomes.insert(control, outcome);
                }
            }
            cx.notify();
        });
    }

    fn client(&self, cx: &Context<Self>) -> x100_client::Client {
        self.session.read(cx).client().clone()
    }

    pub fn set_specs(&mut self, on: bool, cx: &mut Context<Self>) {
        let (client, project) = (self.client(cx), self.project);
        self.send(
            Control::Specs,
            async move {
                client
                    .change_setting(project, SettingChange::Specs(on))
                    .await
            },
            cx,
        );
    }

    pub fn set_code_mode(&mut self, on: bool, cx: &mut Context<Self>) {
        let (client, project) = (self.client(cx), self.project);
        self.send(
            Control::CodeMode,
            async move {
                client
                    .change_setting(project, SettingChange::CodeMode(on))
                    .await
            },
            cx,
        );
    }

    pub fn allow_harness(&mut self, id: HarnessId, allowed: bool, cx: &mut Context<Self>) {
        let (client, project) = (self.client(cx), self.project);
        self.send(
            Control::Harness(id),
            async move {
                client
                    .change_setting(
                        project,
                        SettingChange::Allow {
                            harness: id,
                            allowed,
                        },
                    )
                    .await
            },
            cx,
        );
    }

    pub fn disconnect_harness(&mut self, id: HarnessId, cx: &mut Context<Self>) {
        let client = self.client(cx);
        self.send(
            Control::Harness(id),
            async move { client.disconnect_harness(id).await },
            cx,
        );
    }

    pub fn rename(&mut self, cx: &mut Context<Self>) {
        self.debounce = None;
        let Some((field, _)) = &self.name else {
            return;
        };
        let name = field.read(cx).text().trim().to_owned();
        if self.model.as_ref().and_then(|m| m.name.as_deref()) == Some(name.as_str()) {
            self.outcomes.remove(&Control::Name);
            cx.notify();
            return;
        }
        let (client, project) = (self.client(cx), self.project);
        self.send(
            Control::Name,
            async move { client.rename_project(project, name).await },
            cx,
        );
    }

    fn name_field(&mut self, initial: String, cx: &mut Context<Self>) -> AnyElement {
        let (field, _) = self.name.get_or_insert_with(|| {
            let field = cx.new(|cx| {
                let mut input = TextInput::new("Project name", false, cx);
                input.set_text(initial, cx);
                input
            });
            let sub = cx.subscribe(&field, |this, _, event, cx| match event {
                InputEvent::Changed => {
                    this.debounce = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(ui::AUTOSAVE_DEBOUNCE).await;
                        let _ = this.update(cx, |this, cx| this.rename(cx));
                    }));
                }
                InputEvent::Submit | InputEvent::Blur => this.rename(cx),
            });
            (field, sub)
        });
        div()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(6.))
            .children(self.outcomes.get(&Control::Name).map(notice::line))
            .child(ui::input_box(
                "name-field".into(),
                Some(160.),
                field.clone(),
            ))
            .into_any_element()
    }
}
