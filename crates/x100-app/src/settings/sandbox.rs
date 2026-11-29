//! Settings, Sandbox: whether drivers run contained, and the daemon's one setting that runs them
//! without a sandbox, which asks before it turns on and is shown as unsafe whenever it is on.

use gpui::{Context, Entity, SharedString, Subscription, Window, div, prelude::*};
use x100_client::Change;
use x100_client::daemon_settings::Field;
use x100_core::fold::DaemonState;
use x100_core::settings::DaemonSetting;
use x100_proto::SetDaemonSetting;

use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::settings::ui;
use crate::theme;

/// What the part shows, read from the daemon's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxModel {
    /// The daemon's `run_without_sandbox` setting.
    pub uncontained: bool,
    /// Why no sandbox can be made on the daemon's machine, if none can.
    pub missing: Option<String>,
}

impl SandboxModel {
    pub fn read(daemon: &DaemonState) -> SandboxModel {
        let missing = daemon
            .machines()
            .flat_map(|m| m.passed_over.iter())
            .find(|p| p.why.starts_with("no sandbox can be made"))
            .map(|p| p.why.clone());
        SandboxModel {
            uncontained: daemon.settings().run_without_sandbox,
            missing,
        }
    }
}

pub struct SandboxPart {
    session: Entity<Session>,
    model: SandboxModel,
    outcome: Option<Outcome>,
    /// Turning it on waits for the builder to say so.
    asking: bool,
    _subscription: Subscription,
}

impl SandboxPart {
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
            .with_state(|s| SandboxModel::read(&s.daemon));
        Self {
            session,
            model,
            outcome: None,
            asking: false,
            _subscription: subscription,
        }
    }

    pub fn shown(&self) -> &SandboxModel {
        &self.model
    }

    pub fn outcome(&self) -> Option<&Outcome> {
        self.outcome.as_ref()
    }

    /// Whether turning it on waits for the builder to say so.
    pub fn asking(&self) -> bool {
        self.asking
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let now = self
            .session
            .read(cx)
            .client()
            .with_state(|s| SandboxModel::read(&s.daemon));
        if now != self.model {
            self.model = now;
            cx.notify();
        }
    }

    /// Turns the daemon's `run_without_sandbox` setting off, or asks before it turns it on.
    pub fn set_uncontained(&mut self, on: bool, cx: &mut Context<Self>) {
        if on && !self.asking {
            self.asking = true;
            cx.notify();
            return;
        }
        self.asking = false;
        let client = self.session.read(cx).client().clone();
        self.outcome = Some(Outcome::Working);
        cx.notify();
        let request = async move {
            client
                .request(SetDaemonSetting {
                    setting: DaemonSetting::RunWithoutSandbox(on),
                })
                .await
                .map(drop)
        };
        notice::run(cx, request, |this, result, cx| {
            this.outcome = result.err();
            cx.notify();
        });
    }
}

impl Render for SandboxPart {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let m = &self.model;
        let tip = match (m.uncontained, &m.missing) {
            (true, _) => {
                "Unsafe: drivers run without a sandbox, as you, with your files, logins and \
                 network. Anything an agent runs can read or change them."
                    .to_owned()
            }
            (false, Some(why)) => why.clone(),
            (false, None) => {
                "Every agent's drivers run in a sandbox of its own, showing only their work and \
                 reaching the network through x100's proxy."
                    .to_owned()
            }
        };
        let on = m.uncontained;
        let control = div()
            .flex()
            .items_center()
            .justify_end()
            .gap(crate::theme::px(6.))
            .children(self.outcome.as_ref().map(notice::line))
            .when(on, |d| {
                d.child(
                    div()
                        .text_size(crate::theme::px(theme::TINY))
                        .text_color(theme::error())
                        .child("Unsafe"),
                )
            })
            .when(!on && m.missing.is_some(), |d| {
                d.child(
                    div()
                        .text_size(crate::theme::px(theme::TINY))
                        .text_color(theme::ask())
                        .child("Sandbox unavailable"),
                )
            })
            .child(
                ui::toggle("uncontained", on, true)
                    .debug_selector(|| "run-without-sandbox".to_owned())
                    .on_click(cx.listener(move |this, _, _, cx| this.set_uncontained(!on, cx))),
            );

        let mut rows = vec![
            ui::row_colored(
                "help-run-without-sandbox",
                "Run without sandbox (unsafe)",
                if on { theme::error() } else { theme::text() },
                Some(SharedString::from(tip)),
                control,
            )
            .into_any_element(),
        ];

        if self.asking {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::theme::px(8.))
                    .py(crate::theme::px(7.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(crate::theme::px(theme::TINY))
                            .text_color(theme::error())
                            .child(Field::RunWithoutSandbox.ask_before_on().unwrap_or("")),
                    )
                    .child(
                        ui::danger_button("uncontained-confirm", "Turn it on")
                            .debug_selector(|| "run-without-sandbox-confirm".into())
                            .on_click(cx.listener(|this, _, _, cx| this.set_uncontained(true, cx))),
                    )
                    .child(
                        ui::button("uncontained-keep", "Keep it off")
                            .debug_selector(|| "run-without-sandbox-keep".into())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.asking = false;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }

        div()
            .flex()
            .flex_col()
            .child(ui::section_heading(
                "sandbox",
                "Sandbox",
                Some(SharedString::from(
                    "Applies to every project on this daemon.",
                )),
                None,
            ))
            .child(ui::card(rows))
    }
}
