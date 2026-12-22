use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use crate::zoom::px;
use gpui::{
    AnyElement, Bounds, Context, Entity, EventEmitter, Focusable, FontWeight, Image, ImageFormat,
    ObjectFit, PathBuilder, Pixels, Subscription, Window, canvas, div, img, point, prelude::*,
};
use x100_core::action::AskMeAbout;
use x100_core::effort::Effort;
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::harness::{HarnessKind, HarnessProvider, ModelName, Tier};
use x100_core::id::ProjectId;

use crate::input::TextInput;
use crate::session::Session;
use crate::theme;

mod draw;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelSelection {
    pub model: Option<ModelName>,
    pub effort: Option<Effort>,
    pub fix_subagents: bool,
}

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

    pub(crate) fn for_model(model: &ModelName, harness_kind: &HarnessKind) -> Self {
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

#[derive(Debug, Clone, PartialEq, Eq)]
enum Rail {
    Auto,
    Provider(ProviderGroup),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelOption {
    pub provider: ProviderGroup,
    pub model: ModelName,
    pub label: String,
    pub short_label: String,
    pub tier: Tier,
    pub efforts: Vec<Effort>,
}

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
    pub(super) project_wide: bool,
    approvals_open: bool,
    approval_change: Option<crate::notice::Outcome>,
    _settings: Subscription,
    session: Entity<Session>,
    project: Option<ProjectId>,
    selection: ModelSelection,
    rail: Rail,
    root: gpui::FocusHandle,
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
        let settings = cx.subscribe(&session, |this, _, event, cx| {
            use crate::session::SessionEvent;
            use x100_client::Change;
            match event {
                SessionEvent::Changed(Change::Project { project, changes })
                    if Some(*project) == this.project
                        && changes
                            .parts
                            .contains(&x100_core::fold::ProjectPart::Settings) =>
                {
                    cx.notify()
                }
                SessionEvent::Changed(Change::Reset) => cx.notify(),
                _ => {}
            }
        });
        Self {
            session,
            project,
            approvals_open: false,
            approval_change: None,
            _settings: settings,
            selection,
            rail,
            project_wide: true,
            root: cx.focus_handle(),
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

    fn approvals(&self, cx: &Context<Self>) -> Option<AskMeAbout> {
        if !self.project_wide {
            return None;
        }
        self.session.read(cx).project(self.project?, |p, _| {
            Some(p.project()?.settings.ask_me_about)
        })?
    }

    fn change_approvals(&mut self, level: AskMeAbout, cx: &mut Context<Self>) {
        use crate::notice::{self, Outcome};
        use x100_core::project::SettingChange;
        let Some(project) = self.project else { return };
        self.approvals_open = false;
        cx.notify();
        if self.approvals(cx) == Some(level)
            || matches!(self.approval_change, Some(Outcome::Working))
        {
            return;
        }
        let client = self.session.read(cx).client().clone();
        self.approval_change = Some(Outcome::Working);
        notice::run(
            cx,
            async move {
                client
                    .change_setting(project, SettingChange::AskMeAbout(level))
                    .await
            },
            |this, result, cx| {
                this.approval_change = result.err();
                cx.notify();
            },
        );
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

pub fn trigger_icon(selection: &ModelSelection, catalog: &ModelCatalog) -> AnyElement {
    match selection
        .model
        .as_ref()
        .and_then(|m| catalog.find(m))
        .map(|o| &o.provider)
    {
        Some(provider) => provider_icon(provider, 16.),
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
                    let at = |x: f32, y: f32| point(o.x + gpui::px(x * s), o.y + gpui::px(y * s));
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

pub(super) fn model_button(
    id: impl Into<gpui::ElementId>,
    active: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .cursor_pointer()
        .text_color(theme::text())
        .when(active, |d| d.bg(theme::selected()))
        .when(!active, |d| d.hover(|s| s.bg(theme::hover())))
}

pub(crate) fn provider_icon(provider: &ProviderGroup, size: f32) -> AnyElement {
    static CLAUDE: OnceLock<Arc<Image>> = OnceLock::new();
    static OPENAI: OnceLock<Arc<Image>> = OnceLock::new();
    static ANTIGRAVITY: OnceLock<Arc<Image>> = OnceLock::new();
    let frame = div().flex_none().size(px(size));
    let (cache, format, bytes): (_, _, &[u8]) = match provider {
        ProviderGroup::ClaudeCode => (
            &CLAUDE,
            ImageFormat::Png,
            include_bytes!("../../assets/providers/claude.png"),
        ),
        ProviderGroup::Codex => (
            &OPENAI,
            ImageFormat::Svg,
            include_bytes!("../../assets/providers/openai.svg"),
        ),
        ProviderGroup::Antigravity => (
            &ANTIGRAVITY,
            ImageFormat::Png,
            include_bytes!("../../assets/providers/antigravity.png"),
        ),
        ProviderGroup::Custom(name) => {
            let initial = name.chars().next().unwrap_or('?').to_ascii_uppercase();
            return frame
                .flex()
                .items_center()
                .justify_center()
                .text_size(px((size * 0.62).max(9.)))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text())
                .child(initial.to_string())
                .into_any_element();
        }
    };
    let logo = cache.get_or_init(|| Arc::new(Image::from_bytes(format, bytes.to_vec())));
    frame
        .child(img(logo.clone()).size_full().object_fit(ObjectFit::Contain))
        .into_any_element()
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
                        point(gpui::px(cx + a.cos() * r), gpui::px(cy + a.sin() * r))
                    })
                    .collect();
                circle.add_polygon(&pts, true);
                if let Ok(path) = circle.build() {
                    window.paint_path(path, color);
                }
                let mut handle = PathBuilder::stroke(stroke);
                handle.move_to(point(gpui::px(cx + r * 0.72), gpui::px(cy + r * 0.72)));
                handle.line_to(point(
                    bounds.origin.x + gpui::px(s * 0.86),
                    bounds.origin.y + gpui::px(s * 0.86),
                ));
                if let Ok(path) = handle.build() {
                    window.paint_path(path, color);
                }
            },
        )
        .size_full(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::time::Duration;
    use x100_core::action::AskMeAbout;
    use x100_core::effort::Effort;
    use x100_core::event::{DaemonEvent, Envelope, ProjectEvent, Seq};
    use x100_core::fold::{DaemonState, ProjectState};
    use x100_core::harness::{
        Harness, HarnessKind, Login, Machine, ModelName, ModelOffer, Support, Tier,
    };
    use x100_core::id::{AgentId, HarnessId, MachineId};
    use x100_core::money::{Money, Price, Rates};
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
            reach: x100_core::machine::Reach::Here,
            risk_floor: x100_core::action::Risk::Low,
            health: None,
        }));

        let mut project = ProjectState::default();
        let settings = Settings {
            effort: x100_core::effort::EffortRange::FULL,
            ask_me_about: AskMeAbout::HighRiskOnly,
            budget: Money::from_dollars(50),
            remote_repo: false,
            specs: true,
            spec_dir: "specs".into(),
            max_delegation_depth: x100_core::project::MAX_DELEGATION_DEPTH,
            max_open_children: x100_core::project::MAX_OPEN_CHILDREN,
            code_mode: false,
            after_merge: None,
            pipeline: Vec::new(),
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
                    lead: AgentId::from_u128(1),
                    settings,
                },
            })
            .unwrap();

        let cat = ModelCatalog::read(&daemon, Some(&project));
        assert_eq!(cat.providers, vec![ProviderGroup::ClaudeCode]);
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
            reach: x100_core::machine::Reach::Here,
            risk_floor: x100_core::action::Risk::Low,
            health: None,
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
