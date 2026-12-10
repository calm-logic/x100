use gpui::{AnyElement, Context, SharedString, Window, div, prelude::*};

use super::{ASK, Control, OpenMenu, SettingsView, ui};
use crate::notice;
use crate::zoom::px;
use crate::{theme, words};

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
