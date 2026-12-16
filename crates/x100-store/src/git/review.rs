use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::path::Path;

use sha2::{Digest, Sha256};
use x100_core::git::CommitId;
use x100_core::repo_file::credential_file;
use x100_core::review::{
    ChangeId, Changed, DiffLine, FILE_LINES_MAX, FileBody, FileDiff, FileStatus, Hunk, LineKind,
    generated, paginate,
};

use super::{Git, name_ok, out, run, run_raw, run_up_to};
use crate::error::{Error, Result, io};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prepared {
    UpToDate { head: CommitId },
    Ready { commit: CommitId, base: CommitId },
    Conflict { files: Vec<String>, detail: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Landed {
    Landed,
    Already,
    Moved { head: CommitId },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialFiles {
    Shown,
    Withheld,
}

const PAGE_BYTES: usize = 2 * 1024 * 1024;
const FILE_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffPage {
    pub changed: Vec<Changed>,
    pub files: Vec<FileDiff>,
    pub pages: usize,
}

impl Git {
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

    pub fn drop_scratch(&self, scratch: &Path) {
        let at = scratch.to_string_lossy();
        let _ = run_raw(&self.project, ["worktree", "remove", "--force", &at], &[]);
        let _ = fs::remove_dir_all(scratch);
        let _ = run_raw(&self.project, ["worktree", "prune"], &[]);
    }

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

    pub fn first_parent(&self, commit: &CommitId) -> Result<Option<CommitId>> {
        name_ok(&commit.0)?;
        let spec = format!("{}^1", commit.0);
        let o = run_raw(&self.project, ["rev-parse", "--verify", "-q", &spec], &[])?;
        Ok(o.status
            .success()
            .then(|| CommitId(String::from_utf8_lossy(&o.stdout).trim().to_owned())))
    }

    pub fn is_merge(&self, commit: &CommitId) -> Result<bool> {
        name_ok(&commit.0)?;
        let spec = format!("{}^2", commit.0);
        let o = run_raw(&self.project, ["rev-parse", "--verify", "-q", &spec], &[])?;
        Ok(o.status.success())
    }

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

    pub fn tree_of(&self, commit: &CommitId) -> Result<String> {
        name_ok(&commit.0)?;
        let spec = format!("{}^{{tree}}", commit.0);
        out(&self.project, ["rev-parse", "--verify", &spec], &[])
    }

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

    pub fn file_lines(&self, commit: &CommitId, file: &str) -> Result<Vec<String>> {
        name_ok(&commit.0)?;
        let spec = format!("{}:{file}", commit.0);
        let o = run(&self.project, ["show", &spec], &[])?;
        Ok(String::from_utf8_lossy(&o.stdout)
            .lines()
            .map(str::to_owned)
            .collect())
    }

    pub fn diff_page(
        &self,
        base: &CommitId,
        commit: &CommitId,
        page: usize,
        per_page: u32,
        credentials: CredentialFiles,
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
        let withheld = |c: &Changed| {
            credentials == CredentialFiles::Withheld
                && [Some(&c.path), c.old_path.as_ref()]
                    .into_iter()
                    .flatten()
                    .any(|path| credential_file(path).is_some())
        };
        let shown = |c: &Changed| -> FileBody {
            let lines = c.added.unwrap_or(0) + c.removed.unwrap_or(0);
            match (c.added, c.removed) {
                _ if withheld(c) => FileBody::Credentials,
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
        let mut sections = self.hunks(base, commit, &wanted, &changed)?.into_iter();
        let files = here
            .iter()
            .zip(bodies)
            .map(|(c, body)| FileDiff {
                path: c.path.clone(),
                old_path: c.old_path.clone(),
                status: c.status,
                body: match body {
                    FileBody::Hunks(_) => match sections.next() {
                        Some(None) => FileBody::TooLarge {
                            lines: c.added.unwrap_or(0) + c.removed.unwrap_or(0),
                        },
                        read => FileBody::Hunks(read.flatten().unwrap_or_default()),
                    },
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

    fn hunks(
        &self,
        base: &CommitId,
        commit: &CommitId,
        files: &[&Changed],
        changes: &[Changed],
    ) -> Result<Vec<Option<Vec<Hunk>>>> {
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let mut paths: Vec<_> = changes.iter().flat_map(changed_paths).collect();
        paths.sort_unstable();
        if let Some(text) = self.diff_text(base, commit, files, &paths, PAGE_BYTES)? {
            let sections = parse_sections(&text);
            if sections.len() == files.len() {
                return Ok(sections.into_iter().map(Some).collect());
            }
        }
        let mut left = PAGE_BYTES;
        files
            .iter()
            .map(|file| {
                let most = left.min(FILE_BYTES);
                let Some(text) = self.diff_text(base, commit, &[*file], &paths, most)? else {
                    return Ok(None);
                };
                left -= text.len().min(left);
                Ok(Some(parse_sections(&text).into_iter().flatten().collect()))
            })
            .collect()
    }

    fn diff_text(
        &self,
        base: &CommitId,
        commit: &CommitId,
        files: &[&Changed],
        paths: &[&str],
        most: usize,
    ) -> Result<Option<String>> {
        let mut args: Vec<String> = [
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--submodule=short",
            "--raw",
            "-z",
            "--patch",
            "-M",
            "-U3",
            &base.0,
            &commit.0,
            "--",
        ]
        .map(str::to_owned)
        .to_vec();
        let want: BTreeSet<_> = files.iter().copied().flat_map(changed_paths).collect();
        for path in &want {
            args.push(format!(":(literal){path}"));
            let prefix = format!("{path}/");
            let start = paths.partition_point(|p| *p < prefix.as_str());
            for &child in paths[start..].iter().take_while(|p| p.starts_with(&prefix)) {
                if !want.contains(child) {
                    args.push(format!(":(exclude,literal){child}"));
                }
            }
        }
        let Some(bytes) = run_up_to(&self.project, args.iter().map(OsStr::new), most)? else {
            return Ok(None);
        };
        let patch = checked_patch(&bytes, files).ok_or_else(|| Error::Git {
            args: "diff --raw --patch".into(),
            said: "The paths in the patch did not match the requested files.".into(),
        })?;
        Ok(Some(String::from_utf8_lossy(patch).into_owned()))
    }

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

fn changed_paths(file: &Changed) -> impl Iterator<Item = &str> {
    file.old_path
        .as_deref()
        .into_iter()
        .chain([file.path.as_str()])
}

fn checked_patch<'a>(bytes: &'a [u8], files: &[&Changed]) -> Option<&'a [u8]> {
    let split = bytes.windows(2).position(|pair| pair == [0, 0])?;
    let mut fields = bytes[..split].split(|b| *b == 0);
    for file in files {
        let header = fields.next()?;
        let status = header.rsplit(|b| *b == b' ').next()?.first()?;
        if !header.starts_with(b":") || (*status == b'R') != file.old_path.is_some() {
            return None;
        }
        for path in changed_paths(file) {
            if fields.next()? != path.as_bytes() {
                return None;
            }
        }
    }
    fields.next().is_none().then_some(&bytes[split + 2..])
}

fn parse_sections(text: &str) -> Vec<Vec<Hunk>> {
    let mut sections: Vec<Vec<Hunk>> = Vec::new();
    let (mut old, mut new) = (0u32, 0u32);
    let mut in_hunk = false;
    let mut header = "";
    for line in text.lines() {
        if line.starts_with("diff --git ") {
            if line != header {
                sections.push(Vec::new());
            }
            header = line;
            in_hunk = false;
            continue;
        }
        let Some(hunks) = sections.last_mut() else {
            continue;
        };
        if let Some(rest) = line.strip_prefix("@@ ") {
            let Some((ranges, context)) = rest.split_once(" @@") else {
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
                header: context.trim().to_owned(),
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
