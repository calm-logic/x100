use std::collections::HashMap;

use gpui::Rgba;
use serde::{Deserialize, Serialize};
use x100_client::roadmap::{self, Status};
use x100_client::{team_view, words};
use x100_core::capacity::ByteCount;
use x100_core::event::Seq;
use x100_core::fold::{ProjectState, RunPhase};
use x100_core::id::{FileId, ProjectId, TaskId};
use x100_core::skill::SkillName;
use x100_core::thread::ThreadKey;

use crate::found::FileTarget;
use crate::git::{self, GitPlace};
use crate::{theme, web};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Item {
    Task(TaskId),
    Review(TaskId),
    Run(ThreadKey),
    File(FileTarget),
    Discussion(FileId),
    Page(String),
    Git(GitPlace),
    Skill(SkillName),
    Event(Seq),
}

impl Item {
    pub fn is_same(&self, other: &Item) -> bool {
        match (self, other) {
            (Item::File(a), Item::File(b)) => a.is_same_file(b),
            (Item::Page(a), Item::Page(b)) => web::is_same_page(a, b),
            (Item::Git(_), Item::Git(_)) => true,
            _ => self == other,
        }
    }

    pub fn is_gone(&self, project: ProjectId, p: &ProjectState) -> bool {
        match self {
            Item::Task(task) => p.task(*task).is_none(),
            Item::Review(task) => p.task_merge(*task).is_none(),
            Item::Run(key) => p.run(key.run).is_none_or(|r| r.run.agent != key.agent),
            Item::File(FileTarget::Upload { file, .. }) | Item::Discussion(file) => {
                p.file(*file).is_none()
            }
            Item::File(file) => file.project() != project,
            Item::Page(_) | Item::Git(_) | Item::Skill(_) => false,
            Item::Event(seq) => p.seq().is_none_or(|last| *seq > last),
        }
    }

    fn path(&self) -> Option<&str> {
        match self {
            Item::File(FileTarget::Repo { found, .. }) => Some(&found.path),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Title {
    pub text: String,
    pub tip: String,
    pub dot: Option<Rgba>,
}

impl Title {
    pub(super) fn of(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            tip: text.clone(),
            text,
            dot: None,
        }
    }
}

pub fn titles(items: &[&Item], p: &ProjectState, cap: ByteCount) -> Vec<Title> {
    let numbers = roadmap::task_numbers(p);
    let paths: Vec<&str> = items.iter().filter_map(|i| i.path()).collect();
    let names = short_names(&paths);
    let runs = if items.iter().any(|i| matches!(i, Item::Run(_))) {
        p.run_rows()
            .into_iter()
            .map(|row| (row.run.id, row))
            .collect()
    } else {
        HashMap::new()
    };
    items
        .iter()
        .map(|item| title(item, p, cap, &numbers, &names, &runs))
        .collect()
}

fn title(
    item: &Item,
    p: &ProjectState,
    cap: ByteCount,
    numbers: &HashMap<TaskId, usize>,
    names: &HashMap<&str, String>,
    runs: &HashMap<x100_core::id::RunId, x100_core::fold::RunRow>,
) -> Title {
    const GONE: &str = "Gone";
    let code = |task: &TaskId| numbers.get(task).map(|n| roadmap::task_code(*n));
    match item {
        Item::Task(task) => {
            let (Some(code), Some(t)) = (code(task), p.task(*task)) else {
                return Title::of(GONE);
            };
            let status = Status::of(p, t);
            let text = format!("{code} {}", t.task.title);
            Title {
                tip: format!("{text}, {}", status.label()),
                dot: Some(crate::tasks::status_colour(status)),
                text,
            }
        }
        Item::Review(task) => {
            let Some(code) = code(task) else {
                return Title::of(GONE);
            };
            let what = p.task(*task).map_or("", |t| t.task.title.as_str());
            Title {
                tip: format!("Review {code} {what}"),
                ..Title::of(format!("Review {code}"))
            }
        }
        Item::Run(key) => {
            let Some(row) = runs.get(&key.run) else {
                return Title::of(GONE);
            };
            let label = team_view::label(p, &row.run, &row.title);
            if key.is_child() {
                return Title::of(format!("Subagent of {label}"));
            }
            let output = p.agent(key.agent).and_then(|a| a.build_output.as_ref());
            let parts = [
                Some(label.clone()),
                Some(team_view::phase_word(row.phase).to_owned()),
                words::builds(output, cap),
            ];
            Title {
                tip: parts.into_iter().flatten().collect::<Vec<_>>().join(", "),
                dot: Some(phase_colour(row.phase)),
                ..Title::of(label)
            }
        }
        Item::File(FileTarget::Upload { file, .. }) => {
            Title::of(upload_name(*file, p).unwrap_or_else(|| GONE.into()))
        }
        Item::Discussion(file) => {
            Title::of(upload_name(*file, p).map_or(GONE.into(), |name| format!("About {name}")))
        }
        Item::File(FileTarget::Repo { found, .. }) => named(&found.path, names),
        Item::Page(address) => Title {
            tip: address.clone(),
            ..Title::of(web::short_address(address))
        },
        Item::Skill(name) => Title {
            tip: format!("The skill {}", name.0),
            ..Title::of(name.0.clone())
        },
        Item::Event(seq) => Title {
            tip: format!("Event #{}", seq.0),
            ..Title::of(format!("#{}", seq.0))
        },
        Item::Git(GitPlace::History) => Title::of("Git history"),
        Item::Git(GitPlace::Commit(commit)) => Title {
            tip: format!("Commit {}", commit.0),
            ..Title::of(format!("Commit {}", git::short(commit)))
        },
    }
}

fn upload_name(file: FileId, p: &ProjectState) -> Option<String> {
    let name = &p.file(file)?.file.name;
    let mut same = p.files().filter(|f| f.file.name == *name);
    let at = same.position(|f| f.file.id == file)?;
    Some(match at {
        0 => name.clone(),
        _ => format!("{name} ({})", at + 1),
    })
}

fn named(path: &str, names: &HashMap<&str, String>) -> Title {
    Title {
        tip: path.to_owned(),
        ..Title::of(names.get(path).map_or(path, String::as_str))
    }
}

pub(crate) fn phase_colour(phase: RunPhase) -> Rgba {
    match phase {
        RunPhase::Working => theme::live(),
        RunPhase::Failed => theme::ask(),
        RunPhase::Waiting | RunPhase::Opened | RunPhase::Warm | RunPhase::Ended => theme::dim(),
    }
}

fn short_names<'a>(paths: &[&'a str]) -> HashMap<&'a str, String> {
    paths
        .iter()
        .map(|path| {
            let parts: Vec<&str> = path.split('/').collect();
            let tail = |n: usize| parts[parts.len() - n..].join("/");
            let is_shared = |name: &str| {
                paths.iter().any(|other| {
                    other != path && (*other == name || other.ends_with(&format!("/{name}")))
                })
            };
            let enough = (1..parts.len()).find(|n| !is_shared(&tail(*n)));
            (*path, tail(enough.unwrap_or(parts.len())))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_files_of_one_name_show_enough_path_to_tell_them_apart() {
        let names = short_names(&[
            "src/a/mod.rs",
            "src/b/mod.rs",
            "docs/a/mod.rs",
            "README.md",
            "docs/README.md",
            "src/main.rs",
        ]);
        for (path, name) in [
            ("src/a/mod.rs", "src/a/mod.rs"),
            ("src/b/mod.rs", "b/mod.rs"),
            ("docs/a/mod.rs", "docs/a/mod.rs"),
            ("README.md", "README.md"),
            ("docs/README.md", "docs/README.md"),
            ("src/main.rs", "main.rs"),
        ] {
            assert_eq!(names[path], name);
        }
    }

    #[test]
    fn a_task_and_a_run_are_titled_as_they_are_now() {
        let f = x100_core::testing::fernleaf();
        let p = ProjectState::fold(&f.log).expect("folds");
        let run = p.latest_run(f.tech).unwrap().run.id;
        let items = [Item::Task(f.site), Item::Run(ThreadKey::run(f.tech, run))];
        let titles = titles(&items.iter().collect::<Vec<_>>(), &p, ByteCount::gib(30));
        let code = roadmap::task_code(roadmap::task_numbers(&p)[&f.site]);
        let task = &p.task(f.site).unwrap().task.title;
        assert_eq!(titles[0].text, format!("{code} {task}"));
        assert_eq!(
            Some(&titles[1].text),
            team_view::run_label(&p, run).as_ref()
        );
        assert!(titles.iter().all(|t| t.dot.is_some()));
        assert!(
            items
                .iter()
                .all(|i| !i.is_gone(ProjectId::from_u128(1), &p))
        );
        let unknown = Item::Task(TaskId::from_u128(7));
        assert!(unknown.is_gone(ProjectId::from_u128(1), &p));
    }
}
