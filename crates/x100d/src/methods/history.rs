use x100_core::git::{CommitId, HISTORY_PAGE};
use x100_core::id::ProjectId;
use x100_core::review::PAGE_LINES;
use x100_proto::{
    COMMIT_NAMES, ChangeTotal, CommitDiff, ErrorCode, FileFrom, FindCommits, FoundCommits, History,
    ReadCommit, ReadHistory, RpcError,
};
use x100_store::Git;
use x100_store::git::CredentialFiles;

use super::paths::{main_head, not_found, place};
use super::{blocking, project, store_error};
use crate::hub::Hub;

pub async fn read(hub: &Hub, p: ReadHistory) -> Result<History, RpcError> {
    let git = repository(hub, p.project)?;
    blocking(move || history(&git, p)).await
}

pub async fn commit(hub: &Hub, p: ReadCommit) -> Result<CommitDiff, RpcError> {
    let places = repositories(hub, p.project)?;
    blocking(move || commit_diff(&places, p)).await
}

pub async fn find(hub: &Hub, p: FindCommits) -> Result<FoundCommits, RpcError> {
    if p.names.len() > COMMIT_NAMES {
        return Err(RpcError::new(
            ErrorCode::Rejected,
            format!("at most {COMMIT_NAMES} commits are looked for at once"),
        ));
    }
    let places = repositories(hub, p.project)?;
    blocking(move || {
        let mut found = vec![None; p.names.len()];
        for git in &places {
            let held = git.held_commits(&p.names).map_err(|e| store_error(&e))?;
            for (known, held) in found.iter_mut().zip(held) {
                *known = known.take().or(held);
            }
        }
        Ok(FoundCommits { found })
    })
    .await
}

fn repository(hub: &Hub, id: ProjectId) -> Result<Git, RpcError> {
    let store = project(hub, id)?;
    let main = store.log.with_state(|s| place(s, FileFrom::Main))?;
    Ok(main.git)
}

fn repositories(hub: &Hub, id: ProjectId) -> Result<Vec<Git>, RpcError> {
    let store = project(hub, id)?;
    let skills = [
        x100_skills::project_skills_dir(&store.dir),
        x100_skills::library_dir(&hub.config.data_dir),
    ];
    let held = skills.into_iter().filter(|dir| dir.join(".git").exists());
    let own = repository(hub, id)?;
    Ok(std::iter::once(own).chain(held.map(Git::new)).collect())
}

fn holding<'a>(places: &'a [Git], commit: &CommitId) -> Result<Option<&'a Git>, RpcError> {
    let name = [commit.0.clone()];
    for git in places {
        let held = git.held_commits(&name).map_err(|e| store_error(&e))?;
        if held.iter().any(Option::is_some) {
            return Ok(Some(git));
        }
    }
    Ok(None)
}

fn named_in_full(commit: &CommitId) -> Result<(), RpcError> {
    if !commit.is_full() {
        return Err(RpcError::new(
            ErrorCode::Rejected,
            "a commit is named by its full id",
        ));
    }
    Ok(())
}

fn reached(git: &Git, main: &CommitId, commit: &CommitId) -> Result<(), RpcError> {
    named_in_full(commit)?;
    if !git.reaches(main, commit).map_err(|e| store_error(&e))? {
        return Err(not_found(format!("main has no commit {}", commit.0)));
    }
    Ok(())
}

fn history(git: &Git, p: ReadHistory) -> Result<History, RpcError> {
    let main = main_head(git)?;
    let head = match p.head {
        Some(head) => {
            reached(git, &main, &head)?;
            head
        }
        None => main,
    };
    let mut commits = git
        .history(&head, p.skip, HISTORY_PAGE + 1)
        .map_err(|e| store_error(&e))?;
    let more = commits.len() > HISTORY_PAGE as usize;
    commits.truncate(HISTORY_PAGE as usize);
    Ok(History {
        head,
        skip: p.skip,
        commits,
        more,
    })
}

fn commit_diff(places: &[Git], p: ReadCommit) -> Result<CommitDiff, RpcError> {
    let unread = |e: x100_store::Error| store_error(&e);
    let unknown = || not_found(format!("the project has no commit {}", p.commit.0));
    named_in_full(&p.commit)?;
    let git = holding(places, &p.commit)?.ok_or_else(unknown)?;
    let commit = git
        .history(&p.commit, 0, 1)
        .map_err(unread)?
        .pop()
        .ok_or_else(unknown)?;
    let base = git.first_parent(&p.commit).map_err(unread)?;
    let against = match &base {
        Some(parent) => parent.clone(),
        None => git.empty_tree().map_err(unread)?,
    };
    let found = git
        .diff_page(
            &against,
            &p.commit,
            p.page,
            PAGE_LINES,
            CredentialFiles::Withheld,
        )
        .map_err(unread)?;
    if p.page > 0 && p.page >= found.pages {
        return Err(not_found(format!(
            "the commit has {} pages, from 0",
            found.pages
        )));
    }
    let lines = |n: Option<u32>| u64::from(n.unwrap_or(0));
    let total = ChangeTotal {
        files: found.changed.len(),
        added: found.changed.iter().map(|c| lines(c.added)).sum(),
        removed: found.changed.iter().map(|c| lines(c.removed)).sum(),
    };
    Ok(CommitDiff {
        commit,
        message: git.message_body(&p.commit).map_err(unread)?,
        base,
        changed: found
            .changed
            .into_iter()
            .filter(|c| c.page == p.page)
            .collect(),
        files: found.files,
        total,
        page: p.page,
        pages: found.pages,
    })
}
