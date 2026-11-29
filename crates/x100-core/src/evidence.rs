//! Evidence: a short recording of a task's work running, made by the daemon in a headless browser
//! on the builder's machine and kept as one of the project's files, linked to its task. A report
//! on work that changed the app's pages needs one, or says why there is none.

use serde::{Deserialize, Serialize};

use crate::id::{CommentId, EnvironmentId, EvidenceId, FileId, TaskId};
use crate::party::Party;

/// Kind of first-class evidence attached to a task and captured on an environment.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    /// Headless browser interaction recording (GIF).
    BrowserRecording { of: String, steps: Vec<Step> },
    /// Static screenshot of a page or UI state.
    Screenshot { of: String },
    /// Output log of a verification command or test run.
    CommandLog {
        command: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exit_code: Option<i32>,
    },
    /// Benchmark or evaluation metric (for example, optimization latency or throughput).
    Metric {
        name: String,
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
    },
    /// General file artifact attached as evidence.
    Artifact { media_type: String },
}

/// First-class evidence entity linked to a task, optionally to a comment, and to the environment
/// it was captured on.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EvidenceItem {
    pub id: EvidenceId,
    pub task: TaskId,
    /// The comment this evidence was posted with, if created atomically alongside one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<CommentId>,
    pub captured_on: EnvironmentId,
    pub by: Party,
    pub kind: EvidenceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<FileId>,
    pub summary: String,
}

/// Evidence attached atomically when posting a comment or reporting a task.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EvidenceDraft {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captured_on: Option<EnvironmentId>,
    pub kind: EvidenceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<FileId>,
    pub summary: String,
}

/// The most steps one recording plays.
pub const MAX_STEPS: usize = 30;
/// The longest a `wait` step pauses, in milliseconds.
pub const MAX_WAIT_MS: u32 = 5_000;
/// The most characters a `type` step types.
pub const MAX_TYPED: usize = 200;

/// What a recording file shows: which task's work, played from where, and how.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Evidence {
    pub task: TaskId,
    /// The address or page it was played from, as the agent named it.
    pub of: String,
    pub steps: Vec<Step>,
}

/// Where a recording starts.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    /// A server the project exposed on the builder's machine with `start_process` and a port, or a
    /// page under it.
    Url(String),
    /// A file in the agent's own working directory, such as `index.html`, served read-only by the
    /// daemon for the recording alone.
    Page(String),
}

impl Target {
    pub fn shown(&self) -> &str {
        match self {
            Target::Url(s) | Target::Page(s) => s,
        }
    }
}

/// One thing the browser does, as a person would, with a frame of the page after it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// Click the first element the CSS selector finds.
    Click(String),
    /// Click into the element and type `text`, a key at a time.
    Type { into: String, text: String },
    /// Press a key, such as `Enter` or `Tab`, on whatever has focus.
    Press(String),
    /// Pause, for an animation or a slow answer, in milliseconds.
    Wait(u32),
    /// Go to another path of the same address, such as `/` again to show a reload keeps the work.
    Visit(String),
}

impl Step {
    /// What it does, in words for the builder.
    pub fn describe(&self) -> String {
        match self {
            Step::Click(s) => format!("click {s}"),
            Step::Type { into, text } => format!("type \"{text}\" into {into}"),
            Step::Press(k) => format!("press {k}"),
            Step::Wait(ms) => format!("wait {ms} ms"),
            Step::Visit(p) => format!("open {p}"),
        }
    }

    /// Why it cannot be played, if it cannot.
    pub fn check(&self) -> Result<(), String> {
        match self {
            Step::Click(s) | Step::Type { into: s, .. } if s.trim().is_empty() => {
                Err("a click or a typing step needs a CSS selector".into())
            }
            Step::Type { text, .. } if text.chars().count() > MAX_TYPED => Err(format!(
                "a typing step types at most {MAX_TYPED} characters"
            )),
            Step::Press(k) if k.trim().is_empty() => Err("a key press needs a key".into()),
            Step::Wait(ms) if *ms > MAX_WAIT_MS => {
                Err(format!("a wait is at most {MAX_WAIT_MS} ms"))
            }
            Step::Visit(p) if !p.starts_with('/') => Err(format!(
                "a visit names a path of the same address, starting with /, not {p}"
            )),
            _ => Ok(()),
        }
    }
}

/// What a report says about the recordings of its work, as the daemon found them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shown {
    /// No recording, and the work changed no pages, so none was needed.
    #[default]
    Nothing,
    /// Recordings of the work, by the reporter or the agents under it, since the task opened.
    Recorded(Vec<FileId>),
    /// The work changed these pages and has no recording, for this reason.
    Missing { pages: Vec<String>, why: String },
}

/// Whether a changed file is part of what a person sees in a browser, so the work that changed it
/// needs a recording. Scripts alone are left out: a server's code is a script too.
pub fn is_page(path: &str) -> bool {
    const PAGES: [&str; 11] = [
        "html", "htm", "css", "scss", "sass", "less", "jsx", "tsx", "vue", "svelte", "astro",
    ];
    path.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty()
            && !stem.ends_with('/')
            && PAGES.contains(&ext.to_ascii_lowercase().as_str())
    })
}

/// Whether an evidence item shows inline in chat, beside the task that cites it (PRD-103): a
/// recording or a screenshot with a file the viewer can show. A command log, a metric or any
/// other kind stays on its task's card.
pub fn shows_inline(item: &EvidenceItem) -> bool {
    item.file.is_some()
        && matches!(
            item.kind,
            EvidenceKind::BrowserRecording { .. } | EvidenceKind::Screenshot { .. }
        )
}

/// The files of a task's evidence to show inline, each once and in the order given, so one file
/// posted with a report and again with a comment is one card.
pub fn inline_files<'a>(items: impl IntoIterator<Item = &'a EvidenceItem>) -> Vec<FileId> {
    let mut files: Vec<FileId> = Vec::new();
    for file in items
        .into_iter()
        .filter(|item| shows_inline(item))
        .filter_map(|item| item.file)
    {
        if !files.contains(&file) {
            files.push(file);
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_what_a_browser_shows() {
        for page in [
            "index.html",
            "site/mobile.css",
            "src/App.tsx",
            "src/Todo.VUE",
            "web/form.svelte",
        ] {
            assert!(is_page(page), "{page}");
        }
        for other in [
            "server.js",
            "app.ts",
            "README.md",
            "Cargo.toml",
            "html",
            "a/.css",
        ] {
            assert!(!is_page(other), "{other}");
        }
    }

    #[test]
    fn steps_are_checked_before_they_are_played() {
        assert!(Step::Click("#add".into()).check().is_ok());
        assert!(Step::Click(" ".into()).check().is_err());
        assert!(Step::Wait(MAX_WAIT_MS + 1).check().is_err());
        assert!(Step::Visit("http://elsewhere".into()).check().is_err());
        assert!(Step::Visit("/".into()).check().is_ok());
        let long = "x".repeat(MAX_TYPED + 1);
        assert!(
            Step::Type {
                into: "#t".into(),
                text: long
            }
            .check()
            .is_err()
        );
    }
}
