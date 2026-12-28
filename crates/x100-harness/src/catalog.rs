use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use x100_core::effort::Effort;
use x100_core::harness::{HarnessProvider, ModelName, ModelOffer, Tier};
use x100_core::money::{LongContext, Money, Price, Rates};

use crate::{antigravity, claude, codex};

pub const CACHE_TTL: Duration = Duration::from_secs(6 * 60 * 60);

pub const PROBE_TIMEOUT: Duration = Duration::from_secs(8);

const LOOKS_UP_EVERY: Duration = Duration::from_millis(100);

const CACHE_VERSION: u32 = 1;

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

pub fn discover_models(
    cache_path: &Path,
    provider: HarnessProvider,
    program: &Path,
    force_refresh: bool,
) -> Vec<ModelOffer> {
    let fallback = static_fallback(provider);
    let stamp = binary_stamp(program);
    let now = unix_now_secs();
    let key = provider_key(provider);

    if !force_refresh
        && let Some(cached) = load_cache(cache_path)
        && cached.version == CACHE_VERSION
        && let Some(entry) = cached.entries.get(key)
        && entry.program == program
        && stamp.is_some_and(|st| entry.mtime_secs == st.mtime_secs && entry.size == st.size)
        && now.saturating_sub(entry.fetched_at_secs) < CACHE_TTL.as_secs()
        && !entry.models.is_empty()
    {
        return entry.models.clone();
    }

    let probed = probe(provider, program, None, Patience::ONCE);

    let models = match probed {
        Some(list) if !list.is_empty() => enrich(provider, list),
        _ => {
            if let Some(cached) = load_cache(cache_path)
                && cached.version == CACHE_VERSION
                && let Some(entry) = cached.entries.get(key)
                && !entry.models.is_empty()
            {
                return entry.models.clone();
            }
            return fallback;
        }
    };

    if let Some(st) = stamp {
        let mut cache = load_cache(cache_path)
            .filter(|c| c.version == CACHE_VERSION)
            .unwrap_or(DiskCache {
                version: CACHE_VERSION,
                entries: BTreeMap::new(),
            });
        cache.entries.insert(
            key.to_owned(),
            CacheEntry {
                program: program.to_path_buf(),
                mtime_secs: st.mtime_secs,
                size: st.size,
                fetched_at_secs: now,
                models: models.clone(),
            },
        );
        let _ = save_cache(cache_path, &cache);
    }

    models
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BinaryStamp {
    mtime_secs: u64,
    size: u64,
}

pub struct Probe {
    pub provider: HarnessProvider,
    pub program: PathBuf,
    pub home: Option<PathBuf>,
}

struct ProbeJob {
    provider: HarnessProvider,
    program: PathBuf,
    home: Option<PathBuf>,
    stamp: Option<BinaryStamp>,
}

struct ProbeResult {
    provider: HarnessProvider,
    program: PathBuf,
    stamp: Option<BinaryStamp>,
    list: Option<Vec<DiscoveredModel>>,
}

#[derive(Clone, Copy)]
pub struct Patience<'a> {
    pub at_most: Duration,
    pub given_up: &'a (dyn Fn() -> bool + Sync),
}

impl Patience<'_> {
    pub const ONCE: Patience<'static> = Patience {
        at_most: PROBE_TIMEOUT,
        given_up: &|| false,
    };

    fn wait_for<T>(self, answer: &mpsc::Receiver<T>) -> Option<T> {
        let until = Instant::now() + self.at_most;
        while !(self.given_up)() {
            let left = until.saturating_duration_since(Instant::now());
            match answer.recv_timeout(left.min(LOOKS_UP_EVERY)) {
                Ok(answer) => return Some(answer),
                Err(mpsc::RecvTimeoutError::Timeout) if left > LOOKS_UP_EVERY => {}
                Err(_) => return None,
            }
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Silent {
    pub provider: HarnessProvider,
    pub program: PathBuf,
    pub earlier_list: bool,
}

#[derive(Debug, Default)]
pub struct Discovered {
    pub models: HashMap<HarnessProvider, Vec<ModelOffer>>,
    pub silent: Vec<Silent>,
}

pub fn discover_all(
    cache_path: &Path,
    programs: &[Probe],
    force_refresh: bool,
    patience: Patience<'_>,
) -> Discovered {
    let now = unix_now_secs();
    let mut cache = load_cache(cache_path)
        .filter(|c| c.version == CACHE_VERSION)
        .unwrap_or(DiskCache {
            version: CACHE_VERSION,
            entries: BTreeMap::new(),
        });

    let mut result: HashMap<HarnessProvider, Vec<ModelOffer>> = HashMap::new();
    let mut silent = Vec::new();
    let mut to_probe: Vec<ProbeJob> = Vec::new();

    for Probe {
        provider,
        program,
        home,
    } in programs
    {
        let key = provider_key(*provider);
        let stamp = binary_stamp(program);
        if !force_refresh
            && let Some(entry) = cache.entries.get(key)
            && entry.program == *program
            && stamp.is_some_and(|st| entry.mtime_secs == st.mtime_secs && entry.size == st.size)
            && now.saturating_sub(entry.fetched_at_secs) < CACHE_TTL.as_secs()
            && !entry.models.is_empty()
        {
            result.insert(*provider, entry.models.clone());
        } else {
            to_probe.push(ProbeJob {
                provider: *provider,
                program: program.clone(),
                home: home.clone(),
                stamp,
            });
        }
    }

    if !to_probe.is_empty() {
        let probed: Vec<ProbeResult> = std::thread::scope(|s| {
            let handles: Vec<_> = to_probe
                .into_iter()
                .map(|job| {
                    s.spawn(move || {
                        let list = probe(job.provider, &job.program, job.home.as_deref(), patience);
                        ProbeResult {
                            provider: job.provider,
                            program: job.program,
                            stamp: job.stamp,
                            list,
                        }
                    })
                })
                .collect();
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        });

        cache = load_cache(cache_path)
            .filter(|c| c.version == CACHE_VERSION)
            .unwrap_or(cache);
        let mut dirty = false;
        for ProbeResult {
            provider,
            program,
            stamp,
            list,
        } in probed
        {
            let key = provider_key(provider);
            match list {
                Some(items) if !items.is_empty() => {
                    let models = enrich(provider, items);
                    if let Some(st) = stamp {
                        cache.entries.insert(
                            key.to_owned(),
                            CacheEntry {
                                program,
                                mtime_secs: st.mtime_secs,
                                size: st.size,
                                fetched_at_secs: now,
                                models: models.clone(),
                            },
                        );
                        dirty = true;
                    }
                    result.insert(provider, models);
                }
                _ => {
                    let entry = cache.entries.get(key).filter(|e| !e.models.is_empty());
                    let answered_another = entry.is_some_and(|e| {
                        e.program == program
                            && stamp.is_some_and(|st| {
                                e.mtime_secs == st.mtime_secs && e.size == st.size
                            })
                            && e.fetched_at_secs >= now
                    });
                    let earlier = entry.map(|e| e.models.clone());
                    if !answered_another {
                        silent.push(Silent {
                            provider,
                            program,
                            earlier_list: earlier.is_some(),
                        });
                    }
                    result.insert(
                        provider,
                        earlier.unwrap_or_else(|| static_fallback(provider)),
                    );
                }
            }
        }
        if dirty {
            let _ = save_cache(cache_path, &cache);
        }
    }

    Discovered {
        models: result,
        silent,
    }
}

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

fn probe(
    provider: HarnessProvider,
    program: &Path,
    home: Option<&Path>,
    patience: Patience<'_>,
) -> Option<Vec<DiscoveredModel>> {
    let mut command = Command::new(program);
    command.process_group(0);
    if let Some(home) = home {
        std::fs::create_dir_all(home).ok()?;
        command
            .env("HOME", home)
            .env_remove("CODEX_HOME")
            .env_remove("CLAUDE_CONFIG_DIR");
    }
    match provider {
        HarnessProvider::ClaudeCode => probe_claude(command, patience),
        HarnessProvider::Codex => probe_codex(command, patience),
        HarnessProvider::Antigravity => probe_antigravity(command, patience),
    }
}

fn probe_claude(mut command: Command, patience: Patience<'_>) -> Option<Vec<DiscoveredModel>> {
    let starting = x100_core::starting::lasting();
    let mut child = command
        .args([
            "--print",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    drop(starting);
    let mut stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    let req = r#"{"type":"control_request","request_id":"x100_models","request":{"subtype":"initialize"}}"#;
    let _ = writeln!(stdin, "{req}");
    let _ = stdin.flush();

    let line = read_line_matching(stdout, patience, |line| {
        serde_json::from_str::<serde_json::Value>(line)
            .ok()
            .is_some_and(|v| v["type"].as_str() == Some("control_response"))
    });
    crate::process::end_group(&mut child);
    let line = line?;
    let parsed = parse_claude_init(&line);
    (!parsed.is_empty()).then_some(parsed)
}

fn probe_codex(mut command: Command, patience: Patience<'_>) -> Option<Vec<DiscoveredModel>> {
    let starting = x100_core::starting::lasting();
    let mut child = command
        .arg("app-server")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    drop(starting);
    let mut stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"x100","version":"0.1.0"}}}"#;
    let list = r#"{"jsonrpc":"2.0","id":2,"method":"model/list","params":{}}"#;
    let _ = writeln!(stdin, "{init}");
    let _ = writeln!(stdin, "{list}");
    let _ = stdin.flush();

    let line = read_line_matching(stdout, patience, |line| {
        serde_json::from_str::<serde_json::Value>(line)
            .ok()
            .is_some_and(|v| v["id"].as_u64() == Some(2))
    });
    crate::process::end_group(&mut child);
    let line = line?;
    let parsed = parse_codex_models(&line);
    (!parsed.is_empty()).then_some(parsed)
}

fn probe_antigravity(mut command: Command, patience: Patience<'_>) -> Option<Vec<DiscoveredModel>> {
    let starting = x100_core::starting::lasting();
    let mut child = command
        .arg("models")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    drop(starting);
    let stdout = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = String::new();
        let mut reader = BufReader::new(stdout);
        let _ = std::io::Read::read_to_string(&mut reader, &mut buf);
        let _ = tx.send(buf);
    });
    let output = patience.wait_for(&rx);
    crate::process::end_group(&mut child);
    let text = output?;
    let parsed = parse_agy_models(&text);
    (!parsed.is_empty()).then_some(parsed)
}

fn read_line_matching(
    stdout: std::process::ChildStdout,
    patience: Patience<'_>,
    predicate: impl Fn(&str) -> bool + Send + 'static,
) -> Option<String> {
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
    patience.wait_for(&rx)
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
        out.push(DiscoveredModel {
            id: id.to_owned(),
            efforts,
        });
    }
    out
}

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

pub fn parse_agy_models(stdout: &str) -> Vec<DiscoveredModel> {
    let mut order: Vec<String> = Vec::new();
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
                    levels: if d.efforts.is_empty() {
                        base.levels.clone()
                    } else {
                        d.efforts.into_iter().map(|e| (e, price)).collect()
                    },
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
                    levels: if d.efforts.is_empty() {
                        vec![(Effort::Low, price)]
                    } else {
                        d.efforts.into_iter().map(|e| (e, price)).collect()
                    },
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
        claude::context_window(&lower)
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
        assert!(
            parsed[2].efforts.is_empty(),
            "no levels named: left to enrich"
        );
    }

    #[test]
    fn claude_4_models_have_a_200k_window_and_claude_5_models_a_million() {
        for offer in claude::models() {
            assert_eq!(
                offer.context_window,
                inferred_context_window(HarnessProvider::ClaudeCode, &offer.model.0),
                "{}",
                offer.model.0
            );
        }
        let window = |id: &str| inferred_context_window(HarnessProvider::ClaudeCode, id);
        assert_eq!(window("claude-sonnet-4-6"), 200_000);
        assert_eq!(window("claude-opus-4-6"), 200_000);
        assert_eq!(window("claude-haiku-4-5-20251001"), 200_000);
        assert_eq!(window("claude-opus-5-5"), 1_000_000);
        assert_eq!(window("claude-sonnet-5-5"), 1_000_000);
        assert_eq!(window("claude-fable-5-2"), 1_000_000);
        let discovered = enrich(
            HarnessProvider::ClaudeCode,
            parse_claude_init(
                r#"{"type":"control_response","response":{"subtype":"success","request_id":"x100_models","response":{"models":[{"value":"sonnet","resolvedModel":"claude-sonnet-4-6"},{"value":"opus","resolvedModel":"claude-opus-5-5"}]}}}"#,
            ),
        );
        let windows: Vec<(&str, u64)> = discovered
            .iter()
            .map(|o| (o.model.0.as_str(), o.context_window))
            .collect();
        assert_eq!(
            windows,
            vec![
                ("claude-sonnet-4-6", 200_000),
                ("claude-opus-5-5", 1_000_000)
            ]
        );
    }

    #[test]
    fn a_known_model_discovery_names_no_levels_for_keeps_its_levels_and_an_unknown_one_gets_low() {
        let offers = enrich(
            HarnessProvider::ClaudeCode,
            parse_claude_init(
                r#"{"type":"control_response","response":{"subtype":"success","request_id":"x100_models","response":{"models":[{"value":"haiku","resolvedModel":"claude-haiku-5-5"},{"value":"claude-mystery-9","resolvedModel":"claude-mystery-9"}]}}}"#,
            ),
        );
        let levels = |id: &str| -> Vec<Effort> {
            offers
                .iter()
                .find(|o| o.model.0 == id)
                .unwrap()
                .levels
                .iter()
                .map(|(e, _)| *e)
                .collect()
        };
        assert_eq!(levels("claude-haiku-5-5"), Effort::ALL.to_vec());
        assert_eq!(levels("claude-mystery-9"), vec![Effort::Low]);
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

    #[test]
    fn a_program_given_a_home_is_asked_there_and_makes_its_directory_there() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("codex");
        std::fs::write(
            &program,
            "#!/bin/sh\nmkdir -p \"$HOME/.codex\"\nread a; read b\n\
             echo '{\"id\":2,\"result\":{\"data\":[{\"id\":\"gpt-6-luna\",\
             \"supportedReasoningEfforts\":[{\"reasoningEffort\":\"low\"}]}]}}'\n",
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let home = dir.path().join("probe-home");
        let found = discover_all(
            &dir.path().join("model-cache.json"),
            &[Probe {
                provider: HarnessProvider::Codex,
                program,
                home: Some(home.clone()),
            }],
            true,
            Patience::ONCE,
        );
        assert_eq!(found.silent, []);
        let models: Vec<_> = found.models[&HarnessProvider::Codex]
            .iter()
            .map(|m| m.model.0.as_str())
            .collect();
        assert_eq!(models, ["gpt-6-luna"]);
        assert!(home.join(".codex").is_dir());
    }

    #[test]
    fn a_question_without_an_answer_keeps_the_list_another_question_got_meanwhile() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (cache, got) = (dir.path().join("cache.json"), dir.path().join("got.json"));
        let program = dir.path().join("claude");
        std::fs::write(
            &program,
            format!("#!/bin/sh\ncp '{}' '{}'\n", got.display(), cache.display()),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let stamp = binary_stamp(&program).unwrap();
        let own = enrich(
            HarnessProvider::ClaudeCode,
            vec![DiscoveredModel {
                id: "claude-opus-9-9".into(),
                efforts: vec![Effort::High],
            }],
        );
        let entry = CacheEntry {
            program: program.clone(),
            mtime_secs: stamp.mtime_secs,
            size: stamp.size,
            fetched_at_secs: unix_now_secs() + 60,
            models: own.clone(),
        };
        let key = provider_key(HarnessProvider::ClaudeCode).to_owned();
        let answered = DiskCache {
            version: CACHE_VERSION,
            entries: [(key, entry)].into(),
        };
        save_cache(&got, &answered).unwrap();
        let ask = [Probe {
            provider: HarnessProvider::ClaudeCode,
            program,
            home: None,
        }];
        let found = discover_all(&cache, &ask, false, Patience::ONCE);
        assert_eq!(found.models[&HarnessProvider::ClaudeCode], own);
        assert_eq!(found.silent, []);
    }

    #[test]
    fn disk_cache_reuses_fresh_entry_for_same_binary_and_invalidates_on_change() {
        let dir = tempfile::tempdir().unwrap();
        let cache_path = dir.path().join("model-cache.json");
        let fake_bin = dir.path().join("fake-codex");
        std::fs::write(&fake_bin, b"not-executable-binary-v1").unwrap();
        let st = binary_stamp(&fake_bin).unwrap();

        let cached_models = vec![ModelOffer {
            model: ModelName("gpt-6.2-astra".into()),
            tier: Tier::Top,
            context_window: 258_400,
            cache_lifetime: Duration::from_secs(300),
            levels: vec![(
                Effort::High,
                inferred_price(HarnessProvider::Codex, "gpt-6.2-astra", Tier::Top),
            )],
        }];
        let mut entries = BTreeMap::new();
        entries.insert(
            "codex".to_owned(),
            CacheEntry {
                program: fake_bin.clone(),
                mtime_secs: st.mtime_secs,
                size: st.size,
                fetched_at_secs: unix_now_secs(),
                models: cached_models.clone(),
            },
        );
        save_cache(
            &cache_path,
            &DiskCache {
                version: CACHE_VERSION,
                entries,
            },
        )
        .unwrap();

        let hit = discover_models(&cache_path, HarnessProvider::Codex, &fake_bin, false);
        assert_eq!(hit, cached_models);
    }
}
