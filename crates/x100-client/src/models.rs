use std::collections::BTreeMap;

use x100_core::effort::Effort;
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::harness::{HarnessKind, HarnessProvider, ModelName, Tier};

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

    pub fn for_model(model: &ModelName, harness_kind: &HarnessKind) -> Self {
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

    pub fn key(&self) -> String {
        match self {
            Self::ClaudeCode => "claude_code".into(),
            Self::Codex => "codex".into(),
            Self::Antigravity => "antigravity".into(),
            Self::Custom(name) => name.to_ascii_lowercase().replace(' ', "_"),
        }
    }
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
            segs.push(crate::words::capital(p));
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
            _ => crate::words::capital(part),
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
