//! Three-pane dynamic model and effort picker for the chat composer:
//! - Left rail: icons for Auto plus every LLM provider configured and allowed for the project.
//! - Center pane: live search and model choices for the selected provider (or all providers under
//!   Auto / search).
//! - Right pane: the exact effort levels supported by the selected model.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use gpui::{
    AnyElement, Bounds, Context, Entity, EventEmitter, Focusable, FontWeight, Image, ImageFormat,
    MouseButton, ObjectFit, PathBuilder, Pixels, Rgba, Subscription, Window, canvas, div, img,
    point, prelude::*, px, rgb,
};
use x100_core::effort::Effort;
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::harness::{HarnessKind, HarnessProvider, ModelName, Tier};
use x100_core::id::ProjectId;

use crate::input::TextInput;
use crate::session::Session;
use crate::theme;

/// The builder's model and effort choice for the chief's next turn. Both default to `None` (Auto).
/// With `fix_subagents`, every other agent of the project runs on the model too; it is off
/// whenever no model is chosen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelSelection {
    pub model: Option<ModelName>,
    pub effort: Option<Effort>,
    pub fix_subagents: bool,
}

/// Which provider family a model belongs to, for the left icon rail.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProviderGroup {
    ClaudeCode,
    Codex,
    Antigravity,
    Custom(String),
}

impl ProviderGroup {
    fn of(kind: &HarnessKind) -> Self {
        match kind.provider() {
            Some(HarnessProvider::ClaudeCode) => Self::ClaudeCode,
            Some(HarnessProvider::Codex) => Self::Codex,
            Some(HarnessProvider::Antigravity) => Self::Antigravity,
            None => match kind {
                HarnessKind::Custom { name } => Self::Custom(name.clone()),
                _ => Self::Custom(kind.name().to_owned()),
            },
        }
    }

    /// Groups a model by its own model family so hosted cross-provider models (such as
    /// `claude-opus-5-5` or `claude-sonnet-5-5` offered via Antigravity) appear under their true
    /// provider icon rather than under Antigravity.
    fn for_model(model: &ModelName, harness_kind: &HarnessKind) -> Self {
        let lower = model.0.to_ascii_lowercase();
        if lower.starts_with("claude-") {
            Self::ClaudeCode
        } else if lower.starts_with("gpt-")
            || lower.starts_with("o1")
            || lower.starts_with("o3")
            || lower.starts_with("o4")
            || lower.starts_with("codex")
        {
            Self::Codex
        } else if lower.starts_with("gemini-") {
            Self::Antigravity
        } else {
            Self::of(harness_kind)
        }
    }

    pub fn label(&self) -> &str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::Antigravity => "Antigravity",
            Self::Custom(name) => name,
        }
    }

    fn key(&self) -> String {
        match self {
            Self::ClaudeCode => "claude_code".into(),
            Self::Codex => "codex".into(),
            Self::Antigravity => "antigravity".into(),
            Self::Custom(name) => name.to_ascii_lowercase().replace(' ', "_"),
        }
    }
}

/// Which left-rail tab is active inside the popover.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Rail {
    Auto,
    Provider(ProviderGroup),
}

/// One deduplicated model available in the current project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelOption {
    pub provider: ProviderGroup,
    pub model: ModelName,
    pub label: String,
    pub short_label: String,
    pub tier: Tier,
    pub efforts: Vec<Effort>,
}

/// Dynamic catalog of providers, models and effort levels available for a project (or a new
/// project from the daemon's configured harnesses).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelCatalog {
    pub providers: Vec<ProviderGroup>,
    pub models: Vec<ModelOption>,
    pub all_efforts: Vec<Effort>,
}

impl ModelCatalog {
    pub fn read(daemon: &DaemonState, project: Option<&ProjectState>) -> Self {
        let active_ids: std::collections::BTreeSet<_> = daemon
            .machines()
            .flat_map(|m| m.harnesses.iter().copied())
            .collect();
        let project_allowed = project
            .and_then(|p| p.project())
            .map(|p| &p.settings.allowed);
        let any_configured = daemon.harnesses().any(|h| {
            let on_machine = active_ids.is_empty() || active_ids.contains(&h.id);
            on_machine && h.is_configured()
        });

        // Key by ModelName so a model offered by multiple allowed harnesses (for example
        // `claude-opus-5-5` on both Claude Code and Antigravity) appears once under its provider
        // family with the union of supported effort levels.
        let mut by_model: BTreeMap<ModelName, (ProviderGroup, Tier, Vec<Effort>, usize)> =
            BTreeMap::new();
        let mut order = 0usize;

        for h in daemon.harnesses() {
            let on_machine = active_ids.is_empty() || active_ids.contains(&h.id);
            let shown = match project_allowed {
                Some(allowed) => allowed.contains(&h.id),
                None => !any_configured || h.is_configured(),
            };
            if !on_machine || !shown {
                continue;
            }
            for offer in &h.models {
                let provider = ProviderGroup::for_model(&offer.model, &h.kind);
                let entry = by_model.entry(offer.model.clone()).or_insert_with(|| {
                    let idx = order;
                    order += 1;
                    (provider.clone(), offer.tier, Vec::new(), idx)
                });
                if offer.tier > entry.1 {
                    entry.1 = offer.tier;
                }
                for (effort, _) in &offer.levels {
                    if !entry.2.contains(effort) {
                        entry.2.push(*effort);
                    }
                }
            }
        }

        let mut providers: Vec<ProviderGroup> = Vec::new();
        let mut staged: Vec<(usize, ModelOption)> = Vec::new();
        let mut all_efforts: Vec<Effort> = Vec::new();

        for (model, (provider, tier, mut efforts, idx)) in by_model {
            efforts.sort();
            efforts.dedup();
            for &e in &efforts {
                if !all_efforts.contains(&e) {
                    all_efforts.push(e);
                }
            }
            if !providers.contains(&provider) {
                providers.push(provider.clone());
            }
            let label = display_model_name(&model.0);
            let short_label = short_model_name(&label);
            staged.push((
                idx,
                ModelOption {
                    provider,
                    model,
                    label,
                    short_label,
                    tier,
                    efforts,
                },
            ));
        }
        providers.sort();
        all_efforts.sort();
        // Strongest tier first, preserving the agent CLI's recency order within each tier.
        staged.sort_by(|(idx_a, a), (idx_b, b)| {
            a.provider
                .cmp(&b.provider)
                .then_with(|| b.tier.cmp(&a.tier))
                .then_with(|| idx_a.cmp(idx_b))
        });
        let models = staged.into_iter().map(|(_, m)| m).collect();

        Self {
            providers,
            models,
            all_efforts,
        }
    }

    pub fn find(&self, model: &ModelName) -> Option<&ModelOption> {
        self.models.iter().find(|m| &m.model == model)
    }

    /// Reconciles `selection` against the current catalog so a disallowed model or unsupported
    /// effort falls back cleanly to Auto.
    pub fn sanitize(&self, selection: &ModelSelection) -> ModelSelection {
        let Some(ref model) = selection.model else {
            let effort = selection.effort.filter(|e| self.all_efforts.contains(e));
            return ModelSelection {
                model: None,
                effort,
                fix_subagents: false,
            };
        };
        let Some(opt) = self.find(model) else {
            return ModelSelection::default();
        };
        let effort = selection.effort.filter(|e| opt.efforts.contains(e));
        ModelSelection {
            model: Some(opt.model.clone()),
            effort,
            fix_subagents: selection.fix_subagents,
        }
    }
}

pub enum ModelPickEvent {
    Changed(ModelSelection),
    Close,
}

pub struct ModelPicker {
    session: Entity<Session>,
    project: Option<ProjectId>,
    selection: ModelSelection,
    rail: Rail,
    search: Entity<TextInput>,
    _search_obs: Subscription,
}

impl EventEmitter<ModelPickEvent> for ModelPicker {}

impl ModelPicker {
    pub fn new(
        session: Entity<Session>,
        project: Option<ProjectId>,
        selection: ModelSelection,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| TextInput::new("Search models…", false, cx));
        let _search_obs = cx.observe(&search, |_, _, cx| cx.notify());
        let catalog = read_catalog(&session, project, cx);
        let rail = selection
            .model
            .as_ref()
            .and_then(|m| catalog.find(m))
            .map(|opt| Rail::Provider(opt.provider.clone()))
            .unwrap_or(Rail::Auto);
        Self {
            session,
            project,
            selection,
            rail,
            search,
            _search_obs,
        }
    }

    pub fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.search.focus_handle(cx), cx);
    }

    pub fn selection(&self) -> &ModelSelection {
        &self.selection
    }

    fn catalog(&self, cx: &Context<Self>) -> ModelCatalog {
        read_catalog(&self.session, self.project, cx)
    }

    fn choose_auto(&mut self, cx: &mut Context<Self>) {
        self.selection = ModelSelection::default();
        cx.emit(ModelPickEvent::Changed(self.selection.clone()));
        cx.emit(ModelPickEvent::Close);
        cx.notify();
    }

    fn choose_model(&mut self, opt: &ModelOption, cx: &mut Context<Self>) {
        let effort = self.selection.effort.filter(|e| opt.efforts.contains(e));
        self.selection = ModelSelection {
            model: Some(opt.model.clone()),
            effort,
            fix_subagents: self.selection.fix_subagents,
        };
        self.rail = Rail::Provider(opt.provider.clone());
        cx.emit(ModelPickEvent::Changed(self.selection.clone()));
        cx.notify();
    }

    fn choose_effort(
        &mut self,
        target_model: Option<ModelName>,
        effort: Option<Effort>,
        cx: &mut Context<Self>,
    ) {
        self.selection = ModelSelection {
            fix_subagents: self.selection.fix_subagents && target_model.is_some(),
            model: target_model,
            effort,
        };
        cx.emit(ModelPickEvent::Changed(self.selection.clone()));
        cx.emit(ModelPickEvent::Close);
        cx.notify();
    }

    /// Fixes every other agent to the chosen model, or lets the router choose theirs again. The
    /// picker stays open, as the model and effort may still be changed.
    fn toggle_fix_subagents(&mut self, cx: &mut Context<Self>) {
        if self.selection.model.is_none() {
            return;
        }
        self.selection.fix_subagents = !self.selection.fix_subagents;
        cx.emit(ModelPickEvent::Changed(self.selection.clone()));
        cx.notify();
    }
}

pub fn read_catalog(
    session: &Entity<Session>,
    project: Option<ProjectId>,
    cx: &gpui::App,
) -> ModelCatalog {
    session.read(cx).client().with_state(|s| {
        let p = project.and_then(|id| s.projects.get(&id));
        ModelCatalog::read(&s.daemon, p)
    })
}

/// Human-friendly label for the trigger button beside Send.
pub fn trigger_label(selection: &ModelSelection, catalog: &ModelCatalog) -> String {
    let base = match &selection.model {
        None => "Auto".to_owned(),
        Some(m) => catalog
            .find(m)
            .map(|o| o.label.clone())
            .unwrap_or_else(|| display_model_name(&m.0)),
    };
    let base = match selection.effort {
        None => base,
        Some(e) => format!("{base} · {}", effort_label(e)),
    };
    if selection.fix_subagents && selection.model.is_some() {
        format!("{base} · All agents")
    } else {
        base
    }
}

/// Provider icon for the trigger button beside Send.
pub fn trigger_icon(selection: &ModelSelection, catalog: &ModelCatalog) -> AnyElement {
    match selection
        .model
        .as_ref()
        .and_then(|m| catalog.find(m))
        .map(|o| &o.provider)
    {
        Some(provider) => provider_icon(provider, 14., true),
        None => auto_icon(14., true),
    }
}

pub fn effort_label(effort: Effort) -> &'static str {
    match effort {
        Effort::Low => "Low",
        Effort::Medium => "Medium",
        Effort::High => "High",
        Effort::Max => "Max",
    }
}

/// Formats a wire model identifier like `claude-opus-5-5`, `gpt-6.2-sol`, or
/// `gemini-pro-orchestrator-neon` for display.
pub fn display_model_name(raw: &str) -> String {
    match raw {
        "gemini-pro-orchestrator-neon" => return "Orchestrator (Neon)".into(),
        "gemini-pro-orchestrator" => return "Orchestrator (Carbon)".into(),
        "gemini-pro-orchestrator-argon" => return "Orchestrator (Argon)".into(),
        "gpt-oss-120b-medium" => return "GPT-OSS 120B".into(),
        _ => {}
    }
    let parts: Vec<&str> = raw.split('-').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return raw.to_owned();
    }
    // Trim trailing 8-digit release date stamps such as `20251001` from Claude model IDs.
    let len = if parts.len() > 2
        && parts
            .last()
            .is_some_and(|p| p.len() == 8 && p.chars().all(|c| c.is_ascii_digit()))
    {
        parts.len() - 1
    } else {
        parts.len()
    };
    let parts = &parts[..len];

    // Codex models read cleanest as `GPT-6.2-Sol` / `GPT-6-Astra`.
    if parts.len() >= 3 && parts[0].eq_ignore_ascii_case("gpt") {
        let mut segs = vec!["GPT".to_owned()];
        for &p in &parts[1..] {
            segs.push(crate::notice::capital(p));
        }
        return segs.join("-");
    }

    let mut out: Vec<String> = Vec::with_capacity(parts.len());
    let mut i = 0;
    while i < parts.len() {
        let part = parts[i];
        // Join adjacent numeric version segments such as `5` + `5` -> `5.5`.
        if part.chars().all(|c| c.is_ascii_digit())
            && i + 1 < parts.len()
            && parts[i + 1].chars().all(|c| c.is_ascii_digit())
            && parts[i + 1].len() <= 2
        {
            out.push(format!("{part}.{}", parts[i + 1]));
            i += 2;
            continue;
        }
        let formatted = match part.to_ascii_lowercase().as_str() {
            "gpt" => "GPT".to_owned(),
            "oss" => "OSS".to_owned(),
            "o1" | "o3" | "o4" => part.to_ascii_lowercase(),
            "mini" => "Mini".to_owned(),
            _ => crate::notice::capital(part),
        };
        out.push(formatted);
        i += 1;
    }
    out.join(" ")
}

fn short_model_name(label: &str) -> String {
    for prefix in ["Claude ", "Gemini ", "GPT-", "GPT "] {
        if let Some(rest) = label.strip_prefix(prefix)
            && !rest.is_empty()
        {
            return rest.to_owned();
        }
    }
    label.to_owned()
}

/// Crisp 4-point sparkle icon for Auto.
pub fn auto_icon(size: f32, active: bool) -> AnyElement {
    let color = if active {
        theme::text()
    } else {
        theme::muted()
    };
    div()
        .flex_none()
        .size(px(size))
        .child(
            canvas(
                |_, _, _| (),
                move |bounds: Bounds<Pixels>, (), window, _| {
                    let s = f32::from(bounds.size.width.min(bounds.size.height));
                    let o = bounds.origin;
                    let at = |x: f32, y: f32| point(o.x + px(x * s), o.y + px(y * s));
                    let mut star = PathBuilder::fill();
                    star.add_polygon(
                        &[
                            at(0.50, 0.08),
                            at(0.61, 0.39),
                            at(0.92, 0.50),
                            at(0.61, 0.61),
                            at(0.50, 0.92),
                            at(0.39, 0.61),
                            at(0.08, 0.50),
                            at(0.39, 0.39),
                        ],
                        true,
                    );
                    if let Ok(path) = star.build() {
                        window.paint_path(path, color);
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}

/// Crisp vector provider icon for the left rail and model rows.
pub fn provider_icon(provider: &ProviderGroup, size: f32, active: bool) -> AnyElement {
    let dim = |c: Rgba| -> Rgba { if active { c } else { Rgba { a: 0.72, ..c } } };
    match provider {
        ProviderGroup::ClaudeCode => {
            // Warm coral-orange Anthropic starburst.
            let color = dim(rgb(0xd97757));
            div()
                .flex_none()
                .size(px(size))
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds: Bounds<Pixels>, (), window, _| {
                            let s = f32::from(bounds.size.width.min(bounds.size.height));
                            let cx = f32::from(bounds.origin.x) + s * 0.5;
                            let cy = f32::from(bounds.origin.y) + s * 0.5;
                            let r_out = s * 0.42;
                            let r_in = s * 0.08;
                            let stroke = px((s * 0.11).max(1.3));
                            for i in 0..8 {
                                let angle = (i as f32) * std::f32::consts::FRAC_PI_4;
                                let mut ray = PathBuilder::stroke(stroke);
                                ray.move_to(point(
                                    px(cx + angle.cos() * r_in),
                                    px(cy + angle.sin() * r_in),
                                ));
                                ray.line_to(point(
                                    px(cx + angle.cos() * r_out),
                                    px(cy + angle.sin() * r_out),
                                ));
                                if let Ok(path) = ray.build() {
                                    window.paint_path(path, color);
                                }
                            }
                        },
                    )
                    .size_full(),
                )
                .into_any_element()
        }
        ProviderGroup::Codex => {
            // Crisp hexagonal OpenAI/Codex knot.
            let color = dim(rgb(0xe5e5ea));
            div()
                .flex_none()
                .size(px(size))
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds: Bounds<Pixels>, (), window, _| {
                            let s = f32::from(bounds.size.width.min(bounds.size.height));
                            let cx = f32::from(bounds.origin.x) + s * 0.5;
                            let cy = f32::from(bounds.origin.y) + s * 0.5;
                            let r = s * 0.40;
                            let stroke = px((s * 0.10).max(1.2));
                            let mut outer = PathBuilder::stroke(stroke);
                            let pts: Vec<_> = (0..6)
                                .map(|i| {
                                    let a = (i as f32) * std::f32::consts::FRAC_PI_3
                                        - std::f32::consts::FRAC_PI_6;
                                    point(px(cx + a.cos() * r), px(cy + a.sin() * r))
                                })
                                .collect();
                            outer.add_polygon(&pts, true);
                            if let Ok(path) = outer.build() {
                                window.paint_path(path, color);
                            }
                            // Inner ring / triad spokes.
                            let r_in = s * 0.16;
                            for i in [0, 2, 4] {
                                let a = (i as f32) * std::f32::consts::FRAC_PI_3
                                    - std::f32::consts::FRAC_PI_6;
                                let mut spoke = PathBuilder::stroke(stroke);
                                spoke.move_to(point(
                                    px(cx + a.cos() * r_in),
                                    px(cy + a.sin() * r_in),
                                ));
                                spoke.line_to(pts[i]);
                                if let Ok(path) = spoke.build() {
                                    window.paint_path(path, color);
                                }
                            }
                        },
                    )
                    .size_full(),
                )
                .into_any_element()
        }
        ProviderGroup::Antigravity => {
            // Official Google Antigravity emblem rendered crisply via SVG with the 4-color
            // Google gradient (red/orange -> yellow -> green -> blue).
            let icon = antigravity_svg();
            div()
                .flex_none()
                .size(px(size))
                .when(!active, |d| d.opacity(0.75))
                .child(img(icon).size_full().object_fit(ObjectFit::Contain))
                .into_any_element()
        }
        ProviderGroup::Custom(name) => {
            let initial = name
                .chars()
                .next()
                .map(|c| c.to_ascii_uppercase().to_string())
                .unwrap_or_else(|| "?".into());
            div()
                .flex_none()
                .size(px(size))
                .rounded(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px((size * 0.62).max(9.)))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if active {
                    theme::text()
                } else {
                    theme::muted()
                })
                .child(initial)
                .into_any_element()
        }
    }
}

/// Cached official Google Antigravity SVG emblem.
fn antigravity_svg() -> Arc<Image> {
    static SVG: OnceLock<Arc<Image>> = OnceLock::new();
    Arc::clone(SVG.get_or_init(|| {
        const BYTES: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24">
  <defs>
    <linearGradient id="ag" x1="12%" y1="88%" x2="88%" y2="28%">
      <stop offset="0%" stop-color="#34A853"/>
      <stop offset="28%" stop-color="#FBBC05"/>
      <stop offset="52%" stop-color="#EA4335"/>
      <stop offset="76%" stop-color="#4285F4"/>
      <stop offset="100%" stop-color="#4285F4"/>
    </linearGradient>
  </defs>
  <path fill="url(#ag)" d="M19.94 20.59c1.09.82 2.73.27 1.23-1.23C16.67 15 17.62 3 12.03 3S7.39 15 2.89 19.36c-1.64 1.64.14 2.05 1.23 1.23c4.23-2.86 3.95-7.91 7.91-7.91s3.68 5.05 7.91 7.91"/>
</svg>"##;
        Arc::new(Image::from_bytes(ImageFormat::Svg, BYTES.to_vec()))
    }))
}

fn search_icon() -> impl IntoElement {
    div().flex_none().size(px(14.)).child(
        canvas(
            |_, _, _| (),
            |bounds: Bounds<Pixels>, (), window, _| {
                let s = f32::from(bounds.size.width.min(bounds.size.height));
                let cx = f32::from(bounds.origin.x) + s * 0.44;
                let cy = f32::from(bounds.origin.y) + s * 0.44;
                let r = s * 0.28;
                let color = theme::dim();
                let stroke = px(1.3);
                let mut circle = PathBuilder::stroke(stroke);
                let pts: Vec<_> = (0..16)
                    .map(|i| {
                        let a = (i as f32) * std::f32::consts::TAU / 16.0;
                        point(px(cx + a.cos() * r), px(cy + a.sin() * r))
                    })
                    .collect();
                circle.add_polygon(&pts, true);
                if let Ok(path) = circle.build() {
                    window.paint_path(path, color);
                }
                let mut handle = PathBuilder::stroke(stroke);
                handle.move_to(point(px(cx + r * 0.72), px(cy + r * 0.72)));
                handle.line_to(point(
                    bounds.origin.x + px(s * 0.86),
                    bounds.origin.y + px(s * 0.86),
                ));
                if let Ok(path) = handle.build() {
                    window.paint_path(path, color);
                }
            },
        )
        .size_full(),
    )
}

impl Render for ModelPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let catalog = self.catalog(cx);
        let active_selection = catalog.sanitize(&self.selection);
        let query = self.search.read(cx).text().trim().to_ascii_lowercase();
        let searching = !query.is_empty();

        // Keep the active rail valid if a provider was turned off in project settings.
        if let Rail::Provider(ref p) = self.rail
            && !catalog.providers.contains(p)
        {
            self.rail = Rail::Auto;
        }

        // Models shown in the center column: all configured models when searching or on Auto,
        // otherwise only the selected provider's models.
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

        // The right-hand Effort pane always targets the selected model (or all supported efforts
        // when Auto is active). Hovering another model row on the way to the Effort pane must not
        // retarget it or leave a second row highlighted.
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

        let accent = rgb(0x3b82f6);

        // Left provider icon rail.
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
                    .child(auto_icon(16., true))
                    .when(auto_rail_active, |d| {
                        d.child(
                            div()
                                .absolute()
                                .right(px(-4.))
                                .top(px(6.))
                                .bottom(px(6.))
                                .w(px(2.))
                                .rounded(px(1.))
                                .bg(accent),
                        )
                    }),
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
                crate::widgets::clickable_active(gpui::SharedString::from(sel.clone()), active)
                    .debug_selector(move || sel.clone())
                    .relative()
                    .w(px(34.))
                    .h(px(32.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(active, |d| d.bg(theme::selected()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.rail = Rail::Provider(prov_click.clone());
                        cx.notify();
                    }))
                    .child(provider_icon(provider, 16., true))
                    .when(active, |d| {
                        d.child(
                            div()
                                .absolute()
                                .right(px(-4.))
                                .top(px(6.))
                                .bottom(px(6.))
                                .w(px(2.))
                                .rounded(px(1.))
                                .bg(accent),
                        )
                    }),
            );
        }

        // Center column: search bar + scrollable model list.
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
                crate::widgets::clickable_active(gpui::SharedString::from(sel.clone()), selected)
                    .debug_selector(move || sel.clone())
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(selected, |d| d.bg(theme::selected()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| this.choose_model(&opt_click, cx)),
                    )
                    .child(provider_icon(&opt.provider, 14., true))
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

        // Right column: Effort level choices for the selected model.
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

        // Bottom left: whether every other agent runs on the chosen model too. Auto has no model
        // to fix them to, so there it is off and cannot be turned on.
        let can_fix = active_selection.model.is_some();
        let fixed = can_fix && active_selection.fix_subagents;
        let tip = if can_fix {
            "Every lead and worker runs on this model too"
        } else {
            "Pick a model first: every lead and worker then runs on it too"
        };
        let fix = div()
            .flex_none()
            .px(px(10.))
            .py(px(8.))
            .border_t_1()
            .border_color(theme::line())
            .flex()
            .child(
                div()
                    .id("model-fix-subagents")
                    .debug_selector(|| "model-fix-subagents".into())
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(!can_fix, |d| d.opacity(0.45))
                    .when(can_fix, |d| {
                        d.cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_fix_subagents(cx)))
                    })
                    .tooltip(move |_, cx| cx.new(|_| crate::widgets::HoverTip(tip.into())).into())
                    .child(crate::settings::ui::checkbox(
                        "model-fix-subagents-box",
                        fixed,
                    ))
                    .child(
                        div()
                            .text_size(px(theme::SMALL))
                            .text_color(if can_fix { theme::body() } else { theme::dim() })
                            .child("Fix subagents"),
                    ),
            );

        div()
            .id("model-picker-popover")
            .debug_selector(|| "model-picker-popover".into())
            .w(px(410.))
            .max_w_full()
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
                    .child(right),
            )
            .child(fix)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::time::Duration;
    use x100_core::action::AskMeAbout;
    use x100_core::effort::{Effort, EffortRange};
    use x100_core::event::{DaemonEvent, Envelope, ProjectEvent, Seq};
    use x100_core::fold::{DaemonState, ProjectState};
    use x100_core::harness::{
        Harness, HarnessKind, Login, Machine, ModelName, ModelOffer, Support, Tier,
    };
    use x100_core::id::{AgentId, HarnessId, MachineId};
    use x100_core::money::{Money, Percent, Price, Rates};
    use x100_core::party::Actor;
    use x100_core::project::Settings;
    use x100_core::time::Timestamp;

    fn offer(name: &str, tier: Tier, efforts: &[Effort]) -> ModelOffer {
        let price = Price {
            rates: Rates {
                input: Money::from_micros(100),
                output: Money::from_micros(500),
                cache_read: Money::ZERO,
                cache_write_short: Money::ZERO,
                cache_write_long: Money::ZERO,
            },
            long_context: None,
        };
        ModelOffer {
            model: ModelName(name.into()),
            tier,
            context_window: 200_000,
            cache_lifetime: Duration::from_secs(300),
            levels: efforts.iter().map(|&e| (e, price)).collect(),
        }
    }

    #[test]
    fn catalog_is_dynamic_per_project_and_sanitizes_selection() {
        let mut daemon = DaemonState::default();
        let claude = HarnessId::from_u128(1);
        let codex = HarnessId::from_u128(2);
        let machine = MachineId::from_u128(10);
        let mut seq = 0u64;
        let mut push_d = |e: DaemonEvent| {
            seq += 1;
            daemon
                .apply(&Envelope {
                    seq: Seq(seq),
                    at: Timestamp::from_millis(seq * 1000),
                    by: Actor::Daemon,
                    event: e,
                })
                .unwrap();
        };
        push_d(DaemonEvent::HarnessAdded(Harness {
            id: claude,
            kind: HarnessKind::ClaudeCodeTerminal,
            label: None,
            models: vec![
                offer(
                    "claude-haiku-5-5",
                    Tier::Small,
                    &[Effort::Low, Effort::Medium],
                ),
                offer(
                    "claude-opus-5-5",
                    Tier::Top,
                    &[Effort::Low, Effort::Medium, Effort::High, Effort::Max],
                ),
            ],
            support: Support::default(),
            login: Some(Login("/home/u/.claude".into())),
            credential: None,
        }));
        push_d(DaemonEvent::HarnessAdded(Harness {
            id: codex,
            kind: HarnessKind::CodexTerminal,
            label: None,
            models: vec![offer(
                "gpt-6-astra",
                Tier::Top,
                &[Effort::Medium, Effort::High],
            )],
            support: Support::default(),
            login: Some(Login("/home/u/.codex".into())),
            credential: None,
        }));
        push_d(DaemonEvent::MachineAdded(Machine {
            id: machine,
            name: "host".into(),
            harnesses: vec![claude, codex],
            cap: 8,
            passed_over: Vec::new(),
        }));

        // Project allows only Claude Code (not Codex).
        let mut project = ProjectState::default();
        let settings = Settings {
            ask_me_about: AskMeAbout::HighRiskOnly,
            budget: Money::from_dollars(50),
            lab_share: Percent::new(10).unwrap(),
            trial_before_commit: false,
            remote_repo: false,
            after_merge: None,
            allowed: BTreeSet::from([claude]),
            reflection: Default::default(),
            review: Default::default(),
            sandbox: Default::default(),
        };
        project
            .apply(&Envelope {
                seq: Seq(1),
                at: Timestamp::from_millis(1000),
                by: Actor::Builder,
                event: ProjectEvent::Created {
                    name: "Fernleaf".into(),
                    ceo: AgentId::from_u128(1),
                    charter: "Own it".into(),
                    effort: EffortRange::FULL,
                    settings,
                },
            })
            .unwrap();

        let cat = ModelCatalog::read(&daemon, Some(&project));
        assert_eq!(cat.providers, vec![ProviderGroup::ClaudeCode]);
        // Strongest tier appears first.
        assert_eq!(
            cat.models
                .iter()
                .map(|m| m.model.0.as_str())
                .collect::<Vec<_>>(),
            vec!["claude-opus-5-5", "claude-haiku-5-5"]
        );
        assert_eq!(cat.models[0].label, "Claude Opus 5.5");
        assert_eq!(cat.models[0].short_label, "Opus 5.5");
        assert_eq!(
            cat.models[0].efforts,
            vec![Effort::Low, Effort::Medium, Effort::High, Effort::Max]
        );
        assert_eq!(cat.models[1].efforts, vec![Effort::Low, Effort::Medium]);

        // Unsupported effort on Haiku drops back to Auto effort while keeping Haiku.
        let sanitized = cat.sanitize(&ModelSelection {
            model: Some(ModelName("claude-haiku-5-5".into())),
            effort: Some(Effort::Max),
            fix_subagents: false,
        });
        assert_eq!(
            sanitized,
            ModelSelection {
                model: Some(ModelName("claude-haiku-5-5".into())),
                effort: None,
                fix_subagents: false,
            }
        );

        // Disallowed Codex model drops back to Auto.
        let sanitized_disallowed = cat.sanitize(&ModelSelection {
            model: Some(ModelName("gpt-6-astra".into())),
            effort: Some(Effort::High),
            fix_subagents: true,
        });
        assert_eq!(sanitized_disallowed, ModelSelection::default());
    }

    #[test]
    fn hosted_claude_models_on_antigravity_group_under_claude_and_display_names_match() {
        let mut daemon = DaemonState::default();
        let agy = HarnessId::from_u128(3);
        let machine = MachineId::from_u128(10);
        let mut seq = 0u64;
        let mut push_d = |e: DaemonEvent| {
            seq += 1;
            daemon
                .apply(&Envelope {
                    seq: Seq(seq),
                    at: Timestamp::from_millis(seq * 1000),
                    by: Actor::Daemon,
                    event: e,
                })
                .unwrap();
        };
        push_d(DaemonEvent::HarnessAdded(Harness {
            id: agy,
            kind: HarnessKind::AntigravityLogin,
            label: None,
            models: vec![
                offer("gemini-4-neon", Tier::Top, &[Effort::Low, Effort::Max]),
                offer(
                    "claude-opus-5-5",
                    Tier::Top,
                    &[Effort::Low, Effort::Medium, Effort::High],
                ),
                offer(
                    "claude-sonnet-5-5",
                    Tier::Mid,
                    &[Effort::Low, Effort::Medium, Effort::High],
                ),
            ],
            support: Support::default(),
            login: Some(Login("/home/u/.gemini/antigravity-cli".into())),
            credential: None,
        }));
        push_d(DaemonEvent::MachineAdded(Machine {
            id: machine,
            name: "host".into(),
            harnesses: vec![agy],
            cap: 8,
            passed_over: Vec::new(),
        }));

        let cat = ModelCatalog::read(&daemon, None);
        assert_eq!(
            cat.providers,
            vec![ProviderGroup::ClaudeCode, ProviderGroup::Antigravity]
        );
        assert_eq!(
            cat.find(&ModelName("claude-opus-5-5".into()))
                .map(|m| &m.provider),
            Some(&ProviderGroup::ClaudeCode)
        );
        assert_eq!(
            cat.find(&ModelName("claude-sonnet-5-5".into()))
                .map(|m| &m.provider),
            Some(&ProviderGroup::ClaudeCode)
        );
        assert_eq!(
            cat.find(&ModelName("gemini-4-neon".into()))
                .map(|m| &m.provider),
            Some(&ProviderGroup::Antigravity)
        );

        assert_eq!(
            display_model_name("gemini-pro-orchestrator-neon"),
            "Orchestrator (Neon)"
        );
        assert_eq!(
            display_model_name("gemini-pro-orchestrator"),
            "Orchestrator (Carbon)"
        );
        assert_eq!(display_model_name("gpt-6.2-sol"), "GPT-6.2-Sol");
        assert_eq!(display_model_name("gpt-oss-120b-medium"), "GPT-OSS 120B");
        assert_eq!(
            display_model_name("claude-haiku-4-5-20251001"),
            "Claude Haiku 4.5"
        );
    }
}
