//! Settings, Homebox project: the project of the connected Homebox this project deploys to,
//! picked from a dropdown of that Homebox's projects, and Unlink.

use gpui::{Context, Entity, SharedString, Subscription, Window, div, prelude::*};
use x100_client::Change;
use x100_core::fold::ProjectPart;
use x100_core::id::ProjectId;
use x100_core::integration::HomeboxLink;
use x100_core::project::SettingChange;
use x100_proto::HomeboxProject;

use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::settings::ui;
use crate::theme;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HomeboxModel {
    /// Whether the project's remote GitHub repository (auto-pull & push) is enabled.
    pub remote_repo: bool,
    /// The recorded GitHub repository (`owner/name`), once created or published.
    pub repository: Option<String>,
    /// Whether GitHub is connected in daemon settings.
    pub github_connected: bool,
    /// Whether a Homebox is connected, and at what address.
    pub connected: Option<String>,
    pub link: Option<HomeboxLink>,
    /// The connected Homebox's projects, once it has answered.
    pub projects: Option<Vec<HomeboxProject>>,
}

pub struct HomeboxPart {
    session: Entity<Session>,
    project: ProjectId,
    model: HomeboxModel,
    menu_open: bool,
    outcome: Option<Outcome>,
    remote_outcome: Option<Outcome>,
    _subscription: Subscription,
}

impl HomeboxPart {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            let ours = match event {
                SessionEvent::Changed(Change::Project { project, changes }) => {
                    *project == this.project && changes.parts.contains(&ProjectPart::Settings)
                }
                SessionEvent::Changed(Change::Daemon(_) | Change::Reset) => true,
                _ => false,
            };
            if ours {
                this.refresh(cx);
            }
        });
        let mut part = Self {
            session,
            project,
            model: HomeboxModel::default(),
            menu_open: false,
            outcome: None,
            remote_outcome: None,
            _subscription: subscription,
        };
        part.refresh(cx);
        part
    }

    pub fn shown(&self) -> &HomeboxModel {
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
        let (remote_repo, repository, github_connected, connected, link) =
            self.client(cx).with_state(|s| {
                let github_connected = s.daemon.settings().github.is_some();
                let connected = s
                    .daemon
                    .settings()
                    .homebox
                    .as_ref()
                    .map(|c| c.address.clone());
                let p = s.projects.get(&project).and_then(|p| p.project());
                let remote_repo = p.is_some_and(|p| p.settings.remote_repo);
                let repository = p.and_then(|p| p.repository.clone());
                let link = p.and_then(|p| p.homebox.clone());
                (remote_repo, repository, github_connected, connected, link)
            });
        if (
            remote_repo,
            &repository,
            github_connected,
            &connected,
            &link,
        ) == (
            self.model.remote_repo,
            &self.model.repository,
            self.model.github_connected,
            &self.model.connected,
            &self.model.link,
        ) {
            return;
        }
        let another = connected != self.model.connected;
        self.model.remote_repo = remote_repo;
        self.model.repository = repository;
        self.model.github_connected = github_connected;
        self.model.connected = connected;
        self.model.link = link;
        if another {
            self.model.projects = None;
            if self.model.connected.is_some() {
                self.load(cx);
            }
        }
        cx.notify();
    }

    pub fn toggle_remote_repo(&mut self, cx: &mut Context<Self>) {
        let next = !self.model.remote_repo;
        let (client, project) = (self.client(cx), self.project);
        self.remote_outcome = Some(Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move {
                client
                    .change_setting(project, SettingChange::RemoteRepo(next))
                    .await
            },
            |this, result, cx| {
                this.remote_outcome = result.err();
                cx.notify();
            },
        );
    }

    /// Asks the daemon for the connected Homebox's projects.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        let client = self.client(cx);
        notice::run(
            cx,
            async move { client.homebox_projects().await },
            |this, result, cx| {
                match result {
                    Ok(listed) => this.model.projects = Some(listed.projects),
                    Err(o) => this.outcome = Some(o),
                }
                cx.notify();
            },
        );
    }

    pub fn link(&mut self, index: usize, cx: &mut Context<Self>) {
        self.menu_open = false;
        let Some(chosen) = self
            .model
            .projects
            .as_ref()
            .and_then(|all| all.get(index))
            .map(|p| p.repo_full_name.clone())
        else {
            return;
        };
        let (client, project) = (self.client(cx), self.project);
        self.outcome = Some(Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move { client.link_homebox(project, chosen, None).await },
            |this, result, cx| {
                this.outcome = result.err();
                cx.notify();
            },
        );
    }

    pub fn unlink(&mut self, cx: &mut Context<Self>) {
        self.menu_open = false;
        let (client, project) = (self.client(cx), self.project);
        self.outcome = Some(Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move { client.unlink_homebox(project).await },
            |this, result, cx| {
                this.outcome = result.err();
                cx.notify();
            },
        );
    }
}

impl Render for HomeboxPart {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let m = &self.model;
        let said = match (&m.connected, &m.link) {
            (None, None) => {
                "Not linked. Connect Homebox under Integrations to deploy there.".into()
            }
            (_, Some(l)) => format!(
                "Deploys to {} ({}), {}.",
                l.project_name, l.repo_full_name, l.environment
            ),
            (Some(_), None) => {
                "Not linked. Pick the Homebox project it deploys to, or ask the chief to deploy \
                 it and x100 makes one."
                    .into()
            }
        };
        let linked = m.link.as_ref().map(|l| l.repo_full_name.clone());
        let managed: Vec<_> = m
            .projects
            .iter()
            .flatten()
            .enumerate()
            .filter(|(_, p)| p.managed)
            .collect();

        let control = div()
            .debug_selector(|| "homebox-link".into())
            .flex()
            .items_center()
            .justify_end()
            .gap(crate::theme::px(6.))
            .children(self.outcome.as_ref().map(notice::line))
            .when(!managed.is_empty(), |d| {
                let current_label = m
                    .link
                    .as_ref()
                    .map(|l| l.project_name.clone())
                    .unwrap_or_else(|| "Select project".to_owned());
                let items = managed
                    .into_iter()
                    .map(|(i, p)| {
                        let on = linked.as_deref() == Some(p.repo_full_name.as_str());
                        ui::dropdown_option(
                            ("homebox-project", i),
                            format!("homebox-project-{}", p.name),
                            p.name.clone(),
                            on,
                            cx.listener(move |this, _, _, cx| this.link(i, cx)),
                        )
                    })
                    .collect();
                d.child(ui::dropdown(
                    "homebox-projects-trigger",
                    "homebox-projects".into(),
                    current_label,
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
                    items,
                ))
            })
            .when(
                m.projects
                    .as_ref()
                    .is_none_or(|p| p.iter().all(|x| !x.managed)),
                |d| {
                    let text = match &m.link {
                        Some(l) => l.project_name.clone(),
                        None => "Not linked".to_owned(),
                    };
                    d.child(ui::value_text(text, theme::muted()))
                },
            )
            .when(m.link.is_some(), |d| {
                d.child(
                    ui::button("homebox-unlink", "Unlink")
                        .debug_selector(|| "homebox-unlink".into())
                        .on_click(cx.listener(|this, _, _, cx| this.unlink(cx))),
                )
            });

        let remote_help = match (m.remote_repo, &m.repository, m.github_connected) {
            (true, Some(repo), _) => format!(
                "Syncing main with {repo} (auto-pull and push enabled). Required for Homebox and \
                 cloud deployments."
            ),
            (true, None, _) => {
                "Auto-pull and push enabled. Required for Homebox and cloud deployments.".into()
            }
            (false, Some(repo), _) => format!(
                "Off (auto-pull and push paused; repository {repo} kept). Enable to resume sync \
                 and allow cloud deployments."
            ),
            (false, None, true) => {
                "Off. Turning on creates a private GitHub repository via your GitHub integration \
                 and enables auto-pull and push. Required for Homebox and cloud deployments."
                    .into()
            }
            (false, None, false) => {
                "Off. Connect GitHub under Integrations first; turning on creates a private \
                 GitHub repository and enables auto-pull and push."
                    .into()
            }
        };
        let remote_label = match (m.remote_repo, &m.repository) {
            (true, Some(repo)) => format!("{repo} (auto-sync)"),
            (true, None) => "On (auto-sync)".into(),
            (false, Some(repo)) => format!("{repo} (paused)"),
            (false, None) => "Off".into(),
        };
        let remote_control = div()
            .debug_selector(|| "remote-repo".into())
            .flex()
            .items_center()
            .justify_end()
            .gap(crate::theme::px(8.))
            .children(self.remote_outcome.as_ref().map(notice::line))
            .child(ui::value_text(remote_label, theme::muted()))
            .child(
                ui::toggle("remote-repo-toggle", m.remote_repo, false)
                    .debug_selector(|| "remote-repo-toggle".into())
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_remote_repo(cx))),
            );

        div()
            .flex()
            .flex_col()
            .child(ui::section_heading("deploy", "Deployment", None, None))
            .child(ui::card(vec![
                ui::row(
                    "help-remote-repo",
                    "Remote repository",
                    Some(SharedString::from(remote_help)),
                    remote_control,
                )
                .into_any_element(),
                ui::row(
                    "help-homebox-project",
                    "Homebox project",
                    Some(SharedString::from(said)),
                    control,
                )
                .into_any_element(),
            ]))
    }
}
