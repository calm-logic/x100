mod access;
mod credentials;
mod daemon;
mod decision;
mod environments;
mod homebox;
mod integrations;
mod objective;
mod reflection;
mod review;
mod sandbox;
mod sandboxes;
pub(crate) mod ui;

use std::collections::HashMap;
use std::path::PathBuf;

use crate::zoom::px;
use gpui::{
    AnyElement, Context, Entity, SharedString, Subscription, Task, Window, div, prelude::*,
};
use x100_client::Change;
use x100_core::action::AskMeAbout;
use x100_core::effort::{Effort, EffortRange};
use x100_core::fold::{DaemonState, ProjectPart, ProjectState};
use x100_core::harness::HarnessProvider;
use x100_core::id::{HarnessId, ProjectId};
use x100_core::money::Money;
use x100_core::project::SettingChange;
use x100_proto::{ConnectAuth, Secret};

pub use access::{AccessPart, GrantLine};
pub use credentials::{CredentialModel, Credentials};
pub use daemon::DaemonSettingsView;
pub use decision::{DecisionPart, DecisionPartModel};
pub use homebox::{HomeboxModel, HomeboxPart};
pub use integrations::{IntegrationsModel, IntegrationsPart};
pub use objective::{ObjectiveModel, ObjectivePart};
pub use reflection::{Reflected, ReflectionPart};
pub use review::{ReviewModel, ReviewPart};
pub use sandbox::{SandboxModel, SandboxPart};
pub use sandboxes::SandboxesPart;

use crate::input::{InputEvent, TextInput};
use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::{theme, words};

const ASK: [AskMeAbout; 4] = [
    AskMeAbout::Nothing,
    AskMeAbout::HighRiskOnly,
    AskMeAbout::MediumAndUp,
    AskMeAbout::EveryDecision,
];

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
    pub code_dir: Option<String>,
    pub archived: bool,
    pub remote_infra: Option<String>,
    pub remote_repo: Option<String>,
    pub ask: AskMeAbout,
    pub budget: Money,
    pub effort: EffortRange,
    pub harnesses: Vec<HarnessChoice>,
    pub after_merge: String,
    pub specs: bool,
    pub spec_dir: String,
    pub max_delegation_depth: u32,
    pub max_open_children: u32,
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
            code_dir: project.code_dir.as_ref().map(|d| d.display().to_string()),
            archived: false,
            remote_infra,
            remote_repo,
            ask: project.settings.ask_me_about,
            budget: project.settings.budget,
            effort: project.settings.effort,
            harnesses,
            after_merge: after_merge_words(project),
            specs: project.settings.specs,
            spec_dir: project.settings.spec_dir.clone(),
            max_delegation_depth: project.settings.max_delegation_depth,
            max_open_children: project.settings.max_open_children,
        })
    }
}

fn after_merge_words(project: &x100_core::fold::Project) -> String {
    use x100_client::words as w;
    let Some(setting) = &project.settings.after_merge else {
        return "None".to_owned();
    };
    let mut out = w::after_merge(setting);
    if let Some((run, _)) = &project.after_merge.running {
        out.push_str(&format!(
            ". Running on main at {}",
            &run.commit.0[..run.commit.0.len().min(10)]
        ));
    } else if let Some(last) = &project.after_merge.last {
        out.push_str(&format!(
            ". Last run on main at {} {}",
            &last.commit.0[..last.commit.0.len().min(10)],
            w::after_merge_outcome(&last.outcome)
        ));
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Control {
    Name,
    Ask,
    Specs,
    Budget,
    Effort,
    DelegationDepth,
    OpenChildren,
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
    Ask,
    EffortMin,
    EffortMax,
    ConnectProvider,
    ConnectAuth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuthKind {
    Login,
    ApiKey,
}

impl AuthKind {
    fn label(self) -> &'static str {
        match self {
            AuthKind::Login => "Local login",
            AuthKind::ApiKey => "API key",
        }
    }
}

struct ConnectForm {
    provider: HarnessProvider,
    auth: AuthKind,
    label: Entity<TextInput>,
    login_dir: Option<PathBuf>,
    api_key: Entity<TextInput>,
    _submit_key: Subscription,
}

impl ConnectForm {
    fn new(cx: &mut Context<SettingsView>) -> Self {
        let provider = HarnessProvider::ClaudeCode;
        let label = cx.new(|cx| TextInput::new("Optional, e.g. Work Max", false, cx));
        let api_key = cx.new(|cx| TextInput::new("API key", false, cx).masked());
        let submit_key = cx.subscribe(&api_key, |this, _, event, cx| {
            if *event == InputEvent::Submit {
                this.submit_connect(cx);
            }
        });
        Self {
            provider,
            auth: AuthKind::Login,
            label,
            login_dir: None,
            api_key,
            _submit_key: submit_key,
        }
    }
}

pub struct SettingsView {
    session: Entity<Session>,
    project: ProjectId,
    model: Option<SettingsModel>,
    fields: HashMap<Control, (Entity<TextInput>, Subscription)>,
    debounces: HashMap<Control, Task<()>>,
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
    objective: Entity<ObjectivePart>,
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
                        && [
                            ProjectPart::Settings,
                            ProjectPart::Team,
                            ProjectPart::Budget,
                        ]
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
        let objective = cx.new(|cx| ObjectivePart::new(session.clone(), project, cx));
        let review = cx.new(|cx| ReviewPart::new(session.clone(), project, cx));
        let sandboxes = cx.new(|cx| SandboxesPart::new(session.clone(), project, cx));
        let environments =
            cx.new(|cx| environments::EnvironmentsPart::new(session.clone(), project, cx));
        let access = cx.new(|cx| AccessPart::new(session.clone(), project, cx));
        let mut view = Self {
            session,
            project,
            model: None,
            fields: HashMap::new(),
            debounces: HashMap::new(),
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
            objective,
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

    pub fn objective(&self) -> &Entity<ObjectivePart> {
        &self.objective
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
            let old = self
                .model
                .replace(now.clone().unwrap_or_else(|| SettingsModel {
                    name: None,
                    code_dir: None,
                    archived: false,
                    remote_infra: None,
                    remote_repo: None,
                    ask: AskMeAbout::HighRiskOnly,
                    budget: Money::ZERO,
                    effort: EffortRange::FULL,
                    harnesses: Vec::new(),
                    after_merge: String::new(),
                    specs: false,
                    spec_dir: String::new(),
                    max_delegation_depth: 0,
                    max_open_children: 0,
                }));
            self.model = now;
            self.sync_fields(old.as_ref(), cx);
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

    fn current_field_text(&self, control: Control) -> Option<String> {
        let m = self.model.as_ref()?;
        match control {
            Control::Name => m.name.clone(),
            Control::Budget => Some(words::money(m.budget)),
            Control::DelegationDepth => Some(m.max_delegation_depth.to_string()),
            Control::OpenChildren => Some(m.max_open_children.to_string()),
            _ => None,
        }
    }

    fn sync_fields(&self, old: Option<&SettingsModel>, cx: &mut Context<Self>) {
        let Some(m) = &self.model else {
            return;
        };
        if let (Some(name), Some((field, _))) = (&m.name, self.fields.get(&Control::Name))
            && old.and_then(|o| o.name.as_deref()) != Some(name.as_str())
        {
            let name = name.clone();
            field.update(cx, |f, cx| f.set_text(name, cx));
        }
        if let Some((field, _)) = self.fields.get(&Control::Budget)
            && old.map(|o| o.budget) != Some(m.budget)
        {
            let amount = words::money(m.budget);
            field.update(cx, |f, cx| f.set_text(amount, cx));
        }
        for (control, now, was) in [
            (
                Control::DelegationDepth,
                m.max_delegation_depth,
                old.map(|o| o.max_delegation_depth),
            ),
            (
                Control::OpenChildren,
                m.max_open_children,
                old.map(|o| o.max_open_children),
            ),
        ] {
            if let Some((field, _)) = self.fields.get(&control)
                && was != Some(now)
            {
                field.update(cx, |f, cx| f.set_text(now.to_string(), cx));
            }
        }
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
                    if let (Some(text), Some((field, _))) =
                        (this.current_field_text(control), this.fields.get(&control))
                    {
                        field.update(cx, |f, cx| f.set_text(text, cx));
                    }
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

    pub fn set_ask(&mut self, level: AskMeAbout, cx: &mut Context<Self>) {
        self.open_menu = None;
        let (client, project) = (self.client(cx), self.project);
        self.send(
            Control::Ask,
            async move {
                client
                    .change_setting(project, SettingChange::AskMeAbout(level))
                    .await
            },
            cx,
        );
    }

    pub fn change_effort(&mut self, range: EffortRange, cx: &mut Context<Self>) {
        self.open_menu = None;
        let (client, project) = (self.client(cx), self.project);
        self.send(
            Control::Effort,
            async move {
                client
                    .change_setting(project, SettingChange::Effort(range))
                    .await
            },
            cx,
        );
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

    fn open_connect(&mut self, cx: &mut Context<Self>) {
        if self.connecting.is_some() {
            self.connecting = None;
            self.outcomes.remove(&Control::ConnectHarness);
        } else {
            self.connecting = Some(ConnectForm::new(cx));
            self.outcomes.remove(&Control::ConnectHarness);
        }
        cx.notify();
    }

    fn set_connect_provider(&mut self, provider: HarnessProvider, cx: &mut Context<Self>) {
        self.open_menu = None;
        if let Some(form) = &mut self.connecting {
            form.provider = provider;
        }
        cx.notify();
    }

    fn set_connect_auth(&mut self, auth: AuthKind, cx: &mut Context<Self>) {
        self.open_menu = None;
        if let Some(form) = &mut self.connecting {
            form.auth = auth;
        }
        cx.notify();
    }

    fn pick_connect_login_dir(&mut self, cx: &mut Context<Self>) {
        let chosen = crate::platform::choose_folder(cx, "Choose CLI login directory");
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update(cx, |view, cx| {
                match chosen {
                    Ok(Some(path)) => {
                        if let Some(form) = &mut view.connecting {
                            form.login_dir = Some(path);
                        }
                        view.outcomes.remove(&Control::ConnectHarness);
                    }
                    Ok(None) => {}
                    Err(e) => {
                        view.outcomes.insert(
                            Control::ConnectHarness,
                            Outcome::Failed(format!("Could not open folder picker: {e}")),
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn submit_connect(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.connecting else {
            return;
        };
        let provider = form.provider;
        let label = {
            let text = form.label.read(cx).text().trim().to_owned();
            (!text.is_empty()).then_some(text)
        };
        let auth = match form.auth {
            AuthKind::Login => {
                let Some(dir) = &form.login_dir else {
                    self.outcomes.insert(
                        Control::ConnectHarness,
                        Outcome::Failed("Choose the login directory.".into()),
                    );
                    cx.notify();
                    return;
                };
                ConnectAuth::Login {
                    dir: dir.display().to_string(),
                }
            }
            AuthKind::ApiKey => {
                let key = form.api_key.read(cx).text().trim().to_owned();
                if key.is_empty() {
                    self.outcomes.insert(
                        Control::ConnectHarness,
                        Outcome::Failed("Paste the provider's API key.".into()),
                    );
                    cx.notify();
                    return;
                }
                ConnectAuth::ApiKey {
                    key: Secret::new(key),
                }
            }
        };
        let client = self.client(cx);
        self.outcomes
            .insert(Control::ConnectHarness, Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move {
                client
                    .connect_harness(provider, label, auth)
                    .await
                    .map(drop)
            },
            |this, result, cx| {
                match result {
                    Ok(()) => {
                        this.connecting = None;
                        this.outcomes.remove(&Control::ConnectHarness);
                    }
                    Err(outcome) => {
                        this.outcomes.insert(Control::ConnectHarness, outcome);
                    }
                }
                cx.notify();
            },
        );
    }

    pub fn rename(&mut self, cx: &mut Context<Self>) {
        self.debounces.remove(&Control::Name);
        let Some((field, _)) = self.fields.get(&Control::Name) else {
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

    pub fn apply_budget(&mut self, control: Control, cx: &mut Context<Self>) {
        self.debounces.remove(&control);
        if control == Control::Name {
            return self.rename(cx);
        }
        if matches!(control, Control::DelegationDepth | Control::OpenChildren) {
            return self.apply_bound(control, cx);
        }
        if control != Control::Budget {
            return;
        }
        let Some((field, _)) = self.fields.get(&control) else {
            return;
        };
        let Some(money) = words::parse_money(field.read(cx).text()) else {
            self.outcomes.insert(
                control,
                Outcome::Failed("Enter an amount in dollars, such as 25 or 12.50.".into()),
            );
            cx.notify();
            return;
        };
        if self.model.as_ref().map(|m| m.budget) == Some(money) {
            self.outcomes.remove(&control);
            cx.notify();
            return;
        }
        let (client, project) = (self.client(cx), self.project);
        self.send(
            control,
            async move {
                client
                    .change_setting(project, SettingChange::Budget(money))
                    .await
            },
            cx,
        );
    }

    fn apply_bound(&mut self, control: Control, cx: &mut Context<Self>) {
        let Some((field, _)) = self.fields.get(&control) else {
            return;
        };
        let Some(n) = field
            .read(cx)
            .text()
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|n| *n > 0)
        else {
            self.outcomes.insert(
                control,
                Outcome::Failed("Enter a whole number, 1 or more.".into()),
            );
            cx.notify();
            return;
        };
        if self.current_field_text(control) == Some(n.to_string()) {
            self.outcomes.remove(&control);
            cx.notify();
            return;
        }
        let change = match control {
            Control::DelegationDepth => SettingChange::MaxDelegationDepth(n),
            _ => SettingChange::MaxOpenChildren(n),
        };
        let (client, project) = (self.client(cx), self.project);
        self.send(
            control,
            async move { client.change_setting(project, change).await },
            cx,
        );
    }

    fn schedule_save(&mut self, control: Control, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ui::AUTOSAVE_DEBOUNCE).await;
            let _ = this.update(cx, |this, cx| this.apply_budget(control, cx));
        });
        self.debounces.insert(control, task);
    }

    fn field(
        &mut self,
        control: Control,
        initial: String,
        cx: &mut Context<Self>,
    ) -> Entity<TextInput> {
        if let Some((field, _)) = self.fields.get(&control) {
            return field.clone();
        }
        let placeholder = match control {
            Control::Name => "Project name",
            Control::DelegationDepth | Control::OpenChildren => "1",
            _ => "$0.00",
        };
        let field = cx.new(|cx| {
            let mut input = TextInput::new(placeholder, false, cx);
            input.set_text(initial, cx);
            input
        });
        let sub = cx.subscribe(&field, move |this, _, event, cx| match event {
            InputEvent::Changed => this.schedule_save(control, cx),
            InputEvent::Submit | InputEvent::Blur => this.apply_budget(control, cx),
        });
        self.fields.insert(control, (field.clone(), sub));
        field
    }

    fn amount(
        &mut self,
        control: Control,
        id: String,
        current: String,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let field = self.field(control, current, cx);
        let field_id = format!("{id}-field");
        div()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(6.))
            .children(self.outcomes.get(&control).map(notice::line))
            .child(ui::input_box(field_id, Some(width), field))
            .into_any_element()
    }

    fn effort_dropdown(
        &self,
        end: OpenMenu,
        range: EffortRange,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (key, now) = match end {
            OpenMenu::EffortMin => ("effort-min", range.min()),
            _ => ("effort-max", range.max()),
        };
        ui::dropdown(
            key,
            key.into(),
            words::effort(now),
            100.,
            self.open_menu == Some(end),
            cx.listener(move |this, _, _, cx| {
                this.open_menu = Some(end);
                cx.notify();
            }),
            cx.listener(|this, _, _, cx| {
                this.open_menu = None;
                cx.notify();
            }),
            Effort::ALL
                .into_iter()
                .enumerate()
                .map(|(i, effort)| {
                    let wanted = match end {
                        OpenMenu::EffortMin => EffortRange::new(effort, range.max().max(effort)),
                        _ => EffortRange::new(range.min().min(effort), effort),
                    }
                    .unwrap_or(range);
                    ui::dropdown_option(
                        (key, i),
                        format!("{key}-{i}"),
                        words::effort(effort),
                        effort == now,
                        cx.listener(move |this, _, _, cx| this.change_effort(wanted, cx)),
                    )
                })
                .collect(),
        )
        .into_any_element()
    }

    fn render_connect_form(&self, form: &ConnectForm, cx: &mut Context<Self>) -> AnyElement {
        let provider_menu = ui::dropdown(
            "connect-provider-trigger",
            "connect-provider".into(),
            form.provider.name(),
            135.,
            self.open_menu == Some(OpenMenu::ConnectProvider),
            cx.listener(|this, _, _, cx| {
                this.open_menu = Some(OpenMenu::ConnectProvider);
                cx.notify();
            }),
            cx.listener(|this, _, _, cx| {
                this.open_menu = None;
                cx.notify();
            }),
            HarnessProvider::ALL
                .into_iter()
                .enumerate()
                .map(|(i, p)| {
                    ui::dropdown_option(
                        ("connect-provider", i),
                        format!("connect-provider-{i}"),
                        p.name(),
                        p == form.provider,
                        cx.listener(move |this, _, _, cx| this.set_connect_provider(p, cx)),
                    )
                })
                .collect(),
        );
        let auth_menu = ui::dropdown(
            "connect-auth-trigger",
            "connect-auth".into(),
            form.auth.label(),
            135.,
            self.open_menu == Some(OpenMenu::ConnectAuth),
            cx.listener(|this, _, _, cx| {
                this.open_menu = Some(OpenMenu::ConnectAuth);
                cx.notify();
            }),
            cx.listener(|this, _, _, cx| {
                this.open_menu = None;
                cx.notify();
            }),
            [AuthKind::Login, AuthKind::ApiKey]
                .into_iter()
                .enumerate()
                .map(|(i, a)| {
                    ui::dropdown_option(
                        ("connect-auth", i),
                        format!("connect-auth-{i}"),
                        a.label(),
                        a == form.auth,
                        cx.listener(move |this, _, _, cx| this.set_connect_auth(a, cx)),
                    )
                })
                .collect(),
        );
        let cred_row = match form.auth {
            AuthKind::Login => ui::row(
                "connect-dir-help",
                "Login directory",
                Some(SharedString::from(
                    "Directory holding the CLI login session (for example ~/.claude-work). Point \
                     the CLI there once to sign in to another subscription.",
                )),
                ui::folder_picker(
                    "connect-login-dir-pick",
                    "connect-login-dir".into(),
                    form.login_dir.as_ref().map(|p| p.display().to_string()),
                    form.provider.default_login_hint(),
                    220.,
                    cx.listener(|this, _, _, cx| this.pick_connect_login_dir(cx)),
                    Some((
                        "connect-login-dir-clear".into(),
                        Box::new(cx.listener(|this, _, _, cx| {
                            if let Some(form) = &mut this.connecting {
                                form.login_dir = None;
                            }
                            cx.notify();
                        })),
                    )),
                ),
            ),
            AuthKind::ApiKey => ui::row(
                "connect-key-help",
                "API key",
                Some(SharedString::from(
                    "Stored in x100's vault, scoped to the provider's API host, and never shown.",
                )),
                ui::input_box("connect-api-key".into(), Some(220.), form.api_key.clone()),
            ),
        };
        let rows = vec![
            ui::row(
                "connect-provider-help",
                "Provider",
                Some(SharedString::from(
                    "Connect another Claude Code, Codex or Antigravity account for multi-account handover.",
                )),
                provider_menu,
            )
            .into_any_element(),
            ui::row(
                "connect-auth-help",
                "Auth method",
                Some(SharedString::from(
                    "Use a local subscription login directory or an API key in the vault.",
                )),
                auth_menu,
            )
            .into_any_element(),
            ui::row(
                "connect-label-help",
                "Account label",
                Some(SharedString::from(
                    "Optional name shown beside the provider to tell multiple accounts apart.",
                )),
                ui::input_box("connect-label".into(), Some(220.), form.label.clone()),
            )
            .into_any_element(),
            cred_row.into_any_element(),
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(6.))
                .py(px(7.))
                .children(self.outcomes.get(&Control::ConnectHarness).map(notice::line))
                .child(
                    ui::button("connect-cancel", "Cancel")
                        .debug_selector(|| "connect-cancel".into())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.connecting = None;
                            this.outcomes.remove(&Control::ConnectHarness);
                            cx.notify();
                        })),
                )
                .child(
                    ui::primary_button("connect-submit", "Connect")
                        .debug_selector(|| "connect-submit".into())
                        .on_click(cx.listener(|this, _, _, cx| this.submit_connect(cx))),
                )
                .into_any_element(),
        ];
        div().mb(px(6.)).child(ui::card(rows)).into_any_element()
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = div()
            .id("settings")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .px(px(16.))
            .pb(px(20.));
        let Some(m) = self.model.clone() else {
            return page;
        };
        let outcome = |s: &Self, c: Control| s.outcomes.get(&c).map(notice::line);

        let name = match &m.name {
            Some(name) => ui::row(
                "help-name",
                "Name",
                Some(SharedString::from(format!(
                    "Current name: {name}. Renaming never moves the code directory."
                ))),
                self.amount(Control::Name, "name".into(), name.clone(), 160., cx),
            ),
            None => ui::row(
                "help-name",
                "Name",
                Some(SharedString::from(
                    "The project lead names the project once it knows what it is.",
                )),
                ui::value_text("None yet", theme::muted()),
            ),
        };
        let code = ui::row(
            "help-code-dir",
            "Code directory",
            Some(SharedString::from(
                "Created when the project is set up. Renaming never moves it.",
            )),
            ui::value_text(
                m.code_dir.clone().unwrap_or_else(|| "None yet".to_owned()),
                theme::muted(),
            ),
        );

        let ask_dropdown = ui::dropdown(
            "ask-dropdown",
            "ask".into(),
            words::ask_me_about(m.ask),
            150.,
            self.open_menu == Some(OpenMenu::Ask),
            cx.listener(|this, _, _, cx| {
                this.open_menu = Some(OpenMenu::Ask);
                cx.notify();
            }),
            cx.listener(|this, _, _, cx| {
                this.open_menu = None;
                cx.notify();
            }),
            ASK.into_iter()
                .enumerate()
                .map(|(i, level)| {
                    ui::dropdown_option(
                        ("ask", i),
                        format!("ask-{i}"),
                        words::ask_me_about(level),
                        level == m.ask,
                        cx.listener(move |this, _, _, cx| this.set_ask(level, cx)),
                    )
                })
                .collect(),
        );
        let ask = ui::row(
            "help-ask",
            "Ask me about",
            Some(SharedString::from(
                "Which agent actions pause and wait for your approval before running.",
            )),
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(6.))
                .children(outcome(self, Control::Ask))
                .child(ask_dropdown),
        );

        let budget_now = words::money(m.budget);
        let total = self.amount(
            Control::Budget,
            "budget".into(),
            budget_now.clone(),
            120.,
            cx,
        );
        let budget = ui::row(
            "help-budget",
            "Project budget",
            Some(SharedString::from(format!(
                "Maximum total spend across the whole project, in dollars. Current: {budget_now}."
            ))),
            total,
        );

        let effort = ui::row(
            "help-effort",
            "Effort range",
            Some(SharedString::from(
                "The lowest and highest effort any agent in this project runs at. A delegation \
                 asks for an effort, and x100 keeps it inside this range.",
            )),
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(6.))
                .children(outcome(self, Control::Effort))
                .child(self.effort_dropdown(OpenMenu::EffortMin, m.effort, cx))
                .child("to")
                .child(self.effort_dropdown(OpenMenu::EffortMax, m.effort, cx)),
        );

        let depth_now = m.max_delegation_depth.to_string();
        let depth_field = self.amount(
            Control::DelegationDepth,
            "max-delegation-depth".into(),
            depth_now,
            60.,
            cx,
        );
        let depth = ui::row(
            "help-max-delegation-depth",
            "Delegation depth",
            Some(SharedString::from(
                "How many delegations below the project lead an agent may be. A delegation \
                 deeper than this is refused, naming the setting.",
            )),
            depth_field,
        );
        let open_now = m.max_open_children.to_string();
        let open_field = self.amount(
            Control::OpenChildren,
            "max-open-children".into(),
            open_now,
            60.,
            cx,
        );
        let open_children = ui::row(
            "help-max-open-children",
            "Open children per run",
            Some(SharedString::from(
                "How many delegated runs one run may have open at once. Finished ones do not \
                 count; one more is refused, naming the setting.",
            )),
            open_field,
        );

        let after_merge = ui::row(
            "help-after-merge",
            "After a merge into main",
            Some(SharedString::from(
                "The command x100 runs once its merges into main stop for a while, such as a \
                 local build or a deploy. Set it with `x100 after-merge set` or the builder's \
                 MCP; one on this machine, outside the sandbox, asks you first.",
            )),
            ui::value_text(m.after_merge.clone(), theme::muted())
                .debug_selector(|| "after-merge".into()),
        );
        let specs_on = m.specs;
        let specs = ui::row(
            "help-specs",
            "Specs",
            Some(SharedString::from(x100_client::words::specs_help(
                &m.spec_dir,
            ))),
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(6.))
                .children(outcome(self, Control::Specs))
                .child(
                    ui::toggle("project-specs", specs_on, false)
                        .debug_selector(|| "project-specs".into())
                        .on_click(cx.listener(move |this, _, _, cx| this.set_specs(!specs_on, cx))),
                ),
        );
        let project_rows = vec![
            name.into_any_element(),
            code.into_any_element(),
            ask.into_any_element(),
            specs.into_any_element(),
            budget.into_any_element(),
            effort.into_any_element(),
            depth.into_any_element(),
            open_children.into_any_element(),
            after_merge.into_any_element(),
        ];

        let harness_rows: Vec<AnyElement> = m
            .harnesses
            .iter()
            .enumerate()
            .map(|(i, choice)| {
                let id = choice.id;
                let on = choice.allowed;
                let removable = choice.removable;
                ui::row(
                    ("help-harness", i),
                    choice.label.clone(),
                    Some(SharedString::from(choice.detail.clone())),
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(6.))
                        .children(outcome(self, Control::Harness(id)))
                        .when(removable, |d| {
                            d.child(
                                ui::button(("harness-disconnect", i), "Remove")
                                    .debug_selector(move || format!("harness-disconnect-{i}"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.disconnect_harness(id, cx)
                                    })),
                            )
                        })
                        .child(
                            ui::toggle(("harness-toggle", i), on, false)
                                .debug_selector(move || format!("harness-{i}"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.allow_harness(id, !on, cx)
                                })),
                        ),
                )
                .into_any_element()
            })
            .collect();

        let connect_btn = ui::icon_button("harness-add-open", "+")
            .debug_selector(|| "harness-add-open".into())
            .on_click(cx.listener(|this, _, _, cx| this.open_connect(cx)))
            .into_any_element();

        let connect_form = self
            .connecting
            .as_ref()
            .map(|form| self.render_connect_form(form, cx));

        let harnesses_body = if harness_rows.is_empty() {
            ui::card(vec![
                ui::row(
                    "help-harnesses-empty",
                    "No configured harnesses",
                    Some(SharedString::from(
                        "Click + to connect a Claude Code, Codex or Antigravity account.",
                    )),
                    ui::value_text("Click + to connect", theme::dim()),
                )
                .into_any_element(),
            ])
        } else {
            ui::card(harness_rows)
        };

        let archived = m.archived;
        let archive_label = if archived { "Unarchive" } else { "Archive" };
        let mut danger_rows = vec![
            ui::row(
                "help-project-archive",
                if archived {
                    "Archived project"
                } else {
                    "Archive project"
                },
                Some(SharedString::from(
                    "Hides the project from the sidebar's active list without deleting anything. \
                     You can view and unarchive it from the Archived section in the sidebar.",
                )),
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(6.))
                    .children(outcome(self, Control::Archive))
                    .child(
                        ui::button("project-archive", archive_label)
                            .debug_selector(|| "project-archive".into())
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.set_archived(!archived, cx)),
                            ),
                    ),
            )
            .into_any_element(),
            ui::row(
                "help-project-delete",
                "Delete project",
                Some(SharedString::from(
                    "Permanently removes this project from x100, including its skills, \
                     specs, linked files, event log, worktrees, and project secrets. Remote \
                     infrastructure and the remote GitHub repository are preserved by default.",
                )),
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(6.))
                    .children(outcome(self, Control::Delete))
                    .child(
                        ui::danger_button("project-delete-open", "Delete\u{2026}")
                            .debug_selector(|| "project-delete-open".into())
                            .on_click(cx.listener(|this, _, _, cx| this.open_delete(cx))),
                    ),
            )
            .into_any_element(),
        ];

        if let Some(prompt) = &self.deleting {
            let infra_on = prompt.delete_remote_infra;
            let repo_on = prompt.delete_remote_repo;
            let infra_hint = match &m.remote_infra {
                Some(label) => format!("Clean up remote infrastructure ({label}) first"),
                None => "Clean up remote infrastructure first (none linked)".to_owned(),
            };
            let repo_hint = match &m.remote_repo {
                Some(label) => format!("Delete remote GitHub repository ({label})"),
                None => "Delete remote GitHub repository (none linked)".to_owned(),
            };
            let has_infra = m.remote_infra.is_some();
            let has_repo = m.remote_repo.is_some();
            danger_rows.push(
                div()
                    .debug_selector(|| "project-delete-confirm-panel".into())
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .py(px(10.))
                    .pl(px(10.))
                    .border_l_2()
                    .border_color(theme::error())
                    .child(
                        div()
                            .text_size(px(theme::SMALL))
                            .text_color(theme::text())
                            .child(
                                "Deleting this project permanently removes its x100 event log, \
                                 skills, specs, linked files, worktrees, and \
                                 project-scoped credentials. By default your remote repository and \
                                 remote infrastructure are left untouched.",
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .when(!has_infra, |d| d.opacity(0.5))
                            .child(
                                ui::checkbox("delete-remote-infra", infra_on)
                                    .debug_selector(|| "delete-remote-infra".into())
                                    .when(has_infra, |d| {
                                        d.on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(p) = &mut this.deleting {
                                                p.delete_remote_infra = !p.delete_remote_infra;
                                            }
                                            cx.notify();
                                        }))
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::SMALL))
                                    .text_color(theme::body())
                                    .child(infra_hint),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .when(!has_repo, |d| d.opacity(0.5))
                            .child(
                                ui::checkbox("delete-remote-repo", repo_on)
                                    .debug_selector(|| "delete-remote-repo".into())
                                    .when(has_repo, |d| {
                                        d.on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(p) = &mut this.deleting {
                                                p.delete_remote_repo = !p.delete_remote_repo;
                                            }
                                            cx.notify();
                                        }))
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::SMALL))
                                    .text_color(theme::body())
                                    .child(repo_hint),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(6.))
                            .pt(px(4.))
                            .child(
                                ui::button("project-delete-cancel", "Cancel")
                                    .debug_selector(|| "project-delete-cancel".into())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.deleting = None;
                                        this.outcomes.remove(&Control::Delete);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                ui::danger_button("project-delete-confirm", "Confirm delete")
                                    .debug_selector(|| "project-delete-confirm".into())
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.confirm_delete(cx)),
                                    ),
                            ),
                    )
                    .into_any_element(),
            );
        }

        page.child(ui::section_heading("project", "Project", None, None))
            .child(ui::card(project_rows))
            .child(self.review.clone())
            .child(self.objective.clone())
            .child(ui::section_heading(
                "harnesses",
                "Harnesses",
                Some(SharedString::from(
                    "Configured provider accounts, one per account. Enable multiple accounts \
                     (such as multiple Pro/Max subscriptions) for seamless handover. For each \
                     task x100 picks the cheapest model on an allowed harness that meets the \
                     effort needed.",
                )),
                Some(connect_btn),
            ))
            .children(connect_form)
            .child(harnesses_body)
            .child(self.reflection.clone())
            .child(self.homebox.clone())
            .child(self.sandbox.clone())
            .child(self.sandboxes.clone())
            .child(self.access.clone())
            .child(self.environments.clone())
            .child(self.decision.clone())
            .child(self.integrations.clone())
            .child(self.credentials.clone())
            .child(ui::section_heading(
                "lifecycle",
                "Archive & delete",
                Some(SharedString::from(
                    "Hide this project from the sidebar or permanently remove it and its local \
                     x100 data.",
                )),
                None,
            ))
            .child(ui::card(danger_rows))
            .child(
                div()
                    .debug_selector(|| "version-tag".into())
                    .pt(px(14.))
                    .flex()
                    .justify_center()
                    .text_size(px(theme::TINY))
                    .text_color(theme::dim())
                    .child(self.version_tag.clone()),
            )
    }
}
