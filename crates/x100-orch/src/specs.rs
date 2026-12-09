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
    Ok(Texts { branch, files })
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
    let Some(first) = read.first() else {
        return Err(format!(
            "`{link}`: there is no `{}` on {on}. Commit the file first, or link one that is there",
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
        "`{link}`: `{}` has no heading `#{}` on {on}. {}",
        link.path(),
        link.anchor(),
        spec::offered(&spec::headings(first), link.anchor())
    ))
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
    let dir = &settings.spec_dir;
    let paths = git.files_under(&head.0, dir).ok()?;
    let mut out = String::new();
    for path in paths.into_iter().filter(|p| spec::under(dir, p)) {
        let Some(text) = git.committed_text(&head.0, &path).ok().flatten() else {
            continue;
        };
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
    (!out.is_empty()).then_some(out)
}
