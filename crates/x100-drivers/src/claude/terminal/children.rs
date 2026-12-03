//! A terminal driver's subagents, read from where Claude Code 2.1.333 writes them.
//!
//! Under the session file `<dir>/<session>.jsonl`, each subagent has `<session>/subagents/
//! agent-<id>.jsonl`, its rows, and `agent-<id>.meta.json`, which names the tool call that spawned
//! it (`toolUseId`), its kind, description and model, and says `finished` when it has. The id is
//! Claude Code's own and joins everything:
//!
//! - the file and its meta share `<id>`, and every row of the file says `agentId: <id>`;
//! - the `PostToolUse` hook of the spawning call answers with `tool_response.agentId`;
//! - the `SubagentStart` and `SubagentStop` hooks name `agent_id`, and every hook a subagent
//!   causes carries it too.
//!
//! A subagent is attributed to a call only when those ids name it: the meta file and the hook,
//! when both are heard, must name the same call. Neither description nor order is used, since two
//! subagents may be given one description and start together. When no id joins it, or two
//! disagree, its work is kept under `agent:<id>` and said to be unattributed or to have a gap.
//!
//! The file owns a subagent's own calls and results, and the driver's hooks own the driver's:
//! each is recorded from one place, and the hooks a subagent causes are not read for them. What a
//! subagent does is never part of the driver's turn.

use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde_json::Value;
use x100_core::thread::spawns_subagent;
use x100_core::transcript::{Partial, SubEnd, SubEvent, UNATTRIBUTED_PREFIX};

use super::transcript::Tail;
use crate::claude::rows::{Said, blocks, output};
use crate::output::DriverOutput;

/// Polls a subagent may go unjoined or without a file before it is given up on: about this many
/// quarters of a second.
const GIVE_UP_AFTER: u32 = 40;
/// The most rows held for a subagent whose call is not known yet.
const HOLD_MOST: usize = 5_000;
/// The most a meta file is read as.
const META_MOST: u64 = 64 * 1024;

/// What a call that spawns a subagent asked for.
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
    /// Under this key: the spawning call's id, or `agent:<id>`.
    At(String),
}

struct Child {
    id: String,
    tail: Tail,
    meta_path: PathBuf,
    meta: Meta,
    hook_kind: Option<String>,
    /// How the subagent's own hooks said it stopped.
    stopped: Option<SubEnd>,
    place: Place,
    announced: bool,
    ended: bool,
    held: Vec<(Option<String>, Said)>,
    dropped: usize,
    last_text: Option<String>,
    polls: u32,
    seen_file: bool,
    /// How many times it has been started: a subagent that finished may be sent another message
    /// and go on, which is its next run, with an end of its own.
    runs: u32,
}

pub(super) struct Children {
    /// The id of the driver's session, and the directory under it where subagents are written.
    session: String,
    dir: Option<PathBuf>,
    within: Option<PathBuf>,
    asked: HashMap<String, Asked>,
    /// Which call each subagent's id was returned to by the hook of the spawning call.
    called: HashMap<String, String>,
    known: BTreeMap<String, Child>,
}

impl Children {
    pub fn new() -> Self {
        Self {
            session: String::new(),
            dir: None,
            within: None,
            asked: HashMap::new(),
            called: HashMap::new(),
            known: BTreeMap::new(),
        }
    }

    /// The session file is known: subagents are under it, and read only while they are under
    /// `within` with every link resolved.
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

    /// A call to a tool that spawns a subagent is about to run.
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

    /// The spawning call's `PostToolUse`: its response names the subagent it started.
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
            // Started again after it ended: it was sent another message, and goes on.
            if c.ended && c.announced {
                (c.ended, c.stopped, c.meta.finished) = (false, None, false);
                c.runs += 1;
            }
        }
    }

    /// `SubagentStop`, or a `StopFailure` a subagent caused.
    pub fn stopped(&mut self, agent: &str, how: SubEnd) {
        if let Some(c) = self.child(agent) {
            c.stopped = Some(how);
        }
    }

    /// Whether any subagent still has something to be read from.
    pub fn active(&self) -> bool {
        self.known.values().any(|c| !c.ended)
    }

    fn child(&mut self, id: &str) -> Option<&mut Child> {
        if !valid(id) {
            return None;
        }
        let dir = self.dir.clone()?;
        let within = self.within.clone();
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
            polls: 0,
            seen_file: false,
            runs: 1,
        }))
    }

    /// Finds the subagents' files, reads what each has written since, and says what that adds up
    /// to: each subagent's start once its place is known, its rows, and its end.
    pub fn poll(&mut self) -> Vec<DriverOutput> {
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
        for child in self.known.values_mut().filter(|c| !c.ended) {
            child.poll(&session, &called, &asked, within.as_deref(), &mut out);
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

/// An id Claude Code made, which is a file's name here: nothing else is let in.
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
        out: &mut Vec<DriverOutput>,
    ) {
        self.polls += 1;
        // The meta before the rows: a subagent that says it finished has written every row.
        let meta_was_final = self.meta.finished;
        if !meta_was_final && let Some(meta) = read_meta(&self.meta_path, within) {
            self.meta = meta;
        }
        let finished = self.meta.finished || self.stopped.is_some();
        let scope = format!("claude:{session}:{}", self.id);
        let rows = self.tail.rows();
        if !rows.is_empty() {
            self.seen_file = true;
        }
        let mut gained = Vec::new();
        for row in &rows {
            // Every row of a subagent's file says whose it is; one that does not is not read.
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
        // Which call spawned it: the one its meta file names and the one the spawning call's own
        // hook returned it to. Heard from both, they must agree.
        let from_meta = self.meta.call.clone();
        let from_hook = called.get(&self.id).cloned();
        let place = match (&self.place, from_meta, from_hook) {
            (Place::At(_), ..) => None,
            (Place::Pending, Some(a), Some(b)) if a != b => Some((
                format!("{UNATTRIBUTED_PREFIX}{}", self.id),
                vec![
                    Partial::Unattributed,
                    Partial::Gap {
                        detail: format!(
                            "its meta file names the call {a} and the spawning call's hook {b}"
                        ),
                    },
                ],
            )),
            (Place::Pending, Some(call), _) | (Place::Pending, None, Some(call)) => {
                Some((call, Vec::new()))
            }
            (Place::Pending, None, None) if finished || self.polls >= GIVE_UP_AFTER => Some((
                format!("{UNATTRIBUTED_PREFIX}{}", self.id),
                vec![Partial::Unattributed],
            )),
            (Place::Pending, None, None) => None,
        };
        if let Some((key, partial)) = place {
            self.place = Place::At(key.clone());
            self.announce(&key, &scope, asked, partial, out);
        } else if matches!(self.place, Place::Pending) {
            // Not placed yet: its rows wait for the call that owns them.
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
        if finished && !self.ended {
            // Its file is read to the end, since it said it was done before it was read.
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
                DriverOutput::Subagent {
                    call: key.clone(),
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
        } else if !self.seen_file && self.polls >= GIVE_UP_AFTER && !self.ended {
            out.push(
                DriverOutput::Subagent {
                    call: key,
                    event: SubEvent::Partial {
                        why: Partial::Gap {
                            detail: "its file never appeared".into(),
                        },
                    },
                }
                .placed(None, Some(format!("{scope}:gap"))),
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
        out: &mut Vec<DriverOutput>,
    ) {
        if self.announced {
            return;
        }
        self.announced = true;
        let asked = asked.get(key).cloned().unwrap_or_default();
        out.push(
            DriverOutput::Subagent {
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
                DriverOutput::Subagent {
                    call: key.to_owned(),
                    event: SubEvent::Partial { why },
                }
                .placed(None, Some(format!("{scope}:partial:{i}"))),
            );
        }
        if self.dropped > 0 {
            out.push(
                DriverOutput::Subagent {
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
