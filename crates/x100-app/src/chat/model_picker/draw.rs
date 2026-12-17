use gpui::{Context, FontWeight, MouseButton, Window, div, prelude::*, rgb};
use x100_core::action::AskMeAbout;
use x100_core::effort::Effort;

use super::{ModelOption, ModelPicker, Rail, auto_icon, effort_label, provider_icon, search_icon};
use crate::theme;
use crate::zoom::px;

impl Render for ModelPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let catalog = self.catalog(cx);
        let active_selection = catalog.sanitize(&self.selection);
        let query = self.search.read(cx).text().trim().to_ascii_lowercase();
        let searching = !query.is_empty();

        if let Rail::Provider(ref p) = self.rail
            && !catalog.providers.contains(p)
        {
            self.rail = Rail::Auto;
        }

        let visible_models: Vec<ModelOption> = catalog
            .models
            .iter()
            .filter(|m| {
                let provider_ok = searching
                    || match &self.rail {
                        Rail::Auto => true,
                        Rail::Provider(p) => &m.provider == p,
                    };
                let query_ok = !searching
                    || m.label.to_ascii_lowercase().contains(&query)
                    || m.model.0.to_ascii_lowercase().contains(&query)
                    || m.provider.label().to_ascii_lowercase().contains(&query);
                provider_ok && query_ok
            })
            .cloned()
            .collect();

        let show_auto_row =
            (!searching && self.rail == Rail::Auto) || (searching && "auto".contains(&query));

        let selected_model: Option<&ModelOption> = active_selection
            .model
            .as_ref()
            .and_then(|m| catalog.find(m));
        let effort_target = selected_model.map(|m| m.model.clone());
        let effort_header = selected_model
            .map(|m| m.short_label.clone())
            .unwrap_or_else(|| "Auto".to_owned());
        let effort_levels: Vec<Effort> = selected_model
            .map(|m| m.efforts.clone())
            .unwrap_or_else(|| catalog.all_efforts.clone());

        let auto_rail_active = self.rail == Rail::Auto;
        let mut rail = div()
            .flex_none()
            .w(px(42.))
            .py(px(8.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .child(
                crate::widgets::clickable_active("model-provider-auto", auto_rail_active)
                    .debug_selector(|| "model-provider-auto".into())
                    .relative()
                    .w(px(34.))
                    .h(px(32.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(auto_rail_active, |d| d.bg(theme::selected()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.rail = Rail::Auto;
                        cx.notify();
                    }))
                    .map(|d| crate::widgets::tipped(d, "Auto".into()))
                    .child(auto_icon(16., true)),
            );

        if !catalog.providers.is_empty() {
            rail = rail.child(div().w(px(20.)).h(px(1.)).my(px(2.)).bg(theme::line()));
        }

        for provider in &catalog.providers {
            let active = self.rail == Rail::Provider(provider.clone());
            let key = provider.key();
            let sel = format!("model-provider-{key}");
            let prov_click = provider.clone();
            rail = rail.child(
                super::model_button(gpui::SharedString::from(sel.clone()), active)
                    .debug_selector(move || sel.clone())
                    .relative()
                    .w(px(34.))
                    .h(px(32.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.rail = Rail::Provider(prov_click.clone());
                        cx.notify();
                    }))
                    .map(|d| crate::widgets::tipped(d, provider.label().to_owned().into()))
                    .child(provider_icon(provider, 20.)),
            );
        }

        let mut model_list = div()
            .id("model-picker-list")
            .flex_1()
            .min_h_0()
            .max_h(px(260.))
            .overflow_y_scroll()
            .p(px(6.))
            .flex()
            .flex_col()
            .gap(px(2.));

        if show_auto_row {
            let selected = active_selection.model.is_none();
            model_list = model_list.child(
                crate::widgets::clickable_active("model-option-auto", selected)
                    .debug_selector(|| "model-option-auto".into())
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(selected, |d| d.bg(theme::selected()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.choose_auto(cx)),
                    )
                    .child(auto_icon(14., true))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(theme::SMALL))
                            .font_weight(if selected {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .child("Auto"),
                    )
                    .child(
                        div()
                            .text_size(px(theme::TINY))
                            .text_color(theme::body())
                            .child(if selected { "✓" } else { "Router" }),
                    ),
            );
        }

        for opt in &visible_models {
            let selected = active_selection.model.as_ref() == Some(&opt.model);
            let sel = format!("model-option-{}", opt.model.0);
            let opt_click = opt.clone();
            model_list = model_list.child(
                super::model_button(gpui::SharedString::from(sel.clone()), selected)
                    .debug_selector(move || sel.clone())
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| this.choose_model(&opt_click, cx)),
                    )
                    .child(provider_icon(&opt.provider, 16.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(theme::SMALL))
                            .font_weight(if selected {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .child(opt.label.clone()),
                    )
                    .when(selected, |d| {
                        d.child(div().flex_none().text_size(px(theme::SMALL)).child("✓"))
                    }),
            );
        }

        if !show_auto_row && visible_models.is_empty() {
            model_list = model_list.child(
                div()
                    .px(px(10.))
                    .py(px(14.))
                    .text_size(px(theme::TINY))
                    .text_color(theme::dim())
                    .child("No allowed models match."),
            );
        }

        let center = div()
            .flex_1()
            .min_w(px(210.))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .px(px(10.))
                    .py(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(search_icon())
                    .child(div().flex_1().min_w_0().child(self.search.clone())),
            )
            .child(model_list);

        let mut effort_list = div()
            .flex_1()
            .min_h_0()
            .p(px(6.))
            .flex()
            .flex_col()
            .gap(px(2.));

        let auto_effort_active = active_selection.effort.is_none();
        let target_for_auto = effort_target.clone();
        effort_list = effort_list.child(
            crate::widgets::clickable_active("effort-option-auto", auto_effort_active)
                .debug_selector(|| "effort-option-auto".into())
                .px(px(8.))
                .py(px(6.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .when(auto_effort_active, |d| d.bg(theme::selected()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.choose_effort(target_for_auto.clone(), None, cx)
                    }),
                )
                .child(
                    div()
                        .text_size(px(theme::SMALL))
                        .font_weight(if auto_effort_active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .child("Auto"),
                )
                .when(auto_effort_active, |d| {
                    d.child(div().text_size(px(theme::SMALL)).child("✓"))
                }),
        );

        for effort in effort_levels {
            let active = active_selection.effort == Some(effort);
            let label = effort_label(effort);
            let sel = format!("effort-option-{}", label.to_ascii_lowercase());
            let target = effort_target.clone();
            effort_list = effort_list.child(
                crate::widgets::clickable_active(gpui::SharedString::from(sel.clone()), active)
                    .debug_selector(move || sel.clone())
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .when(active, |d| d.bg(theme::selected()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.choose_effort(target.clone(), Some(effort), cx)
                        }),
                    )
                    .child(
                        div()
                            .text_size(px(theme::SMALL))
                            .font_weight(if active {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .child(label),
                    )
                    .when(active, |d| {
                        d.child(div().text_size(px(theme::SMALL)).child("✓"))
                    }),
            );
        }

        let right = div()
            .flex_none()
            .w(px(148.))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .px(px(10.))
                    .py(px(9.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(theme::SMALL))
                            .text_color(theme::muted())
                            .child("Effort"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_right()
                            .text_size(px(theme::TINY))
                            .text_color(theme::dim())
                            .child(effort_header),
                    ),
            )
            .child(effort_list);

        let can_fix = active_selection.model.is_some();
        let fixed = can_fix && active_selection.fix_subagents;
        let tip = if can_fix {
            "Every agent runs on this model too"
        } else {
            "Pick a model first: every agent then runs on it too"
        };
        let approvals = self.approvals(cx);
        let fix = div()
            .flex_none()
            .px(px(10.))
            .py(px(8.))
            .border_t_1()
            .border_color(theme::line())
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(6.))
            .child(
                div()
                    .id("model-fix-subagents")
                    .debug_selector(|| "model-fix-subagents".into())
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(can_fix, |d| {
                        d.cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_fix_subagents(cx)))
                    })
                    .tooltip(move |_, cx| cx.new(|_| crate::widgets::HoverTip(tip.into())).into())
                    .child(
                        crate::settings::ui::checkbox("model-fix-subagents-box", fixed)
                            .when(!can_fix, |d| d.opacity(0.45)),
                    )
                    .child(
                        div()
                            .text_size(px(theme::SMALL))
                            .text_color(if can_fix { theme::body() } else { theme::dim() })
                            .child("Fix subagents"),
                    ),
            )
            .when_some(approvals, |d, level| {
                d.child(
                    crate::widgets::clickable_active("model-approvals", self.approvals_open)
                        .debug_selector(|| "model-approvals".into())
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(7.))
                        .py(px(4.))
                        .rounded(px(5.))
                        .text_size(px(theme::SMALL))
                        .child(div().text_color(theme::muted()).child("Ask me about"))
                        .child(
                            div()
                                .debug_selector(move || format!("model-approvals-{level:?}"))
                                .child(crate::words::ask_me_about(level)),
                        )
                        .child("▾")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.approvals_open = !this.approvals_open;
                            cx.notify();
                        })),
                )
            });
        let options = approvals.filter(|_| self.approvals_open).map(|current| {
            use AskMeAbout::*;
            div()
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .justify_end()
                .items_end()
                .p(px(6.))
                .id("approval-overlay")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.approvals_open = false;
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .id("approval-options")
                        .overflow_y_scroll()
                        .max_h_full()
                        .p(px(4.))
                        .gap(px(2.))
                        .rounded(px(8.))
                        .bg(theme::raised())
                        .shadow_lg()
                        .children(
                            [Nothing, HighRiskOnly, MediumAndUp, EveryDecision]
                                .into_iter()
                                .enumerate()
                                .map(|(i, level)| {
                                    crate::settings::ui::dropdown_option(
                                        ("ask", i),
                                        format!("ask-{i}"),
                                        crate::words::ask_me_about(level),
                                        level == current,
                                        cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.change_approvals(level, cx);
                                        }),
                                    )
                                }),
                        ),
                )
        });

        crate::widgets::confined(div(), &self.root)
            .id("model-picker-popover")
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape"
                    && !event.keystroke.modifiers.modified()
                    && !this.search.read(cx).is_composing()
                {
                    cx.stop_propagation();
                    if this.approvals_open {
                        this.approvals_open = false;
                        cx.notify();
                    } else {
                        cx.emit(super::ModelPickEvent::Close);
                    }
                }
            }))
            .debug_selector(|| "model-picker-popover".into())
            .w(px(410.))
            .max_w(window.viewport_size().width - px(16.))
            .max_h(window.viewport_size().height - px(16.))
            .min_h(px(210.))
            .rounded(px(10.))
            .bg(rgb(0x141416))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(rail)
                    .child(center)
                    .child(right)
                    .children(options),
            )
            .when(self.project_wide, |d| d.child(fix))
            .children(self.approval_change.as_ref().map(crate::notice::line))
    }
}
