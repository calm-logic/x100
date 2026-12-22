use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use x100_core::thread::{Partial, SubEnd, SubEvent, UNATTRIBUTED_PREFIX, spawns_subagent};

use super::transcript::Tail;
use crate::claude::rows::{Said, blocks, output};
use crate::output::ConnectionOutput;

const GIVE_UP_AFTER: Duration = Duration::from_secs(10);
const CONFIRM_AFTER: Duration = Duration::from_secs(2);
const SETTLE_FOR: Duration = Duration::from_secs(3);
const HOLD_MOST: usize = 5_000;
const META_MOST: u64 = 64 * 1024;

#[derive(Debug, Default, Clone)]
struct Asked {
    kind: Option<String>,
    description: Option<String>,
    model: Option<String>,
}

#[derive(Debug, Default, Clone)]
struct Meta {
    call: Option<String>,
    kind: Option<String>,
    description: Option<String>,
    model: Option<String>,
    finished: bool,
}

enum Place {
    Pending,
    At(String),
}

struct Child {
    id: String,
    tail: Tail,
    meta_path: PathBuf,
    meta: Meta,
    hook_kind: Option<String>,
    stopped: Option<SubEnd>,
    place: Place,
    announced: bool,
    ended: bool,
    held: Vec<(Option<String>, Said)>,
    dropped: usize,
    last_text: Option<String>,
    first_seen: Duration,
    named_at: Option<Duration>,
    stopped_at: Option<Duration>,
    disagreed: bool,
    runs: u32,
}

pub(super) struct Children {
    now: Box<dyn Fn() -> Duration + Send>,
    session: String,
    dir: Option<PathBuf>,
    within: Option<PathBuf>,
    asked: HashMap<String, Asked>,
    called: HashMap<String, String>,
    known: BTreeMap<String, Child>,
}

impl Children {
    pub fn new() -> Self {
        let start = std::time::Instant::now();
        Self::with_clock(Box::new(move || start.elapsed()))
    }

    pub fn now(&self) -> Duration {
        (self.now)()
    }

    pub fn with_clock(now: Box<dyn Fn() -> Duration + Send>) -> Self {
        Self {
            now,
            session: String::new(),
            dir: None,
            within: None,
            asked: HashMap::new(),
            called: HashMap::new(),
            known: BTreeMap::new(),
        }
    }

    pub fn locate(&mut self, session_file: &Path, within: Option<&Path>) {
        if self.dir.is_some() {
            return;
        }
        let Some(stem) = session_file.file_stem().and_then(|s| s.to_str()) else {
            return;
        };
        self.session = stem.to_owned();
        self.dir = Some(session_file.with_extension("").join("subagents"));
        self.within = within.map(|w| w.canonicalize().unwrap_or_else(|_| w.to_path_buf()));
    }

    pub fn spawning(&mut self, call: &str, tool: &str, input: &Value) {
        if !spawns_subagent(tool) || call.is_empty() {
            return;
        }
        let text = |k: &str| input[k].as_str().map(str::to_owned);
        self.asked.insert(
            call.to_owned(),
            Asked {
                kind: text("subagent_type"),
                description: text("description"),
                model: text("model"),
            },
        );
    }

    pub fn spawned(&mut self, call: &str, tool: &str, response: &Value) {
        if !spawns_subagent(tool) || call.is_empty() {
            return;
        }
        let parsed;
        let response = match response {
            Value::String(text) => {
                parsed = serde_json::from_str::<Value>(text).unwrap_or(Value::Null);
                &parsed
            }
            other => other,
        };
        if let Some(agent) = response["agentId"].as_str().filter(|a| valid(a)) {
            self.called.insert(agent.to_owned(), call.to_owned());
            self.child(agent);
        }
    }

    pub fn started(&mut self, agent: &str, kind: Option<&str>) {
        if let Some(c) = self.child(agent) {
            c.hook_kind = kind.map(str::to_owned);
            if c.ended && c.announced {
                (c.ended, c.stopped, c.meta.finished, c.stopped_at) = (false, None, false, None);
                c.runs += 1;
            }
        }
    }

    pub fn stopped(&mut self, agent: &str, how: SubEnd) {
        if let Some(c) = self.child(agent) {
            c.stopped = Some(how);
        }
    }

    pub fn active(&self) -> bool {
        self.known.values().any(|c| !c.ended)
    }

    fn child(&mut self, id: &str) -> Option<&mut Child> {
        if !valid(id) {
            return None;
        }
        let dir = self.dir.clone()?;
        let within = self.within.clone();
        let first_seen = (self.now)();
        Some(self.known.entry(id.to_owned()).or_insert_with(|| Child {
            id: id.to_owned(),
            tail: Tail::new(dir.join(format!("agent-{id}.jsonl")), within),
            meta_path: dir.join(format!("agent-{id}.meta.json")),
            meta: Meta::default(),
            hook_kind: None,
            stopped: None,
            place: Place::Pending,
            announced: false,
            ended: false,
            held: Vec::new(),
            dropped: 0,
            last_text: None,
            first_seen,
            named_at: None,
            stopped_at: None,
            disagreed: false,
            runs: 1,
        }))
    }

    pub fn poll(&mut self) -> Vec<ConnectionOutput> {
        let Some(dir) = self.dir.clone() else {
            return Vec::new();
        };
        self.discover(&dir);
        let mut out = Vec::new();
        let (session, called, asked) = (
            self.session.clone(),
            self.called.clone(),
            self.asked.clone(),
        );
        let within = self.within.clone();
        let now = (self.now)();
        for child in self.known.values_mut().filter(|c| !c.ended) {
            child.poll(&session, &called, &asked, within.as_deref(), now, &mut out);
        }
        out
    }

    fn discover(&mut self, dir: &Path) {
        if let Some(root) = &self.within
            && !dir.canonicalize().is_ok_and(|real| real.starts_with(root))
        {
            return;
        }
        let Ok(names) = std::fs::read_dir(dir) else {
            return;
        };
        let ids: Vec<String> = names
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let id = name.strip_prefix("agent-")?.strip_suffix(".jsonl")?;
                valid(id).then(|| id.to_owned())
            })
            .collect();
        for id in ids {
            self.child(&id);
        }
    }
}

fn valid(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

impl Child {
    fn poll(
        &mut self,
        session: &str,
        called: &HashMap<String, String>,
        asked: &HashMap<String, Asked>,
        within: Option<&Path>,
        now: Duration,
        out: &mut Vec<ConnectionOutput>,
    ) {
        if !self.meta.finished
            && let Some(meta) = read_meta(&self.meta_path, within)
        {
            self.meta = meta;
        }
        let said_stopped = self.meta.finished || self.stopped.is_some();
        if said_stopped {
            self.stopped_at.get_or_insert(now);
        }
        let scope = format!("claude:{session}:{}", self.id);
        let rows = self.tail.rows();
        let mut gained = Vec::new();
        for row in &rows {
            if row["agentId"].as_str() != Some(self.id.as_str()) || row["isSidechain"] != true {
                continue;
            }
            for b in blocks(row, &scope) {
                if let Said::Text(t) = &b.said {
                    self.last_text = Some(t.clone());
                }
                gained.push((b.source, b.said));
            }
        }
        let from_meta = self.meta.call.clone();
        let from_hook = called.get(&self.id).cloned();
        if (from_meta.is_some() || from_hook.is_some()) && self.named_at.is_none() {
            self.named_at = Some(now);
        }
        let apart = format!("{UNATTRIBUTED_PREFIX}{}", self.id);
        if let Place::At(key) = &self.place {
            let other = [&from_meta, &from_hook]
                .into_iter()
                .flatten()
                .find(|c| *c != key && *key != apart);
            if let (Some(other), false) = (other, self.disagreed) {
                self.disagreed = true;
                out.push(
                    ConnectionOutput::Subagent {
                        call: key.clone(),
                        event: SubEvent::Partial {
                            why: Partial::Gap {
                                detail: format!(
                                    "it was placed under {key}, and then {other} was named for it"
                                ),
                            },
                        },
                    }
                    .placed(None, Some(format!("{scope}:disagreed"))),
                );
            }
        }
        let place = match (&self.place, &from_meta, &from_hook) {
            (Place::At(_), ..) => None,
            (Place::Pending, Some(a), Some(b)) if a != b => Some((
                apart.clone(),
                vec![
                    Partial::Unattributed,
                    Partial::Gap {
                        detail: format!(
                            "its meta file names the call {a} and the spawning call's hook {b}"
                        ),
                    },
                ],
            )),
            (Place::Pending, Some(call), Some(_)) => Some((call.clone(), Vec::new())),
            (Place::Pending, Some(call), None) | (Place::Pending, None, Some(call)) => {
                let named = self.named_at.unwrap_or(now);
                (now.saturating_sub(named) >= CONFIRM_AFTER).then(|| (call.clone(), Vec::new()))
            }
            (Place::Pending, None, None)
                if said_stopped || now.saturating_sub(self.first_seen) >= GIVE_UP_AFTER =>
            {
                Some((apart.clone(), vec![Partial::Unattributed]))
            }
            (Place::Pending, None, None) => None,
        };
        if let Some((key, partial)) = place {
            self.place = Place::At(key.clone());
            self.announce(&key, &scope, asked, partial, out);
        } else if matches!(self.place, Place::Pending) {
            for (source, said) in gained {
                if self.held.len() >= HOLD_MOST {
                    self.dropped += 1;
                } else {
                    self.held.push((source, said));
                }
            }
            return;
        }
        let Place::At(key) = &self.place else { return };
        let key = key.clone();
        for (source, said) in gained {
            out.push(output(said, Some(key.clone()), source));
        }
        if self.ended || !said_stopped && self.tail.opened() {
            return;
        }
        let stopped_for = now.saturating_sub(self.stopped_at.unwrap_or(now));
        let whole =
            self.tail.opened() && !self.tail.pending() && (self.meta.finished || !self.tail.grew());
        let gap = if said_stopped && !whole && stopped_for >= SETTLE_FOR {
            Some(if self.tail.opened() {
                "its file was still being written when it stopped"
            } else {
                "its file never appeared"
            })
        } else if !said_stopped
            && !self.tail.opened()
            && now.saturating_sub(self.first_seen) >= GIVE_UP_AFTER
        {
            Some("its file never appeared")
        } else {
            None
        };
        if let Some(detail) = gap {
            out.push(
                ConnectionOutput::Subagent {
                    call: key.clone(),
                    event: SubEvent::Partial {
                        why: Partial::Gap {
                            detail: detail.into(),
                        },
                    },
                }
                .placed(None, Some(format!("{scope}:gap:{}", self.runs))),
            );
        }
        if said_stopped && whole || gap.is_some() {
            let how = match self.stopped.clone() {
                Some(failed @ SubEnd::Failed { .. }) => failed,
                Some(SubEnd::Completed { summary }) => SubEnd::Completed {
                    summary: self.last_text.clone().or(summary),
                },
                None => SubEnd::Completed {
                    summary: self.last_text.clone(),
                },
            };
            out.push(
                ConnectionOutput::Subagent {
                    call: key,
                    event: SubEvent::Ended { how },
                }
                .placed(
                    None,
                    Some(match self.runs {
                        1 => format!("{scope}:ended"),
                        n => format!("{scope}:ended:{n}"),
                    }),
                ),
            );
            self.ended = true;
        }
    }

    fn announce(
        &mut self,
        key: &str,
        scope: &str,
        asked: &HashMap<String, Asked>,
        partial: Vec<Partial>,
        out: &mut Vec<ConnectionOutput>,
    ) {
        if self.announced {
            return;
        }
        self.announced = true;
        let asked = asked.get(key).cloned().unwrap_or_default();
        out.push(
            ConnectionOutput::Subagent {
                call: key.to_owned(),
                event: SubEvent::Started {
                    kind: self
                        .meta
                        .kind
                        .clone()
                        .or(self.hook_kind.clone())
                        .or(asked.kind),
                    description: self.meta.description.clone().or(asked.description),
                    model: self.meta.model.clone().or(asked.model),
                    agent: Some(self.id.clone()),
                },
            }
            .placed(None, Some(format!("{scope}:started"))),
        );
        for (i, why) in partial.into_iter().enumerate() {
            out.push(
                ConnectionOutput::Subagent {
                    call: key.to_owned(),
                    event: SubEvent::Partial { why },
                }
                .placed(None, Some(format!("{scope}:partial:{i}"))),
            );
        }
        if self.dropped > 0 {
            out.push(
                ConnectionOutput::Subagent {
                    call: key.to_owned(),
                    event: SubEvent::Partial {
                        why: Partial::Gap {
                            detail: format!(
                                "{} rows came before its call was known and were not kept",
                                self.dropped
                            ),
                        },
                    },
                }
                .placed(None, Some(format!("{scope}:dropped"))),
            );
        }
        for (source, said) in std::mem::take(&mut self.held) {
            out.push(output(said, Some(key.to_owned()), source));
        }
    }
}

fn read_meta(path: &Path, within: Option<&Path>) -> Option<Meta> {
    if let Some(root) = within
        && !path.canonicalize().ok()?.starts_with(root)
    {
        return None;
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .open(path)
        .ok()?;
    let mut text = String::new();
    file.take(META_MOST).read_to_string(&mut text).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let s = |k: &str| v[k].as_str().filter(|t| !t.is_empty()).map(str::to_owned);
    Some(Meta {
        call: s("toolUseId"),
        kind: s("agentType"),
        description: s("description"),
        model: s("model"),
        finished: v["finished"].as_bool().unwrap_or(false),
    })
}
