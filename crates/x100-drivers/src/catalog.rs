//! Runtime model discovery from the installed agent CLIs (`claude`, `codex`, `agy`), with an
//! on-disk cache keyed by binary path, modification time, size, and TTL.
//!
//! Each probe asks the agent binary itself for its current models and supported effort levels
//! without spending tokens:
//! - Claude Code: `claude --print --input-format stream-json --output-format stream-json --verbose`
//!   with an `initialize` control request, reading `response.response.models`.
//! - Codex: `codex app-server`, sending `initialize` followed by `model/list`.
//! - Antigravity: `agy models`, grouping effort-suffixed entries into base models that match
//!   `agy acp` `session/set_config_option`.
//!
//! A program is asked only in a sandbox of its own, through the command wrapper the daemon gives
//! [`ask`], with the home and login its harness lays out ([`crate::Harness::probe_command`]);
//! discovery itself only reads what is [`known`]. A probe is ended within [`PROBE_TIMEOUT`], and
//! any failure leaves the last cached list, or the static catalogs in [`crate::claude`],
//! [`crate::codex`] and [`crate::antigravity`] (PRD-87).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use x100_core::effort::Effort;
use x100_core::harness::{HarnessProvider, ModelName, ModelOffer, Tier};
use x100_core::money::{LongContext, Money, Price, Rates};

use crate::{antigravity, claude, codex};

/// How long a cached probe result stays fresh before the daemon re-queries the agent binary.
pub const CACHE_TTL: Duration = Duration::from_secs(6 * 60 * 60);

/// Maximum wall time given to one CLI probe before giving up and falling back.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(8);

/// Schema version of `model-cache.json`. Bump when the enrichment/mapping rules change so stale
/// cache files refresh automatically.
const CACHE_VERSION: u32 = 1;

/// Raw model entry parsed from an agent CLI before pricing/tier enrichment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredModel {
    pub id: String,
    pub efforts: Vec<Effort>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct DiskCache {
    version: u32,
    entries: BTreeMap<String, CacheEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CacheEntry {
    program: PathBuf,
    mtime_secs: u64,
    size: u64,
    fetched_at_secs: u64,
    models: Vec<ModelOffer>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BinaryStamp {
    mtime_secs: u64,
    size: u64,
}

/// What the daemon knows of an installed program's models without asking it, and whether it
/// should be asked again.
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    pub models: Vec<ModelOffer>,
    /// No list fresh for this binary is cached, or a refresh was asked for: the program is to be
    /// asked, in a sandbox (see [`ask`]).
    pub stale: bool,
}

/// The models of each `(provider, program)` from the cache at `cache_path`, never asking a
/// program: its cached list for this binary while fresh; otherwise, marked stale, the last list
/// cached for the provider, or the static catalog. With `refresh`, every one is stale.
pub fn known(
    cache_path: &Path,
    programs: &[(HarnessProvider, PathBuf)],
    refresh: bool,
) -> HashMap<HarnessProvider, Known> {
    let now = unix_now_secs();
    let cache = load_cache(cache_path).filter(|c| c.version == CACHE_VERSION);
    programs
        .iter()
        .map(|(provider, program)| {
            let entry = cache
                .as_ref()
                .and_then(|c| c.entries.get(provider_key(*provider)))
                .filter(|e| !e.models.is_empty());
            let stamp = binary_stamp(program);
            let fresh = entry.is_some_and(|e| {
                e.program == *program
                    && stamp.is_some_and(|st| e.mtime_secs == st.mtime_secs && e.size == st.size)
                    && now.saturating_sub(e.fetched_at_secs) < CACHE_TTL.as_secs()
            });
            let models = entry
                .map(|e| e.models.clone())
                .unwrap_or_else(|| static_fallback(*provider));
            (
                *provider,
                Known {
                    models,
                    stale: refresh || !fresh,
                },
            )
        })
        .collect()
}

/// Keeps what `program` answered as `provider`'s models in the cache at `cache_path`, enriched
/// with tiers and prices, and returns them.
pub fn record(
    cache_path: &Path,
    provider: HarnessProvider,
    program: &Path,
    found: Vec<DiscoveredModel>,
) -> std::io::Result<Vec<ModelOffer>> {
    let models = enrich(provider, found);
    let Some(st) = binary_stamp(program) else {
        return Ok(models);
    };
    let mut cache = load_cache(cache_path)
        .filter(|c| c.version == CACHE_VERSION)
        .unwrap_or(DiskCache {
            version: CACHE_VERSION,
            entries: BTreeMap::new(),
        });
    cache.entries.insert(
        provider_key(provider).to_owned(),
        CacheEntry {
            program: program.to_path_buf(),
            mtime_secs: st.mtime_secs,
            size: st.size,
            fetched_at_secs: unix_now_secs(),
            models: models.clone(),
        },
    );
    save_cache(cache_path, &cache)?;
    Ok(models)
}

/// How a harness's program is asked for its models where it runs: as which provider, which
/// program, and with what environment. Nothing else of the daemon's environment reaches it but
/// `PATH`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeCommand {
    pub provider: HarnessProvider,
    pub program: PathBuf,
    pub env: Vec<(String, String)>,
}

/// Makes `state/home` and names it the probe's `HOME`, in place of any the harness passed on,
/// and drops `TMPDIR`, which the sandbox sets. The home a harness lays out is under it.
pub(crate) fn probe_home(
    env: &mut Vec<(String, String)>,
    state: &Path,
) -> std::io::Result<PathBuf> {
    let home = state.join("home");
    std::fs::create_dir_all(&home)?;
    env.retain(|(k, _)| k != "HOME" && k != "TMPDIR");
    env.push(("HOME".into(), home.display().to_string()));
    Ok(home)
}

/// Why a program gave no models.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeFailure {
    /// It said nothing within [`PROBE_TIMEOUT`], and was ended.
    TimedOut,
    Failed(String),
}

impl std::fmt::Display for ProbeFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProbeFailure::TimedOut => write!(
                f,
                "it gave no answer within {} s and was ended",
                PROBE_TIMEOUT.as_secs()
            ),
            ProbeFailure::Failed(why) => f.write_str(why),
        }
    }
}

/// Asks the program `command` names for its models, run through `wrap`, such as a sandbox's,
/// and ended within [`PROBE_TIMEOUT`]. It spends no tokens.
pub fn ask(
    command: &ProbeCommand,
    wrap: &crate::harness::CommandWrapper,
) -> Result<Vec<DiscoveredModel>, ProbeFailure> {
    let args: &[&str] = match command.provider {
        HarnessProvider::ClaudeCode => &[
            "--print",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
        ],
        HarnessProvider::Codex => &["app-server"],
        HarnessProvider::Antigravity => &["models"],
    };
    let line = wrap.apply(crate::harness::CommandLine {
        program: command.program.clone(),
        args: args.iter().map(Into::into).collect(),
    });
    let mut run = Command::new(&line.program);
    run.args(&line.args).env_clear();
    if let Some(path) = std::env::var_os("PATH") {
        run.env("PATH", path);
    }
    run.envs(command.env.iter().map(|(k, v)| (k, v)));
    let found = match command.provider {
        HarnessProvider::ClaudeCode => probe_claude(run),
        HarnessProvider::Codex => probe_codex(run),
        HarnessProvider::Antigravity => probe_antigravity(run),
    }?;
    if found.is_empty() {
        return Err(ProbeFailure::Failed("it listed no models".into()));
    }
    Ok(found)
}

/// Filters Antigravity's discovered models down to the direct Gemini API models available on a
/// `GEMINI_API_KEY` (excluding login-only hosted Claude, GPT-OSS, and Orchestrator models).
pub fn filter_antigravity_api_models(models: &[ModelOffer]) -> Vec<ModelOffer> {
    let filtered: Vec<ModelOffer> = models
        .iter()
        .filter(|m| {
            let id = m.model.0.as_str();
            id.starts_with("gemini-") && !id.starts_with("gemini-pro-orchestrator")
        })
        .cloned()
        .collect();
    if filtered.is_empty() {
        antigravity::models()
    } else {
        filtered
    }
}

fn provider_key(provider: HarnessProvider) -> &'static str {
    match provider {
        HarnessProvider::ClaudeCode => "claude_code",
        HarnessProvider::Codex => "codex",
        HarnessProvider::Antigravity => "antigravity",
    }
}

fn static_fallback(provider: HarnessProvider) -> Vec<ModelOffer> {
    match provider {
        HarnessProvider::ClaudeCode => claude::models(),
        HarnessProvider::Codex => codex::models(),
        HarnessProvider::Antigravity => antigravity::login_models(),
    }
}

fn binary_stamp(program: &Path) -> Option<BinaryStamp> {
    let meta = std::fs::metadata(program).ok()?;
    let mtime_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Some(BinaryStamp {
        mtime_secs,
        size: meta.len(),
    })
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn load_cache(path: &Path) -> Option<DiskCache> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn save_cache(path: &Path, cache: &DiskCache) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
    let json = serde_json::to_vec_pretty(cache).map_err(std::io::Error::other)?;
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path)
}

fn spawned(command: &mut Command, stdin: Stdio) -> Result<std::process::Child, ProbeFailure> {
    command
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| ProbeFailure::Failed(format!("it could not be started: {e}")))
}

/// Ends the probe it started, by its own process, whether it answered or not.
fn end(mut child: std::process::Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// Asks `claude` with its stream-json `initialize` control request (zero tokens spent).
fn probe_claude(mut command: Command) -> Result<Vec<DiscoveredModel>, ProbeFailure> {
    let mut child = spawned(&mut command, Stdio::piped())?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        end(child);
        return Err(ProbeFailure::Failed("it gave no pipes".into()));
    };
    let req = r#"{"type":"control_request","request_id":"x100_models","request":{"subtype":"initialize"}}"#;
    let _ = writeln!(stdin, "{req}");
    let _ = stdin.flush();
    let line = read_line_matching(stdout, PROBE_TIMEOUT, |line| {
        serde_json::from_str::<serde_json::Value>(line)
            .ok()
            .is_some_and(|v| v["type"].as_str() == Some("control_response"))
    });
    end(child);
    Ok(parse_claude_init(&line?))
}

/// Asks `codex app-server` with JSON-RPC `initialize` and `model/list`.
fn probe_codex(mut command: Command) -> Result<Vec<DiscoveredModel>, ProbeFailure> {
    let mut child = spawned(&mut command, Stdio::piped())?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        end(child);
        return Err(ProbeFailure::Failed("it gave no pipes".into()));
    };
    let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"x100","version":"0.1.0"}}}"#;
    let list = r#"{"jsonrpc":"2.0","id":2,"method":"model/list","params":{}}"#;
    let _ = writeln!(stdin, "{init}");
    let _ = writeln!(stdin, "{list}");
    let _ = stdin.flush();
    let line = read_line_matching(stdout, PROBE_TIMEOUT, |line| {
        serde_json::from_str::<serde_json::Value>(line)
            .ok()
            .is_some_and(|v| v["id"].as_u64() == Some(2))
    });
    end(child);
    Ok(parse_codex_models(&line?))
}

/// Asks `agy models` for the live Antigravity model list.
fn probe_antigravity(mut command: Command) -> Result<Vec<DiscoveredModel>, ProbeFailure> {
    let mut child = spawned(&mut command, Stdio::null())?;
    let Some(stdout) = child.stdout.take() else {
        end(child);
        return Err(ProbeFailure::Failed("it gave no pipe".into()));
    };
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = String::new();
        let mut reader = BufReader::new(stdout);
        let _ = std::io::Read::read_to_string(&mut reader, &mut buf);
        let _ = tx.send(buf);
    });
    let output = rx.recv_timeout(PROBE_TIMEOUT);
    end(child);
    match output {
        Ok(text) => Ok(parse_agy_models(&text)),
        Err(_) => Err(ProbeFailure::TimedOut),
    }
}

fn read_line_matching(
    stdout: std::process::ChildStdout,
    timeout: Duration,
    predicate: impl Fn(&str) -> bool + Send + 'static,
) -> Result<String, ProbeFailure> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if predicate(&line) {
                let _ = tx.send(line);
                return;
            }
        }
    });
    // A program that ends without the line closes its output, which ends the reader too.
    rx.recv_timeout(timeout).map_err(|e| match e {
        mpsc::RecvTimeoutError::Timeout => ProbeFailure::TimedOut,
        mpsc::RecvTimeoutError::Disconnected => {
            ProbeFailure::Failed("it ended without answering".into())
        }
    })
}

fn map_effort(raw: &str) -> Option<Effort> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "low" => Some(Effort::Low),
        "medium" => Some(Effort::Medium),
        "high" => Some(Effort::High),
        "xhigh" | "extra" | "max" | "ultra" => Some(Effort::Max),
        _ => None,
    }
}

/// Parses Claude Code's `control_response` to `initialize`.
pub fn parse_claude_init(json_line: &str) -> Vec<DiscoveredModel> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(json_line) else {
        return Vec::new();
    };
    let Some(models) = val["response"]["response"]["models"].as_array() else {
        return Vec::new();
    };
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for m in models {
        let value = m["value"].as_str().unwrap_or_default();
        if value == "default" {
            continue;
        }
        let id = m["resolvedModel"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(value);
        if id.is_empty() || !seen.insert(id.to_owned()) {
            continue;
        }
        let mut efforts: Vec<Effort> = m["supportedEffortLevels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().and_then(map_effort))
            .collect();
        efforts.sort();
        efforts.dedup();
        if efforts.is_empty() {
            efforts.push(Effort::Low);
        }
        out.push(DiscoveredModel {
            id: id.to_owned(),
            efforts,
        });
    }
    out
}

/// Parses Codex `app-server`'s `model/list` JSON-RPC response.
pub fn parse_codex_models(json_line: &str) -> Vec<DiscoveredModel> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(json_line) else {
        return Vec::new();
    };
    let Some(data) = val["result"]["data"].as_array() else {
        return Vec::new();
    };
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for m in data {
        if m["hidden"].as_bool().unwrap_or(false) {
            continue;
        }
        let id = m["id"]
            .as_str()
            .or_else(|| m["model"].as_str())
            .unwrap_or_default();
        if id.is_empty() || !seen.insert(id.to_owned()) {
            continue;
        }
        let mut efforts: Vec<Effort> = m["supportedReasoningEfforts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| e["reasoningEffort"].as_str().and_then(map_effort))
            .collect();
        efforts.sort();
        efforts.dedup();
        if efforts.is_empty() {
            efforts = Effort::ALL.to_vec();
        }
        out.push(DiscoveredModel {
            id: id.to_owned(),
            efforts,
        });
    }
    out
}

/// Parses `agy models` stdout (`<id>\t<Display Name>`) into base models and their supported
/// effort levels.
pub fn parse_agy_models(stdout: &str) -> Vec<DiscoveredModel> {
    let mut order: Vec<String> = Vec::new();
    // base -> (raw ids seen, efforts seen)
    let mut groups: BTreeMap<String, (Vec<String>, Vec<Effort>)> = BTreeMap::new();
    for line in stdout.lines() {
        let Some((raw_id, _name)) = line.split_once('\t') else {
            continue;
        };
        let raw_id = raw_id.trim();
        if raw_id.is_empty() {
            continue;
        }
        let (base, eff) = split_agy_effort_suffix(raw_id);
        let entry = groups.entry(base.to_owned()).or_insert_with(|| {
            order.push(base.to_owned());
            (Vec::new(), Vec::new())
        });
        entry.0.push(raw_id.to_owned());
        if let Some(e) = eff
            && !entry.1.contains(&e)
        {
            entry.1.push(e);
        }
    }
    let mut out = Vec::new();
    for base in order {
        let Some((raw_ids, mut efforts)) = groups.remove(&base) else {
            continue;
        };
        // A single effort-suffixed entry (like `gpt-oss-120b-medium`) keeps its wire id as-is
        // because `agy acp` expects that exact string; multi-effort models use the base id.
        let id = if raw_ids.len() == 1 && !efforts.is_empty() {
            raw_ids.into_iter().next().unwrap_or(base)
        } else {
            base
        };
        efforts.sort();
        efforts.dedup();
        if efforts.is_empty() {
            efforts = vec![Effort::Low, Effort::Medium, Effort::High];
        }
        out.push(DiscoveredModel { id, efforts });
    }
    out
}

fn split_agy_effort_suffix(id: &str) -> (&str, Option<Effort>) {
    for (suffix, eff) in [
        ("-xhigh", Effort::Max),
        ("-max", Effort::Max),
        ("-high", Effort::High),
        ("-medium", Effort::Medium),
        ("-low", Effort::Low),
    ] {
        if let Some(base) = id.strip_suffix(suffix)
            && !base.is_empty()
        {
            return (base, Some(eff));
        }
    }
    (id, None)
}

fn enrich(provider: HarnessProvider, discovered: Vec<DiscoveredModel>) -> Vec<ModelOffer> {
    let known: BTreeMap<String, ModelOffer> = static_fallback(provider)
        .into_iter()
        .map(|o| (o.model.0.clone(), o))
        .collect();
    discovered
        .into_iter()
        .map(|d| {
            if let Some(base) = known.get(&d.id) {
                let price = base
                    .levels
                    .first()
                    .map(|(_, p)| *p)
                    .unwrap_or_else(|| inferred_price(provider, &d.id, base.tier));
                ModelOffer {
                    model: ModelName(d.id),
                    tier: base.tier,
                    context_window: base.context_window,
                    cache_lifetime: base.cache_lifetime,
                    levels: d.efforts.into_iter().map(|e| (e, price)).collect(),
                }
            } else {
                let tier = inferred_tier(&d.id);
                let price = inferred_price(provider, &d.id, tier);
                let context_window = inferred_context_window(provider, &d.id);
                ModelOffer {
                    model: ModelName(d.id),
                    tier,
                    context_window,
                    cache_lifetime: Duration::from_secs(5 * 60),
                    levels: d.efforts.into_iter().map(|e| (e, price)).collect(),
                }
            }
        })
        .collect()
}

fn inferred_tier(id: &str) -> Tier {
    let lower = id.to_ascii_lowercase();
    if lower.contains("fable")
        || lower.contains("opus")
        || lower.contains("astra")
        || lower.contains("neon")
        || lower.contains("pro-orchestrator")
    {
        Tier::Top
    } else if lower.contains("haiku")
        || lower.contains("luna")
        || lower.contains("terra")
        || lower.contains("flash")
        || lower.contains("mini")
        || lower.contains("nano")
        || lower.contains("gpt-oss")
    {
        Tier::Small
    } else {
        Tier::Mid
    }
}

fn inferred_context_window(provider: HarnessProvider, id: &str) -> u64 {
    let lower = id.to_ascii_lowercase();
    if lower.starts_with("gemini-") {
        1_048_576
    } else if lower.starts_with("claude-") {
        1_000_000
    } else {
        match provider {
            HarnessProvider::ClaudeCode => 1_000_000,
            HarnessProvider::Codex => 258_400,
            HarnessProvider::Antigravity => 1_048_576,
        }
    }
}

fn inferred_price(provider: HarnessProvider, id: &str, tier: Tier) -> Price {
    let flat = |input: u64, output: u64, cache_read: u64| Price {
        rates: Rates {
            input: Money::from_micros(input),
            output: Money::from_micros(output),
            cache_read: Money::from_micros(cache_read),
            cache_write_short: Money::from_micros(input * 5 / 4),
            cache_write_long: Money::from_micros(input * 2),
        },
        long_context: None,
    };
    let codex_price = |input: u64, output: u64| {
        let mk = |i: u64, o: u64| Rates {
            input: Money::from_micros(i),
            output: Money::from_micros(o),
            cache_read: Money::from_micros(i / 10),
            cache_write_short: Money::from_micros(i),
            cache_write_long: Money::from_micros(i),
        };
        Price {
            rates: mk(input, output),
            long_context: Some(LongContext {
                above: 272_000,
                rates: mk(input * 2, output * 2),
            }),
        }
    };
    let lower = id.to_ascii_lowercase();
    if lower.starts_with("claude-") {
        return match tier {
            Tier::Top if lower.contains("fable") => flat(8_000_000, 40_000_000, 200_000),
            Tier::Top => flat(4_000_000, 20_000_000, 200_000),
            Tier::Mid => flat(2_000_000, 10_000_000, 100_000),
            Tier::Small => flat(500_000, 2_500_000, 50_000),
        };
    }
    match provider {
        HarnessProvider::ClaudeCode => match tier {
            Tier::Top => flat(4_000_000, 20_000_000, 200_000),
            Tier::Mid => flat(2_000_000, 10_000_000, 100_000),
            Tier::Small => flat(500_000, 2_500_000, 50_000),
        },
        HarnessProvider::Codex => match tier {
            Tier::Top => codex_price(10_000_000, 50_000_000),
            Tier::Mid => codex_price(2_000_000, 10_000_000),
            Tier::Small if lower.contains("luna") => codex_price(100_000, 500_000),
            Tier::Small => codex_price(1_000_000, 5_000_000),
        },
        HarnessProvider::Antigravity => match tier {
            Tier::Top => flat(2_000_000, 12_000_000, 200_000),
            Tier::Mid => flat(1_250_000, 10_000_000, 125_000),
            Tier::Small => flat(300_000, 2_500_000, 30_000),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_claude_initialize_models_and_deduplicates_default_alias() {
        let sample = r#"{"type":"control_response","response":{"subtype":"success","request_id":"x100_models","response":{"models":[{"value":"default","resolvedModel":"claude-opus-5-5","supportedEffortLevels":["low","medium","high","xhigh","max"]},{"value":"opus","resolvedModel":"claude-opus-5-5","supportedEffortLevels":["low","medium","high","xhigh","max"]},{"value":"fable","resolvedModel":"claude-fable-5-2","supportedEffortLevels":["low","medium","high","max"]},{"value":"claude-haiku-4-5-20251001","resolvedModel":"claude-haiku-4-5-20251001"}]}}}"#;
        let parsed = parse_claude_init(sample);
        assert_eq!(
            parsed.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec![
                "claude-opus-5-5",
                "claude-fable-5-2",
                "claude-haiku-4-5-20251001"
            ]
        );
        assert_eq!(parsed[0].efforts, Effort::ALL.to_vec());
        assert_eq!(parsed[2].efforts, vec![Effort::Low]);
    }

    #[test]
    fn parses_codex_model_list_and_skips_hidden_models() {
        let sample = r#"{"id":2,"result":{"data":[{"id":"gpt-6.2-sol","hidden":false,"supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"medium"},{"reasoningEffort":"high"},{"reasoningEffort":"xhigh"},{"reasoningEffort":"ultra"}]},{"id":"gpt-6.2-astra","hidden":false,"supportedReasoningEfforts":[{"reasoningEffort":"medium"},{"reasoningEffort":"high"}]},{"id":"gpt-internal","hidden":true,"supportedReasoningEfforts":[]}]}}"#;
        let parsed = parse_codex_models(sample);
        assert_eq!(
            parsed.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec!["gpt-6.2-sol", "gpt-6.2-astra"]
        );
        assert_eq!(parsed[0].efforts, Effort::ALL.to_vec());
        assert_eq!(parsed[1].efforts, vec![Effort::Medium, Effort::High]);
        let enriched = enrich(HarnessProvider::Codex, parsed);
        assert_eq!(enriched[0].tier, Tier::Mid);
        assert_eq!(enriched[1].tier, Tier::Top);
    }

    #[test]
    fn parses_agy_models_and_groups_effort_suffixes() {
        let sample = "\
Fetching available models...
gemini-4-neon-high\tGemini 4 Neon (High)
gemini-4-neon-xhigh\tGemini 4 Neon (XHigh)
gemini-4-neon-medium\tGemini 4 Neon (Medium)
gemini-4-neon-low\tGemini 4 Neon (Low)
gemini-4-carbon-medium\tGemini 4 Carbon (Medium)
gemini-4-carbon-high\tGemini 4 Carbon (High)
gemini-pro-orchestrator-neon\tOrchestrator (Neon)
claude-opus-5-5-low\tClaude Opus 5.5 (Low)
claude-opus-5-5-high\tClaude Opus 5.5 (High)
gpt-oss-120b-medium\tGPT-OSS 120B (Medium)
";
        let parsed = parse_agy_models(sample);
        assert_eq!(
            parsed.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec![
                "gemini-4-neon",
                "gemini-4-carbon",
                "gemini-pro-orchestrator-neon",
                "claude-opus-5-5",
                "gpt-oss-120b-medium",
            ]
        );
        assert_eq!(parsed[0].efforts, Effort::ALL.to_vec());
        assert_eq!(parsed[1].efforts, vec![Effort::Medium, Effort::High]);
        assert_eq!(parsed[4].efforts, vec![Effort::Medium]);

        let enriched = enrich(HarnessProvider::Antigravity, parsed);
        let api_only = filter_antigravity_api_models(&enriched);
        assert_eq!(
            api_only
                .iter()
                .map(|m| m.model.0.as_str())
                .collect::<Vec<_>>(),
            vec!["gemini-4-neon", "gemini-4-carbon"]
        );
    }

    fn stand_in(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let program = dir.join("codex");
        std::fs::write(&program, format!("#!/bin/sh\n{body}")).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        program
    }

    /// A probe gets nothing of the daemon's environment but `PATH`: its home and login are what
    /// the harness laid out for it, never the builder's (PRD-87).
    #[test]
    fn a_program_is_asked_with_only_the_environment_it_is_given() {
        let dir = tempfile::tempdir().unwrap();
        let seen = dir.path().join("seen");
        let program = stand_in(
            dir.path(),
            &format!(
                "env > {}\nread a; read b\n\
                 echo '{{\"id\":2,\"result\":{{\"data\":[{{\"id\":\"gpt-6-luna\",\
                 \"supportedReasoningEfforts\":[{{\"reasoningEffort\":\"low\"}}]}}]}}}}'\n",
                seen.display()
            ),
        );
        let home = dir.path().join("probe-home");
        let command = ProbeCommand {
            provider: HarnessProvider::Codex,
            program,
            env: vec![("HOME".into(), home.display().to_string())],
        };
        let found = ask(&command, &crate::harness::CommandWrapper::identity()).unwrap();
        assert_eq!(
            found.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["gpt-6-luna"]
        );
        let seen = std::fs::read_to_string(seen).unwrap();
        assert!(
            seen.lines()
                .any(|l| l == format!("HOME={}", home.display())),
            "{seen}"
        );
        // Every variable of the daemon's but PATH stays out, the builder's home among them.
        let (theirs, _) = std::env::vars()
            .find(|(k, _)| k != "PATH" && k != "HOME" && k != "PWD")
            .expect("the test runs with a variable besides PATH");
        assert!(
            !seen.lines().any(|l| l.starts_with(&format!("{theirs}="))),
            "{theirs} reached the probe: {seen}"
        );
    }

    /// A program that never answers is ended, by the process the probe started, within the bound.
    #[test]
    fn a_program_that_never_answers_is_ended_within_the_bound() {
        let dir = tempfile::tempdir().unwrap();
        let pid = dir.path().join("pid");
        let program = stand_in(
            dir.path(),
            &format!("echo $$ > {}\nexec sleep 600\n", pid.display()),
        );
        let command = ProbeCommand {
            provider: HarnessProvider::Codex,
            program,
            env: Vec::new(),
        };
        let started = std::time::Instant::now();
        let failed = ask(&command, &crate::harness::CommandWrapper::identity());
        assert_eq!(failed, Err(ProbeFailure::TimedOut));
        assert!(started.elapsed() < PROBE_TIMEOUT + Duration::from_secs(2));
        let pid = std::fs::read_to_string(pid).unwrap();
        assert!(
            !Path::new(&format!("/proc/{}", pid.trim())).exists(),
            "the probe {pid} is still running"
        );
    }

    #[test]
    fn the_cache_is_fresh_for_its_binary_and_stale_on_a_change_or_a_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let cache_path = dir.path().join("model-cache.json");
        let program = dir.path().join("fake-codex");
        std::fs::write(&program, b"v1").unwrap();
        let programs = [(HarnessProvider::Codex, program.clone())];

        // Nothing cached: the static catalog, to be asked.
        let first = &known(&cache_path, &programs, false)[&HarnessProvider::Codex];
        assert_eq!((first.models.clone(), first.stale), (codex::models(), true));

        let found = vec![DiscoveredModel {
            id: "gpt-6.2-astra".into(),
            efforts: vec![Effort::High],
        }];
        let recorded = record(&cache_path, HarnessProvider::Codex, &program, found).unwrap();
        let cached = &known(&cache_path, &programs, false)[&HarnessProvider::Codex];
        assert_eq!(
            (cached.models.clone(), cached.stale),
            (recorded.clone(), false)
        );
        assert!(known(&cache_path, &programs, true)[&HarnessProvider::Codex].stale);

        // Another binary: the last list still stands until it is asked again.
        std::fs::write(&program, b"version two").unwrap();
        let changed = &known(&cache_path, &programs, false)[&HarnessProvider::Codex];
        assert_eq!((changed.models.clone(), changed.stale), (recorded, true));
    }
}
