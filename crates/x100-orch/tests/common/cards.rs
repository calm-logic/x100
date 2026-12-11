use x100_core::fold::Key;
use x100_core::need::{How, Need};
use x100_core::party::Actor;
use x100_core::thread::{ItemBody, ThreadItem};

use super::World;

pub fn need_of(row: &ThreadItem) -> &Need {
    match &row.body {
        ItemBody::Need { need } => need,
        other => panic!("a need row holds a need: {other:?}"),
    }
}

impl World {
    pub fn cards(&self) -> Vec<(ThreadItem, Need)> {
        self.store
            .threads
            .read_thread_kind("lead", "need")
            .expect("the lead thread")
            .into_iter()
            .map(|row| {
                let need = need_of(&row).clone();
                (row, need)
            })
            .collect()
    }

    pub fn open_card(&self, key: Key) -> ThreadItem {
        let cards = self.cards();
        let open: Vec<_> = cards
            .iter()
            .filter(|(_, n)| n.key() == key && n.is_open())
            .collect();
        assert_eq!(open.len(), 1, "one open card for {key:?}: {cards:#?}");
        let (row, _) = open[0];
        assert!(row.streaming, "an open card may still change");
        row.clone()
    }

    pub fn no_open_card(&self, key: Key) {
        let cards = self.cards();
        assert!(
            !cards.iter().any(|(_, n)| n.key() == key && n.is_open()),
            "no open card for {key:?}: {cards:#?}"
        );
    }

    pub fn settled_card(&self, opened: &ThreadItem, by: Option<Actor>, how: How) -> Need {
        let cards = self.cards();
        let of: Vec<_> = cards
            .iter()
            .filter(|(row, _)| row.item_id == opened.item_id)
            .collect();
        assert_eq!(of.len(), 1, "{} is one row: {cards:#?}", opened.item_id);
        let (row, need) = of[0];
        assert_eq!(row.position, opened.position, "settled in place");
        let settled = need.settled.expect("settled");
        assert_eq!(settled.how, how, "{need:?}");
        if let Some(by) = by {
            assert_eq!(settled.by, by, "{need:?}");
        }
        assert!(!row.streaming, "a settled card is final");
        need.clone()
    }
}
