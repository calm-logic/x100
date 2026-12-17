use std::collections::HashMap;
use std::path::PathBuf;

use gpui::{App, Context, Global};
use x100_core::id::ProjectId;
use x100_proto::{FileFrom, FindPaths};

use super::strip::{Saved, Strip};
use super::{Item, MainPanel};
use crate::found::FileTarget;

pub struct TabsFolder(PathBuf);

impl Global for TabsFolder {}

impl TabsFolder {
    pub fn here() -> Option<Self> {
        dirs::config_local_dir().map(|d| Self(d.join("x100").join("tabs")))
    }

    pub fn at(folder: PathBuf) -> Self {
        Self(folder)
    }

    fn file(&self, project: ProjectId) -> PathBuf {
        self.0.join(format!("{project}.json"))
    }
}

pub fn read(project: ProjectId, cx: &App) -> Option<Saved> {
    let file = cx.try_global::<TabsFolder>()?.file(project);
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

pub fn write(project: ProjectId, strip: &Strip, last: &mut Option<Saved>, cx: &App) {
    let Some(folder) = cx.try_global::<TabsFolder>() else {
        return;
    };
    let now = strip.saved();
    if last.as_ref() == Some(&now) {
        return;
    }
    if let Err(e) = put(folder, project, &now) {
        log::warn!("could not remember the open tabs: {e}");
    }
    *last = Some(now);
}

fn put(folder: &TabsFolder, project: ProjectId, saved: &Saved) -> std::io::Result<()> {
    std::fs::create_dir_all(&folder.0)?;
    let file = folder.file(project);
    let part = file.with_extension("part");
    std::fs::write(&part, serde_json::to_vec(saved)?)?;
    std::fs::rename(part, file)
}

impl MainPanel {
    pub(super) fn check_restored(&mut self, cx: &mut Context<Self>) {
        self.find_absent(cx);
        if !self.unchecked {
            return;
        }
        let project = self.project;
        let gone = self.state(cx, |p| {
            self.strip
                .items()
                .filter(|(_, item)| item.is_gone(project, p))
                .map(|(_, item)| item.clone())
                .collect::<Vec<_>>()
        });
        let Some(gone) = gone else { return };
        self.unchecked = false;
        self.strip.drop_items(|item| gone.contains(item));
        self.check_children(cx);
        self.check_files(cx);
        self.settle(cx);
    }

    fn check_children(&self, cx: &mut Context<Self>) {
        let project = self.project;
        let mut children = HashMap::new();
        for (id, item) in self.strip.items() {
            if let Item::Run(key) = item
                && key.is_child()
            {
                children
                    .entry(key.agent)
                    .or_insert_with(Vec::new)
                    .push((id, key.clone()));
            }
        }
        for (agent, saved) in children {
            let client = self.session.read(cx).client().clone();
            cx.spawn(async move |this, cx| {
                let Ok(list) = client
                    .request(x100_proto::ListThreads {
                        project,
                        agent: Some(agent),
                        task: None,
                    })
                    .await
                else {
                    return;
                };
                let _ = this.update(cx, |this, cx| {
                    for (id, key) in saved {
                        if this.strip.item(id) != Some(&Item::Run(key.clone())) {
                            continue;
                        }
                        if list.threads.iter().any(|info| info.key == key) {
                            this.view(id, cx);
                        } else {
                            this.close(id, cx);
                        }
                    }
                });
            })
            .detach();
        }
    }

    fn check_files(&self, cx: &mut Context<Self>) {
        let mut by_place: HashMap<FileFrom, Vec<String>> = HashMap::new();
        for (_, item) in self.strip.items() {
            if let Item::File(FileTarget::Repo { found, .. }) = item {
                by_place
                    .entry(found.from)
                    .or_default()
                    .push(found.path.clone());
            }
        }
        let project = self.project;
        for (from, paths) in by_place {
            let client = self.session.read(cx).client().clone();
            let asked = paths.clone();
            cx.spawn(async move |this, cx| {
                let found = client
                    .request(FindPaths {
                        readable: false,
                        project,
                        from,
                        paths,
                    })
                    .await;
                let Ok(found) = found else { return };
                let gone: Vec<String> = asked
                    .into_iter()
                    .zip(found.found)
                    .filter_map(|(path, found)| {
                        let readable = found.is_some_and(|found| {
                            found.from == from || found.from == FileFrom::Main
                        });
                        (!readable).then_some(path)
                    })
                    .collect();
                let _ = this.update(cx, |this, cx| {
                    this.strip.drop_items(|item| {
                        matches!(item, Item::File(FileTarget::Repo { found, .. })
                            if found.from == from && gone.contains(&found.path))
                    });
                    this.settle(cx);
                });
            })
            .detach();
        }
    }
}
