use x100_core::thread::Step;
use x100_core::time::Timestamp;
use x100_proto::FileFrom;

use super::group::{join_and, tail};
use super::{By, FileRead, Group, Item, Part, RunStart, Separator, Shown, SubState, sub_state};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fold {
    pub at: Option<Timestamp>,
    pub summary: String,
    pub rows: usize,
    pub open: bool,
    pub failed: bool,
    pub flip: Vec<String>,
    pub file_reads: Vec<FileRead>,
}

const OPENED: &str = "fold:";
const SHUT: &str = "shut:";

pub fn stands_alone(item: &Item) -> bool {
    match item {
        Item::Posted(p) => p.by != By::X100,
        Item::Message { .. } | Item::Need(_) => true,
        Item::Action(a) => matches!(a.standing(), Step::Held),
        _ => false,
    }
}

pub fn folded(rows: Vec<Shown>, live: bool, is_open: impl Fn(&str) -> bool) -> Vec<Shown> {
    let mut out = Vec::with_capacity(rows.len());
    let mut run: Vec<Shown> = Vec::new();
    for row in rows {
        if !stands_alone(&row.item) {
            run.push(row);
            continue;
        }
        close(&mut out, std::mem::take(&mut run), live, &is_open);
        out.push(row);
    }
    close(&mut out, run, live, &is_open);
    out
}

fn close(out: &mut Vec<Shown>, run: Vec<Shown>, live: bool, is_open: &impl Fn(&str) -> bool) {
    if run.len() < 2 {
        out.extend(run);
        return;
    }
    let (open, flip) = open_state(&run, is_open);
    let tally = Tally::of(&run, live);
    out.push(Shown {
        after: run[0].after,
        key: format!("{OPENED}{}", run[0].key),
        item: Item::Fold(Fold {
            at: run.iter().find_map(|r| r.item.at()),
            summary: tally.line(),
            rows: run.len(),
            open,
            failed: tally.failed(),
            flip,
            file_reads: run
                .iter()
                .filter_map(|row| match &row.item {
                    Item::Group(group) => Some(group),
                    _ => None,
                })
                .flat_map(Group::file_reads)
                .collect(),
        }),
    });
    if open {
        out.extend(run);
    }
}

fn open_state(run: &[Shown], is_open: &impl Fn(&str) -> bool) -> (bool, Vec<String>) {
    let marks = |prefix: &str| -> Vec<String> {
        run.iter().map(|r| format!("{prefix}{}", r.key)).collect()
    };
    let (opened, shut) = (marks(OPENED), marks(SHUT));
    let set =
        |keys: &[String]| -> Vec<String> { keys.iter().filter(|k| is_open(k)).cloned().collect() };
    let (opened_set, shut_set) = (set(&opened), set(&shut));
    let open = !opened_set.is_empty() || shut_set.is_empty() && run.iter().any(|r| is_open(&r.key));
    let flip = if open {
        opened_set
            .into_iter()
            .chain(shut.into_iter().filter(|k| !is_open(k)))
            .collect()
    } else {
        shut_set.into_iter().chain([opened[0].clone()]).collect()
    };
    (open, flip)
}

enum Bucket {
    Count {
        one: &'static str,
        many: &'static str,
        n: usize,
    },
    Work,
}

struct Tally {
    buckets: Vec<Bucket>,
    work: Group,
    running: bool,
    working: usize,
    broke: bool,
}

impl Tally {
    fn of(rows: &[Shown], live: bool) -> Self {
        let mut t = Tally {
            buckets: Vec::new(),
            work: Group {
                parts: Vec::new(),
                from: FileFrom::Main,
            },
            running: false,
            working: 0,
            broke: false,
        };
        for row in rows {
            t.add(&row.item, live);
        }
        t
    }

    fn add(&mut self, item: &Item, live: bool) {
        match item {
            Item::RunBoundary { start, .. } => match start {
                RunStart::New => self.count("a new run", "{n} new runs"),
                RunStart::Woken => self.count("woke", "woke {n} times"),
                RunStart::Handoff => self.count("a connection handoff", "{n} connection handoffs"),
                RunStart::Resumed => self.count("resumed its session", "resumed {n} times"),
            },
            Item::Notices(notices) => {
                for row in notices.rows() {
                    self.add(&row.item, live);
                }
            }
            Item::Pack(..) => self.count("a system prompt", "{n} system prompts"),
            Item::Separator(_, Separator::ConnectionStarted { .. }) => {
                self.count("a new connection", "{n} new connections")
            }
            Item::Input { .. } => self.count("an input", "{n} inputs"),
            Item::Group(g) => {
                self.running = g.running();
                self.work(g.parts.iter().cloned());
            }
            Item::Action(a) => self.work([Part::Outcome(a.clone())]),
            Item::Delegated(..) => self.count("a delegation", "{n} delegations"),
            Item::Subagent(s) => {
                self.count("a subagent", "{n} subagents");
                match sub_state(s, live) {
                    SubState::Working => self.working += 1,
                    SubState::Failed => self.broke = true,
                    SubState::Done | SubState::Unfinished => {}
                }
            }
            Item::Separator(_, Separator::TurnFailed(_)) => {
                self.broke = true;
                self.count("a turn failed", "{n} turns failed")
            }
            Item::Separator(_, Separator::TurnInterrupted) => {
                self.count("interrupted", "interrupted {n} times")
            }
            Item::Separator(_, Separator::Error(_)) => {
                self.broke = true;
                self.count("an error", "{n} errors")
            }
            Item::Separator(_, Separator::Warning(_)) => self.count("a warning", "{n} warnings"),
            Item::Separator(_, Separator::ModelChanged { .. }) => {
                self.count("the model changed", "the model changed {n} times")
            }
            Item::Separator(_, Separator::Compaction(_)) => {
                self.count("compacted", "compacted {n} times")
            }
            Item::Separator(_, Separator::CaptureGap(_)) => {
                self.count("a capture gap", "{n} capture gaps")
            }
            Item::Posted(_) => self.count("an x100 notice", "{n} x100 notices"),
            Item::Message { .. } | Item::Need(_) | Item::Fold(_) => {}
        }
    }

    fn count(&mut self, one: &'static str, many: &'static str) {
        let seen = self.buckets.iter_mut().find_map(|b| match b {
            Bucket::Count { one: o, n, .. } if *o == one => Some(n),
            _ => None,
        });
        match seen {
            Some(n) => *n += 1,
            None => self.buckets.push(Bucket::Count { one, many, n: 1 }),
        }
    }

    fn work(&mut self, parts: impl IntoIterator<Item = Part>) {
        if !self.buckets.iter().any(|b| matches!(b, Bucket::Work)) {
            self.buckets.push(Bucket::Work);
        }
        self.work.parts.extend(parts);
    }

    fn failed(&self) -> bool {
        self.broke || self.work.failures() > 0
    }

    fn line(&self) -> String {
        let phrases = self.work.phrases();
        let words: Vec<String> = self
            .buckets
            .iter()
            .filter_map(|b| match b {
                Bucket::Count { one, n: 1, .. } => Some((*one).to_owned()),
                Bucket::Count { many, n, .. } => Some(many.replace("{n}", &n.to_string())),
                Bucket::Work if phrases.is_empty() => None,
                Bucket::Work => Some(with_first(&join_and(&phrases), |c| {
                    c.to_lowercase().collect()
                })),
            })
            .collect();
        let mut line = with_first(&words.join(", "), |c| c.to_uppercase().collect());
        if self.running {
            line.push_str(" \u{b7} running");
        }
        line.push_str(&tail(self.work.failures(), self.work.denied()));
        match self.working {
            0 => {}
            1 => line.push_str(" \u{b7} 1 subagent working"),
            n => line.push_str(&format!(" \u{b7} {n} subagents working")),
        }
        line
    }
}

pub(super) fn with_first(text: &str, case: impl Fn(char) -> String) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|c| case(c) + chars.as_str())
        .unwrap_or_default()
}

pub fn summary(rows: &[Shown], live: bool) -> String {
    Tally::of(rows, live).line()
}
