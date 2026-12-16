use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{Item, Tab};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TabId {
    Core(Tab),
    Item(u32),
}

#[derive(Debug, Clone, PartialEq)]
enum Slot {
    Core(Tab),
    Item(u32, Item),
}

impl Slot {
    fn id(&self) -> TabId {
        match self {
            Slot::Core(tab) => TabId::Core(*tab),
            Slot::Item(n, _) => TabId::Item(*n),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Strip {
    slots: Vec<Slot>,
    closed: BTreeSet<Tab>,
    absent: BTreeSet<Tab>,
    shown: Option<TabId>,
    recent: Vec<TabId>,
    next: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    tabs: Vec<SavedTab>,
    shown: Option<usize>,
    #[serde(default)]
    recent: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SavedTab {
    Core { tab: Tab, closed: bool },
    Item(Item),
}

impl Default for Strip {
    fn default() -> Self {
        Self {
            slots: Tab::ALL.into_iter().map(Slot::Core).collect(),
            closed: BTreeSet::new(),
            absent: BTreeSet::new(),
            shown: Some(TabId::Core(Tab::Tasks)),
            recent: Vec::new(),
            next: 0,
        }
    }
}

impl Strip {
    pub fn restore(saved: Saved) -> Self {
        let mut strip = Self {
            slots: Vec::new(),
            closed: BTreeSet::new(),
            absent: BTreeSet::new(),
            shown: None,
            recent: Vec::new(),
            next: 0,
        };
        let mut ids = vec![None; saved.tabs.len()];
        for (at, tab) in saved.tabs.into_iter().enumerate() {
            let id = match tab {
                SavedTab::Core { tab, closed } if !strip.has_core(tab) => {
                    strip.slots.push(Slot::Core(tab));
                    if closed {
                        strip.closed.insert(tab);
                    }
                    TabId::Core(tab)
                }
                SavedTab::Item(item) => strip.find(&item).unwrap_or_else(|| strip.push(item)),
                _ => continue,
            };
            ids[at] = Some(id);
        }
        for tab in Tab::ALL {
            if !strip.has_core(tab) {
                strip.slots.push(Slot::Core(tab));
            }
        }
        for at in saved.recent.into_iter().chain(saved.shown) {
            if let Some(&Some(id)) = ids.get(at)
                && strip.is_drawn(id)
            {
                strip.show(id);
            }
        }
        strip.settle();
        strip
    }

    pub fn saved(&self) -> Saved {
        let positions: BTreeMap<_, _> = self
            .slots
            .iter()
            .enumerate()
            .map(|(at, slot)| (slot.id(), at))
            .collect();
        Saved {
            tabs: self
                .slots
                .iter()
                .map(|slot| match slot {
                    Slot::Core(tab) => SavedTab::Core {
                        tab: *tab,
                        closed: self.closed.contains(tab),
                    },
                    Slot::Item(_, item) => SavedTab::Item(item.clone()),
                })
                .collect(),
            shown: self.shown.map(|id| positions[&id]),
            recent: self.recent.iter().map(|id| positions[id]).collect(),
        }
    }

    pub fn tabs(&self) -> Vec<TabId> {
        self.slots
            .iter()
            .map(Slot::id)
            .filter(|id| self.is_drawn(*id))
            .collect()
    }

    pub fn icons(&self) -> Vec<Tab> {
        Tab::ALL
            .into_iter()
            .filter(|t| self.closed.contains(t) && !self.absent.contains(t))
            .collect()
    }

    pub fn shown(&self) -> Option<TabId> {
        self.shown
    }

    pub fn item(&self, id: TabId) -> Option<&Item> {
        match &self.slots[self.slot(id)?] {
            Slot::Item(_, item) => Some(item),
            Slot::Core(_) => None,
        }
    }

    pub fn items(&self) -> impl Iterator<Item = (TabId, &Item)> {
        self.slots.iter().filter_map(|slot| match slot {
            Slot::Item(n, item) => Some((TabId::Item(*n), item)),
            Slot::Core(_) => None,
        })
    }

    pub fn find(&self, item: &Item) -> Option<TabId> {
        self.items()
            .find(|(_, open)| open.is_same(item))
            .map(|(id, _)| id)
    }

    pub fn is_absent(&self, tab: Tab) -> bool {
        self.absent.contains(&tab)
    }

    pub fn open(&mut self, item: Item) -> TabId {
        let id = match self.find(&item) {
            Some(id) => {
                self.change(id, item);
                id
            }
            None => self.push(item),
        };
        self.show(id);
        id
    }

    pub fn show(&mut self, id: TabId) {
        if let TabId::Core(tab) = id
            && !self.absent.contains(&tab)
        {
            self.closed.remove(&tab);
        }
        if self.shown != Some(id) && self.is_drawn(id) {
            self.recent.retain(|other| *other != id);
            self.recent.extend(self.shown.replace(id));
        }
    }

    pub fn change(&mut self, id: TabId, to: Item) {
        for slot in &mut self.slots {
            if let Slot::Item(n, item) = slot
                && TabId::Item(*n) == id
            {
                *item = to;
                return;
            }
        }
    }

    pub fn close(&mut self, id: TabId) {
        if !self.is_drawn(id) {
            return;
        }
        if self.shown == Some(id) {
            self.shown = self.recent.pop().or_else(|| self.beside(id));
        } else {
            self.recent.retain(|other| *other != id);
        }
        match id {
            TabId::Core(tab) => {
                self.closed.insert(tab);
            }
            TabId::Item(_) => self.slots.retain(|slot| slot.id() != id),
        }
    }

    pub fn drop_items(&mut self, gone: impl Fn(&Item) -> bool) {
        let gone: Vec<TabId> = self
            .items()
            .filter(|(_, item)| gone(item))
            .map(|(id, _)| id)
            .collect();
        for id in gone {
            self.close(id);
        }
    }

    pub fn move_before(&mut self, id: TabId, before: Option<TabId>) {
        let Some(from) = self.slot(id).filter(|_| before != Some(id)) else {
            return;
        };
        let slot = self.slots.remove(from);
        let to = before
            .and_then(|b| self.slot(b))
            .unwrap_or(self.slots.len());
        self.slots.insert(to, slot);
    }

    pub fn set_absent(&mut self, absent: BTreeSet<Tab>) {
        self.recent
            .retain(|id| !matches!(id, TabId::Core(tab) if absent.contains(tab)));
        self.absent = absent;
        self.settle();
    }

    pub fn beyond(&self, by: isize) -> Option<TabId> {
        let tabs = self.tabs();
        let at = tabs.iter().position(|id| Some(*id) == self.shown)?;
        let to = (at as isize + by).rem_euclid(tabs.len() as isize);
        tabs.get(to as usize).copied()
    }

    fn settle(&mut self) {
        if self.shown.is_some_and(|id| self.is_drawn(id)) {
            return;
        }
        let tabs = self.tabs();
        let tasks = TabId::Core(Tab::Tasks);
        self.shown = tabs
            .iter()
            .find(|id| **id == tasks)
            .or(tabs.first())
            .copied();
        self.recent.retain(|id| Some(*id) != self.shown);
    }

    fn beside(&self, id: TabId) -> Option<TabId> {
        let tabs = self.tabs();
        let at = tabs.iter().position(|t| *t == id)?;
        tabs.get(at + 1)
            .or_else(|| tabs.get(at.checked_sub(1)?))
            .copied()
    }

    fn push(&mut self, item: Item) -> TabId {
        let n = self.next;
        self.next += 1;
        self.slots.push(Slot::Item(n, item));
        TabId::Item(n)
    }

    fn slot(&self, id: TabId) -> Option<usize> {
        self.slots.iter().position(|slot| slot.id() == id)
    }

    fn has_core(&self, tab: Tab) -> bool {
        self.slot(TabId::Core(tab)).is_some()
    }

    fn is_drawn(&self, id: TabId) -> bool {
        match id {
            TabId::Core(tab) => !self.closed.contains(&tab) && !self.absent.contains(&tab),
            TabId::Item(_) => self.slot(id).is_some(),
        }
    }
}

pub fn landing(widths: &[f32], gap: f32, left: f32) -> usize {
    let mut best = (0, left.abs());
    let mut edge = 0.;
    for (i, width) in widths.iter().enumerate() {
        edge += width + gap;
        let away = (left - edge).abs();
        if away < best.1 {
            best = (i + 1, away);
        }
    }
    best.0
}

#[cfg(test)]
mod tests;
