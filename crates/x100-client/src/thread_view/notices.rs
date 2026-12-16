use super::fold::with_first;
use super::{Item, Separator, Shown, pack_words};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notices {
    rows: Vec<Shown>,
}

struct Notice {
    brief: String,
    words: String,
}

fn notice(item: &Item) -> Option<Notice> {
    match item {
        Item::RunBoundary { title, .. } => Some(Notice {
            brief: title.clone(),
            words: title.clone(),
        }),
        Item::Pack(_, chars) => Some(Notice {
            brief: "system prompt".into(),
            words: pack_words(*chars),
        }),
        Item::Separator(at, what) => {
            let brief = match what {
                Separator::ConnectionStarted { first: true, model } => {
                    format!("first connection on {model}")
                }
                Separator::ConnectionStarted {
                    first: false,
                    model,
                } => format!("new connection on {model}"),
                Separator::ModelChanged { model, .. } => format!("model changed to {model}"),
                _ => return None,
            };
            Some(Notice {
                brief,
                words: what.words(at.turn),
            })
        }
        _ => None,
    }
}

impl Notices {
    pub fn rows(&self) -> &[Shown] {
        &self.rows
    }

    pub fn line(&self) -> String {
        let briefs: Vec<String> = self.each().map(|n| n.brief).collect();
        with_first(&briefs.join(" \u{b7} "), |c| c.to_uppercase().collect())
    }

    pub fn words(&self) -> Vec<String> {
        self.each().map(|n| n.words).collect()
    }

    fn each(&self) -> impl Iterator<Item = Notice> + '_ {
        self.rows.iter().filter_map(|row| notice(&row.item))
    }
}

pub fn coalesced(rows: Vec<Shown>) -> Vec<Shown> {
    let mut out = Vec::with_capacity(rows.len());
    let mut block: Vec<Shown> = Vec::new();
    for row in rows {
        let joins = notice(&row.item).is_some();
        if !joins || matches!(row.item, Item::RunBoundary { .. }) {
            close(&mut out, std::mem::take(&mut block));
        }
        if joins {
            block.push(row);
        } else {
            out.push(row);
        }
    }
    close(&mut out, block);
    out
}

fn close(out: &mut Vec<Shown>, block: Vec<Shown>) {
    if block.len() < 2 {
        out.extend(block);
        return;
    }
    out.push(Shown {
        after: block[0].after,
        key: block[0].key.clone(),
        item: Item::Notices(Notices { rows: block }),
    });
}
