use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use gpui::{App, Context, Global};
use x100_core::event::Seq;
use x100_core::fold::WaitingKind;
use x100_core::id::ProjectId;

use crate::session::{Session, SessionEvent};

struct Directory(PathBuf);

impl Global for Directory {}

pub fn remember(cx: &mut App, directory: PathBuf) {
    cx.set_global(Directory(directory));
}

#[derive(Default)]
pub(crate) struct Acknowledgements {
    directory: Option<PathBuf>,
    saved: HashMap<ProjectId, HashSet<Seq>>,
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
                    .filter_map(|entry| Some(Seq(entry.file_name().to_str()?.parse().ok()?)))
                    .collect();
                (!ids.is_empty()).then_some((project, ids))
            })
            .collect();
        Self {
            directory: Some(dir.clone()),
            saved,
        }
    }

    pub(crate) fn needs_attention(&self, project: ProjectId, kind: &WaitingKind) -> bool {
        kind.harness_occurrence()
            .is_none_or(|id| self.saved.get(&project).is_none_or(|s| !s.contains(&id)))
    }
}

impl Session {
    pub(crate) fn acknowledge(
        &mut self,
        project: ProjectId,
        kind: &WaitingKind,
        cx: &mut Context<Self>,
    ) -> std::io::Result<()> {
        let Some(occurrence) = kind.harness_occurrence() else {
            return Err(std::io::Error::other("Invalid harness alert"));
        };
        let current = self.project(project, |p, d| {
            d.waiting([p])
                .iter()
                .any(|w| w.kind.harness_occurrence() == Some(occurrence))
        });
        if current != Some(true) || !self.acknowledgements.needs_attention(project, kind) {
            return Ok(());
        }
        if let Some(dir) = &self.acknowledgements.directory {
            let dir = dir.join(project.to_string());
            std::fs::create_dir_all(&dir)?;
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join(occurrence.0.to_string()))?;
        }
        self.acknowledgements
            .saved
            .entry(project)
            .or_default()
            .insert(occurrence);
        self.update_open();
        cx.emit(SessionEvent::Open);
        Ok(())
    }
}
