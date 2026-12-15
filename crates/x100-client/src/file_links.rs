use std::collections::BTreeSet;
use std::ops::Range;

use x100_core::fold::{ProjectPart, ProjectState};
use x100_core::repo_file::CREDENTIAL_REFUSAL;
use x100_proto::ReadFrom;

use crate::ClientError;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FileLink {
    pub path: String,
    pub line: Option<u32>,
    pub col: Option<u32>,
}

const SCHEMES: [&str; 4] = ["http:", "https:", "mailto:", "ftp:"];

pub fn may_bring_files(parts: &BTreeSet<ProjectPart>) -> bool {
    [ProjectPart::Chat, ProjectPart::Team, ProjectPart::Tasks]
        .iter()
        .any(|p| parts.contains(p))
}

pub fn is_web(target: &str) -> bool {
    target.split_once(':').is_some_and(|(scheme, _)| {
        ["http", "https", "mailto"]
            .iter()
            .any(|s| scheme.eq_ignore_ascii_case(s))
    })
}

pub fn target(text: &str) -> Option<FileLink> {
    let text = text.trim();
    let text = text.strip_prefix("file://").unwrap_or(text);
    if text.is_empty() || SCHEMES.iter().any(|s| text.starts_with(s)) || text.contains("://") {
        return None;
    }
    if let Some((path, line)) = text.split_once("#L") {
        let line = line.split('-').next()?.parse().ok()?;
        return link(path, Some(line), None);
    }
    let mut parts = text.rsplitn(3, ':');
    let last = parts.next()?;
    let Ok(last_n) = last.parse::<u32>() else {
        return link(text, None, None);
    };
    match (parts.next(), parts.next()) {
        (Some(mid), Some(path)) => match mid.parse::<u32>() {
            Ok(line) => link(path, Some(line), Some(last_n)),
            Err(_) => link(&format!("{path}:{mid}"), Some(last_n), None),
        },
        (Some(path), None) => link(path, Some(last_n), None),
        _ => None,
    }
}

fn link(path: &str, line: Option<u32>, col: Option<u32>) -> Option<FileLink> {
    let path = path.trim();
    (!path.is_empty() && !path.contains(char::is_whitespace)).then(|| FileLink {
        path: path.to_owned(),
        line: line.filter(|n| *n > 0),
        col: col.filter(|n| *n > 0),
    })
}

fn path_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '~' | '@' | '+' | ':' | '#')
}

fn looks_like_path(path: &str) -> bool {
    let base = path.rsplit('/').next().unwrap_or(path);
    let named_file = base.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty()
            && (1..=10).contains(&ext.len())
            && ext.chars().all(|c| c.is_ascii_alphanumeric())
            && ext.chars().any(|c| c.is_ascii_alphabetic())
    });
    let nested = path.contains('/') && !base.is_empty() && !path.starts_with("//");
    (named_file || nested) && !path.starts_with('@') && path.chars().any(char::is_alphabetic)
}

pub fn bare(text: &str) -> Vec<(Range<usize>, FileLink)> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let Some(start) = rest.find(path_char) else {
            break;
        };
        let start = at + start;
        let len = text[start..]
            .find(|c: char| !path_char(c))
            .unwrap_or(text.len() - start);
        let end = start + len;
        at = end.max(start + 1);
        let before = text[..start].chars().next_back();
        if before.is_some_and(|c| c.is_alphanumeric() || c == '\\') {
            continue;
        }
        let word = text[start..end].trim_end_matches(['.', ':', ',', '#']);
        let word_end = start + word.len();
        if text[word_end..].starts_with("://") || word.contains("://") {
            at = text[at..]
                .find(char::is_whitespace)
                .map_or(text.len(), |i| at + i);
            continue;
        }
        if let Some(link) = target(word).filter(|l| looks_like_path(&l.path)) {
            found.push((start..word_end, link));
        }
    }
    found
}

pub fn refusal(e: &ClientError) -> String {
    match e {
        ClientError::Rpc(e) if e.message.starts_with(CREDENTIAL_REFUSAL) => {
            format!("{CREDENTIAL_REFUSAL}.")
        }
        ClientError::Rpc(e) => e.message.clone(),
        other => other.to_string(),
    }
}

pub fn origin(read_from: &ReadFrom, p: Option<&ProjectState>) -> String {
    match read_from {
        ReadFrom::Main { commit } => format!("main at {}", &commit.0[..commit.0.len().min(8)]),
        ReadFrom::Worktree { agent } => {
            let name = p.map_or_else(|| agent.to_string(), |p| p.name_of(*agent));
            format!("{name}'s worktree, as it is now")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(path: &str, line: Option<u32>, col: Option<u32>) -> FileLink {
        FileLink {
            path: path.into(),
            line,
            col,
        }
    }

    #[test]
    fn a_target_may_carry_a_line_and_a_column() {
        assert_eq!(target("src/main.rs"), Some(link("src/main.rs", None, None)));
        assert_eq!(
            target("src/main.rs:42"),
            Some(link("src/main.rs", Some(42), None))
        );
        assert_eq!(
            target("src/main.rs:42:7"),
            Some(link("src/main.rs", Some(42), Some(7)))
        );
        assert_eq!(
            target("docs/a.md#L12-L20"),
            Some(link("docs/a.md", Some(12), None))
        );
        assert_eq!(
            target("/home/ada/x/src/lib.rs:3"),
            Some(link("/home/ada/x/src/lib.rs", Some(3), None))
        );
        assert_eq!(target("https://x100.dev/a.md"), None);
        assert_eq!(target("mailto:ada@x.dev"), None);
        assert_eq!(target(""), None);
    }

    #[test]
    fn only_web_and_mail_addresses_are_for_the_browser() {
        for web in ["https://x100.dev", "HTTP://x100.dev", "mailto:ada@x.dev"] {
            assert!(is_web(web), "{web}");
        }
        for not in [
            "specs/a.md:1",
            "calc.exe",
            "C:/x.exe",
            "file:///C:/x.exe",
            "//host/x.exe",
            "ms-settings:",
            "",
        ] {
            assert!(!is_web(not), "{not}");
        }
    }

    #[test]
    fn what_may_be_a_path_is_a_candidate_with_its_line_and_urls_versions_and_packages_are_not() {
        let text = "I changed src/main.rs:12 and `README.md`, see /home/ada/x/web/app.ts:3:9. \
                    Version 1.2 and e.g. or https://x100.dev/docs/a.md are not files; \
                    neither is @types/node nor and/or... but Cargo.toml is.";
        let found: Vec<(&str, FileLink)> =
            bare(text).into_iter().map(|(r, l)| (&text[r], l)).collect();
        assert_eq!(
            found,
            [
                ("src/main.rs:12", link("src/main.rs", Some(12), None)),
                ("README.md", link("README.md", None, None)),
                (
                    "/home/ada/x/web/app.ts:3:9",
                    link("/home/ada/x/web/app.ts", Some(3), Some(9))
                ),
                ("e.g", link("e.g", None, None)),
                ("and/or", link("and/or", None, None)),
                ("Cargo.toml", link("Cargo.toml", None, None)),
            ]
        );
    }
}
