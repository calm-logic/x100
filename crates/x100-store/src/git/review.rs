//! What review before merge needs of git: a merge made ready off to the side and landed later
//! exactly as it was made, a merge's diff as the builder reads it, and who wrote a line.

use std::ffi::OsStr;
use std::fs;
use std::path::Path;

use sha2::{Digest, Sha256};
use x100_core::git::CommitId;
use x100_core::review::{
    ChangeId, Changed, DiffLine, FILE_LINES_MAX, FileBody, FileDiff, FileStatus, Hunk, LineKind,
    generated, paginate,
};

use super::{Git, name_ok, out, run, run_raw};
use crate::error::{Error, Result, io};

/// What making a merge ready came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prepared {
    /// What it goes into has the work already: there is nothing to merge.
    UpToDate { head: CommitId },
    /// The squash commit, whose one parent is `base`.
    Ready { commit: CommitId, base: CommitId },
    /// It conflicts. Nothing was made.
    Conflict { files: Vec<String>, detail: String },
}

/// What landing a merge made ready came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Landed {
    /// The target now points at the merge.
    Landed,
    /// The target already holds it: it landed before, and the record of it was lost.
    Already,
    /// The target moved on from what the merge was made on, so it must be made again.
    Moved { head: CommitId },
}

/// A merge's diff, one page of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffPage {
    pub changed: Vec<Changed>,
    pub files: Vec<FileDiff>,
    pub pages: usize,
}

impl Git {
    /// Squashes `from` onto a copy of `into`, both revisions, in a worktree of its own at
    /// `scratch`, which is made and removed here, so neither branch and no agent's worktree is
    /// touched. What lands is one commit on `into` with `message`, the task's own, like a squash
    /// merge of a merge request: main's history has one commit per task, and blame on main names
    /// the task that wrote a line. The branch keeps its own history.
    pub fn prepare_merge(
        &self,
        into: &str,
        from: &str,
        scratch: &Path,
        message: &str,
    ) -> Result<Prepared> {
        self.synced(|_| self.prepare_merge_now(into, from, scratch, message))
    }

    fn prepare_merge_now(
        &self,
        into: &str,
        from: &str,
        scratch: &Path,
        message: &str,
    ) -> Result<Prepared> {
        name_ok(into)?;
        name_ok(from)?;
        let base = self.resolve(into)?;
        self.drop_scratch(scratch);
        if let Some(parent) = scratch.parent() {
            fs::create_dir_all(parent).map_err(io(parent))?;
        }
        let at = scratch.to_string_lossy();
        run(
            &self.project,
            ["worktree", "add", "-q", "--detach", &at, &base.0],
            &[],
        )?;
        let made = self.squash_in(scratch, &base, from, message);
        self.drop_scratch(scratch);
        made
    }

    fn squash_in(
        &self,
        scratch: &Path,
        base: &CommitId,
        from: &str,
        message: &str,
    ) -> Result<Prepared> {
        let merge = run_raw(scratch, ["merge", "--squash", "--no-edit", from], &[])?;
        if merge.status.success() {
            let staged = run_raw(scratch, ["diff", "--cached", "--quiet"], &[])?;
            if staged.status.success() {
                return Ok(Prepared::UpToDate { head: base.clone() });
            }
            run(scratch, ["commit", "-q", "--no-verify", "-m", message], &[])?;
            let head = CommitId(out(scratch, ["rev-parse", "HEAD"], &[])?);
            return Ok(Prepared::Ready {
                commit: head,
                base: base.clone(),
            });
        }
        let unmerged = run(
            scratch,
            ["diff", "--name-only", "--diff-filter=U", "-z"],
            &[],
        )?;
        let files: Vec<String> = unmerged
            .stdout
            .split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect();
        let detail = String::from_utf8_lossy(&merge.stdout).trim().to_owned();
        if files.is_empty() {
            return Err(Error::Git {
                args: format!("merge --squash {from}"),
                said: format!("{detail}\n{}", super::said(&merge)),
            });
        }
        Ok(Prepared::Conflict { files, detail })
    }

    /// Removes a scratch worktree left by this or an earlier run, and git's note of it.
    /// Removes a worktree a merge was being made in, and its registration: a daemon killed while
    /// it made one leaves both.
    pub fn drop_scratch(&self, scratch: &Path) {
        let at = scratch.to_string_lossy();
        let _ = run_raw(&self.project, ["worktree", "remove", "--force", &at], &[]);
        let _ = fs::remove_dir_all(scratch);
        let _ = run_raw(&self.project, ["worktree", "prune"], &[]);
    }

    /// Moves what `dir` has checked out to `commit`, a merge made on `base`, by a fast-forward,
    /// so what lands is exactly what was made and checked. Says so when it is there already, and
    /// lands nothing when the target has moved on from `base`.
    pub fn land(&self, dir: &Path, commit: &CommitId, base: &CommitId) -> Result<Landed> {
        self.synced(|_| {
            self.head_is_own(dir)?;
            self.land_now(dir, commit, base)
        })
    }

    fn land_now(&self, dir: &Path, commit: &CommitId, base: &CommitId) -> Result<Landed> {
        name_ok(&commit.0)?;
        let head = CommitId(out(dir, ["rev-parse", "HEAD"], &[])?);
        if &head == commit || self.is_ancestor(commit, &head)? {
            return Ok(Landed::Already);
        }
        if &head != base {
            return Ok(Landed::Moved { head });
        }
        run(dir, ["merge", "--ff-only", "-q", &commit.0], &[])?;
        Ok(Landed::Landed)
    }

    /// Whether `a` is `b` or in its history.
    pub fn is_ancestor(&self, a: &CommitId, b: &CommitId) -> Result<bool> {
        name_ok(&a.0)?;
        name_ok(&b.0)?;
        let o = run_raw(
            &self.project,
            ["merge-base", "--is-ancestor", &a.0, &b.0],
            &[],
        )?;
        match o.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(Error::Git {
                args: format!("merge-base --is-ancestor {} {}", a.0, b.0),
                said: super::said(&o),
            }),
        }
    }

    /// A merge commit's first parent, what it was made on. `None` for a commit with none.
    pub fn first_parent(&self, commit: &CommitId) -> Result<Option<CommitId>> {
        name_ok(&commit.0)?;
        let spec = format!("{}^1", commit.0);
        let o = run_raw(&self.project, ["rev-parse", "--verify", "-q", &spec], &[])?;
        Ok(o.status
            .success()
            .then(|| CommitId(String::from_utf8_lossy(&o.stdout).trim().to_owned())))
    }

    /// Whether `commit` is a merge: it has a second parent.
    pub fn is_merge(&self, commit: &CommitId) -> Result<bool> {
        name_ok(&commit.0)?;
        let spec = format!("{}^2", commit.0);
        let o = run_raw(&self.project, ["rev-parse", "--verify", "-q", &spec], &[])?;
        Ok(o.status.success())
    }

    /// The change `commit` brings to `base`, as one identity: the patch between them, renames not
    /// looked for and binary files whole, with each hunk's header reduced to `@@` and each file's
    /// `index` line dropped, hashed. So a merge made again on a target that gained lines elsewhere,
    /// even in the same file, has the same one; any changed hunk, any changed line among the three
    /// around one, and any changed file, mode or whitespace gives another. Every option the user's
    /// configuration could change is given, so the identity depends on the two commits alone: the
    /// diff's own, how a blank line, an unusual path and a large file are printed, and the user's
    /// attributes file, which could mark a file binary. The repository's own attributes still
    /// count, as the files of the change are read with them.
    pub fn change_id(&self, base: &CommitId, commit: &CommitId) -> Result<ChangeId> {
        name_ok(&base.0)?;
        name_ok(&commit.0)?;
        let o = run(
            &self.project,
            [
                "-c",
                "diff.suppressBlankEmpty=false",
                "-c",
                "core.quotePath=true",
                "-c",
                "core.attributesFile=/dev/null",
                "-c",
                "core.bigFileThreshold=512m",
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--no-renames",
                "--binary",
                "--full-index",
                "--unified=3",
                "--inter-hunk-context=0",
                "--diff-algorithm=myers",
                "--indent-heuristic",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                "--no-relative",
                "--submodule=short",
                "--ignore-submodules=none",
                "-O/dev/null",
                &base.0,
                &commit.0,
            ],
            &[],
        )?;
        let mut hash = Sha256::new();
        // A line of a hunk starts with a space, `+`, `-` or `\`, and a line of a binary patch with a
        // letter, so only the headers are touched.
        for line in o.stdout.split_inclusive(|b| *b == b'\n') {
            if line.starts_with(b"index ") {
                continue;
            }
            hash.update(if line.starts_with(b"@@") {
                b"@@\n"
            } else {
                line
            });
        }
        let digest: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        Ok(ChangeId(digest))
    }

    /// How many commits `to`'s first-parent history holds that `from`'s does not: how far a
    /// target moved.
    pub fn moved(&self, from: &CommitId, to: &CommitId) -> Result<u32> {
        name_ok(&from.0)?;
        name_ok(&to.0)?;
        let range = format!("{}..{}", from.0, to.0);
        let n = out(
            &self.project,
            ["rev-list", "--count", "--first-parent", &range],
            &[],
        )?;
        n.parse().map_err(|_| Error::Git {
            args: format!("rev-list --count {range}"),
            said: format!("not a count: {n}"),
        })
    }

    /// The tree `commit` holds.
    pub fn tree_of(&self, commit: &CommitId) -> Result<String> {
        name_ok(&commit.0)?;
        let spec = format!("{}^{{tree}}", commit.0);
        out(&self.project, ["rev-parse", "--verify", &spec], &[])
    }

    /// The commit that brought line `line` (from 1) of `file` as `commit` has it.
    pub fn blame_line(&self, commit: &CommitId, file: &str, line: u32) -> Result<CommitId> {
        name_ok(&commit.0)?;
        let range = format!("{line},{line}");
        let o = out(
            &self.project,
            ["blame", "--porcelain", "-L", &range, &commit.0, "--", file],
            &[],
        )?;
        o.split_whitespace()
            .next()
            .map(|c| CommitId(c.trim_start_matches('^').to_owned()))
            .ok_or_else(|| Error::Git {
                args: format!("blame -L {range} {} -- {file}", commit.0),
                said: "no line".into(),
            })
    }

    /// The commit between `base` and `commit` that removed line `line` (from 1) of `file` as
    /// `base` has it, by the history: reverse blame gives the last commit that still had the
    /// line and its number there, and the commit removing it is the child of that commit whose
    /// change drops the line, one that is not a merge if there is one. `None` when `commit` still
    /// has the line or no child can be told to drop it.
    pub fn removed_in(
        &self,
        base: &CommitId,
        commit: &CommitId,
        file: &str,
        line: u32,
    ) -> Result<Option<CommitId>> {
        name_ok(&base.0)?;
        name_ok(&commit.0)?;
        let range = format!("{}..{}", base.0, commit.0);
        let lines = format!("{line},{line}");
        let blamed = out(
            &self.project,
            [
                "blame",
                "--reverse",
                "--porcelain",
                "-L",
                &lines,
                &range,
                "--",
                file,
            ],
            &[],
        )?;
        let mut first = blamed.split_whitespace();
        let (Some(last), Some(at)) = (first.next(), first.next()) else {
            return Ok(None);
        };
        let last = CommitId(last.trim_start_matches('^').to_owned());
        let Ok(at) = at.parse::<u32>() else {
            return Ok(None);
        };
        if last == *commit {
            return Ok(None);
        }
        // Each commit in the range with its parents; the children of `last` are those that name it.
        let listed = out(&self.project, ["log", "--format=%H %P", &range], &[])?;
        let mut children: Vec<(CommitId, bool)> = listed
            .lines()
            .filter_map(|l| {
                let mut ids = l.split_whitespace();
                let child = ids.next()?;
                let parents: Vec<&str> = ids.collect();
                parents
                    .contains(&last.0.as_str())
                    .then(|| (CommitId(child.to_owned()), parents.len() > 1))
            })
            .collect();
        children.sort_by_key(|(_, merge)| *merge);
        for (child, _) in children {
            if self.drops_line(&last, &child, file, at)? {
                return Ok(Some(child));
            }
        }
        Ok(None)
    }

    /// Whether going from `from` to `to` removes line `line` of `file` as `from` has it.
    fn drops_line(&self, from: &CommitId, to: &CommitId, file: &str, line: u32) -> Result<bool> {
        let diff = out(
            &self.project,
            ["diff", "-U0", "--no-color", &from.0, &to.0, "--", file],
            &[],
        )?;
        Ok(diff
            .lines()
            .filter_map(old_range)
            .any(|(start, count)| count > 0 && (start..start + count).contains(&line)))
    }

    /// The lines of `file` as `commit` has it.
    pub fn file_lines(&self, commit: &CommitId, file: &str) -> Result<Vec<String>> {
        name_ok(&commit.0)?;
        let spec = format!("{}:{file}", commit.0);
        let o = run(&self.project, ["show", &spec], &[])?;
        Ok(String::from_utf8_lossy(&o.stdout)
            .lines()
            .map(str::to_owned)
            .collect())
    }

    /// Page `page` (from 0) of what `commit` changes on `base`, renames found, with each file's
    /// counts in the list and the page's files with their lines, about `per_page` changed lines
    /// to a page. A binary file, a generated one and one with more than [`FILE_LINES_MAX`] changed
    /// lines are named with their counts and not shown.
    pub fn diff_page(
        &self,
        base: &CommitId,
        commit: &CommitId,
        page: usize,
        per_page: u32,
    ) -> Result<DiffPage> {
        name_ok(&base.0)?;
        name_ok(&commit.0)?;
        let marked = self.marked_generated(commit);
        let changed = self.changed(base, commit)?;
        let sizes: Vec<u32> = changed
            .iter()
            .map(|c| c.added.unwrap_or(0) + c.removed.unwrap_or(0))
            .collect();
        let (on, pages) = paginate(&sizes, per_page);
        let changed: Vec<Changed> = changed
            .into_iter()
            .zip(on)
            .map(|(c, page)| Changed { page, ..c })
            .collect();
        let here: Vec<&Changed> = changed.iter().filter(|c| c.page == page).collect();
        let shown = |c: &Changed| -> FileBody {
            let lines = c.added.unwrap_or(0) + c.removed.unwrap_or(0);
            match (c.added, c.removed) {
                (None, _) | (_, None) => FileBody::Binary,
                _ if generated(&c.path) || marked(&c.path) => FileBody::Generated { lines },
                _ if lines > FILE_LINES_MAX => FileBody::TooLarge { lines },
                _ if lines == 0 => FileBody::Nothing,
                _ => FileBody::Hunks(Vec::new()),
            }
        };
        let bodies: Vec<FileBody> = here.iter().map(|c| shown(c)).collect();
        let wanted: Vec<&Changed> = here
            .iter()
            .zip(&bodies)
            .filter(|(_, b)| matches!(b, FileBody::Hunks(_)))
            .map(|(c, _)| *c)
            .collect();
        let mut sections = self.hunks(base, commit, &wanted)?.into_iter();
        let files = here
            .iter()
            .zip(bodies)
            .map(|(c, body)| FileDiff {
                path: c.path.clone(),
                old_path: c.old_path.clone(),
                status: c.status,
                body: match body {
                    FileBody::Hunks(_) => FileBody::Hunks(sections.next().unwrap_or_default()),
                    other => other,
                },
            })
            .collect();
        Ok(DiffPage {
            changed,
            files,
            pages,
        })
    }

    /// Every file `commit` changes on `base`, with its counts, in git's order.
    pub fn changed(&self, base: &CommitId, commit: &CommitId) -> Result<Vec<Changed>> {
        name_ok(&base.0)?;
        name_ok(&commit.0)?;
        let args = |what: &'static str| {
            [
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "-M",
                "-z",
                what,
                &base.0,
                &commit.0,
            ]
            .map(str::to_owned)
        };
        let status = run(&self.project, args("--name-status"), &[])?;
        let counts = run(&self.project, args("--numstat"), &[])?;
        let mut fields = status.stdout.split(|b| *b == 0).filter(|p| !p.is_empty());
        let mut out = Vec::new();
        while let Some(code) = fields.next() {
            let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
            let (status, old_path, path) = match code.first() {
                Some(b'R') => {
                    let old = fields.next().map(text);
                    (FileStatus::Renamed, old, fields.next().map(text))
                }
                Some(b'C') => {
                    fields.next();
                    (FileStatus::Added, None, fields.next().map(text))
                }
                Some(b'A') => (FileStatus::Added, None, fields.next().map(text)),
                Some(b'D') => (FileStatus::Deleted, None, fields.next().map(text)),
                _ => (FileStatus::Modified, None, fields.next().map(text)),
            };
            let Some(path) = path else { break };
            out.push(Changed {
                path,
                old_path,
                status,
                added: None,
                removed: None,
                page: 0,
            });
        }
        // `--numstat -z` writes `added\tremoved\tpath\0`, or for a rename
        // `added\tremoved\t\0old\0new\0`; a binary file's counts are `-`.
        let mut parts = counts.stdout.split(|b| *b == 0);
        let mut i = 0;
        while let Some(head) = parts.next() {
            if head.is_empty() || i >= out.len() {
                break;
            }
            let head = String::from_utf8_lossy(head);
            let mut cols = head.splitn(3, '\t');
            let added = cols.next().and_then(|n| n.parse().ok());
            let removed = cols.next().and_then(|n| n.parse().ok());
            if cols.next().is_some_and(str::is_empty) {
                parts.next();
                parts.next();
            }
            out[i].added = added;
            out[i].removed = removed;
            i += 1;
        }
        Ok(out)
    }

    /// The hunks of each of `files`, in their order, from one run of git.
    fn hunks(
        &self,
        base: &CommitId,
        commit: &CommitId,
        files: &[&Changed],
    ) -> Result<Vec<Vec<Hunk>>> {
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let mut args: Vec<String> = [
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "-M",
            "-U3",
            &base.0,
            &commit.0,
            "--",
        ]
        .map(str::to_owned)
        .to_vec();
        for c in files {
            args.extend(c.old_path.iter().map(|p| format!(":(literal){p}")));
            args.push(format!(":(literal){}", c.path));
        }
        let o = run(&self.project, args.iter().map(OsStr::new), &[])?;
        Ok(parse_sections(&String::from_utf8_lossy(&o.stdout)))
    }

    /// Whether the root `.gitattributes` at `commit` marks a path `linguist-generated` or
    /// `-diff`. Only the root file is read, with its plain patterns: a path, a `*.ext`, or a
    /// directory ending in `/**` or `/`.
    fn marked_generated(&self, commit: &CommitId) -> Box<dyn Fn(&str) -> bool> {
        let text = self
            .file_lines(commit, ".gitattributes")
            .unwrap_or_default();
        let patterns: Vec<String> = text
            .iter()
            .filter_map(|l| {
                let mut words = l.split_whitespace();
                let pattern = words.next()?;
                if pattern.starts_with('#') {
                    return None;
                }
                words
                    .any(|a| {
                        matches!(
                            a,
                            "linguist-generated" | "linguist-generated=true" | "-diff"
                        )
                    })
                    .then(|| pattern.to_owned())
            })
            .collect();
        Box::new(move |path: &str| patterns.iter().any(|p| matches_pattern(p, path)))
    }
}

fn matches_pattern(pattern: &str, path: &str) -> bool {
    let pattern = pattern.trim_start_matches('/');
    if let Some(dir) = pattern
        .strip_suffix("/**")
        .or_else(|| pattern.strip_suffix('/'))
    {
        return path.starts_with(&format!("{dir}/"));
    }
    if let Some(ext) = pattern.strip_prefix('*') {
        if !ext.contains('*') && !ext.contains('/') {
            let name = path.rsplit('/').next().unwrap_or(path);
            return name.ends_with(ext);
        }
        return false;
    }
    path == pattern || path.rsplit('/').next() == Some(pattern) && !pattern.contains('/')
}

/// The hunks of each file section of a unified diff, in order.
/// The lines a hunk header says it takes from the old file: its first line and how many, with
/// git's `-a` read as one line.
fn old_range(line: &str) -> Option<(u32, u32)> {
    let ranges = line.strip_prefix("@@ -")?.split(' ').next()?;
    let mut parts = ranges.split(',');
    let start = parts.next()?.parse().ok()?;
    let count = match parts.next() {
        Some(n) => n.parse().ok()?,
        None => 1,
    };
    Some((start, count))
}

fn parse_sections(text: &str) -> Vec<Vec<Hunk>> {
    let mut sections: Vec<Vec<Hunk>> = Vec::new();
    let (mut old, mut new) = (0u32, 0u32);
    let mut in_hunk = false;
    for line in text.lines() {
        if line.starts_with("diff --git ") {
            sections.push(Vec::new());
            in_hunk = false;
            continue;
        }
        let Some(hunks) = sections.last_mut() else {
            continue;
        };
        if let Some(rest) = line.strip_prefix("@@ ") {
            let Some((ranges, header)) = rest.split_once(" @@") else {
                continue;
            };
            let mut it = ranges.split_whitespace();
            let start = |r: Option<&str>| {
                r.and_then(|r| r.get(1..))
                    .and_then(|r| r.split(',').next())
                    .and_then(|n| n.parse::<u32>().ok())
                    .unwrap_or(0)
            };
            old = start(it.next());
            new = start(it.next());
            hunks.push(Hunk {
                old_start: old,
                new_start: new,
                header: header.trim().to_owned(),
                lines: Vec::new(),
            });
            in_hunk = true;
            continue;
        }
        if !in_hunk {
            continue;
        }
        let Some(hunk) = hunks.last_mut() else {
            continue;
        };
        let (kind, body) = match line.as_bytes().first() {
            Some(b'+') => (LineKind::Added, &line[1..]),
            Some(b'-') => (LineKind::Removed, &line[1..]),
            Some(b' ') => (LineKind::Context, &line[1..]),
            Some(b'\\') => continue,
            None => (LineKind::Context, ""),
            _ => {
                in_hunk = false;
                continue;
            }
        };
        let (o, n) = match kind {
            LineKind::Added => {
                new += 1;
                (None, Some(new - 1))
            }
            LineKind::Removed => {
                old += 1;
                (Some(old - 1), None)
            }
            LineKind::Context => {
                old += 1;
                new += 1;
                (Some(old - 1), Some(new - 1))
            }
        };
        hunk.lines.push(DiffLine {
            kind,
            old: o,
            new: n,
            text: body.to_owned(),
        });
    }
    sections
}
