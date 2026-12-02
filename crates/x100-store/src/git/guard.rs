//! What the landing guard needs of git: which lines of main a landing would drop, and which
//! landing on main brought each of them. Main's history has one squash commit per task, and
//! blame along its first parents names that commit for every line, as it names the merge commit
//! that brought a line under an earlier build.

use x100_core::git::CommitId;

use super::{Git, name_ok, out, run};
use crate::error::Result;

/// Lines of one file that `commit` drops of what `base` has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dropped {
    /// The file's path as `base` has it.
    pub file: String,
    /// The whole file is gone, not moved.
    pub whole: bool,
    pub hunks: Vec<DroppedHunk>,
}

/// One hunk's removed lines, and how many more it removes than it adds. A hunk that puts as many
/// lines back as it takes out is an edit; only what it takes out beyond that is dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DroppedHunk {
    /// Each removed line's number in `base` (from 1) and its text.
    pub lines: Vec<(u32, String)>,
    pub net: u32,
}

/// A hunk being read: where its removed lines start in `base`, those lines, and how many it adds.
struct Open {
    start: u32,
    lines: Vec<(u32, String)>,
    added: u32,
}

impl Open {
    /// The hunk as dropped lines, if it removes more than it adds.
    fn dropped(self) -> Option<DroppedHunk> {
        let net = (self.lines.len() as u32).saturating_sub(self.added);
        (net > 0).then_some(DroppedHunk {
            lines: self.lines,
            net,
        })
    }
}

impl Git {
    /// The lines `commit` drops of `base`: each deleted file whole, and each hunk of a changed or
    /// moved file that removes more lines than it adds. Renames are followed, so a file moved is
    /// not taken for one deleted.
    pub fn dropped(&self, base: &CommitId, commit: &CommitId) -> Result<Vec<Dropped>> {
        name_ok(&base.0)?;
        name_ok(&commit.0)?;
        let listed = run(
            &self.project,
            [
                "diff",
                "--no-color",
                "--no-ext-diff",
                "-M",
                "--name-status",
                "-z",
                &base.0,
                &commit.0,
            ],
            &[],
        )?;
        let fields: Vec<String> = listed
            .stdout
            .split(|b| *b == 0)
            .filter(|f| !f.is_empty())
            .map(|f| String::from_utf8_lossy(f).into_owned())
            .collect();
        let mut out_ = Vec::new();
        let mut i = 0;
        while i < fields.len() {
            let status = fields[i].as_str();
            let kind = status.chars().next().unwrap_or(' ');
            let paths = if matches!(kind, 'R' | 'C') { 2 } else { 1 };
            let Some(named) = fields.get(i + 1..i + 1 + paths) else {
                break;
            };
            i += 1 + paths;
            match kind {
                'D' => {
                    let lines = self.file_lines(base, &named[0])?;
                    let lines: Vec<(u32, String)> = lines
                        .into_iter()
                        .enumerate()
                        .map(|(n, l)| (n as u32 + 1, l))
                        .collect();
                    let net = lines.len() as u32;
                    out_.push(Dropped {
                        file: named[0].clone(),
                        whole: true,
                        hunks: vec![DroppedHunk { lines, net }],
                    });
                }
                'M' | 'R' => {
                    let hunks = self.dropped_hunks(base, commit, named)?;
                    if !hunks.is_empty() {
                        out_.push(Dropped {
                            file: named[0].clone(),
                            whole: false,
                            hunks,
                        });
                    }
                }
                _ => {}
            }
        }
        Ok(out_)
    }

    fn dropped_hunks(
        &self,
        base: &CommitId,
        commit: &CommitId,
        paths: &[String],
    ) -> Result<Vec<DroppedHunk>> {
        let mut args: Vec<&str> = vec![
            "diff",
            "--no-color",
            "--no-ext-diff",
            "-M",
            "-U0",
            &base.0,
            &commit.0,
            "--",
        ];
        args.extend(paths.iter().map(String::as_str));
        let o = run(&self.project, args, &[])?;
        let text = String::from_utf8_lossy(&o.stdout);
        let mut hunks = Vec::new();
        let mut current: Option<Open> = None;
        for line in text.lines() {
            if let Some(header) = line.strip_prefix("@@ -") {
                hunks.extend(current.take().and_then(Open::dropped));
                let start = header
                    .split([',', ' '])
                    .next()
                    .and_then(|n| n.parse::<u32>().ok())
                    .unwrap_or(0);
                current = Some(Open {
                    start,
                    lines: Vec::new(),
                    added: 0,
                });
            } else if let Some(open) = current.as_mut() {
                if let Some(removed) = line.strip_prefix('-') {
                    let n = open.start + open.lines.len() as u32;
                    open.lines.push((n, removed.to_owned()));
                } else if line.starts_with('+') {
                    open.added += 1;
                }
            }
        }
        hunks.extend(current.and_then(Open::dropped));
        Ok(hunks)
    }

    /// For each line of `file` as `rev` has it, the commit on `rev`'s first-parent line that
    /// brought it: the squash commit of the task that wrote it, or the merge commit an earlier
    /// build landed it with.
    pub fn landed_by(&self, rev: &CommitId, file: &str) -> Result<Vec<CommitId>> {
        name_ok(&rev.0)?;
        let o = out(
            &self.project,
            ["blame", "--first-parent", "--porcelain", &rev.0, "--", file],
            &[],
        )?;
        let mut by: Vec<CommitId> = Vec::new();
        for line in o.lines() {
            if line.starts_with('\t') {
                continue;
            }
            let mut words = line.split(' ');
            let (Some(sha), Some(_), Some(final_line)) = (words.next(), words.next(), words.next())
            else {
                continue;
            };
            let hex = sha.len() >= 40 && sha.bytes().all(|b| b.is_ascii_hexdigit());
            let Ok(n) = final_line.parse::<usize>() else {
                continue;
            };
            if !hex || n == 0 {
                continue;
            }
            if by.len() < n {
                by.resize(n, CommitId(String::new()));
            }
            by[n - 1] = CommitId(sha.to_owned());
        }
        Ok(by)
    }

    /// The commit on `rev`'s first-parent line that last added `file`.
    pub fn added_by(&self, rev: &CommitId, file: &str) -> Result<Option<CommitId>> {
        name_ok(&rev.0)?;
        let o = out(
            &self.project,
            [
                "log",
                "--first-parent",
                "--diff-filter=A",
                "--format=%H",
                "-n",
                "1",
                &rev.0,
                "--",
                file,
            ],
            &[],
        )?;
        Ok(o.lines().next().map(|h| CommitId(h.trim().to_owned())))
    }

    /// The full message of `commit`.
    pub fn message(&self, commit: &CommitId) -> Result<String> {
        name_ok(&commit.0)?;
        out(&self.project, ["log", "-1", "--format=%B", &commit.0], &[])
    }
}
