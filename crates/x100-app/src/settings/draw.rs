use gpui::{AnyElement, Context, SharedString, Window, div, prelude::*};

use super::{Control, SettingsView, ui};
use crate::notice;
use crate::theme;
use crate::zoom::px;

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
                self.name_field(name.clone(), cx),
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
        let code_mode_on = m.code_mode;
        let code_mode =
            ui::row(
                "help-code-mode",
                "Code Mode (experimental)",
                Some(SharedString::from(x100_client::words::CODE_MODE_HELP)),
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(6.))
                    .children(outcome(self, Control::CodeMode))
                    .child(
                        ui::toggle("project-code-mode", code_mode_on, false)
                            .debug_selector(|| "project-code-mode".into())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_code_mode(!code_mode_on, cx)
                            })),
                    ),
            );
        let project_rows = vec![
            name.into_any_element(),
            specs.into_any_element(),
            code_mode.into_any_element(),
        ];

        let mut harness_rows: Vec<AnyElement> = m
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

        let connect_btn =
            ui::add_button("harness-add-open", "harness-add-open", "Connect an account")
                .on_click(cx.listener(|this, _, _, cx| this.open_connect(cx)))
                .into_any_element();

        let connect_form = self
            .connecting
            .as_ref()
            .map(|form| self.render_connect_form(form, cx));

        if harness_rows.is_empty() {
            harness_rows.push(
                ui::row(
                    "help-harnesses-empty",
                    "No connected model accounts",
                    Some(SharedString::from(
                        "Click + to connect a Claude Code, Codex or Antigravity account.",
                    )),
                    ui::value_text("Click + to connect", theme::dim()),
                )
                .into_any_element(),
            );
        }
        harness_rows.push(self.integrations.clone().into_any_element());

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
                "integrations",
                "Integrations",
                Some(SharedString::from(
                    "Choose the model accounts allowed for this project. Connected services are available across projects.",
                )),
                Some(connect_btn),
            ))
            .children(connect_form)
            .child(ui::card(harness_rows))
            .child(self.reflection.clone())
            .child(self.homebox.clone())
            .child(ui::section_heading(
                "sandboxes",
                "Sandboxes",
                Some(SharedString::from(
                    "The isolation switch applies to all projects. Paths, variables and reserved disk apply to this project.",
                )),
                None,
            ))
            .child(ui::card(vec![
                self.sandbox.clone().into_any_element(),
                self.sandboxes.clone().into_any_element(),
            ]))
            .child(self.access.clone())
            .child(self.environments.clone())
            .child(self.decision.clone())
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
