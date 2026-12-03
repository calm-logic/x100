//! Settings, Integrations: Homebox, where projects are deployed, and GitHub, where their code is
//! hosted so Homebox can deploy it.

use gpui::{AnyElement, Context, Entity, SharedString, Subscription, Window, div, prelude::*, px};
use x100_client::Change;
use x100_core::fold::DaemonState;
use x100_core::integration::{GitHubConnection, GitHubWay, HomeboxConnection, HomeboxWay};
use x100_proto::{GitHubConnecting, GitHubMethod, Integration, IntegrationList};

use crate::input::{InputEvent, TextInput};
use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::settings::ui;
use crate::theme;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IntegrationsModel {
    pub homebox: Option<HomeboxConnection>,
    pub github: Option<GitHubConnection>,
    /// `None` until the daemon has said.
    pub found: Option<IntegrationList>,
}

impl IntegrationsModel {
    fn read(daemon: &DaemonState, found: Option<IntegrationList>) -> IntegrationsModel {
        IntegrationsModel {
            homebox: daemon.settings().homebox.clone(),
            github: daemon.settings().github.clone(),
            found,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpenMenu {
    Homebox,
    GitHub,
}

pub struct IntegrationsPart {
    session: Entity<Session>,
    model: IntegrationsModel,
    homebox_way: Option<HomeboxWay>,
    confirming: bool,
    address: Entity<TextInput>,
    key: Entity<TextInput>,
    github_way: Option<GitHubMethod>,
    github_code: Option<(String, String)>,
    open_menu: Option<OpenMenu>,
    homebox_outcome: Option<Outcome>,
    github_outcome: Option<Outcome>,
    gitlab_outcome: Option<Outcome>,
    _submit: Subscription,
    _subscription: Subscription,
}

impl IntegrationsPart {
    pub fn new(session: Entity<Session>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            if matches!(
                event,
                SessionEvent::Changed(Change::Daemon(_) | Change::Reset)
            ) {
                this.refresh(cx);
            }
        });
        let model = session
            .read(cx)
            .client()
            .with_state(|s| IntegrationsModel::read(&s.daemon, None));
        let address = cx.new(|cx| TextInput::new("https://homebox.example.com", false, cx));
        let (key, submit) = key_field(cx);
        let mut part = Self {
            session,
            model,
            homebox_way: None,
            confirming: false,
            address,
            key,
            github_way: None,
            github_code: None,
            open_menu: None,
            homebox_outcome: None,
            github_outcome: None,
            gitlab_outcome: None,
            _submit: submit,
            _subscription: subscription,
        };
        part.look(cx);
        part
    }

    pub fn shown(&self) -> &IntegrationsModel {
        &self.model
    }

    /// The Homebox way the part offers now: the builder's pick, or the daemon's default.
    pub fn homebox_way(&self) -> HomeboxWay {
        self.homebox_way
            .or(self.model.found.as_ref().map(|f| f.homebox.default_way))
            .unwrap_or(HomeboxWay::Address)
    }

    pub fn github_way(&self) -> Option<GitHubMethod> {
        self.github_way
            .or(self.model.found.as_ref().and_then(|f| f.github.default_way))
    }

    pub fn confirming(&self) -> bool {
        self.confirming
    }

    pub fn homebox_outcome(&self) -> Option<&Outcome> {
        self.homebox_outcome.as_ref()
    }

    pub fn github_outcome(&self) -> Option<&Outcome> {
        self.github_outcome.as_ref()
    }

    pub fn github_code(&self) -> Option<&(String, String)> {
        self.github_code.as_ref()
    }

    /// What the key field holds now; empty once the daemon has taken a key.
    pub fn key_text(&self, cx: &gpui::App) -> String {
        self.key.read(cx).text().to_owned()
    }

    fn client(&self, cx: &Context<Self>) -> x100_client::Client {
        self.session.read(cx).client().clone()
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let found = self.model.found.clone();
        let now = self
            .session
            .read(cx)
            .client()
            .with_state(|s| IntegrationsModel::read(&s.daemon, found));
        if now != self.model {
            self.model = now;
            cx.notify();
        }
    }

    pub fn look(&mut self, cx: &mut Context<Self>) {
        let client = self.client(cx);
        notice::run(
            cx,
            async move { client.list_integrations().await },
            |this, result, cx| {
                match result {
                    Ok(found) => this.model.found = Some(found),
                    Err(o) => this.homebox_outcome = Some(o),
                }
                cx.notify();
            },
        );
    }

    pub fn choose_homebox(&mut self, way: HomeboxWay, cx: &mut Context<Self>) {
        self.open_menu = None;
        self.homebox_way = Some(way);
        self.confirming = false;
        self.homebox_outcome = None;
        cx.notify();
    }

    pub fn choose_github(&mut self, way: GitHubMethod, cx: &mut Context<Self>) {
        self.open_menu = None;
        self.github_way = Some(way);
        self.github_outcome = None;
        cx.notify();
    }

    pub fn use_local(&mut self, cx: &mut Context<Self>) {
        self.confirming = true;
        cx.notify();
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.confirming = false;
        cx.notify();
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        let client = self.client(cx);
        self.confirming = false;
        self.homebox_outcome = Some(Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move { client.connect_local_homebox().await },
            |this, result, cx| {
                this.homebox_outcome = result.err();
                cx.notify();
            },
        );
    }

    pub fn connect_address(&mut self, cx: &mut Context<Self>) {
        let address = self.address.read(cx).text().trim().to_owned();
        let key = self.key.read(cx).text().trim().to_owned();
        if address.is_empty() || key.is_empty() {
            self.homebox_outcome = Some(Outcome::Failed(
                "Give Homebox's address and an API key made there.".into(),
            ));
            cx.notify();
            return;
        }
        let client = self.client(cx);
        self.homebox_outcome = Some(Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move { client.connect_homebox_at(address, key).await },
            |this, result, cx| {
                match result {
                    Ok(_) => {
                        let (key, submit) = key_field(cx);
                        this.key = key;
                        this._submit = submit;
                        this.homebox_outcome = None;
                    }
                    Err(o) => this.homebox_outcome = Some(o),
                }
                cx.notify();
            },
        );
    }

    pub fn connect_github(&mut self, cx: &mut Context<Self>) {
        let Some(way) = self.github_way() else {
            return;
        };
        let client = self.client(cx);
        self.github_outcome = Some(Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move { client.connect_github(way).await },
            |this, result, cx| {
                match result {
                    Ok(GitHubConnecting::Approve {
                        user_code,
                        verification_uri,
                    }) => {
                        this.github_code = Some((user_code, verification_uri));
                        this.github_outcome = None;
                    }
                    Ok(GitHubConnecting::Connected { .. }) => this.github_outcome = None,
                    Err(o) => this.github_outcome = Some(o),
                }
                cx.notify();
            },
        );
    }

    pub fn disconnect(&mut self, which: Integration, cx: &mut Context<Self>) {
        let client = self.client(cx);
        let outcome = Some(Outcome::Working);
        match which {
            Integration::Homebox => self.homebox_outcome = outcome,
            Integration::GitLab => self.gitlab_outcome = outcome,
            Integration::GitHub => {
                self.github_outcome = outcome;
                self.github_code = None;
            }
        }
        cx.notify();
        notice::run(
            cx,
            async move { client.disconnect_integration(which).await },
            move |this, result, cx| {
                match which {
                    Integration::Homebox => this.homebox_outcome = result.err(),
                    Integration::GitLab => this.gitlab_outcome = result.err(),
                    Integration::GitHub => this.github_outcome = result.err(),
                }
                this.look(cx);
                cx.notify();
            },
        );
    }

    fn homebox_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if let Some(c) = &self.model.homebox {
            let how = match c.way {
                HomeboxWay::Local => "the Homebox on this machine",
                HomeboxWay::Address => "a Homebox elsewhere, with its key",
            };
            let domain = c
                .primary_domain
                .as_ref()
                .map(|d| format!(" Deploys are public under {d}."))
                .unwrap_or_default();
            return vec![
                ui::row(
                    "help-homebox",
                    "Homebox",
                    Some(SharedString::from(format!(
                        "Connected to {}, {how}. Its key is in x100's vault.{domain}",
                        c.address
                    ))),
                    div()
                        .debug_selector(|| "homebox-status".into())
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(6.))
                        .children(self.homebox_outcome.as_ref().map(notice::line))
                        .child(ui::value_text(c.address.clone(), theme::muted()))
                        .child(
                            ui::button("homebox-disconnect", "Disconnect")
                                .debug_selector(|| "homebox-disconnect".into())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.disconnect(Integration::Homebox, cx)
                                })),
                        ),
                )
                .into_any_element(),
            ];
        }
        let local = self
            .model
            .found
            .as_ref()
            .and_then(|f| f.homebox.local.clone());
        let way = self.homebox_way();
        let mut ways = Vec::new();
        if local.is_some() {
            ways.push((HomeboxWay::Local, "Use local", "homebox-way-local"));
        }
        ways.push((HomeboxWay::Address, "Host and key", "homebox-way-address"));
        let current_label = ways
            .iter()
            .find(|(w, ..)| *w == way)
            .map_or("Host and key", |(_, label, _)| *label);
        let way_dropdown = ui::dropdown(
            "homebox-ways-trigger",
            "homebox-ways".into(),
            current_label,
            135.,
            self.open_menu == Some(OpenMenu::Homebox),
            cx.listener(|this, _, _, cx| {
                this.open_menu = Some(OpenMenu::Homebox);
                cx.notify();
            }),
            cx.listener(|this, _, _, cx| {
                this.open_menu = None;
                cx.notify();
            }),
            ways.into_iter()
                .map(|(w, label, selector)| {
                    ui::dropdown_option(
                        selector,
                        selector.to_owned(),
                        label,
                        w == way,
                        cx.listener(move |this, _, _, cx| this.choose_homebox(w, cx)),
                    )
                })
                .collect(),
        );

        let tip = match &local {
            Some(at) => format!(
                "Not connected. Homebox is running on this machine at {at}. Projects cannot be \
                 deployed until Homebox is connected."
            ),
            None => "Not connected. Projects cannot be deployed until Homebox is connected.".into(),
        };

        let mut rows = vec![
            ui::row(
                "help-homebox",
                "Homebox",
                Some(SharedString::from(tip)),
                div()
                    .debug_selector(|| "homebox-status".into())
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(6.))
                    .children(self.homebox_outcome.as_ref().map(notice::line))
                    .child(way_dropdown)
                    .when(
                        way == HomeboxWay::Local && local.is_some() && !self.confirming,
                        |d| {
                            d.child(
                                ui::primary_button("homebox-use-local", "Use local")
                                    .debug_selector(|| "homebox-use-local".into())
                                    .on_click(cx.listener(|this, _, _, cx| this.use_local(cx))),
                            )
                        },
                    ),
            )
            .into_any_element(),
        ];

        match (way, local) {
            (HomeboxWay::Local, Some(at)) if self.confirming => {
                rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .py(px(7.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(theme::TINY))
                                .text_color(theme::muted())
                                .child(format!(
                                    "x100 will run homebox-admin in Homebox's container to mint an \
                                     edit key named x100 for {at} and store it in the vault."
                                )),
                        )
                        .child(
                            ui::button("homebox-cancel", "Cancel")
                                .debug_selector(|| "homebox-cancel".into())
                                .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                        )
                        .child(
                            ui::primary_button("homebox-confirm", "Make key & connect")
                                .debug_selector(|| "homebox-confirm".into())
                                .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                        )
                        .into_any_element(),
                );
            }
            (HomeboxWay::Local, Some(_)) => {}
            _ => {
                rows.push(
                    ui::row(
                        "help-homebox-address",
                        "Homebox address & key",
                        Some(SharedString::from(
                            "Enter the Homebox server URL and an edit API key created there.",
                        )),
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(6.))
                            .child(ui::input_box(
                                "homebox-address".into(),
                                Some(180.),
                                self.address.clone(),
                            ))
                            .child(ui::input_box(
                                "homebox-key".into(),
                                Some(150.),
                                self.key.clone(),
                            ))
                            .child(
                                ui::primary_button("homebox-connect", "Connect")
                                    .debug_selector(|| "homebox-connect".into())
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.connect_address(cx)),
                                    ),
                            ),
                    )
                    .into_any_element(),
                );
            }
        }
        rows
    }

    fn github_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if let Some(g) = &self.model.github {
            let how = match g.way {
                GitHubWay::LocalGh => "through gh on this machine, which keeps its own token",
                GitHubWay::DeviceFlow { .. } => "through GitHub's sign-in",
            };
            return vec![
                ui::row(
                    "help-github",
                    "GitHub",
                    Some(SharedString::from(format!(
                        "Connected as {}, {how}.",
                        g.account
                    ))),
                    div()
                        .debug_selector(|| "github-status".into())
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(6.))
                        .children(self.github_outcome.as_ref().map(notice::line))
                        .child(ui::value_text(g.account.clone(), theme::muted()))
                        .child(
                            ui::button("github-disconnect", "Disconnect")
                                .debug_selector(|| "github-disconnect".into())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.disconnect(Integration::GitHub, cx)
                                })),
                        ),
                )
                .into_any_element(),
            ];
        }
        let ways = self
            .model
            .found
            .as_ref()
            .map(|f| f.github.ways.clone())
            .unwrap_or_default();
        if ways.is_empty() {
            return vec![
                ui::row(
                    "help-github",
                    "GitHub",
                    Some(SharedString::from(
                        "Not connected. Install the gh CLI and sign in with `gh auth login`, then \
                         reopen Settings.",
                    )),
                    div()
                        .debug_selector(|| "github-status".into())
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(6.))
                        .children(self.github_outcome.as_ref().map(notice::line))
                        .child(ui::value_text("Not connected", theme::ask())),
                )
                .into_any_element(),
            ];
        }
        let chosen = self.github_way();
        let current_label = match chosen {
            Some(GitHubMethod::LocalGh) => "Use local gh",
            Some(GitHubMethod::DeviceFlow) => "Sign in with GitHub",
            None => "Select method",
        };
        let way_dropdown = ui::dropdown(
            "github-ways-trigger",
            "github-ways".into(),
            current_label,
            145.,
            self.open_menu == Some(OpenMenu::GitHub),
            cx.listener(|this, _, _, cx| {
                this.open_menu = Some(OpenMenu::GitHub);
                cx.notify();
            }),
            cx.listener(|this, _, _, cx| {
                this.open_menu = None;
                cx.notify();
            }),
            ways.into_iter()
                .map(|w| {
                    let (label, selector) = match w {
                        GitHubMethod::LocalGh => ("Use local gh", "github-way-local"),
                        GitHubMethod::DeviceFlow => ("Sign in with GitHub", "github-way-signin"),
                    };
                    ui::dropdown_option(
                        selector,
                        selector.to_owned(),
                        label,
                        Some(w) == chosen,
                        cx.listener(move |this, _, _, cx| this.choose_github(w, cx)),
                    )
                })
                .collect(),
        );
        let mut rows = vec![
            ui::row(
                "help-github",
                "GitHub",
                Some(SharedString::from(
                    "Not connected. A project's code stays on this machine until GitHub is \
                     connected, so Homebox cannot deploy it.",
                )),
                div()
                    .debug_selector(|| "github-status".into())
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(6.))
                    .children(self.github_outcome.as_ref().map(notice::line))
                    .child(way_dropdown)
                    .child(
                        ui::primary_button("github-connect", "Connect")
                            .debug_selector(|| "github-connect".into())
                            .on_click(cx.listener(|this, _, _, cx| this.connect_github(cx))),
                    ),
            )
            .into_any_element(),
        ];
        if let Some((code, at)) = &self.github_code {
            rows.push(
                ui::row(
                    "help-github-code",
                    "Sign-in code",
                    Some(SharedString::from(
                        "Enter this code on GitHub to authorize x100.",
                    )),
                    ui::value_text(format!("{code} at {at}"), theme::text())
                        .debug_selector(|| "github-code".into()),
                )
                .into_any_element(),
            );
        }
        rows
    }
}

fn key_field(cx: &mut Context<IntegrationsPart>) -> (Entity<TextInput>, Subscription) {
    let key = cx.new(|cx| TextInput::new("API key, hbk_…", false, cx).masked());
    let submit = cx.subscribe(&key, |this, _, event, cx| {
        if *event == InputEvent::Submit {
            this.connect_address(cx);
        }
    });
    (key, submit)
}

impl Render for IntegrationsPart {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rows = self.homebox_rows(cx);
        rows.extend(self.github_rows(cx));
        let connected = self
            .model
            .found
            .as_ref()
            .is_some_and(|f| f.gitlab.connected);
        let button = ui::button(
            "gitlab-connect",
            if connected { "Disconnect" } else { "Connect" },
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            if connected {
                this.disconnect(Integration::GitLab, cx);
            } else {
                let client = this.client(cx);
                this.gitlab_outcome = Some(Outcome::Working);
                notice::run(
                    cx,
                    async move { client.connect_gitlab().await },
                    |this, result, cx| {
                        this.gitlab_outcome = result.err();
                        this.look(cx);
                        cx.notify();
                    },
                );
            }
        }));
        rows.push(
            ui::row(
                "help-gitlab",
                "GitLab",
                Some(SharedString::from(if connected {
                    "Connected through glab on this machine."
                } else {
                    "Run glab auth login for gitlab.com, then connect."
                })),
                div()
                    .children(self.gitlab_outcome.as_ref().map(notice::line))
                    .child(button),
            )
            .into_any_element(),
        );
        div()
            .flex()
            .flex_col()
            .child(ui::section_heading(
                "integrations",
                "Integrations",
                Some(SharedString::from(
                    "Applies to every project on this daemon. Connect Homebox to deploy projects \
                     and GitHub to host their repositories.",
                )),
                None,
            ))
            .child(ui::card(rows))
    }
}
