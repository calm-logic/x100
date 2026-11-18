//! Specs: the BRD, PRD and ADD, stored as Markdown in the project and written from the log.

use serde::{Deserialize, Serialize};

use crate::id::AgentId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpecKind {
    /// Business requirements, written by the CEO.
    Brd,
    /// Product requirements, written by the Product lead or the CEO.
    Prd,
    /// Architecture design, written by the Tech lead or the CEO.
    Add,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpecStatus {
    Draft,
    Approved,
}

/// One revision of one spec. The log holds every revision, so the Markdown files can be written
/// from it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SpecRevision {
    pub kind: SpecKind,
    pub author: AgentId,
    /// 1 for the first revision, counted by the daemon.
    pub revision: u32,
    pub status: SpecStatus,
    pub body: String,
}

impl SpecRevision {
    /// The text of each Markdown heading, in order.
    pub fn headings(&self) -> Vec<&str> {
        self.body
            .lines()
            .filter_map(|l| {
                let text = l.trim_start().strip_prefix('#')?;
                let text = text.trim_start_matches('#');
                // `#tag` is not a heading: Markdown needs the space.
                (text.starts_with(char::is_whitespace) && !text.trim().is_empty())
                    .then(|| text.trim())
            })
            .collect()
    }

    /// The heading `section` names, as this revision writes it.
    pub fn section(&self, section: &str) -> Option<&str> {
        let wanted = normal(section);
        self.headings().into_iter().find(|h| normal(h) == wanted)
    }
}

/// A heading as it is compared: the words alone, in lower case, so `## Sign-up  flow` and
/// `sign-up flow` name the same part.
fn normal(heading: &str) -> String {
    heading
        .trim_start_matches('#')
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The part of a spec a task serves: one of its sections, named by its heading, or the whole
/// document. A heading is matched by its words, so a revision that keeps a heading keeps every
/// task's link to it; one that renames or drops it leaves the link naming a part the spec no
/// longer has, which [`SpecPart::found_in`] tells.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SpecPart {
    pub spec: SpecKind,
    /// The heading, as the spec wrote it when the task was opened. `None` for the whole
    /// document, which is how the first task names the BRD it starts by writing.
    #[serde(default)]
    pub section: Option<String>,
}

impl SpecPart {
    /// Whether `latest`, the spec's latest revision, still has this part.
    pub fn found_in(&self, latest: &SpecRevision) -> bool {
        self.section
            .as_deref()
            .is_none_or(|s| latest.section(s).is_some())
    }
}

impl std::fmt::Display for SpecPart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let spec = match self.spec {
            SpecKind::Brd => "BRD",
            SpecKind::Prd => "PRD",
            SpecKind::Add => "ADD",
        };
        match &self.section {
            Some(s) => write!(f, "{spec}: {s}"),
            None => f.write_str(spec),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(body: &str) -> SpecRevision {
        SpecRevision {
            kind: SpecKind::Brd,
            author: AgentId::from_u128(1),
            revision: 1,
            status: SpecStatus::Draft,
            body: body.into(),
        }
    }

    #[test]
    fn a_section_is_named_by_its_headings_words() {
        let s = spec("# Fernleaf\nIntro.\n\n## Sign-up  flow\nText\n#tag is not one\n###\n");
        assert_eq!(s.headings(), ["Fernleaf", "Sign-up  flow"]);
        assert_eq!(s.section("sign-up flow"), Some("Sign-up  flow"));
        assert_eq!(s.section("## Sign-up flow"), Some("Sign-up  flow"));
        assert_eq!(s.section("Checkout"), None);
    }

    #[test]
    fn a_revision_that_drops_a_heading_leaves_the_link_unfound() {
        let part = SpecPart {
            spec: SpecKind::Brd,
            section: Some("Waitlist".into()),
        };
        assert!(part.found_in(&spec("# BRD\n## Waitlist\n")));
        assert!(!part.found_in(&spec("# BRD\n## Launch\n")));
        let whole = SpecPart {
            spec: SpecKind::Brd,
            section: None,
        };
        assert!(whole.found_in(&spec("no headings at all")));
    }

    #[test]
    fn a_spec_part_stored_without_a_section_names_the_whole_document() {
        let part: SpecPart = serde_json::from_str(r#"{"spec":"brd"}"#).unwrap();
        assert_eq!(
            part,
            SpecPart {
                spec: SpecKind::Brd,
                section: None,
            }
        );
        assert_eq!(part.to_string(), "BRD");
    }
}
