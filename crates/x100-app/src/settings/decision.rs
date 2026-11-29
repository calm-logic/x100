//! Settings, Decision model: configured decision model providers (Gemini, OpenAI, Jev), toggled
//! on or off like Harnesses, with a hover settings cog to configure API key, confidence threshold,
//! or removal per provider.

use gpui::{AnyElement, Context, Entity, SharedString, Subscription, Window, div, prelude::*};
use x100_client::Change;
use x100_core::decision::{ConfiguredDecisionModel, DecisionProvider};
use x100_core::fold::DaemonState;
use x100_core::money::Percent;
use x100_core::settings::DaemonSetting;
use x100_proto::SetDaemonSetting;

use crate::input::{InputEvent, TextInput};
use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::settings::ui;
use crate::{theme, widgets, words};

/// What the part shows, read from the daemon's settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionPartModel {
    /// Configured providers in order, each independently toggled on or off.
    pub providers: Vec<ConfiguredDecisionModel>,
    /// The first enabled provider, or `None` when none are enabled.
    pub connected: Option<DecisionProvider>,
    /// The daemon's confidence threshold, in percent.
    pub threshold: u8,
}

/// The values offered, inside the range the daemon accepts (50 to 95).
const THRESHOLDS: [u8; 5] = [50, 60, 70, 80, 90];

impl DecisionPartModel {
    pub fn read(daemon: &DaemonState) -> DecisionPartModel {
        let settings = daemon.settings();
        let providers = settings.configured_decision_models();
        let connected = providers.iter().find(|m| m.enabled).map(|m| m.provider);
        DecisionPartModel {
            providers,
            connected,
            threshold: settings.decision_threshold.value(),
        }
    }

    fn offered(&self) -> Vec<u8> {
        let mut all = THRESHOLDS.to_vec();
        if !all.contains(&self.threshold) {
            all.push(self.threshold);
            all.sort_unstable();
        }
        all
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpenMenu {
    AddProvider,
    Threshold,
}

pub struct DecisionPart {
    session: Entity<Session>,
    model: DecisionPartModel,
    /// The provider a key is being entered for (in the add form or config panel).
    chosen: DecisionProvider,
    /// Whether the inline `+` add-provider form is open.
    adding: bool,
    /// Which configured provider currently has its inline settings panel expanded.
    configuring: Option<DecisionProvider>,
    key: Entity<TextInput>,
    open_menu: Option<OpenMenu>,
    outcome: Option<Outcome>,
    _submit: Subscription,
    _subscription: Subscription,
}

impl DecisionPart {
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
            .with_state(|s| DecisionPartModel::read(&s.daemon));
        let (key, submit) = key_field(cx);
        let chosen = first_unconfigured(&model.providers).unwrap_or(DecisionProvider::Gemini);
        Self {
            session,
            chosen,
            adding: false,
            configuring: None,
            model,
            key,
            open_menu: None,
            outcome: None,
            _submit: submit,
            _subscription: subscription,
        }
    }

    pub fn shown(&self) -> &DecisionPartModel {
        &self.model
    }

    pub fn chosen(&self) -> DecisionProvider {
        self.chosen
    }

    pub fn outcome(&self) -> Option<&Outcome> {
        self.outcome.as_ref()
    }

    pub fn configuring(&self) -> Option<DecisionProvider> {
        self.configuring
    }

    /// What the key field holds now; empty once the daemon has taken a key.
    pub fn key_text(&self, cx: &gpui::App) -> String {
        self.key.read(cx).text().to_owned()
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let now = self
            .session
            .read(cx)
            .client()
            .with_state(|s| DecisionPartModel::read(&s.daemon));
        if now != self.model {
            if let Some(cfg) = self.configuring
                && !now.providers.iter().any(|p| p.provider == cfg)
            {
                self.configuring = None;
            }
            self.model = now;
            cx.notify();
        }
    }

    pub fn toggle_add(&mut self, cx: &mut Context<Self>) {
        self.open_menu = None;
        self.outcome = None;
        if self.adding {
            self.adding = false;
        } else {
            self.configuring = None;
            self.adding = true;
            if let Some(next) = first_unconfigured(&self.model.providers) {
                self.chosen = next;
            }
            let (key, submit) = key_field(cx);
            self.key = key;
            self._submit = submit;
        }
        cx.notify();
    }

    pub fn open_config(&mut self, provider: DecisionProvider, cx: &mut Context<Self>) {
        self.open_menu = None;
        self.outcome = None;
        self.adding = false;
        if self.configuring == Some(provider) {
            self.configuring = None;
        } else {
            self.configuring = Some(provider);
            self.chosen = provider;
            let (key, submit) = key_field(cx);
            self.key = key;
            self._submit = submit;
        }
        cx.notify();
    }

    pub fn choose(&mut self, provider: DecisionProvider, cx: &mut Context<Self>) {
        self.open_menu = None;
        self.chosen = provider;
        self.outcome = None;
        cx.notify();
    }

    /// Sends the key for the chosen provider. Once the daemon has it the field is replaced with
    /// an empty one, so the key is held nowhere in the app.
    pub fn connect(&mut self, cx: &mut Context<Self>) {
        let key = self.key.read(cx).text().trim().to_owned();
        if key.is_empty() {
            self.outcome = Some(Outcome::Failed("Paste the provider's API key.".into()));
            cx.notify();
            return;
        }
        let client = self.session.read(cx).client().clone();
        let provider = self.configuring.unwrap_or(self.chosen);
        self.outcome = Some(Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move { client.connect_decision_model(provider, key).await },
            |this, result, cx| {
                match result {
                    Ok(_) => {
                        let (key, submit) = key_field(cx);
                        this.key = key;
                        this._submit = submit;
                        this.adding = false;
                        this.outcome = None;
                    }
                    Err(o) => this.outcome = Some(o),
                }
                cx.notify();
            },
        );
    }

    /// Enables or disables a configured provider without removing its key.
    pub fn set_enabled(
        &mut self,
        provider: DecisionProvider,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let client = self.session.read(cx).client().clone();
        self.outcome = Some(Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move { client.set_decision_model_enabled(provider, enabled).await },
            |this, result, cx| {
                this.outcome = result.err();
                cx.notify();
            },
        );
    }

    /// Sets the daemon's confidence threshold.
    pub fn set_threshold(&mut self, percent: u8, cx: &mut Context<Self>) {
        self.open_menu = None;
        let Ok(percent) = Percent::new(percent) else {
            return;
        };
        let client = self.session.read(cx).client().clone();
        self.outcome = Some(Outcome::Working);
        cx.notify();
        let request = async move {
            client
                .request(SetDaemonSetting {
                    setting: DaemonSetting::DecisionThreshold(percent),
                })
                .await
                .map(drop)
        };
        notice::run(cx, request, |this, result, cx| {
            this.outcome = result.err();
            cx.notify();
        });
    }

    /// Disconnects all configured providers.
    pub fn disconnect(&mut self, cx: &mut Context<Self>) {
        let client = self.session.read(cx).client().clone();
        self.outcome = Some(Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move { client.disconnect_decision_model().await },
            |this, result, cx| {
                this.outcome = result.err();
                if this.outcome.is_none() {
                    this.configuring = None;
                }
                cx.notify();
            },
        );
    }

    /// Disconnects one configured provider and removes its key.
    pub fn disconnect_provider(&mut self, provider: DecisionProvider, cx: &mut Context<Self>) {
        let client = self.session.read(cx).client().clone();
        self.outcome = Some(Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move { client.disconnect_decision_provider(provider).await },
            move |this, result, cx| {
                this.outcome = result.err();
                if this.outcome.is_none() && this.configuring == Some(provider) {
                    this.configuring = None;
                }
                cx.notify();
            },
        );
    }

    fn render_add_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let provider_dropdown = ui::dropdown(
            "decision-providers-trigger",
            "decision-providers".into(),
            words::decision_provider(self.chosen),
            165.,
            self.open_menu == Some(OpenMenu::AddProvider),
            cx.listener(|this, _, _, cx| {
                this.open_menu = Some(OpenMenu::AddProvider);
                cx.notify();
            }),
            cx.listener(|this, _, _, cx| {
                this.open_menu = None;
                cx.notify();
            }),
            DecisionProvider::ALL
                .into_iter()
                .enumerate()
                .map(|(i, p)| {
                    ui::dropdown_option(
                        ("decision-provider", i),
                        selector(p).to_owned(),
                        words::decision_provider(p),
                        p == self.chosen,
                        cx.listener(move |this, _, _, cx| this.choose(p, cx)),
                    )
                })
                .collect(),
        );
        let rows = vec![
            ui::row(
                "decision-add-provider-help",
                "Provider",
                Some(SharedString::from(
                    "Decision model provider to configure for classifying unruled actions.",
                )),
                provider_dropdown,
            )
            .into_any_element(),
            ui::row(
                "decision-add-key-help",
                "API key",
                Some(SharedString::from(
                    "Stored in x100's vault, scoped to the provider's host alone, and never shown.",
                )),
                ui::input_box("decision-key".into(), Some(210.), self.key.clone()),
            )
            .into_any_element(),
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(crate::theme::px(6.))
                .py(crate::theme::px(7.))
                .children(self.outcome.as_ref().map(notice::line))
                .child(
                    ui::button("decision-add-cancel", "Cancel")
                        .debug_selector(|| "decision-add-cancel".into())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.adding = false;
                            this.outcome = None;
                            cx.notify();
                        })),
                )
                .child(
                    ui::primary_button("decision-connect", "Connect")
                        .debug_selector(|| "decision-connect".into())
                        .on_click(cx.listener(|this, _, _, cx| this.connect(cx))),
                )
                .into_any_element(),
        ];
        div()
            .mb(crate::theme::px(6.))
            .child(ui::card(rows))
            .into_any_element()
    }

    fn render_config_panel(
        &self,
        provider: DecisionProvider,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let offered = self.model.offered();
        let threshold_dropdown = ui::dropdown(
            "decision-thresholds-trigger",
            "decision-thresholds".into(),
            format!("{}%", self.model.threshold),
            90.,
            self.open_menu == Some(OpenMenu::Threshold),
            cx.listener(|this, _, _, cx| {
                this.open_menu = Some(OpenMenu::Threshold);
                cx.notify();
            }),
            cx.listener(|this, _, _, cx| {
                this.open_menu = None;
                cx.notify();
            }),
            offered
                .into_iter()
                .map(|n| {
                    ui::dropdown_option(
                        ("decision-threshold", usize::from(n)),
                        format!("decision-threshold-{n}"),
                        format!("{n}%"),
                        n == self.model.threshold,
                        cx.listener(move |this, _, _, cx| this.set_threshold(n, cx)),
                    )
                })
                .collect(),
        );

        div()
            .debug_selector(move || format!("decision-config-panel-{}", slug(provider)))
            .flex()
            .flex_col()
            .gap(crate::theme::px(6.))
            .py(crate::theme::px(8.))
            .pl(crate::theme::px(10.))
            .border_l_2()
            .border_color(gpui::rgba(0xffffff1a))
            .child(ui::row(
                "help-decision-threshold",
                "Confidence threshold",
                Some(SharedString::from(
                    "Raise the risk one level when the decision model is less sure than this.",
                )),
                threshold_dropdown,
            ))
            .child(ui::row(
                "help-decision-key",
                "Replace API key",
                Some(SharedString::from(
                    "Stored in x100's vault, scoped to the provider's host alone, and never shown.",
                )),
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(crate::theme::px(6.))
                    .child(ui::input_box(
                        "decision-key".into(),
                        Some(190.),
                        self.key.clone(),
                    ))
                    .child(
                        ui::primary_button("decision-connect", "Update key")
                            .debug_selector(|| "decision-connect".into())
                            .on_click(cx.listener(|this, _, _, cx| this.connect(cx))),
                    ),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(crate::theme::px(6.))
                    .pt(crate::theme::px(2.))
                    .children(self.outcome.as_ref().map(notice::line))
                    .child(
                        ui::button("decision-disconnect", "Remove")
                            .debug_selector(|| "decision-disconnect".into())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.disconnect_provider(provider, cx)
                            })),
                    )
                    .child(
                        ui::button("decision-config-done", "Done").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.configuring = None;
                                this.open_menu = None;
                                cx.notify();
                            },
                        )),
                    ),
            )
            .into_any_element()
    }
}

fn first_unconfigured(configured: &[ConfiguredDecisionModel]) -> Option<DecisionProvider> {
    DecisionProvider::ALL
        .into_iter()
        .find(|p| !configured.iter().any(|c| c.provider == *p))
}

fn key_field(cx: &mut Context<DecisionPart>) -> (Entity<TextInput>, Subscription) {
    let key = cx.new(|cx| TextInput::new("API key", false, cx).masked());
    let submit = cx.subscribe(&key, |this, _, event, cx| {
        if *event == InputEvent::Submit {
            this.connect(cx);
        }
    });
    (key, submit)
}

fn slug(provider: DecisionProvider) -> &'static str {
    match provider {
        DecisionProvider::Gemini => "gemini",
        DecisionProvider::OpenAi => "openai",
        DecisionProvider::Jev => "jev",
    }
}

fn selector(provider: DecisionProvider) -> &'static str {
    match provider {
        DecisionProvider::Gemini => "decision-provider-gemini",
        DecisionProvider::OpenAi => "decision-provider-openai",
        DecisionProvider::Jev => "decision-provider-jev",
    }
}

impl Render for DecisionPart {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let add_btn = ui::icon_button("decision-add-open", "+")
            .debug_selector(|| "decision-add-open".into())
            .on_click(cx.listener(|this, _, _, cx| this.toggle_add(cx)))
            .into_any_element();

        let add_form = self.adding.then(|| self.render_add_form(cx));

        let mut rows: Vec<AnyElement> = Vec::new();
        for (i, cfg) in self.model.providers.iter().enumerate() {
            let provider = cfg.provider;
            let enabled = cfg.enabled;
            let is_open = self.configuring == Some(provider);
            let group_name: SharedString = format!("decision-row-{i}").into();
            let tip = format!(
                "Host: {}. Key is stored in x100's vault and used by x100 alone. Toggle off to \
                 keep the key configured without using it.",
                provider.host()
            );

            let cog = widgets::clickable_active(("decision-config", i), is_open)
                .debug_selector(move || format!("decision-config-{}", slug(provider)))
                .flex_none()
                .size(crate::theme::px(24.))
                .rounded(crate::theme::px(6.))
                .flex()
                .items_center()
                .justify_center()
                .when(is_open, |d| d.bg(theme::selected()))
                .when(!is_open, |d| {
                    d.opacity(0.)
                        .group_hover(group_name.clone(), |s| s.opacity(1.))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.open_config(provider, cx)))
                .child(ui::cog_icon(14.));

            let toggle = ui::toggle(("decision-toggle", i), enabled, false)
                .debug_selector(move || format!("decision-toggle-{}", slug(provider)))
                .on_click(
                    cx.listener(move |this, _, _, cx| this.set_enabled(provider, !enabled, cx)),
                );

            let row = ui::row(
                ("help-decision-provider", i),
                words::decision_provider(provider),
                Some(SharedString::from(tip)),
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(crate::theme::px(6.))
                    .child(cog)
                    .child(toggle),
            )
            .group(group_name);

            rows.push(row.into_any_element());
            if is_open {
                rows.push(self.render_config_panel(provider, cx));
            }
        }

        let body = if rows.is_empty() {
            ui::card(vec![
                ui::row(
                    "help-decision-empty",
                    "No configured providers",
                    Some(SharedString::from(
                        "Click + to configure Gemini Decision 1, OpenAI Decisions, or Jev.",
                    )),
                    ui::value_text("Click + to configure", theme::dim()),
                )
                .into_any_element(),
            ])
        } else {
            ui::card(rows)
        };

        div()
            .flex()
            .flex_col()
            .child(ui::section_heading(
                "decision",
                "Decision model",
                Some(SharedString::from(
                    "Applies to every project on this daemon. Configure one or more providers and \
                     toggle them on or off; hover a row and click the gear icon to update its key \
                     or confidence threshold.",
                )),
                Some(add_btn),
            ))
            .children(add_form)
            .child(body)
    }
}
