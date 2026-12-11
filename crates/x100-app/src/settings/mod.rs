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
use x100_core::action::AskMeAbout;
use x100_core::effort::{Effort, EffortRange};
use x100_core::fold::{DaemonState, ProjectPart, ProjectState};
use x100_core::id::{HarnessId, ProjectId};
use x100_core::money::Money;
use x100_core::project::SettingChange;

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
}
