use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use x100_client::Client;
use x100_client::file_links::FileLink;
use x100_client::found_files::{Asked, Lookups, Moved};
use x100_core::id::{FileId, ProjectId};
use x100_proto::{FileFrom, FindPaths, FoundPath};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum At {
    Line(u32),
    Heading(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileTarget {
    Repo {
        project: ProjectId,
        found: FoundPath,
        at: Option<At>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        picked: bool,
    },
    Upload {
        project: ProjectId,
        file: FileId,
    },
}

impl FileTarget {
    pub fn project(&self) -> ProjectId {
        match self {
            FileTarget::Repo { project, .. } | FileTarget::Upload { project, .. } => *project,
        }
    }

    pub fn is_same_file(&self, other: &FileTarget) -> bool {
        match (self, other) {
            (
                FileTarget::Repo { project, found, .. },
                FileTarget::Repo {
                    project: of,
                    found: other,
                    ..
                },
            ) => {
                project == of
                    && found.path == other.path
                    && (found.from == other.from
                        || (!matches!(found.from, FileFrom::Run { .. })
                            && !matches!(other.from, FileFrom::Run { .. })))
            }
            _ => self == other,
        }
    }

    pub fn whole(self) -> Self {
        match self {
            FileTarget::Repo {
                project,
                found,
                picked,
                ..
            } => FileTarget::Repo {
                project,
                found,
                at: None,
                picked,
            },
            upload => upload,
        }
    }

    pub fn main(project: ProjectId, path: String, heading: Option<String>) -> Self {
        FileTarget::Repo {
            project,
            found: FoundPath {
                path,
                from: FileFrom::Main,
            },
            at: heading.map(At::Heading),
            picked: false,
        }
    }

    pub fn at(&self) -> Option<&At> {
        match self {
            FileTarget::Repo { at, .. } => at.as_ref(),
            FileTarget::Upload { .. } => None,
        }
    }

    pub fn line(&self) -> Option<u32> {
        match self.at()? {
            At::Line(line) => Some(*line),
            At::Heading(_) => None,
        }
    }

    pub fn display_name(
        &self,
        session: &gpui::Entity<crate::session::Session>,
        cx: &gpui::App,
    ) -> String {
        match self {
            FileTarget::Repo { found, .. } => found.path.clone(),
            FileTarget::Upload { project, file } => session
                .read(cx)
                .project(*project, |p, _| p.file(*file).map(|f| f.file.name.clone()))
                .flatten()
                .unwrap_or_else(|| "file".into()),
        }
    }

    pub fn is_media(
        &self,
        session: &gpui::Entity<crate::session::Session>,
        cx: &gpui::App,
    ) -> bool {
        match self {
            FileTarget::Repo { found, .. } => x100_core::repo_file::named_media(&found.path),
            FileTarget::Upload { project, file } => session
                .read(cx)
                .project(*project, |p, _| {
                    p.file(*file).map(|f| {
                        let m = f.file.media_type.as_str();
                        m.starts_with("image/")
                            || m.starts_with("video/")
                            || m == "application/pdf"
                            || x100_core::repo_file::named_media(&f.file.name)
                    })
                })
                .flatten()
                .unwrap_or(false),
        }
    }
}

type Ask = (ProjectId, bool, Asked);

pub struct Found {
    targets: Vec<FileTarget>,
    ids: HashMap<FileTarget, u32>,
    lookups: HashMap<(ProjectId, bool), Lookups>,
    ask: UnboundedSender<Ask>,
}

impl Found {
    pub fn new() -> (Self, UnboundedReceiver<Ask>) {
        let (ask, asks) = unbounded_channel();
        let found = Self {
            targets: Vec::new(),
            ids: HashMap::new(),
            lookups: HashMap::new(),
            ask,
        };
        (found, asks)
    }

    pub fn intern(&mut self, target: FileTarget) -> u32 {
        if let Some(id) = self.ids.get(&target) {
            return *id;
        }
        let id = self.targets.len() as u32;
        self.targets.push(target.clone());
        self.ids.insert(target, id);
        id
    }

    pub fn target(&self, id: u32) -> Option<&FileTarget> {
        self.targets.get(id as usize)
    }

    pub fn link(
        &mut self,
        project: ProjectId,
        from: FileFrom,
        link: &FileLink,
        readable: bool,
    ) -> Option<u32> {
        let asked = (from, link.path.clone());
        let lookups = self.lookups.entry((project, readable)).or_default();
        let found = lookups.found(&asked).cloned();
        if lookups.wants(&asked) {
            lookups.sent(asked.clone());
            let _ = self.ask.send((project, readable, asked));
        }
        Some(self.intern(FileTarget::Repo {
            project,
            found: found?,
            at: (link.line.map(At::Line)).or_else(|| link.heading.clone().map(At::Heading)),
            picked: false,
        }))
    }

    pub fn look_again(&mut self, moved: Moved) {
        for ((project, _), lookups) in &mut self.lookups {
            if moved.reaches(*project) {
                lookups.files_may_have_moved();
            }
        }
    }

    fn learn(
        &mut self,
        project: ProjectId,
        readable: bool,
        from: FileFrom,
        paths: Vec<String>,
        found: Option<Vec<Option<FoundPath>>>,
    ) -> bool {
        self.lookups
            .entry((project, readable))
            .or_default()
            .learn(from, paths, found)
    }
}

const BATCH: usize = 200;

pub async fn answer(
    client: Client,
    mut asks: UnboundedReceiver<Ask>,
    mut learned: impl FnMut(ProjectId, Box<dyn FnOnce(&mut Found) -> bool>) -> bool,
) {
    while let Some(first) = asks.recv().await {
        let mut batch = vec![first];
        while batch.len() < BATCH * 4
            && let Ok(more) = asks.try_recv()
        {
            batch.push(more);
        }
        let mut groups: HashMap<(ProjectId, bool, FileFrom), Vec<String>> = HashMap::new();
        for (project, readable, (from, path)) in batch {
            groups
                .entry((project, readable, from))
                .or_default()
                .push(path);
        }
        for ((project, readable, from), paths) in groups {
            for chunk in paths.chunks(BATCH) {
                let paths = chunk.to_vec();
                let found = match client
                    .request(FindPaths {
                        project,
                        from,
                        paths: paths.clone(),
                        readable,
                    })
                    .await
                {
                    Ok(found) => Some(found.found),
                    Err(e) => {
                        log::warn!("could not look for the files a text names: {e}");
                        None
                    }
                };
                if !learned(
                    project,
                    Box::new(move |f| f.learn(project, readable, from, paths, found)),
                ) {
                    return;
                }
            }
        }
    }
}
