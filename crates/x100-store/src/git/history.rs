use std::time::Duration;

use x100_core::git::{CommitId, CommitSummary, MESSAGE_CHARS, SUBJECT_CHARS};
use x100_core::time::Timestamp;

use super::{Git, name_ok, out, run, run_raw};
use crate::Result;

const FIELDS: &str = "%H%x00%P%x00%an%x00%ct%x00%s";

impl Git {
    pub fn head(&self) -> Result<CommitId> {
        self.resolve_now("HEAD")
    }

    pub fn history(&self, head: &CommitId, skip: u32, count: u32) -> Result<Vec<CommitSummary>> {
        name_ok(&head.0)?;
        let (skip, count) = (format!("--skip={skip}"), format!("--max-count={count}"));
        let format = format!("--format={FIELDS}");
        let o = run(
            &self.project,
            [
                "log",
                "-z",
                "--no-patch",
                "--no-show-signature",
                "--no-color",
                "--encoding=UTF-8",
                &skip,
                &count,
                &format,
                &head.0,
                "--",
            ],
            &[],
        )?;
        let fields: Vec<String> = o
            .stdout
            .split(|b| *b == 0)
            .map(|field| String::from_utf8_lossy(field).into_owned())
            .collect();
        Ok(fields
            .as_chunks::<5>()
            .0
            .iter()
            .map(|f| CommitSummary {
                commit: CommitId(f[0].clone()),
                parents: f[1]
                    .split_whitespace()
                    .map(|id| CommitId(id.to_owned()))
                    .collect(),
                author: cut(&f[2], SUBJECT_CHARS),
                at: Timestamp::EPOCH + Duration::from_secs(f[3].parse().unwrap_or(0)),
                subject: cut(&f[4], SUBJECT_CHARS),
            })
            .collect())
    }

    pub fn message_body(&self, commit: &CommitId) -> Result<String> {
        name_ok(&commit.0)?;
        let body = out(
            &self.project,
            [
                "log",
                "--no-patch",
                "--no-show-signature",
                "--no-color",
                "--encoding=UTF-8",
                "--max-count=1",
                "--format=%b",
                &commit.0,
                "--",
            ],
            &[],
        )?;
        Ok(cut(&body, MESSAGE_CHARS))
    }

    pub fn reaches(&self, head: &CommitId, commit: &CommitId) -> Result<bool> {
        if !commit.is_full() {
            return Ok(false);
        }
        let spec = format!("{}^{{commit}}", commit.0);
        let o = run_raw(&self.project, ["rev-parse", "--verify", "-q", &spec], &[])?;
        let is_commit =
            o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == commit.0.as_str();
        if !is_commit {
            return Ok(false);
        }
        self.is_ancestor(commit, head)
    }

    pub fn empty_tree(&self) -> Result<CommitId> {
        out(
            &self.project,
            ["hash-object", "-t", "tree", "/dev/null"],
            &[],
        )
        .map(CommitId)
    }
}

fn cut(text: &str, chars: usize) -> String {
    match text.char_indices().nth(chars) {
        Some((at, _)) => format!("{}\u{2026}", &text[..at]),
        None => text.to_owned(),
    }
}
