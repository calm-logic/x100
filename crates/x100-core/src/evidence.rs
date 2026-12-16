use serde::{Deserialize, Serialize};

use crate::id::{CommentId, EnvironmentId, EvidenceId, FileId, TaskId};
use crate::party::Party;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    BrowserRecording {
        of: String,
        steps: Vec<Step>,
    },
    Screenshot {
        of: String,
    },
    CommandLog {
        command: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exit_code: Option<i32>,
    },
    Metric {
        name: String,
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
    },
    EnvironmentHttp(Box<crate::environment::http::HttpEvidence>),
    Artifact {
        media_type: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EvidenceItem {
    pub id: EvidenceId,
    pub task: TaskId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<CommentId>,
    pub captured_on: EnvironmentId,
    pub by: Party,
    pub kind: EvidenceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<FileId>,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EvidenceDraft {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captured_on: Option<EnvironmentId>,
    pub kind: EvidenceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<FileId>,
    pub summary: String,
}

pub const MAX_STEPS: usize = 30;
pub const MAX_WAIT_MS: u32 = 5_000;
pub(crate) const MAX_TYPED: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Evidence {
    pub task: TaskId,
    pub of: String,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Url(String),
    Page(String),
}

impl Target {
    pub fn shown(&self) -> &str {
        match self {
            Target::Url(s) | Target::Page(s) => s,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Viewport { width: u32, height: u32 },
    Click(String),
    Type { into: String, text: String },
    Press(String),
    Wait(u32),
    Visit(String),
}

impl Step {
    pub fn describe(&self) -> String {
        match self {
            Step::Viewport { width, height } => format!("viewport {width}×{height}"),
            Step::Click(s) => format!("click {s}"),
            Step::Type { into, text } => format!("type \"{text}\" into {into}"),
            Step::Press(k) => format!("press {k}"),
            Step::Wait(ms) => format!("wait {ms} ms"),
            Step::Visit(p) => format!("open {p}"),
        }
    }

    pub fn check(&self) -> Result<(), String> {
        match self {
            Step::Viewport { width, height }
                if !(240..=1920).contains(width) || !(240..=1200).contains(height) =>
            {
                Err("viewport width must be 240 to 1920 and height 240 to 1200".into())
            }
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

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shown {
    #[default]
    Nothing,
    Recorded(Vec<FileId>),
    Missing {
        pages: Vec<String>,
        why: String,
    },
}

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
