//! The start pack's account of the agent's work since its task began: every changed file with its
//! line counts, and hunks only for the files worth reading, within a budget.
//!
//! A worktree can hold a vendored library or a generated bundle, and a patch of one is megabytes
//! that no model can use and no provider will accept. The list says everything changed; the
//! hunks are for text the agent wrote.

use std::collections::HashMap;
use std::fmt::Write as _;

use x100_store::git::{Change, ChangeKind, Diff};

/// The most files the list names; a change touching more says how many it leaves out.
const LISTED_FILES: usize = 300;

/// Directories whose contents the agent did not write.
const THIRD_PARTY_DIRS: &[&str] = &["vendor", "node_modules", "third_party", "third-party"];

const GENERATED_SUFFIXES: &[&str] = &[".min.js", ".min.css", ".map", ".lock", ".lockb"];

const GENERATED_NAMES: &[&str] = &["package-lock.json", "go.sum", "npm-shrinkwrap.json"];

/// Why a file's hunks are left out, or `None` when they may be shown.
fn skip_reason(path: &str, binary: bool) -> Option<&'static str> {
    if binary {
        return Some("binary");
    }
    let mut parts = path.split('/');
    let name = parts.next_back().unwrap_or(path);
    if parts.any(|d| THIRD_PARTY_DIRS.contains(&d)) {
        return Some("vendored or third-party");
    }
    if GENERATED_NAMES.contains(&name) || GENERATED_SUFFIXES.iter().any(|s| name.ends_with(s)) {
        return Some("generated or minified");
    }
    None
}

struct Chunk<'a> {
    text: &'a str,
    added: usize,
    removed: usize,
    binary: bool,
}

/// The patch split per file, keyed by its `a/<path> b/<path>` header. The diff is taken with no
/// renames, so both names are the path.
fn chunks(patch: &str) -> HashMap<&str, Chunk<'_>> {
    let mut starts: Vec<usize> = patch
        .match_indices("diff --git ")
        .filter(|(i, _)| *i == 0 || patch.as_bytes()[i - 1] == b'\n')
        .map(|(i, _)| i)
        .collect();
    starts.push(patch.len());
    let mut out = HashMap::new();
    for w in starts.windows(2) {
        let text = &patch[w[0]..w[1]];
        let header = text["diff --git ".len()..].lines().next().unwrap_or("");
        let (mut added, mut removed) = (0, 0);
        let mut binary = false;
        for line in text.lines().skip(1) {
            if line.starts_with("Binary files") || line.starts_with("GIT binary patch") {
                binary = true;
            } else if line.starts_with('+') && !line.starts_with("+++") {
                added += 1;
            } else if line.starts_with('-') && !line.starts_with("---") {
                removed += 1;
            }
        }
        out.insert(
            header,
            Chunk {
                text,
                added,
                removed,
                binary,
            },
        );
    }
    out
}

/// Cuts `s` to at most `max` bytes at a character boundary.
pub(super) fn cut(s: &str, max: usize) -> &str {
    let mut end = max.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// The section's text: the file list, then the hunks that fit in `budget` bytes. `base` is what
/// the agent can diff against itself for the rest.
pub(super) fn section(diff: &Diff, base: &str, budget: usize) -> String {
    let chunks = chunks(&diff.patch);
    let chunk_of = |c: &Change| chunks.get(format!("a/{0} b/{0}", c.path).as_str());
    let mut out = String::new();
    for c in diff.files.iter().take(LISTED_FILES) {
        let _ = write!(out, "{:?} {}", c.kind, c.path);
        match chunk_of(c) {
            Some(k) if k.binary => out.push_str(" (binary)"),
            Some(k) => {
                let _ = write!(out, " (+{} -{})", k.added, k.removed);
            }
            None => {}
        }
        if let Some(why) = chunk_of(c).and_then(|k| skip_reason(&c.path, k.binary)) {
            let _ = write!(out, " [hunks skipped: {why}]");
        }
        out.push('\n');
    }
    if diff.files.len() > LISTED_FILES {
        let _ = writeln!(
            out,
            "and {} more changed files not listed",
            diff.files.len() - LISTED_FILES
        );
    }
    let how = format!("run `git diff {base}` in your working directory");
    let mut omitted = false;
    let mut room = budget.saturating_sub(out.len() + how.len() + 200);
    let mut hunks = String::new();
    for c in &diff.files {
        let Some(k) = chunk_of(c) else { continue };
        if skip_reason(&c.path, k.binary).is_some() || c.kind == ChangeKind::Deleted {
            continue;
        }
        if k.text.len() + 1 > room {
            omitted = true;
            continue;
        }
        room -= k.text.len() + 1;
        hunks.push('\n');
        hunks.push_str(k.text.trim_end());
        hunks.push('\n');
    }
    out.push_str(&hunks);
    if omitted {
        let _ = writeln!(
            out,
            "\n[some hunks are not shown because they do not fit here; to see them, {how}]"
        );
    }
    if out.len() > budget {
        let kept = cut(&out, budget.saturating_sub(how.len() + 80)).len();
        out.truncate(kept);
        let _ = write!(out, "\n[cut; to see everything, {how}]\n");
    }
    out
}
