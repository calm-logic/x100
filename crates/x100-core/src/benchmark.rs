//! Bundled Artificial Analysis measurements. Model identity is independent of the login that offers it.

use std::sync::LazyLock;

use serde::Deserialize;

use crate::harness::{HarnessProvider, Tier};

#[derive(Debug, Deserialize)]
pub struct Measurement {
    pub id: String,
    /// The endpoint on which these figures were measured.
    pub provider: HarnessProvider,
    #[serde(default)]
    pub also_on: Vec<HarnessProvider>,
    pub intelligence_v5: Option<f64>,
    pub coding_agent: Option<f64>,
    pub input_usd_per_1m: Option<f64>,
    pub output_usd_per_1m: Option<f64>,
    pub blended_3to1_usd_per_1m: Option<f64>,
    pub output_tok_per_sec: Option<u32>,
    pub output_tok_per_sec_range: Option<String>,
    pub effort_measured: String,
    pub suggested_tier: SuggestedTier,
}

impl Measurement {
    /// Base input and output rates in microdollars per million tokens.
    pub fn rates_micros(&self) -> Option<(u64, u64)> {
        let micros = |usd: f64| (usd * 1_000_000.0).round() as u64;
        Some((
            micros(self.input_usd_per_1m?),
            micros(self.output_usd_per_1m?),
        ))
    }
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuggestedTier {
    Small,
    Mid,
    TopOrUpperMid,
    Top,
}

impl SuggestedTier {
    /// An existing harness tier takes precedence. The upper-mid suggestion keeps Carbon at Mid.
    pub fn fallback(self) -> Tier {
        match self {
            Self::Small => Tier::Small,
            Self::Mid | Self::TopOrUpperMid => Tier::Mid,
            Self::Top => Tier::Top,
        }
    }
}

#[derive(Debug, Deserialize)]
struct Legacy {
    models: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct Snapshot {
    pub source: String,
    pub captured_at: String,
    models: Vec<Measurement>,
    legacy_models_note: Legacy,
}

pub static SNAPSHOT: LazyLock<Snapshot> = LazyLock::new(|| {
    serde_json::from_str(include_str!("artificial-analysis-2026-11-30.json"))
        .expect("validated Artificial Analysis snapshot")
});

#[derive(Debug, Clone, Copy)]
pub enum Coverage<'a> {
    Measured(&'a Measurement),
    Legacy,
    Unknown,
}

impl Snapshot {
    /// The same endpoint family across distinct logins and explicitly listed hosted aliases.
    pub fn offered(&self, provider: Option<HarnessProvider>, id: &str) -> Coverage<'_> {
        match self.lookup(id) {
            Coverage::Measured(row)
                if provider.is_some_and(|p| p == row.provider || row.also_on.contains(&p)) =>
            {
                Coverage::Measured(row)
            }
            Coverage::Legacy
                if matches!(
                    (provider, id.split('-').next()),
                    (Some(HarnessProvider::ClaudeCode), Some("claude"))
                        | (Some(HarnessProvider::Codex), Some("gpt"))
                ) =>
            {
                Coverage::Legacy
            }
            _ => Coverage::Unknown,
        }
    }

    pub fn lookup(&self, id: &str) -> Coverage<'_> {
        if let Some(row) = self.models.iter().find(|row| row.id == id) {
            Coverage::Measured(row)
        } else if self.legacy_models_note.models.iter().any(|m| m == id) {
            Coverage::Legacy
        } else {
            Coverage::Unknown
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn the_offline_snapshot_has_unique_identities_and_consistent_rates() {
        let table = &*SNAPSHOT;
        assert_eq!(table.captured_at, "2026-11-30");
        assert_eq!(table.models.len(), 17);
        assert_eq!(table.legacy_models_note.models.len(), 11);
        let mut seen = BTreeSet::new();
        for row in &table.models {
            assert!(seen.insert(&row.id));
            assert!(!row.effort_measured.is_empty());
            for score in [row.intelligence_v5, row.coding_agent]
                .into_iter()
                .flatten()
            {
                assert!((0.0..=100.0).contains(&score));
            }
            match (
                row.input_usd_per_1m,
                row.output_usd_per_1m,
                row.blended_3to1_usd_per_1m,
            ) {
                (Some(input), Some(output), Some(blend)) => {
                    assert!(input >= 0.0 && output >= 0.0);
                    let cents = ((3.0 * input + output) * 25.0).round();
                    assert_eq!(cents, (blend * 100.0).round(), "{}", row.id);
                }
                (None, None, None) => {}
                rates => panic!("partial rates for {}: {rates:?}", row.id),
            }
            assert!(row.output_tok_per_sec.is_none_or(|n| n > 0));
            assert!(!row.also_on.contains(&row.provider));
        }
        for legacy in &table.legacy_models_note.models {
            assert!(seen.insert(legacy));
            assert!(matches!(table.lookup(legacy), Coverage::Legacy));
        }
        let Coverage::Measured(opus) = table.lookup("claude-opus-5-5") else {
            panic!("missing current Opus");
        };
        assert_eq!(opus.provider, HarnessProvider::ClaudeCode);
        assert_eq!(opus.also_on, [HarnessProvider::Antigravity]);
        assert!(
            matches!(table.offered(Some(HarnessProvider::Antigravity), &opus.id), Coverage::Measured(row) if std::ptr::eq(row, opus))
        );
        assert!(matches!(
            table.offered(Some(HarnessProvider::Codex), &opus.id),
            Coverage::Unknown
        ));
        assert!(matches!(
            table.lookup("prefix-claude-opus-5-5"),
            Coverage::Unknown
        ));
    }
}
