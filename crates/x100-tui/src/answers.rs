//! The keys and answers of the Settings tab, and the prompts' answers every tab shares.

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use x100_core::action::AskMeAbout;
use x100_core::money::Percent;
use x100_core::project::SettingChange;

use crate::app::{App, Then};
use crate::msg::Msg;
use crate::page::{Setting, Target};

impl App {
    pub(crate) fn key_settings(&mut self, key: KeyEvent) {
        let Some(project) = self.project_ui().map(|u| u.id) else {
            return;
        };
        let target = self.selected();
        let client = self.client.clone();
        match (key.code, target) {
            (KeyCode::Char('c'), _) => self.ask("Name of the credential", Then::CredentialName),
            (KeyCode::Char('v'), Some(Target::Credential(c))) => {
                self.ask_secret("New value (it is sent, never shown)", Then::ReplaceValue(c))
            }
            (KeyCode::Char('x'), Some(Target::Credential(c))) => {
                self.ask("Remove this credential? (y/n)", Then::RemoveCredential(c))
            }
            (KeyCode::Char('x'), Some(Target::Grant(path))) => self.ask(
                &format!(
                    "Take back {}? No sandbox of the project shows it after (y/n)",
                    path.display()
                ),
                Then::TakeBack(path),
            ),
            (KeyCode::Enter, Some(Target::Setting(s))) => {
                let p = client.project(project);
                let Some(settings) = p
                    .as_ref()
                    .and_then(|p| p.project())
                    .map(|p| p.settings.clone())
                else {
                    return;
                };
                match s {
                    Setting::AskMeAbout => {
                        let next = match settings.ask_me_about {
                            AskMeAbout::Nothing => AskMeAbout::HighRiskOnly,
                            AskMeAbout::HighRiskOnly => AskMeAbout::MediumAndUp,
                            AskMeAbout::MediumAndUp => AskMeAbout::EveryDecision,
                            AskMeAbout::EveryDecision => AskMeAbout::Nothing,
                        };
                        self.change(project, SettingChange::AskMeAbout(next));
                    }
                    Setting::Budget => self.ask("Project budget in dollars", Then::ProjectBudget),
                    Setting::LabShare => {
                        self.ask("Lab share of the budget, 0 to 100", Then::LabShare)
                    }
                    Setting::TrialBeforeCommit => self.change(
                        project,
                        SettingChange::TrialBeforeCommit(!settings.trial_before_commit),
                    ),
                    Setting::RemoteRepo => {
                        self.change(project, SettingChange::RemoteRepo(!settings.remote_repo))
                    }
                    Setting::ReshapeTeam => self.change(
                        project,
                        SettingChange::ReshapeTeam(!settings.reflection.reshape_team),
                    ),
                    Setting::Reflect(when) => self.change(
                        project,
                        SettingChange::Reflect {
                            when,
                            on: !settings.reflection.on(when),
                        },
                    ),
                    Setting::ReflectEvery => {
                        use x100_core::signal::ReflectEvery as E;
                        let next = match settings.reflection.every {
                            E::Off => E::SixHours,
                            E::SixHours => E::Daily,
                            E::Daily => E::Off,
                        };
                        self.change(project, SettingChange::ReflectEvery(next));
                    }
                    Setting::Allow(harness) => {
                        let allowed = !settings.allowed.contains(&harness);
                        self.change(project, SettingChange::Allow { harness, allowed });
                    }
                    Setting::DecisionModel => {
                        if self
                            .client
                            .with_state(|s| s.daemon.settings().decision_model.is_some())
                        {
                            self.spawn(async move {
                                client.disconnect_decision_model().await?;
                                Ok("Disconnected the decision model".into())
                            });
                        } else {
                            self.ask(
                                "Provider: 1 Gemini, 2 OpenAI, 3 Jev",
                                Then::DecisionProvider,
                            );
                        }
                    }
                    Setting::ReflectNow => self.spawn(async move {
                        client.reflect(project).await?;
                        Ok("The chief was asked to reflect".into())
                    }),
                    Setting::Objective => self.ask_objective(project),
                    Setting::MergeReview => {
                        use x100_core::review::MergeReview as M;
                        let next = match settings.review.merges {
                            None => Some(M::None),
                            Some(M::None) => Some(M::Main),
                            Some(M::Main) => Some(M::All),
                            Some(M::All) => None,
                        };
                        self.change(project, SettingChange::MergeReview(next));
                    }
                    Setting::Check => {
                        let now = settings.review.check.map(|c| c.command).unwrap_or_default();
                        self.ask_with(
                            "Check command, run by /bin/sh -c before a merge",
                            Then::CheckCommand,
                            &now,
                        );
                    }
                    Setting::CheckGates => {
                        use x100_core::review::CheckGates as G;
                        if let Some(mut check) = settings.review.check {
                            check.gates = match check.gates {
                                G::Every => G::Main,
                                G::Main => G::Every,
                            };
                            self.change(project, SettingChange::Check(Some(check)));
                        }
                    }
                    Setting::CheckNetwork
                    | Setting::CheckNestedSandbox
                    | Setting::CheckSessionBus => {
                        if let Some(mut check) = settings.review.check {
                            match s {
                                Setting::CheckNetwork => check.network = !check.network,
                                Setting::CheckNestedSandbox => {
                                    check.nested_sandbox = !check.nested_sandbox
                                }
                                _ => check.session_bus = !check.session_bus,
                            }
                            self.change(project, SettingChange::Check(Some(check)));
                        }
                    }
                    Setting::CheckBrowser => {
                        let now = settings
                            .review
                            .check
                            .and_then(|c| c.browser)
                            .map_or_else(|| "none".to_owned(), |b| b.display().to_string());
                        self.ask_with(
                            "The browser's path, or none. Install one once with `npx playwright \
                             install chromium`; a snap's browser cannot start in a sandbox",
                            Then::CheckBrowser,
                            &now,
                        );
                    }
                    Setting::ClearCheck => self.change(project, SettingChange::Check(None)),
                    Setting::Sandbox => {
                        let now = settings
                            .sandbox
                            .show
                            .iter()
                            .map(|p| p.display().to_string())
                            .collect::<Vec<_>>()
                            .join(":");
                        self.ask_with(
                            "Paths the project's sandboxes show read-only, separated by :",
                            Then::SandboxShow,
                            &now,
                        );
                    }
                    Setting::ClearObjective => {
                        self.ask("Clear the objective? (y/n)", Then::ClearObjective)
                    }
                    other => self.integration_chosen(project, other),
                }
            }
            _ => {}
        }
    }

    pub(crate) fn change(&mut self, project: x100_core::id::ProjectId, change: SettingChange) {
        let client = self.client.clone();
        self.spawn(async move {
            client.change_setting(project, change).await?;
            Ok(String::new())
        });
    }

    /// Acts on what a prompt was for.
    pub(crate) fn answered(&mut self, then: Then, text: String) {
        use x100_client::words::parse_money;
        let text = text.trim().to_owned();
        let Some(project) = self.project_ui().map(|u| u.id) else {
            return;
        };
        let client = self.client.clone();
        let yes = text.eq_ignore_ascii_case("y") || text.eq_ignore_ascii_case("yes");
        match then {
            Then::NewProjectDir => {}
            Then::AttachPath => self.upload(project, &text, true),
            Then::ProjectBudget => match parse_money(&text) {
                Some(m) => self.change(project, SettingChange::Budget(m)),
                None => self.fail("That is not an amount of dollars"),
            },
            Then::LabShare => match text.parse::<u8>().ok().and_then(|n| Percent::new(n).ok()) {
                Some(p) => self.change(project, SettingChange::LabShare(p)),
                None => self.fail("That is not a share from 0 to 100"),
            },
            Then::LeadBudget(lead) => match parse_money(&text) {
                Some(m) => self.spawn(async move {
                    client.set_lead_budget(project, lead, m).await?;
                    Ok(String::new())
                }),
                None => self.fail("That is not an amount of dollars"),
            },
            Then::Comment(on) if !text.is_empty() => self.spawn(async move {
                client.comment(project, on, text, None).await?;
                Ok("Comment left: its owner is woken to answer in the thread".into())
            }),
            Then::Comment(_) => {}
            Then::CredentialName if !text.is_empty() => self.ask(
                "Hosts it may reach, separated by commas",
                Then::CredentialHosts { name: text },
            ),
            Then::CredentialName => {}
            Then::CredentialHosts { name } => self.ask(
                "Commands that may receive it, separated by commas",
                Then::CredentialCommands { name, hosts: text },
            ),
            Then::CredentialCommands { name, hosts } => self.ask_secret(
                "Value (it is sent, never shown)",
                Then::CredentialValue {
                    name,
                    hosts,
                    commands: text,
                },
            ),
            Then::CredentialValue {
                name,
                hosts,
                commands,
            } => {
                let list = |s: &str| -> std::collections::BTreeSet<String> {
                    s.split(',')
                        .map(str::trim)
                        .filter(|x| !x.is_empty())
                        .map(str::to_owned)
                        .collect()
                };
                let scope = x100_core::credential::CredentialScope {
                    hosts: list(&hosts),
                    commands: list(&commands),
                    projects: x100_core::credential::Projects::Only([project].into()),
                };
                // The value leaves here; the only copy kept is the one in this task.
                self.spawn(async move {
                    client.add_credential(name, text, scope).await?;
                    Ok("Added the credential".into())
                });
            }
            Then::ReplaceValue(c) => self.spawn(async move {
                client.replace_credential(c, text).await?;
                Ok("Replaced the value".into())
            }),
            Then::TakeBack(path) => {
                if yes && let Some(project) = self.project_ui().map(|u| u.id) {
                    self.spawn(async move {
                        let said = format!("Took back {}", path.display());
                        client.revoke_access(project, path).await?;
                        Ok(said)
                    });
                }
            }
            Then::RemoveCredential(c) => {
                if yes {
                    self.spawn(async move {
                        client.remove_credential(c).await?;
                        Ok("Removed the credential".into())
                    });
                }
            }
            Then::DecisionProvider => {
                use x100_core::decision::DecisionProvider as P;
                let provider = match text.to_ascii_lowercase().as_str() {
                    "1" | "gemini" => Some(P::Gemini),
                    "2" | "openai" => Some(P::OpenAi),
                    "3" | "jev" => Some(P::Jev),
                    _ => None,
                };
                match provider {
                    Some(p) => {
                        self.ask_secret("API key (it is sent, never shown)", Then::DecisionKey(p))
                    }
                    None => self.fail("Choose 1, 2 or 3"),
                }
            }
            Then::DecisionKey(provider) => self.spawn(async move {
                client.connect_decision_model(provider, text).await?;
                Ok("Connected the decision model".into())
            }),
            Then::Agent(asked) => self.agent_answered(project, asked, text),
            Then::Daemon(asked) => self.daemon_answered(asked, text),
            Then::Integration(asked) => self.integration_answered(asked, text, yes),
            Then::Objective(asked) => self.objective_answered(project, asked, text),
            Then::ClearObjective if yes => self.clear_objective(project),
            Then::ClearObjective => {}
            Then::RevertTeamChange(change) if yes => self.spawn(async move {
                client.revert_team_change(project, change).await?;
                Ok(format!("Reverted the change to the team at #{}", change.0))
            }),
            Then::RevertTeamChange(_) => {}
            Then::LineComment { task, at } if !text.is_empty() => self.spawn(async move {
                client.comment_on_line(project, task, at, text).await?;
                Ok("Comment left on the line: the agent that wrote it is woken to answer".into())
            }),
            Then::LineComment { .. } => {}
            Then::SendBack(task) => self.spawn(async move {
                client.send_back(project, task, text).await?;
                Ok("Sent back: the work goes back with your comments".into())
            }),
            Then::CheckCommand if !text.is_empty() => {
                let limit = x100_client::words::duration(x100_core::review::DEFAULT_CHECK_LIMIT);
                self.ask_with(
                    "Time limit, such as 30m",
                    Then::CheckLimit { command: text },
                    &limit,
                )
            }
            Then::CheckCommand => {}
            Then::CheckBrowser => {
                let now = client
                    .project(project)
                    .and_then(|p| p.project()?.settings.review.check.clone());
                if let Some(mut check) = now {
                    let text = text.trim();
                    check.browser = (!text.is_empty() && text != "none").then(|| text.into());
                    self.change(project, SettingChange::Check(Some(check)));
                }
            }
            Then::SandboxShow => {
                let now = client
                    .project(project)
                    .and_then(|p| {
                        let vars = &p.project()?.settings.sandbox.env;
                        Some(
                            vars.iter()
                                .map(|(k, v)| format!("{k}={v}"))
                                .collect::<Vec<_>>()
                                .join(" "),
                        )
                    })
                    .unwrap_or_default();
                self.ask_with(
                    "Variables for every command in them, as NAME=value separated by spaces",
                    Then::SandboxEnv { show: text },
                    &now,
                )
            }
            Then::SandboxEnv { show } => {
                let now = client
                    .project(project)
                    .and_then(|p| p.project()?.settings.sandbox.build_room)
                    .map(|r| format!("{}G", r.0 >> 30))
                    .unwrap_or_else(|| "none".to_owned());
                self.ask_with(
                    "Disk each agent's build may take, such as 40G, or none",
                    Then::SandboxRoom { show, env: text },
                    &now,
                )
            }
            Then::SandboxRoom { show, env } => {
                match x100_client::words::parse_sandbox_setup(&show, &env, &text) {
                    Ok(setup) => self.change(project, SettingChange::Sandbox(setup)),
                    Err(why) => self.fail(&why),
                }
            }
            Then::CheckLimit { command } => match x100_client::words::parse_duration(&text) {
                Some(limit) => {
                    let now = client
                        .project(project)
                        .and_then(|p| p.project()?.settings.review.check.clone());
                    self.change(
                        project,
                        SettingChange::Check(Some(x100_core::review::CheckCommand {
                            command,
                            dir: "".into(),
                            limit,
                            network: now.as_ref().is_some_and(|c| c.network),
                            nested_sandbox: now.as_ref().is_some_and(|c| c.nested_sandbox),
                            browser: now.as_ref().and_then(|c| c.browser.clone()),
                            session_bus: now.as_ref().is_some_and(|c| c.session_bus),
                            gates: now.map(|c| c.gates).unwrap_or_default(),
                        })),
                    )
                }
                None => self.fail("That is not a time limit: write it as 30m or 90s"),
            },
        }
    }

    fn upload(&mut self, project: x100_core::id::ProjectId, path: &str, attach: bool) {
        let path = std::path::PathBuf::from(path);
        let (client, tx) = (self.client.clone(), self.tx.clone());
        self.handle.spawn(async move {
            let name = path
                .file_name()
                .map_or_else(|| "file".into(), |n| n.to_string_lossy().into_owned());
            let msg = match tokio::fs::read(&path).await {
                Err(e) => Msg::Notice(format!("! {}: {e}", path.display())),
                Ok(data) => {
                    let media = x100_client::words::media_type(&name);
                    match client.upload_file(project, name, media, data).await {
                        Ok(file) if attach => Msg::Uploaded(Ok(file)),
                        Ok(file) => Msg::Notice(format!("Added {}", file.name)),
                        Err(e) => Msg::Notice(format!("! {e}")),
                    }
                }
            };
            let _ = tx.send(msg);
        });
    }
}
