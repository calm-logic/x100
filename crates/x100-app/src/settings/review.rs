//! Settings, Review before merge (R7): which merges wait for the builder's review, and the check
//! command that must pass before a merge, with its directory picker, time limit, network and which
//! merges it gates. Changes save automatically in real time.

use std::path::PathBuf;
use x100_client::review::{
    GRANT_BROWSER, GRANT_NESTED_SANDBOX, GRANT_NETWORK, GRANT_SESSION_BUS, NO_CONTAINERS,
};

use gpui::{Context, Entity, SharedString, Subscription, Task, Window, div, prelude::*, px};
use x100_client::{Change, words};
use x100_core::fold::ProjectPart;
use x100_core::id::ProjectId;
use x100_core::project::SettingChange;
use x100_core::review::{CheckCommand, CheckGates, DEFAULT_CHECK_LIMIT, MergeReview, Review};

use crate::input::{InputEvent, TextInput};
use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::settings::ui;

const CHOICES: [(Option<MergeReview>, &str, &str); 4] = [
    (None, "review-follows", "As Ask me about says"),
    (Some(MergeReview::None), "review-none", "None"),
    (Some(MergeReview::Main), "review-main", "Into main"),
    (Some(MergeReview::All), "review-all", "Every merge"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpenMenu {
    Merges,
    Gates,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReviewModel {
    pub review: Review,
    /// What waits now, the builder's choice or the one "Ask me about" gives.
    pub in_force: Option<MergeReview>,
    pub code_dir: Option<PathBuf>,
}

pub struct ReviewPart {
    session: Entity<Session>,
    project: ProjectId,
    model: ReviewModel,
    command: Entity<TextInput>,
    dir: String,
    limit: Entity<TextInput>,
    network: bool,
    nested_sandbox: bool,
    /// The browser granted to the check, by its path; empty for none.
    browser: Entity<TextInput>,
    session_bus: bool,
    gates: CheckGates,
    open_menu: Option<OpenMenu>,
    debounce: Option<Task<()>>,
    outcome: Option<Outcome>,
    _subscriptions: Vec<Subscription>,
}

impl ReviewPart {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let command = cx.new(|cx| TextInput::new("cargo test --workspace", false, cx));
        let limit = cx.new(|cx| TextInput::new("30m", false, cx));
        let browser = cx.new(|cx| TextInput::new("/opt/google/chrome/chrome", false, cx));
        let mut subscriptions = vec![cx.subscribe(&session, |this, _, event, cx| {
            let ours = match event {
                SessionEvent::Changed(Change::Project { project, changes }) => {
                    *project == this.project && changes.parts.contains(&ProjectPart::Settings)
                }
                SessionEvent::Changed(Change::Reset) => true,
                _ => false,
            };
            if ours {
                this.refresh(cx);
            }
        })];
        for field in [&command, &limit, &browser] {
            subscriptions.push(cx.subscribe(field, |this, _, event, cx| match event {
                InputEvent::Changed => this.schedule_save(cx),
                InputEvent::Submit => this.save(true, cx),
                InputEvent::Blur => this.save(false, cx),
            }));
        }
        let mut part = Self {
            session,
            project,
            model: ReviewModel::default(),
            command,
            dir: String::new(),
            limit,
            network: false,
            nested_sandbox: false,
            browser,
            session_bus: false,
            gates: CheckGates::default(),
            open_menu: None,
            debounce: None,
            outcome: None,
            _subscriptions: subscriptions,
        };
        part.refresh(cx);
        part.fill(cx);
        part
    }

    pub fn shown(&self) -> &ReviewModel {
        &self.model
    }

    pub fn outcome(&self) -> Option<&Outcome> {
        self.outcome.as_ref()
    }

    pub fn command_input(&self) -> &Entity<TextInput> {
        &self.command
    }

    fn client(&self, cx: &Context<Self>) -> x100_client::Client {
        self.session.read(cx).client().clone()
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let project = self.project;
        let now = self
            .client(cx)
            .with_state(|s| {
                let p = s.projects.get(&project)?.project()?;
                Some(ReviewModel {
                    review: p.settings.review.clone(),
                    in_force: Some(p.settings.merge_review()),
                    code_dir: p.code_dir.clone(),
                })
            })
            .unwrap_or_default();
        if now == self.model {
            return;
        }
        let changed = now.review.check != self.model.review.check;
        self.model = now;
        if changed {
            self.fill(cx);
        }
        cx.notify();
    }

    /// The fields hold the check in force, or a new one's defaults.
    fn fill(&mut self, cx: &mut Context<Self>) {
        let check = self.model.review.check.clone();
        self.network = check.as_ref().is_some_and(|c| c.network);
        self.nested_sandbox = check.as_ref().is_some_and(|c| c.nested_sandbox);
        self.session_bus = check.as_ref().is_some_and(|c| c.session_bus);
        let browser = check
            .as_ref()
            .and_then(|c| c.browser.as_ref())
            .map(|b| b.display().to_string())
            .unwrap_or_default();
        self.browser.update(cx, |f, cx| f.set_text(browser, cx));
        self.gates = check.as_ref().map(|c| c.gates).unwrap_or_default();
        let (command, dir, limit) = match check {
            Some(c) => (
                c.command,
                c.dir.display().to_string(),
                words::duration(c.limit),
            ),
            None => (
                String::new(),
                String::new(),
                words::duration(DEFAULT_CHECK_LIMIT),
            ),
        };
        self.dir = dir;
        self.command.update(cx, |f, cx| f.set_text(command, cx));
        self.limit.update(cx, |f, cx| f.set_text(limit, cx));
    }

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        self.debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ui::AUTOSAVE_DEBOUNCE).await;
            let _ = this.update(cx, |this, cx| this.save(false, cx));
        }));
    }

    pub fn choose(&mut self, review: Option<MergeReview>, cx: &mut Context<Self>) {
        self.open_menu = None;
        self.send(SettingChange::MergeReview(review), cx);
    }

    pub fn set_network(&mut self, on: bool, cx: &mut Context<Self>) {
        self.network = on;
        self.save(false, cx);
    }

    pub fn set_nested_sandbox(&mut self, on: bool, cx: &mut Context<Self>) {
        self.nested_sandbox = on;
        self.save(false, cx);
    }

    pub fn set_session_bus(&mut self, on: bool, cx: &mut Context<Self>) {
        self.session_bus = on;
        self.save(false, cx);
    }

    pub fn set_gates(&mut self, gates: CheckGates, cx: &mut Context<Self>) {
        self.open_menu = None;
        self.gates = gates;
        self.save(false, cx);
    }

    pub fn pick_dir(&mut self, cx: &mut Context<Self>) {
        let chosen = crate::platform::choose_folder(cx, "Choose check directory");
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update(cx, |part, cx| match chosen {
                Ok(Some(path)) => {
                    let rel = match &part.model.code_dir {
                        Some(root) => crate::platform::relative_to(root, &path),
                        None => Ok(path),
                    };
                    match rel {
                        Ok(rel) => {
                            part.dir = rel.display().to_string();
                            part.save(false, cx);
                        }
                        Err(why) => {
                            part.outcome = Some(Outcome::Failed(why));
                            cx.notify();
                        }
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    part.outcome = Some(Outcome::Failed(format!(
                        "Could not open folder picker: {e}"
                    )));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn clear_dir(&mut self, cx: &mut Context<Self>) {
        self.dir.clear();
        self.save(false, cx);
    }

    /// Sends the check command the fields hold.
    pub fn set(&mut self, cx: &mut Context<Self>) {
        self.save(true, cx);
    }

    fn save(&mut self, explicit: bool, cx: &mut Context<Self>) {
        self.debounce = None;
        let command = self.command.read(cx).text().trim().to_owned();
        if command.is_empty() {
            if self.model.review.check.is_some() {
                self.clear(cx);
            } else if !explicit {
                self.outcome = None;
                cx.notify();
            }
            return;
        }
        let text = self.limit.read(cx).text().trim().to_owned();
        let Some(limit) = words::parse_duration(&text) else {
            self.outcome = Some(Outcome::Failed(format!(
                "\u{201c}{text}\u{201d} is not a time limit: write it as 30m or 90s"
            )));
            cx.notify();
            return;
        };
        let check = CheckCommand {
            command,
            dir: self.dir.trim().into(),
            limit,
            network: self.network,
            nested_sandbox: self.nested_sandbox,
            browser: Some(self.browser.read(cx).text().trim())
                .filter(|b| !b.is_empty())
                .map(Into::into),
            session_bus: self.session_bus,
            gates: self.gates,
        };
        if self.model.review.check.as_ref() == Some(&check) {
            self.outcome = None;
            cx.notify();
            return;
        }
        self.send(SettingChange::Check(Some(check)), cx);
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.debounce = None;
        self.send(SettingChange::Check(None), cx);
    }

    fn send(&mut self, change: SettingChange, cx: &mut Context<Self>) {
        let (client, project) = (self.client(cx), self.project);
        self.outcome = Some(Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move { client.change_setting(project, change).await },
            |this, result, cx| {
                this.outcome = result.err();
                cx.notify();
            },
        );
    }
}

impl Render for ReviewPart {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let m = &self.model;
        let chosen = CHOICES
            .iter()
            .position(|(r, ..)| *r == m.review.merges)
            .unwrap_or(0);
        let waits = match m.in_force {
            Some(MergeReview::None) | None => {
                "Currently no merge waits for you; each lands once its check passes."
            }
            Some(MergeReview::Main) => {
                "Currently the chief's report into main waits for your review; agent-to-agent merges go through."
            }
            Some(MergeReview::All) => "Currently every merge waits for your review.",
        };
        let set = m.review.check.is_some();
        let now = match &m.review.check {
            Some(c) => format!(
                "Active: \u{201c}{}\u{201d} before {}, limit {}, {}.",
                c.command,
                match c.gates {
                    CheckGates::Every => "every merge",
                    CheckGates::Main => "merge into main",
                },
                words::duration(c.limit),
                x100_client::review::grants_words(&c.runs())
            ),
            None => "No check configured: merges land without running a check.".to_owned(),
        };

        let merges_dropdown = ui::dropdown(
            "review-merges-trigger",
            "review-switch".into(),
            CHOICES[chosen].2,
            175.,
            self.open_menu == Some(OpenMenu::Merges),
            cx.listener(|this, _, _, cx| {
                this.open_menu = Some(OpenMenu::Merges);
                cx.notify();
            }),
            cx.listener(|this, _, _, cx| {
                this.open_menu = None;
                cx.notify();
            }),
            CHOICES
                .iter()
                .enumerate()
                .map(|(i, (review, key, label))| {
                    let review = *review;
                    ui::dropdown_option(
                        *key,
                        (*key).to_owned(),
                        *label,
                        i == chosen,
                        cx.listener(move |this, _, _, cx| this.choose(review, cx)),
                    )
                })
                .collect(),
        );

        let gates = self.gates;
        let gate_label = match gates {
            CheckGates::Every => "Every merge",
            CheckGates::Main => "Into main only",
        };
        let gates_dropdown = ui::dropdown(
            "check-gates-trigger",
            "check-gates-switch".into(),
            gate_label,
            145.,
            self.open_menu == Some(OpenMenu::Gates),
            cx.listener(|this, _, _, cx| {
                this.open_menu = Some(OpenMenu::Gates);
                cx.notify();
            }),
            cx.listener(|this, _, _, cx| {
                this.open_menu = None;
                cx.notify();
            }),
            [
                (CheckGates::Every, "check-every", "Every merge"),
                (CheckGates::Main, "check-main", "Into main only"),
            ]
            .into_iter()
            .map(|(g, key, label)| {
                ui::dropdown_option(
                    key,
                    key.to_owned(),
                    label,
                    g == gates,
                    cx.listener(move |this, _, _, cx| this.set_gates(g, cx)),
                )
            })
            .collect(),
        );

        let network = self.network;
        let nested = self.nested_sandbox;
        let bus = self.session_bus;
        let dir_value = (!self.dir.is_empty()).then(|| self.dir.clone());
        let mut rows = vec![
            ui::row(
                "help-review-merges",
                "Merges that wait for you",
                Some(SharedString::from(format!(
                    "Only you set this. Until you choose, Ask me about decides. {waits}"
                ))),
                merges_dropdown,
            )
            .debug_selector(|| "review-now".into())
            .into_any_element(),
            ui::row(
                "help-check-command",
                "Check command",
                Some(SharedString::from(format!(
                    "Run by /bin/sh -c on the files a merge would make; exit 0 passes. {now}"
                ))),
                ui::input_box("check-command".into(), Some(260.), self.command.clone()),
            )
            .debug_selector(|| "check-now".into())
            .into_any_element(),
            ui::row(
                "help-check-dir",
                "Directory",
                Some(SharedString::from(
                    "Subfolder inside the project's root; leave unset for the root.",
                )),
                ui::folder_picker(
                    "check-dir-pick",
                    "check-dir".into(),
                    dir_value,
                    "Project root",
                    180.,
                    cx.listener(|this, _, _, cx| this.pick_dir(cx)),
                    Some((
                        "check-dir-clear".into(),
                        Box::new(cx.listener(|this, _, _, cx| this.clear_dir(cx))),
                    )),
                ),
            )
            .into_any_element(),
            ui::row(
                "help-check-limit",
                "Time limit",
                Some(SharedString::from(
                    "Such as 30m or 90s; past it the check is stopped and you are told.",
                )),
                ui::input_box("check-limit".into(), Some(110.), self.limit.clone()),
            )
            .into_any_element(),
            ui::row(
                "help-check-gates",
                "Checks before",
                Some(SharedString::from(
                    "Into main only unless you choose every merge, which runs it for each worker's merge.",
                )),
                gates_dropdown,
            )
            .into_any_element(),
            ui::row(
                "help-check-network",
                "Check network",
                Some(SharedString::from(GRANT_NETWORK.help)),
                ui::toggle("check-network", network, false)
                    .debug_selector(|| "check-network".into())
                    .on_click(cx.listener(move |this, _, _, cx| this.set_network(!network, cx))),
            )
            .into_any_element(),
            ui::row(
                "help-check-nested-sandbox",
                "Check nested sandbox",
                Some(SharedString::from(GRANT_NESTED_SANDBOX.help)),
                ui::toggle("check-nested-sandbox", nested, false)
                    .debug_selector(|| "check-nested-sandbox".into())
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.set_nested_sandbox(!nested, cx)),
                    ),
            )
            .into_any_element(),
            ui::row(
                "help-check-browser",
                "Check browser",
                Some(SharedString::from(format!(
                    "{} Leave it empty for none.",
                    GRANT_BROWSER.help
                ))),
                ui::input_box("check-browser".into(), Some(260.), self.browser.clone()),
            )
            .into_any_element(),
            ui::row(
                "help-check-session-bus",
                "Check session bus",
                Some(SharedString::from(format!(
                    "{} {NO_CONTAINERS}",
                    GRANT_SESSION_BUS.help
                ))),
                ui::toggle("check-session-bus", bus, false)
                    .debug_selector(|| "check-session-bus".into())
                    .on_click(cx.listener(move |this, _, _, cx| this.set_session_bus(!bus, cx))),
            )
            .into_any_element(),
        ];
        if set || self.outcome.is_some() {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(6.))
                    .py(px(7.))
                    .children(self.outcome.as_ref().map(notice::line))
                    .when(set, |d| {
                        d.child(
                            ui::button("check-clear", "Clear")
                                .debug_selector(|| "check-clear".into())
                                .on_click(cx.listener(|this, _, _, cx| this.clear(cx))),
                        )
                    })
                    .into_any_element(),
            );
        }

        div()
            .flex()
            .flex_col()
            .child(ui::section_heading(
                "review",
                "Review before merge",
                Some(SharedString::from(
                    "A check that fails sends work back to its assignee with the end of its \
                     output. One that times out or cannot start waits in Needs you. Checks run in \
                     their own sandbox with no credentials.",
                )),
                None,
            ))
            .child(ui::card(rows))
    }
}
