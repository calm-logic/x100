use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use gpui::{App, Context, Global, Task};
use x100_core::fold::{DaemonState, ProjectState, WaitingKind};
use x100_core::harness::Blocked;
use x100_core::id::{HarnessId, ProjectId};
use x100_core::thread::{ItemBody, Pos, ThreadAddress, ThreadItem};
use x100_proto::OpenNeeds;

use crate::session::{Session, SessionEvent};

const NEW_LEAD_ROWS: Pos = Pos(i64::MAX as u64);

struct Directory(PathBuf);

impl Global for Directory {}

pub fn remember(cx: &mut App, directory: PathBuf) {
    cx.set_global(Directory(directory));
}

#[derive(Default)]
pub(crate) struct Acknowledgements {
    directory: Option<PathBuf>,
    saved: HashMap<ProjectId, HashSet<Occurrence>>,
    open: HashMap<ProjectId, HashMap<Occurrence, HarnessId>>,
    watching: HashMap<ProjectId, Task<()>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Occurrence {
    card: u64,
    why: Blocked,
}

impl Occurrence {
    fn of(item: &str, kind: &WaitingKind) -> Option<(Self, HarnessId)> {
        let WaitingKind::Harness { harness, why } = *kind else {
            return None;
        };
        let card = item.strip_prefix("need:")?.parse().ok()?;
        Some((Self { card, why }, harness))
    }

    fn parse(marker: &str) -> Option<Self> {
        let (card, why) = marker.split_once('.')?;
        Some(Self {
            card: card.parse().ok()?,
            why: serde_json::from_value(why.into()).ok()?,
        })
    }

    fn marker(self) -> String {
        let why = serde_json::to_value(self.why).expect("a serialized block reason");
        format!(
            "{}.{}",
            self.card,
            why.as_str().expect("a block reason name")
        )
    }
}

fn entries(dir: &std::path::Path) -> impl Iterator<Item = std::fs::DirEntry> {
    std::fs::read_dir(dir).into_iter().flatten().flatten()
}

impl Acknowledgements {
    pub(crate) fn load(cx: &App) -> Self {
        let Some(Directory(dir)) = cx.try_global::<Directory>() else {
            return Self::default();
        };
        let saved = entries(dir)
            .filter_map(|entry| {
                let project = entry.file_name().to_str()?.parse().ok()?;
                let ids: HashSet<_> = entries(&entry.path())
                    .filter_map(|entry| Occurrence::parse(entry.file_name().to_str()?))
                    .collect();
                (!ids.is_empty()).then_some((project, ids))
            })
            .collect();
        Self {
            directory: Some(dir.clone()),
            saved,
            ..Self::default()
        }
    }

    pub(crate) fn contains(&self, project: ProjectId, item: &str, kind: &WaitingKind) -> bool {
        Occurrence::of(item, kind)
            .is_some_and(|(id, _)| self.saved.get(&project).is_some_and(|s| s.contains(&id)))
    }

    pub(crate) fn excludes(&self, project: ProjectId, kind: &WaitingKind) -> bool {
        let WaitingKind::Harness { harness, why } = *kind else {
            return false;
        };
        self.open
            .get(&project)
            .is_some_and(|open| open.iter().any(|(id, h)| *h == harness && id.why == why))
    }

    pub(crate) fn count_excluded(
        &self,
        project: ProjectId,
        p: &ProjectState,
        d: &DaemonState,
    ) -> usize {
        if self.open.get(&project).is_none_or(HashMap::is_empty) {
            return 0;
        }
        d.waiting([p])
            .iter()
            .filter(|w| self.excludes(project, &w.kind))
            .count()
    }
}

fn harness_card(row: &ThreadItem) -> Option<(Occurrence, HarnessId, bool)> {
    let ItemBody::Need { need } = &row.body else {
        return None;
    };
    let (id, harness) = Occurrence::of(&row.item_id, &need.waiting.kind)?;
    Some((id, harness, need.is_open()))
}

impl Session {
    pub(crate) fn acknowledge(
        &mut self,
        project: ProjectId,
        item: &str,
        kind: &WaitingKind,
        cx: &mut Context<Self>,
    ) -> std::io::Result<()> {
        let Some((id, harness)) = Occurrence::of(item, kind) else {
            return Err(std::io::Error::other("Invalid harness alert"));
        };
        if let Some(dir) = &self.acknowledgements.directory {
            let dir = dir.join(project.to_string());
            std::fs::create_dir_all(&dir)?;
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join(id.marker()))?;
        }
        self.acknowledgements
            .saved
            .entry(project)
            .or_default()
            .insert(id);
        self.acknowledgements
            .open
            .entry(project)
            .or_default()
            .insert(id, harness);
        self.attention_changed(project, Vec::new(), cx);
        self.watch_acknowledgements_in(project, cx);
        Ok(())
    }

    pub(crate) fn watch_acknowledgements(&mut self, cx: &mut Context<Self>) {
        self.acknowledgements.watching.clear();
        let projects: Vec<_> = self.client().with_state(|s| {
            self.acknowledgements
                .saved
                .keys()
                .copied()
                .filter(|p| s.projects.contains_key(p))
                .collect()
        });
        for project in projects {
            self.watch_acknowledgements_in(project, cx);
        }
    }

    fn watch_acknowledgements_in(&mut self, project: ProjectId, cx: &mut Context<Self>) {
        let client = self.client().clone();
        let task = cx.spawn(async move |this, cx| {
            let read = || client.request(OpenNeeds { project });
            let Ok(list) = read().await else {
                return;
            };
            if !matches!(
                this.update(cx, |s, cx| s.update_acknowledgements(
                    project,
                    &list.needs,
                    true,
                    cx
                )),
                Ok(true)
            ) {
                return;
            }
            let Ok(mut stream) = client
                .follow_thread(project, ThreadAddress::lead(), Some(NEW_LEAD_ROWS))
                .await
            else {
                return;
            };
            let Ok(list) = read().await else {
                return;
            };
            if !matches!(
                this.update(cx, |s, cx| s.update_acknowledgements(
                    project,
                    &list.needs,
                    true,
                    cx
                )),
                Ok(true)
            ) {
                return;
            }
            while let Some((_, row)) = stream.next().await {
                if !matches!(row.body, ItemBody::Need { .. }) {
                    continue;
                }
                if !matches!(
                    this.update(cx, |s, cx| {
                        s.update_acknowledgements(project, std::slice::from_ref(&row), false, cx)
                    }),
                    Ok(true)
                ) {
                    return;
                }
            }
        });
        self.acknowledgements.watching.insert(project, task);
    }

    fn update_acknowledgements(
        &mut self,
        project: ProjectId,
        rows: &[ThreadItem],
        snapshot: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let acknowledgements = &mut self.acknowledgements;
        let saved = acknowledgements.saved.entry(project).or_default();
        let previous = acknowledgements.open.entry(project).or_default();
        let mut open = if snapshot {
            HashMap::new()
        } else {
            previous.clone()
        };
        let mut changed_cards = Vec::new();
        for row in rows {
            let Some((id, harness, is_open)) = harness_card(row) else {
                continue;
            };
            if saved
                .iter()
                .any(|old| old.card == id.card && (*old != id || !is_open))
            {
                changed_cards.push(row.clone());
            }
            open.retain(|old, _| old.card != id.card);
            if is_open && saved.contains(&id) {
                open.insert(id, harness);
            }
            saved.retain(|old| {
                if old.card != id.card || *old == id {
                    return true;
                }
                if let Some(dir) = &acknowledgements.directory {
                    let marker = dir.join(project.to_string()).join(old.marker());
                    if let Err(error) = std::fs::remove_file(marker)
                        && error.kind() != std::io::ErrorKind::NotFound
                    {
                        log::warn!("could not remove an old acknowledgement: {error}");
                    }
                }
                false
            });
        }
        let watching = !open.is_empty();
        if *previous != open || !changed_cards.is_empty() {
            *previous = open;
            self.attention_changed(project, changed_cards, cx);
        }
        watching
    }

    fn attention_changed(
        &mut self,
        project: ProjectId,
        rows: Vec<ThreadItem>,
        cx: &mut Context<Self>,
    ) {
        cx.emit(SessionEvent::Attention(project, rows));
        if self.update_open() {
            cx.emit(SessionEvent::Open);
        }
    }
}
