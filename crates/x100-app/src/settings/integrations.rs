use crate::zoom::px;
use gpui::{AnyElement, Context, Entity, SharedString, Subscription, Window, div, prelude::*};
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
    GitLab,
}

pub struct IntegrationsPart {
    session: Entity<Session>,
    model: IntegrationsModel,
    homebox_way: Option<HomeboxWay>,
    address: Entity<TextInput>,
    key: Entity<TextInput>,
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
            address,
            key,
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

    pub fn homebox_way(&self) -> Option<HomeboxWay> {
        self.homebox_way
    }

    pub fn confirming(&self) -> bool {
        self.homebox_way == Some(HomeboxWay::Local)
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
        self.homebox_outcome = None;
        cx.notify();
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.homebox_way = None;
        self.homebox_outcome = None;
        cx.notify();
    }

    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        let client = self.client(cx);
        self.homebox_way = None;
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
                        this.homebox_way = None;
                    }
                    Err(o) => this.homebox_outcome = Some(o),
                }
                cx.notify();
            },
        );
    }

    pub fn connect_github(&mut self, way: GitHubMethod, cx: &mut Context<Self>) {
        self.open_menu = None;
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
        self.open_menu = None;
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

    fn menu(
        &self,
        which: OpenMenu,
        selector: &'static str,
        label: impl Into<SharedString>,
        options: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        ui::dropdown(
            format!("{selector}-trigger"),
            selector.into(),
            label,
            135.,
            self.open_menu == Some(which),
            cx.listener(move |this, _, _, cx| {
                this.open_menu = Some(which);
                cx.notify();
            }),
            cx.listener(|this, _, _, cx| {
                this.open_menu = None;
                cx.notify();
            }),
            options,
        )
    }

    fn option(
        &self,
        selector: &'static str,
        label: &'static str,
        act: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let act = cx.listener(move |this, _, _, cx| act(this, cx));
        ui::dropdown_option(selector, selector.to_owned(), label, false, act)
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
            let tip = format!(
                "Connected to {}, {how}. Its key is in x100's vault.{domain}",
                c.address
            );
            let leave = self.option(
                "homebox-disconnect",
                "Disconnect",
                |this, cx| this.disconnect(Integration::Homebox, cx),
                cx,
            );
            let menu = self.menu(
                OpenMenu::Homebox,
                "homebox-ways",
                c.address.clone(),
                vec![leave],
                cx,
            );
            return vec![row(
                "homebox-status",
                "Homebox",
                tip,
                self.homebox_outcome.as_ref(),
                menu,
            )];
        }
        let found = self.model.found.as_ref();
        let local = found.and_then(|f| f.homebox.local.clone());
        let mut options = Vec::new();
        if local.is_some() {
            options.push(self.option(
                "homebox-way-local",
                "Use local",
                |this, cx| this.choose_homebox(HomeboxWay::Local, cx),
                cx,
            ));
        }
        options.push(self.option(
            "homebox-way-address",
            "Host and key",
            |this, cx| this.choose_homebox(HomeboxWay::Address, cx),
            cx,
        ));
        let label = match self.homebox_way {
            Some(HomeboxWay::Local) => "Use local",
            Some(HomeboxWay::Address) => "Host and key",
            None => NOT_CONNECTED,
        };
        let menu = self.menu(OpenMenu::Homebox, "homebox-ways", label, options, cx);
        let running = local
            .as_ref()
            .map(|at| format!(" Homebox is running on this machine at {at}."))
            .unwrap_or_default();
        let tip = format!(
            "Not connected.{running} Projects cannot be deployed until Homebox is connected."
        );
        let mut rows = vec![row(
            "homebox-status",
            "Homebox",
            tip,
            self.homebox_outcome.as_ref(),
            menu,
        )];
        match (self.homebox_way, local) {
            (Some(HomeboxWay::Local), Some(at)) => rows.push(Self::minting_row(&at, cx)),
            (Some(HomeboxWay::Address), _) => rows.push(self.address_row(cx)),
            _ => {}
        }
        rows
    }

    fn minting_row(at: &str, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(8.))
            .py(px(7.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(200.))
                    .text_size(px(theme::TINY))
                    .text_color(theme::muted())
                    .child(format!(
                        "x100 will run homebox-admin in Homebox's container to mint an edit key \
                         named x100 for {at} and store it in the vault."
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
            .into_any_element()
    }

    fn address_row(&self, cx: &mut Context<Self>) -> AnyElement {
        ui::row(
            "help-homebox-address",
            "Homebox address & key",
            Some(SharedString::from(
                "Enter the Homebox server URL and an edit API key created there.",
            )),
            div()
                .flex()
                .flex_wrap()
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
                        .on_click(cx.listener(|this, _, _, cx| this.connect_address(cx))),
                ),
        )
        .into_any_element()
    }

    fn github_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let outcome = self.github_outcome.as_ref();
        if let Some(g) = &self.model.github {
            let how = match g.way {
                GitHubWay::LocalGh => "through gh on this machine, which keeps its own token",
                GitHubWay::DeviceFlow { .. } => "through GitHub's sign-in",
            };
            let tip = format!("Connected as {}, {how}.", g.account);
            let leave = self.option(
                "github-disconnect",
                "Disconnect",
                |this, cx| this.disconnect(Integration::GitHub, cx),
                cx,
            );
            let account = g.account.clone();
            let menu = self.menu(OpenMenu::GitHub, "github-ways", account, vec![leave], cx);
            return vec![row("github-status", "GitHub", tip, outcome, menu)];
        }
        let found = self.model.found.as_ref();
        let ways = found.map(|f| f.github.ways.clone()).unwrap_or_default();
        if ways.is_empty() {
            let tip = "Not connected. Install the gh CLI and sign in with `gh auth login`, then \
                       reopen Settings.";
            let value = div().child(ui::value_text(NOT_CONNECTED, theme::muted()));
            return vec![row("github-status", "GitHub", tip, outcome, value)];
        }
        let options = ways
            .into_iter()
            .map(|way| {
                let (selector, label) = match way {
                    GitHubMethod::LocalGh => ("github-way-local", "Use local gh"),
                    GitHubMethod::DeviceFlow => ("github-way-signin", "Sign in with GitHub"),
                };
                let connect = move |this: &mut Self, cx: &mut Context<Self>| {
                    this.connect_github(way, cx);
                };
                self.option(selector, label, connect, cx)
            })
            .collect();
        let menu = self.menu(OpenMenu::GitHub, "github-ways", NOT_CONNECTED, options, cx);
        let tip = "Not connected. A project's code stays on this machine until GitHub is \
                   connected, so Homebox cannot deploy it.";
        let mut rows = vec![row("github-status", "GitHub", tip, outcome, menu)];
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

    fn connect_gitlab(&mut self, cx: &mut Context<Self>) {
        self.open_menu = None;
        let client = self.client(cx);
        self.gitlab_outcome = Some(Outcome::Working);
        cx.notify();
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

    fn gitlab_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let found = self.model.found.as_ref();
        let (label, tip, option) = if found.is_some_and(|f| f.gitlab.connected) {
            let leave = self.option(
                "gitlab-disconnect",
                "Disconnect",
                |this, cx| this.disconnect(Integration::GitLab, cx),
                cx,
            );
            let tip = "Connected through glab on this machine.";
            ("Connected", tip, leave)
        } else {
            let join = self.option(
                "gitlab-way-local",
                "Use local glab",
                Self::connect_gitlab,
                cx,
            );
            let tip = "Run glab auth login for gitlab.com, then connect.";
            (NOT_CONNECTED, tip, join)
        };
        let menu = self.menu(OpenMenu::GitLab, "gitlab-ways", label, vec![option], cx);
        row(
            "gitlab-status",
            "GitLab",
            tip,
            self.gitlab_outcome.as_ref(),
            menu,
        )
    }
}

const NOT_CONNECTED: &str = "Not connected";

fn row(
    selector: &'static str,
    name: &'static str,
    tip: impl Into<SharedString>,
    outcome: Option<&Outcome>,
    value: gpui::Div,
) -> AnyElement {
    let value = div()
        .debug_selector(move || selector.into())
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(px(6.))
        .children(outcome.map(notice::line))
        .child(value);
    ui::row(selector, name, Some(tip.into()), value).into_any_element()
}

fn key_field(cx: &mut Context<IntegrationsPart>) -> (Entity<TextInput>, Subscription) {
    let key = cx.new(|cx| TextInput::new("API key, hbk_…", false, cx).masked());
    let submit = cx.subscribe(&key, |this, _, event: &crate::input::InputEvent, cx| {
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
        rows.push(self.gitlab_row(cx));
        div().flex().flex_col().children(rows)
    }
}
