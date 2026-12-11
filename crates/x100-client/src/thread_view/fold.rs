use x100_core::thread::Step;
use x100_core::time::Timestamp;

use super::{Group, Item, Part, Separator, Shown};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fold {
    pub at: Option<Timestamp>,
    pub summary: String,
    pub rows: usize,
    pub open: bool,
}

pub fn stands_alone(item: &Item) -> bool {
    match item {
        Item::Message { .. }
        | Item::Posted(_)
        | Item::Need(_)
        | Item::Subagent(_)
        | Item::Delegated(_, Some(_)) => true,
        Item::Action(a) => matches!(a.standing(), Step::Held),
        _ => false,
    }
}

pub fn folded(rows: Vec<Shown>, is_open: impl Fn(&str) -> bool) -> Vec<Shown> {
    let mut out = Vec::with_capacity(rows.len());
    let mut run: Vec<Shown> = Vec::new();
    for row in rows {
        if !stands_alone(&row.item) {
            run.push(row);
            continue;
        }
        close(&mut out, std::mem::take(&mut run), &is_open);
        out.push(row);
    }
    close(&mut out, run, &is_open);
    out
}

fn close(out: &mut Vec<Shown>, run: Vec<Shown>, is_open: &impl Fn(&str) -> bool) {
    if run.len() < 2 {
        out.extend(run);
        return;
    }
    let key = format!("fold:{}", run[0].key);
    let open = is_open(&key);
    out.push(Shown {
        item: Item::Fold(Fold {
            at: run.iter().find_map(|r| r.item.at()),
            summary: summary(&run),
            rows: run.len(),
            open,
        }),
        key,
    });
    if open {
        out.extend(run);
    }
}

struct Tally(Vec<(&'static str, &'static str, usize)>);

impl Tally {
    fn add(&mut self, one: &'static str, many: &'static str) {
        match self.0.iter_mut().find(|(o, _, _)| *o == one) {
            Some((_, _, n)) => *n += 1,
            None => self.0.push((one, many, 1)),
        }
    }

    fn words(&self) -> impl Iterator<Item = String> + '_ {
        self.0.iter().map(|(one, many, n)| match n {
            1 => (*one).to_owned(),
            n => many.replace("{n}", &n.to_string()),
        })
    }
}

pub fn summary(rows: &[Shown]) -> String {
    let mut before = Tally(Vec::new());
    let mut after = Tally(Vec::new());
    let mut work = Group { parts: Vec::new() };
    for row in rows {
        match &row.item {
            Item::RunBoundary { title, .. } if title.starts_with("Woken") => {
                before.add("woke", "woke {n} times")
            }
            Item::RunBoundary { .. } => before.add("a new run", "{n} new runs"),
            Item::Pack(..) => before.add("a start pack", "{n} start packs"),
            Item::Separator(_, Separator::ConnectionStarted { .. }) => {
                before.add("a new connection", "{n} new connections")
            }
            Item::Input { .. } => before.add("1 input", "{n} inputs"),
            Item::Group(g) => work.parts.extend(g.parts.iter().cloned()),
            Item::Delegated(..) => after.add("1 delegation", "{n} delegations"),
            Item::Action(a) => work.parts.push(Part::Outcome(a.clone())),
            Item::Separator(_, Separator::TurnFailed(_)) => {
                after.add("a turn failed", "{n} turns failed")
            }
            Item::Separator(_, Separator::TurnInterrupted) => {
                after.add("interrupted", "interrupted {n} times")
            }
            Item::Separator(_, Separator::Error(_)) => after.add("1 error", "{n} errors"),
            Item::Separator(_, Separator::Warning(_)) => after.add("1 warning", "{n} warnings"),
            Item::Separator(_, Separator::ModelChanged { .. }) => {
                after.add("the model changed", "the model changed {n} times")
            }
            Item::Separator(_, Separator::Compaction(_)) => {
                after.add("compacted", "compacted {n} times")
            }
            Item::Separator(_, Separator::CaptureGap(_)) => {
                after.add("a capture gap", "{n} capture gaps")
            }
            Item::Message { .. }
            | Item::Posted(_)
            | Item::Need(_)
            | Item::Subagent(_)
            | Item::Fold(_) => {}
        }
    }
    let work = (!work.parts.is_empty())
        .then(|| with_first(&work.summary(), |c| c.to_lowercase().collect()));
    let line = before
        .words()
        .chain(work)
        .chain(after.words())
        .collect::<Vec<_>>()
        .join(", ");
    with_first(&line, |c| c.to_uppercase().collect())
}

fn with_first(text: &str, case: impl Fn(char) -> String) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|c| case(c) + chars.as_str())
        .unwrap_or_default()
}
