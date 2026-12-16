use x100_core::git::{CommitId, HISTORY_PAGE};
use x100_core::id::ProjectId;
use x100_core::review::PAGE_LINES;
use x100_proto::{
    ChangeTotal, CommitDiff, ErrorCode, FileFrom, History, ReadCommit, ReadHistory, RpcError,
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
    let git = repository(hub, p.project)?;
    blocking(move || commit_diff(&git, p)).await
}

fn repository(hub: &Hub, id: ProjectId) -> Result<Git, RpcError> {
    let store = project(hub, id)?;
    let main = store.log.with_state(|s| place(s, FileFrom::Main))?;
    Ok(main.git)
}

fn reached(git: &Git, main: &CommitId, commit: &CommitId) -> Result<(), RpcError> {
    if !commit.is_full() {
        return Err(RpcError::new(
            ErrorCode::Rejected,
            "a commit is named by its full id",
        ));
    }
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

fn commit_diff(git: &Git, p: ReadCommit) -> Result<CommitDiff, RpcError> {
    let unread = |e: x100_store::Error| store_error(&e);
    let main = main_head(git)?;
    reached(git, &main, &p.commit)?;
    let commit = git
        .history(&p.commit, 0, 1)
        .map_err(unread)?
        .pop()
        .ok_or_else(|| not_found(format!("main has no commit {}", p.commit.0)))?;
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
