use std::collections::{HashMap, HashSet};

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use x100_client::Client;
use x100_client::file_links::FileLink;
use x100_core::id::{FileId, ProjectId};
use x100_proto::{FileFrom, FindPaths, FoundPath};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FileTarget {
    Repo {
        project: ProjectId,
        found: FoundPath,
        line: Option<u32>,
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

    pub fn line(&self) -> Option<u32> {
        match self {
            FileTarget::Repo { line, .. } => *line,
            FileTarget::Upload { .. } => None,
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

type Asked = (ProjectId, FileFrom, String);

pub struct Found {
    targets: Vec<FileTarget>,
    ids: HashMap<FileTarget, u32>,
    known: HashMap<Asked, Option<FoundPath>>,
    asked: HashSet<Asked>,
    ask: UnboundedSender<Asked>,
}

impl Found {
    pub fn new() -> (Self, UnboundedReceiver<Asked>) {
        let (ask, asks) = unbounded_channel();
        let found = Self {
            targets: Vec::new(),
            ids: HashMap::new(),
            known: HashMap::new(),
            asked: HashSet::new(),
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

    pub fn link(&mut self, project: ProjectId, from: FileFrom, link: &FileLink) -> Option<u32> {
        let asked = (project, from, link.path.clone());
        match self.known.get(&asked) {
            Some(Some(found)) => {
                let target = FileTarget::Repo {
                    project,
                    found: found.clone(),
                    line: link.line,
                };
                Some(self.intern(target))
            }
            Some(None) => None,
            None => {
                if self.asked.insert(asked.clone()) {
                    let _ = self.ask.send(asked);
                }
                None
            }
        }
    }

    pub fn forget_missing(&mut self, project: ProjectId) {
        self.known
            .retain(|(of, ..), found| *of != project || found.is_some());
    }

    fn learn(&mut self, asked: Vec<Asked>, found: Option<Vec<Option<FoundPath>>>) -> bool {
        let Some(found) = found else {
            for asked in &asked {
                self.asked.remove(asked);
            }
            return false;
        };
        let any = found.iter().any(Option::is_some);
        for (asked, found) in asked.into_iter().zip(found) {
            self.asked.remove(&asked);
            self.known.insert(asked, found);
        }
        any
    }
}

const BATCH: usize = 200;

pub async fn answer(
    client: Client,
    mut asks: UnboundedReceiver<Asked>,
    mut learned: impl FnMut(Box<dyn FnOnce(&mut Found) -> bool>) -> bool,
) {
    while let Some(first) = asks.recv().await {
        let mut batch = vec![first];
        while batch.len() < BATCH * 4
            && let Ok(more) = asks.try_recv()
        {
            batch.push(more);
        }
        let mut groups: HashMap<(ProjectId, FileFrom), Vec<Asked>> = HashMap::new();
        for asked in batch {
            groups.entry((asked.0, asked.1)).or_default().push(asked);
        }
        for ((project, from), asked) in groups {
            for chunk in asked.chunks(BATCH) {
                let paths = chunk.iter().map(|a| a.2.clone()).collect();
                let found = match client
                    .request(FindPaths {
                        project,
                        from,
                        paths,
                    })
                    .await
                {
                    Ok(found) => Some(found.found),
                    Err(e) => {
                        log::warn!("could not look for the files a text names: {e}");
                        None
                    }
                };
                let chunk = chunk.to_vec();
                if !learned(Box::new(move |f| f.learn(chunk, found))) {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_that_was_not_there_is_looked_for_again_once_its_misses_are_forgotten() {
        let (mut found, mut asks) = Found::new();
        let (project, other) = (
            "prj_01JC6Q4ZB0Q1V7XK4N5W1D8M3E".parse().unwrap(),
            "prj_01JC6Q4ZB0Q1V7XK4N5W1D8M3F".parse().unwrap(),
        );
        let from = FileFrom::Main;
        let link = FileLink {
            path: "specs/game.md".into(),
            line: Some(1),
            col: None,
        };
        for p in [project, other] {
            assert_eq!(found.link(p, from, &link), None);
            assert!(!found.learn(vec![asks.try_recv().unwrap()], Some(vec![None])));
            assert_eq!(found.link(p, from, &link), None);
            assert!(asks.try_recv().is_err(), "a miss is not asked about again");
        }

        found.forget_missing(project);
        assert_eq!(found.link(other, from, &link), None);
        assert!(asks.try_recv().is_err(), "another project keeps its misses");
        assert_eq!(found.link(project, from, &link), None);
        let there = FoundPath {
            path: link.path.clone(),
            from,
        };
        assert!(found.learn(vec![asks.try_recv().unwrap()], Some(vec![Some(there)])));
        let id = found.link(project, from, &link).expect("it is there now");
        assert_eq!(found.target(id).unwrap().line(), Some(1));

        found.forget_missing(project);
        assert_eq!(found.link(project, from, &link), Some(id));
        assert!(asks.try_recv().is_err(), "what was found stays known");
    }
}
