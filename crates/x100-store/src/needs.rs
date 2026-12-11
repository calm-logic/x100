use std::collections::BTreeMap;

use rusqlite::Connection;
use x100_core::event::Envelope;
use x100_core::fold::{Key, Waiting, WaitingKind};
use x100_core::need::{self, Need};
use x100_core::thread::{ItemBody, NewThreadItem};
use x100_core::time::Timestamp;

use crate::error::Result;
use crate::log::Folded;
use crate::threads;

pub(crate) const KIND: &str = "need";

#[derive(Debug, Default)]
pub(crate) struct Cards {
    open: BTreeMap<Key, (String, Need)>,
    pub(crate) outside: Vec<Waiting>,
    next: usize,
}

pub(crate) fn held<'a>(conn: &Connection, held: &'a mut Option<Cards>) -> Result<&'a mut Cards> {
    let cards = match held.take() {
        Some(cards) => cards,
        None => load(conn)?,
    };
    Ok(held.insert(cards))
}

fn load(conn: &Connection) -> Result<Cards> {
    let rows = threads::read_kind(conn, "lead", KIND)?;
    let next = rows.len();
    let open: BTreeMap<Key, (String, Need)> = rows
        .into_iter()
        .filter_map(|row| match row.body {
            ItemBody::Need { need } if need.is_open() => Some((need.key(), (row.item_id, need))),
            _ => None,
        })
        .collect();
    let outside = open
        .values()
        .filter(|(_, need)| matches!(need.waiting.kind, WaitingKind::Harness { .. }))
        .map(|(_, need)| need.waiting.clone())
        .collect();
    Ok(Cards {
        open,
        outside,
        next,
    })
}

pub(crate) fn sync<S: Folded>(
    cards: &mut Cards,
    state: &S,
    envelopes: &[Envelope<S::Event>],
    at: Timestamp,
) -> Vec<NewThreadItem> {
    let now: BTreeMap<Key, Waiting> = state
        .needs()
        .into_iter()
        .chain(cards.outside.iter().cloned())
        .filter(|w| need::is_card(&w.kind))
        .map(|w| (w.key(), w))
        .collect();
    let gone: Vec<Key> = cards
        .open
        .keys()
        .filter(|k| !now.contains_key(k))
        .copied()
        .collect();
    let mut out = Vec::new();
    for key in gone {
        let (id, mut card) = cards.open.remove(&key).expect("a listed key is open");
        card.settled = Some(need::settled(&card.waiting.kind, envelopes, at));
        out.push(card.item(id));
    }
    for (key, waiting) in now {
        match cards.open.get_mut(&key) {
            Some((id, card)) if card.waiting.kind != waiting.kind => {
                card.waiting.kind = waiting.kind;
                out.push(card.item(id.clone()));
            }
            Some(_) => {}
            None => {
                let id = format!("need:{}", cards.next);
                cards.next += 1;
                let card = Need::open(waiting);
                out.push(card.item(id.clone()));
                cards.open.insert(key, (id, card));
            }
        }
    }
    out
}
