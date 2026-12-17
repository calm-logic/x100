use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use x100_client::Client;
use x100_client::file_links::FileLink;
use x100_client::found_files::{Asked, Lookups, Moved};
use x100_core::git::CommitId;
use x100_core::id::{FileId, ProjectId};
use x100_core::skill::SkillName;
use x100_proto::{COMMIT_NAMES, FileFrom, FindCommits, FindPaths, FoundPath, ListSkills};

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

pub enum Ask {
    File(ProjectId, bool, Asked),
    Commit(ProjectId, String),
    Shelf(ProjectId),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Commit {
    Asked,
    Unknown,
    Held(u32),
}

pub struct Found {
    targets: Vec<FileTarget>,
    ids: HashMap<FileTarget, u32>,
    lookups: HashMap<(ProjectId, bool), Lookups>,
    commits: Vec<CommitId>,
    skills: Vec<SkillName>,
    named: HashMap<(ProjectId, String), Commit>,
    shelves: HashMap<ProjectId, HashSet<String>>,
    ask: UnboundedSender<Ask>,
}

impl Found {
    pub fn new() -> (Self, UnboundedReceiver<Ask>) {
        let (ask, asks) = unbounded_channel();
        let found = Self {
            targets: Vec::new(),
            ids: HashMap::new(),
            lookups: HashMap::new(),
            commits: Vec::new(),
            skills: Vec::new(),
            named: HashMap::new(),
            shelves: HashMap::new(),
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
            let _ = self.ask.send(Ask::File(project, readable, asked));
        }
        Some(self.intern(FileTarget::Repo {
            project,
            found: found?,
            at: (link.line.map(At::Line)).or_else(|| link.heading.clone().map(At::Heading)),
            picked: false,
        }))
    }

    pub fn commit(&self, id: u32) -> Option<&CommitId> {
        self.commits.get(id as usize)
    }

    pub fn skill(&self, id: u32) -> Option<&SkillName> {
        self.skills.get(id as usize)
    }

    pub fn skill_named(&mut self, name: &str) -> u32 {
        let at = self.skills.iter().position(|s| s.0 == name);
        let at = at.unwrap_or_else(|| {
            self.skills.push(SkillName(name.to_owned()));
            self.skills.len() - 1
        });
        at as u32
    }

    pub fn shelf_holds(&mut self, project: ProjectId, name: &str) -> bool {
        if let Some(shelf) = self.shelves.get(&project) {
            return shelf.contains(name);
        }
        let _ = self.ask.send(Ask::Shelf(project));
        self.shelves.insert(project, HashSet::new());
        false
    }

    fn learn_shelf(&mut self, project: ProjectId, names: HashSet<String>) -> bool {
        let is_new = !names.is_empty();
        self.shelves.insert(project, names);
        is_new
    }

    pub fn commit_named(&mut self, project: ProjectId, name: &str) -> Option<u32> {
        let key = (project, name.to_owned());
        match self.named.get(&key) {
            Some(Commit::Held(id)) => Some(*id),
            Some(Commit::Asked | Commit::Unknown) => None,
            None => {
                let _ = self.ask.send(Ask::Commit(project, name.to_owned()));
                self.named.insert(key, Commit::Asked);
                None
            }
        }
    }

    fn learn_commits(
        &mut self,
        project: ProjectId,
        names: Vec<String>,
        found: Vec<Option<CommitId>>,
    ) -> bool {
        let mut found = found.into_iter();
        let mut changed = false;
        for name in names {
            let answer = match found.next().flatten() {
                Some(commit) => {
                    changed = true;
                    self.commits.push(commit);
                    Commit::Held(self.commits.len() as u32 - 1)
                }
                None => Commit::Unknown,
            };
            self.named.insert((project, name), answer);
        }
        changed
    }

    pub fn look_again(&mut self, moved: Moved) {
        self.named
            .retain(|(project, _), c| matches!(c, Commit::Held(_)) || !moved.reaches(*project));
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
        let mut commits: HashMap<ProjectId, Vec<String>> = HashMap::new();
        let mut shelves = Vec::new();
        for ask in batch {
            let (project, readable, (from, path)) = match ask {
                Ask::File(project, readable, asked) => (project, readable, asked),
                Ask::Commit(project, name) => {
                    commits.entry(project).or_default().push(name);
                    continue;
                }
                Ask::Shelf(project) => {
                    shelves.push(project);
                    continue;
                }
            };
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
        for (project, names) in commits {
            for chunk in names.chunks(COMMIT_NAMES) {
                let names = chunk.to_vec();
                let asked = FindCommits {
                    project,
                    names: names.clone(),
                };
                let found = match client.request(asked).await {
                    Ok(found) => found.found,
                    Err(e) => {
                        log::warn!("could not look for the commits a text names: {e}");
                        Vec::new()
                    }
                };
                if !learned(
                    project,
                    Box::new(move |f| f.learn_commits(project, names, found)),
                ) {
                    return;
                }
            }
        }
        for project in shelves {
            let asked = ListSkills {
                project: Some(project),
                scope: None,
            };
            let names = match client.request(asked).await {
                Ok(shelf) => shelf.skills.into_iter().map(|s| s.name.0).collect(),
                Err(e) => {
                    log::warn!("could not list the skills a text may name: {e}");
                    HashSet::new()
                }
            };
            if !learned(project, Box::new(move |f| f.learn_shelf(project, names))) {
                return;
            }
        }
    }
}
