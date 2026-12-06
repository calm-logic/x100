//! `read_merge_request`: a reviewer reads the work it is asked to accept, as the daemon reads it
//! from the repository. A reviewer's sandbox shows no other agent's branch by name, and a lead
//! that could not find its worker's branch once accepted the work on the worker's word.

use std::fmt::Write as _;

use x100_core::fold::ProjectState;
use x100_core::git::CommitId;
use x100_core::id::{AgentId, TaskId};
use x100_core::party::Party;
use x100_core::review::{AGENT_PAGE_LINES, FileBody, LineKind};
use x100_store::Git;
use x100_store::git::DiffPage;

use super::{At, Plan, Refusal};

/// The lines of a file one call gives.
pub(crate) const FILE_PAGE_LINES: usize = 400;
/// The most characters of one line shown: a minified line would fill the reader's context.
const LONG_LINE: usize = 300;

/// What the daemon read for a call, before it is planned.
#[derive(Debug)]
pub(crate) struct Read {
    pub branch: String,
    pub base: CommitId,
    pub commit: CommitId,
    /// Whether `commit` is the one the latest report was made at, rather than the branch's tip.
    pub reported: bool,
    pub body: Body,
}

#[derive(Debug)]
pub(crate) enum Body {
    Diff(DiffPage),
    /// The file's lines at the commit, or `None` when it has no such file.
    File {
        path: String,
        lines: Option<Vec<String>>,
    },
}

/// Whether `me` delegated `task` or a task it is under: a reviewer reads what it reviews and
/// what its reviewees accepted below it.
fn may_read(state: &ProjectState, me: AgentId, task: TaskId) -> bool {
    state.ancestry(task).iter().any(|t| {
        state
            .task(*t)
            .and_then(|r| r.state.assignment())
            .is_some_and(|a| a.delegated_by(Party::Agent(me)))
    })
}

/// The branch and commit the call reads: the latest report's, or else the assignee's branch as
/// it is. Only reads the state.
pub(crate) fn target(
    state: &ProjectState,
    task: TaskId,
) -> Result<(String, Option<CommitId>), String> {
    let rec = state
        .task(task)
        .ok_or_else(|| format!("there is no task {task}"))?;
    if let Some(change) = rec.state.report().and_then(|r| r.change.as_ref()) {
        return Ok((change.branch.clone(), Some(change.commit.clone())));
    }
    let a = rec
        .state
        .assignment()
        .ok_or_else(|| format!("task {task} has no assignee, so it has no branch"))?;
    Ok((crate::branches::task_branch(a.assignee, task), None))
}

/// Reads what the call asks for from the repository. Blocks on git.
pub(crate) fn fetch(
    git: &Git,
    branch: &str,
    reported: Option<CommitId>,
    page: usize,
    file: Option<&str>,
) -> Result<Read, String> {
    let commit = match &reported {
        Some(c) => c.clone(),
        None => git
            .resolve(branch)
            .map_err(|_| format!("{branch} has no commits yet: there is nothing to read"))?,
    };
    let main = crate::branches::main_branch(git)?;
    let base = git
        .merge_base(&main, &commit.0)
        .map_err(|e| format!("could not find where {branch} leaves {main}: {e}"))?;
    let body = match file {
        Some(path) => Body::File {
            path: path.to_owned(),
            lines: git
                .committed_text(&commit.0, path)
                .map_err(|e| format!("could not read {path} at {}: {e}", short(&commit)))?
                .map(|t| t.lines().map(str::to_owned).collect()),
        },
        None => Body::Diff(
            git.diff_page(&base, &commit, page, AGENT_PAGE_LINES)
                .map_err(|e| format!("could not read the diff: {e}"))?,
        ),
    };
    Ok(Read {
        branch: branch.to_owned(),
        base,
        commit,
        reported: reported.is_some(),
        body,
    })
}

/// The reply to a call whose reading `at.ctx.merge_request` holds: the diff or the file it asked
/// for.
pub(super) fn read(at: &At, task: TaskId, page: Option<usize>) -> Result<Plan, Refusal> {
    if at.state.task(task).is_none() {
        return Err(format!("there is no task {task}"));
    }
    if !may_read(at.state, at.id(), task) {
        return Err(format!(
            "you did not delegate task {task} or a task it is under: you read the merge \
             requests you review"
        ));
    }
    let read = match at.ctx.merge_request {
        Some(Ok(r)) => r,
        Some(Err(why)) => return Err(why.clone()),
        None => return Err("the daemon did not read the repository for this call".into()),
    };
    let page = page.unwrap_or(0);
    let reply = match &read.body {
        Body::Diff(d) => diff_words(read, d, page)?,
        Body::File { path, lines } => file_words(read, path, lines.as_deref(), page)?,
    };
    Ok(Plan {
        reply: Some(reply),
        ..Plan::default()
    })
}

fn short(c: &CommitId) -> &str {
    c.0.get(..12).unwrap_or(&c.0)
}

fn head(read: &Read) -> String {
    let which = if read.reported {
        "the reported commit"
    } else {
        "the branch's tip: no report named a commit yet"
    };
    format!(
        "{branch} at {commit} ({which}), against main at {base}. Your sandbox's git reads it too: \
         `git show {c}`, `git diff {b} {c}`, `git worktree add --detach <dir> {c}` to run it.\n",
        branch = read.branch,
        commit = read.commit.0,
        base = read.base.0,
        c = short(&read.commit),
        b = short(&read.base),
    )
}

fn diff_words(read: &Read, d: &DiffPage, page: usize) -> Result<String, Refusal> {
    if d.changed.is_empty() {
        return Ok(format!(
            "{}It changes nothing on main: there is no work to accept.",
            head(read)
        ));
    }
    if page >= d.pages {
        return Err(format!("the diff has {} pages, from 0", d.pages));
    }
    let mut out = head(read);
    let _ = writeln!(
        out,
        "Page {page} of {} (from 0). Every file it changes:",
        d.pages
    );
    for c in &d.changed {
        let _ = writeln!(
            out,
            "  {} ({}, {}) page {}",
            c.path,
            status(c.status),
            counts(c.added, c.removed),
            c.page
        );
    }
    for f in &d.files {
        let _ = write!(out, "\n=== {} ({})", f.path, status(f.status));
        if let Some(old) = &f.old_path {
            let _ = write!(out, " from {old}");
        }
        out.push('\n');
        match &f.body {
            FileBody::Hunks(hunks) => {
                for h in hunks {
                    let at = format!("@@ -{} +{} @@ {}", h.old_start, h.new_start, h.header);
                    let _ = writeln!(out, "{}", at.trim_end());
                    for l in &h.lines {
                        let (mark, at) = match l.kind {
                            LineKind::Added => ('+', l.new),
                            LineKind::Removed => ('-', l.old),
                            LineKind::Context => (' ', l.new),
                        };
                        let text = match l.text.char_indices().nth(LONG_LINE) {
                            Some((cut, _)) => format!(
                                "{}... ({} more characters)",
                                &l.text[..cut],
                                l.text[cut..].chars().count()
                            ),
                            None => l.text.clone(),
                        };
                        let at = at.map_or_else(String::new, |n| n.to_string());
                        let _ = writeln!(out, "{mark}{at:>5} {text}");
                    }
                }
            }
            FileBody::Binary => out.push_str("(binary: not shown)\n"),
            FileBody::TooLarge { lines } => {
                let _ = writeln!(
                    out,
                    "({lines} changed lines: too many to show; read it with `file`)"
                );
            }
            FileBody::Generated { lines } => {
                let _ = writeln!(out, "(generated, {lines} changed lines: not shown)");
            }
            FileBody::Nothing => out.push_str("(no line changed)\n"),
        }
    }
    if page + 1 < d.pages {
        let _ = writeln!(out, "\nMore on page {}.", page + 1);
    }
    Ok(out)
}

fn file_words(
    read: &Read,
    path: &str,
    lines: Option<&[String]>,
    page: usize,
) -> Result<String, Refusal> {
    let Some(lines) = lines else {
        return Err(format!(
            "{path} is not in {} at {}",
            read.branch,
            short(&read.commit)
        ));
    };
    let pages = lines.len().div_ceil(FILE_PAGE_LINES).max(1);
    if page >= pages {
        return Err(format!("{path} has {pages} pages, from 0"));
    }
    let mut out = head(read);
    let from = page * FILE_PAGE_LINES;
    let _ = writeln!(
        out,
        "{path}, lines {} to {} of {}:",
        (from + 1).min(lines.len()),
        (from + FILE_PAGE_LINES).min(lines.len()),
        lines.len()
    );
    for (n, line) in lines.iter().enumerate().skip(from).take(FILE_PAGE_LINES) {
        let _ = writeln!(out, "{:>5} {line}", n + 1);
    }
    if page + 1 < pages {
        let _ = writeln!(out, "\nMore on page {}.", page + 1);
    }
    Ok(out)
}

pub(crate) fn status(s: x100_core::review::FileStatus) -> &'static str {
    use x100_core::review::FileStatus as S;
    match s {
        S::Added => "added",
        S::Modified => "modified",
        S::Deleted => "deleted",
        S::Renamed => "renamed",
    }
}

pub(crate) fn counts(added: Option<u32>, removed: Option<u32>) -> String {
    match (added, removed) {
        (Some(a), Some(r)) => format!("+{a} -{r}"),
        _ => "binary".to_owned(),
    }
}
