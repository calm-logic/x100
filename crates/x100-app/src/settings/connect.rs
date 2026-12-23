use std::path::PathBuf;

use gpui::{AnyElement, Context, Entity, SharedString, Subscription, div, prelude::*};
use x100_core::harness::HarnessProvider;
use x100_proto::{ConnectAuth, Secret};

use super::{Control, OpenMenu, SettingsView, ui};
use crate::input::{InputEvent, TextInput};
use crate::notice::{self, Outcome};
use crate::zoom::px;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuthKind {
    Login,
    ApiKey,
    Token,
}

impl AuthKind {
    fn label(self) -> &'static str {
        match self {
            AuthKind::Login => "Local login",
            AuthKind::ApiKey => "API key",
            AuthKind::Token => "Token",
        }
    }

    fn offered(provider: HarnessProvider) -> &'static [AuthKind] {
        match provider {
            HarnessProvider::ClaudeCode => &[AuthKind::Login, AuthKind::ApiKey, AuthKind::Token],
            _ => &[AuthKind::Login, AuthKind::ApiKey],
        }
    }
}

pub(super) struct ConnectForm {
    provider: HarnessProvider,
    auth: AuthKind,
    label: Entity<TextInput>,
    login_dir: Option<PathBuf>,
    api_key: Entity<TextInput>,
    token: Entity<TextInput>,
    _submit: [Subscription; 2],
}

impl ConnectForm {
    fn new(cx: &mut Context<SettingsView>) -> Self {
        let provider = HarnessProvider::ClaudeCode;
        let label = cx.new(|cx| TextInput::new("Optional, e.g. Work Max", false, cx));
        let api_key = cx.new(|cx| TextInput::new("API key", false, cx).masked());
        let token = cx.new(|cx| TextInput::new("Token", false, cx).masked());
        let submit = [&api_key, &token].map(|input| {
            cx.subscribe(input, |this, _, event: &InputEvent, cx| {
                if *event == InputEvent::Submit {
                    this.submit_connect(cx);
                }
            })
        });
        Self {
            provider,
            auth: AuthKind::Login,
            label,
            login_dir: None,
            api_key,
            token,
            _submit: submit,
        }
    }
}

impl SettingsView {
    pub(super) fn open_connect(&mut self, cx: &mut Context<Self>) {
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
            if !AuthKind::offered(provider).contains(&form.auth) {
                form.auth = AuthKind::Login;
            }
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
            AuthKind::Token => {
                let token = form.token.read(cx).text().trim().to_owned();
                if token.is_empty() {
                    self.outcomes.insert(
                        Control::ConnectHarness,
                        Outcome::Failed("Paste the token `claude setup-token` prints.".into()),
                    );
                    cx.notify();
                    return;
                }
                ConnectAuth::Token {
                    token: Secret::new(token),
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

    pub(super) fn render_connect_form(
        &self,
        form: &ConnectForm,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let provider_menu = ui::dropdown(
            "connect-provider-trigger",
            "connect-provider".into(),
            form.provider.name(),
            135.,
            self.open_menu == Some(OpenMenu::ConnectProvider),
            cx.listener(|this, open: &bool, _, cx| {
                this.open_menu = open.then_some(OpenMenu::ConnectProvider);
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
            cx.listener(|this, open: &bool, _, cx| {
                this.open_menu = open.then_some(OpenMenu::ConnectAuth);
                cx.notify();
            }),
            AuthKind::offered(form.provider)
                .iter()
                .copied()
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
            AuthKind::Token => ui::row(
                "connect-token-help",
                "Token",
                Some(SharedString::from(
                    "Run `claude setup-token` in a terminal and paste what it prints. Agents run on \
                     your subscription and never see the token, which is stored in x100's vault.",
                )),
                ui::input_box("connect-token".into(), Some(220.), form.token.clone()),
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
                    "Use a local subscription login directory, or an API key or a Claude Code token in the vault.",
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
