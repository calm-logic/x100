use std::collections::BTreeMap;

use x100_core::id::{AgentId, TaskId};
use x100_core::project::Settings;
use x100_core::spec::{self, SpecLink, SpecList, SpecText};
use x100_core::task::TaskState;
use x100_store::Git;

use crate::Refused;
use crate::ctx::ProjectCtx;

pub(crate) const OFF: &str = "specs are off in this project: leave out `specs`";

#[derive(Debug, Default)]
pub(crate) struct Texts {
    pub branch: Option<String>,
    pub files: BTreeMap<String, [Option<String>; 2]>,
    pub on_record: Vec<SpecFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SpecFile {
    pub path: String,
    pub anchor: String,
}

impl SpecFile {
    pub(crate) fn of(path: &str, text: &str) -> Option<SpecFile> {
        let first = spec::headings(text).into_iter().next()?;
        Some(SpecFile {
            path: path.to_owned(),
            anchor: first.anchor,
        })
    }
}

pub(crate) fn caller_branch(git: &Git, agent: AgentId, task: Option<TaskId>) -> String {
    task.map(|task| crate::branches::task_branch(agent, task))
        .filter(|branch| git.resolve(branch).is_ok())
        .unwrap_or_else(|| crate::branches::branch(agent))
}

pub(crate) fn fetch(
    git: &Git,
    branch: Option<String>,
    links: &[SpecLink],
) -> Result<Texts, String> {
    let main = crate::branches::main_branch(git)?;
    let mut files = BTreeMap::new();
    for link in links {
        let path = link.path();
        if files.contains_key(path) {
            continue;
        }
        let on_branch = branch
            .as_deref()
            .and_then(|b| git.committed_text(b, path).ok().flatten());
        let on_main = git
            .committed_text(&main, path)
            .map_err(|e| format!("could not read {path} on {main}: {e}"))?;
        files.insert(path.to_owned(), [on_branch, on_main]);
    }
    Ok(Texts {
        branch,
        files,
        on_record: Vec::new(),
    })
}

fn spec_files(git: &Git, rev: &str, dir: &str) -> Result<Vec<(String, String)>, String> {
    let paths = git
        .files_under(rev, dir)
        .map_err(|e| format!("could not list {dir} on {rev}: {e}"))?;
    Ok(paths
        .into_iter()
        .filter(|p| spec::under(dir, p))
        .filter_map(|p| {
            let text = git.committed_text(rev, &p).ok().flatten()?;
            (!spec::headings(&text).is_empty()).then_some((p, text))
        })
        .collect())
}

pub(crate) fn on_record(git: &Git, branch: &str, dir: &str) -> Result<Vec<SpecFile>, String> {
    let main = crate::branches::main_branch(git)?;
    let mut files = spec_files(git, &main, dir)?;
    if git.resolve(branch).is_ok() {
        files.extend(spec_files(git, branch, dir)?);
    }
    let mut found: BTreeMap<String, SpecFile> = BTreeMap::new();
    for (path, text) in files {
        if let Some(file) = SpecFile::of(&path, &text) {
            found.entry(path).or_insert(file);
        }
    }
    Ok(found.into_values().collect())
}

pub(crate) fn check(
    settings: &Settings,
    texts: Option<&Result<Texts, String>>,
    links: &[SpecLink],
) -> Result<(), String> {
    if !settings.specs {
        return Err(OFF.into());
    }
    if links.is_empty() {
        return Ok(());
    }
    let texts = match texts {
        Some(Ok(texts)) => texts,
        Some(Err(why)) => return Err(why.clone()),
        None => return Err("the daemon did not read the repository for this call".into()),
    };
    links
        .iter()
        .try_for_each(|link| found(settings, texts, link))
}

fn found(settings: &Settings, texts: &Texts, link: &SpecLink) -> Result<(), String> {
    let dir = &settings.spec_dir;
    if !spec::under(dir, link.path()) {
        return Err(format!(
            "`{link}` is not a spec: the project's specs are the Markdown files under `{dir}/`"
        ));
    }
    let read: Vec<&str> = texts
        .files
        .get(link.path())
        .into_iter()
        .flatten()
        .flatten()
        .map(String::as_str)
        .collect();
    let on = match &texts.branch {
        Some(branch) => format!("your branch {branch} or main"),
        None => "main".into(),
    };
    let add = adding(texts, link);
    let Some(first) = read.first() else {
        return Err(format!(
            "`{link}`: there is no `{}` on {on}. {add}",
            link.path()
        ));
    };
    if read
        .iter()
        .any(|text| spec::find(&spec::headings(text), link.anchor()).is_some())
    {
        return Ok(());
    }
    Err(format!(
        "`{link}`: `{}` has no heading `#{}` on {on}. {} {add}",
        link.path(),
        link.anchor(),
        spec::offered(&spec::headings(first), link.anchor())
    ))
}

fn adding(texts: &Texts, link: &SpecLink) -> String {
    match texts.branch {
        Some(_) => format!(
            "To add it, write the heading in `{}` in your checkout, commit it on your branch, \
             and raise the task again; the spec lands on main with the task's merge. Or link \
             a heading that is there.",
            link.path()
        ),
        None => "Commit it on main first, or link a heading that is there.".into(),
    }
}

pub(crate) fn list(ctx: &ProjectCtx) -> Result<SpecList, Refused> {
    let (git, dir, links) = ctx.store.log.with_state(|s| {
        let project = s.project().ok_or(Refused::NotFound("no project".into()))?;
        if !project.settings.specs {
            return Err(Refused::WrongState(OFF.into()));
        }
        let links: Vec<_> = s
            .tasks()
            .filter(|t| !matches!(t.state, TaskState::Cancelled(..)))
            .flat_map(|t| t.task.specs.iter().map(|l| (t.task.id, l.clone())))
            .collect();
        Ok((
            crate::ctx::git_of(s),
            project.settings.spec_dir.clone(),
            links,
        ))
    })?;
    let Some(git) = git else {
        return Ok(spec::listed(
            &dir,
            None,
            [],
            links.iter().map(|(t, l)| (*t, l)),
        ));
    };
    let Ok(head) = crate::branches::main_head(&git) else {
        return Ok(spec::listed(
            &dir,
            None,
            [],
            links.iter().map(|(t, l)| (*t, l)),
        ));
    };
    let paths = git
        .files_under(&head.0, &dir)
        .map_err(|e| Refused::Rejected(format!("could not list {dir}: {e}")))?;
    let files: Vec<(String, String)> = paths
        .into_iter()
        .filter(|p| spec::under(&dir, p))
        .filter_map(|p| {
            let text = git.committed_text(&head.0, &p).ok().flatten()?;
            Some((p, text))
        })
        .collect();
    Ok(spec::listed(
        &dir,
        Some(head),
        files,
        links.iter().map(|(t, l)| (*t, l)),
    ))
}

pub(crate) fn read(ctx: &ProjectCtx, path: &str) -> Result<SpecText, Refused> {
    let (git, dir) = ctx.store.log.with_state(|s| {
        let project = s.project().ok_or(Refused::NotFound("no project".into()))?;
        if !project.settings.specs {
            return Err(Refused::WrongState(OFF.into()));
        }
        Ok((crate::ctx::git_of(s), project.settings.spec_dir.clone()))
    })?;
    if !spec::under(&dir, path) {
        return Err(Refused::NotFound(format!(
            "{path} is not a spec: the project's specs are the Markdown files under {dir}/"
        )));
    }
    let git = git.ok_or(Refused::NotFound(
        "the project has no repository yet".into(),
    ))?;
    let commit = crate::branches::main_head(&git).map_err(Refused::NotFound)?;
    let text = git
        .committed_text(&commit.0, path)
        .map_err(|e| Refused::Rejected(format!("could not read {path}: {e}")))?
        .ok_or_else(|| Refused::NotFound(format!("main has no {path}")))?;
    Ok(SpecText {
        path: path.to_owned(),
        commit,
        text,
    })
}

pub(crate) fn summary(git: &Git, settings: &Settings, budget: usize) -> Option<String> {
    if !settings.specs {
        return None;
    }
    let head = crate::branches::main_head(git).ok()?;
    let files = spec_files(git, &head.0, &settings.spec_dir).ok()?;
    let mut out = String::new();
    for (path, text) in files {
        let top: Vec<String> = spec::headings(&text)
            .into_iter()
            .filter(|h| h.level <= 2)
            .map(|h| format!("  - {} (`{path}#{}`)\n", h.text, h.anchor))
            .collect();
        let entry = format!("- {path}\n{}", top.concat());
        if out.len() + entry.len() > budget {
            out.push_str("- (more files are in the folder)\n");
            break;
        }
        out.push_str(&entry);
    }
    Some(out)
}
