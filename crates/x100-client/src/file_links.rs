use std::ops::Range;

use x100_core::fold::ProjectState;
use x100_core::git::CommitId;
use x100_core::repo_file::CREDENTIAL_REFUSAL;
use x100_proto::ReadFrom;

use crate::ClientError;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FileLink {
    pub path: String,
    pub line: Option<u32>,
    pub col: Option<u32>,
    pub heading: Option<String>,
}

const SCHEMES: [&str; 4] = ["http:", "https:", "mailto:", "ftp:"];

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
    if CommitId::may_be_short(text) {
        return link(text, None, None);
    }
    if let Some((path, part)) = text.split_once('#') {
        let first = part.split('-').next().unwrap_or(part);
        if let Some(Ok(line)) = first.strip_prefix('L').map(str::parse) {
            return link(path, Some(line), None);
        }
        let path = path.trim();
        return (!part.is_empty() && !path.contains(char::is_whitespace)).then(|| FileLink {
            path: path.to_owned(),
            line: None,
            col: None,
            heading: Some(part.to_owned()),
        });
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
        heading: None,
    })
}

pub fn beside(document: &str, path: &str) -> Option<String> {
    if path.is_empty() || path.starts_with(['/', '~']) {
        return None;
    }
    let folder = document.rsplit_once('/').map_or("", |(folder, _)| folder);
    let mut parts: Vec<&str> = folder.split('/').filter(|p| !p.is_empty()).collect();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

pub fn addresses(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find("://").map(|i| from + i) {
        from = at + 3;
        let scheme = ["https", "http"]
            .into_iter()
            .find(|s| text[..at].ends_with(s));
        let Some(start) = scheme.map(|s| at - s.len()) else {
            continue;
        };
        let before = text[..start].chars().next_back();
        if before.is_some_and(char::is_alphanumeric) {
            continue;
        }
        let end = text[from..]
            .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`' | '|' | '\\'))
            .map_or(text.len(), |i| from + i);
        let address = trimmed(&text[start..end]);
        let host = text[from..start + address.len().max(from - start)]
            .chars()
            .next();
        if host.is_some_and(|c| c.is_alphanumeric() || c == '[') {
            found.push(start..start + address.len());
            from = start + address.len();
        }
    }
    found
}

fn trimmed(address: &str) -> &str {
    let mut left = address;
    while let Some(last) = left.chars().next_back() {
        let is_unopened = |open: char, close: char| {
            last == close && left.matches(close).count() > left.matches(open).count()
        };
        let is_outside = matches!(last, '.' | ',' | ':' | ';' | '!' | '?' | '\'' | '*' | '_')
            || is_unopened('(', ')')
            || is_unopened('[', ']');
        if !is_outside {
            break;
        }
        left = &left[..left.len() - last.len_utf8()];
    }
    left
}

fn path_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '~' | '@' | '+' | ':' | '#')
}

pub fn names_commit(link: &FileLink) -> bool {
    link.line.is_none() && link.heading.is_none() && CommitId::may_be_short(&link.path)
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
        if let Some(link) = target(word).filter(|l| looks_like_path(&l.path) || names_commit(l)) {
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
        ReadFrom::Run { agent, run } => {
            let name = p.map_or_else(|| agent.to_string(), |p| p.name_of(*agent));
            format!("{name}'s worktree for {run}, as it is now")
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
            heading: None,
        }
    }

    #[test]
    fn web_addresses_are_found_in_prose_without_what_ends_the_sentence() {
        let found = |text: &str| -> Vec<String> {
            addresses(text)
                .into_iter()
                .map(|r| text[r].to_owned())
                .collect()
        };
        assert_eq!(
            found("See http://localhost:5173/a_b?x=1&y=2#z, then (https://a.test/b)."),
            ["http://localhost:5173/a_b?x=1&y=2#z", "https://a.test/b"]
        );
        assert_eq!(
            found("https://a.test/x_(y) and é https://b.test/é!"),
            ["https://a.test/x_(y)", "https://b.test/é"]
        );
        assert_eq!(found("http://[::1]:80/"), ["http://[::1]:80/"]);
        for none in [
            "http://",
            "http://.",
            "xhttp://a.test",
            "ftp://a.test",
            "src/main.rs",
            "://",
        ] {
            assert_eq!(found(none), [""; 0], "{none}");
        }
    }

    #[test]
    fn a_target_may_name_a_heading_of_a_file_or_of_the_document_it_is_in() {
        let heading = |path: &str, heading: &str| FileLink {
            heading: Some(heading.into()),
            ..link(path, None, None)
        };
        assert_eq!(
            target("docs/a.md#later"),
            Some(heading("docs/a.md", "later"))
        );
        assert_eq!(target("#later"), Some(heading("", "later")));
        assert_eq!(target("a.md#Lists"), Some(heading("a.md", "Lists")));
        assert_eq!(target("a.md#"), None);
    }

    #[test]
    fn a_link_in_a_document_starts_at_its_folder_and_never_leaves_the_project() {
        let beside = |path| beside("docs/guide/start.md", path);
        assert_eq!(beside("README.md").as_deref(), Some("docs/guide/README.md"));
        assert_eq!(beside("./a/b.md").as_deref(), Some("docs/guide/a/b.md"));
        assert_eq!(beside("../other.md").as_deref(), Some("docs/other.md"));
        assert_eq!(beside("../../README.md").as_deref(), Some("README.md"));
        assert_eq!(beside("../../../etc/passwd"), None);
        assert_eq!(beside("/etc/passwd"), None);
        assert_eq!(beside(""), None);
        assert_eq!(super::beside("README.md", "a.md").as_deref(), Some("a.md"));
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

    #[test]
    fn a_commit_id_is_a_candidate_from_seven_digits_up_and_a_number_with_a_line_is_not() {
        let text = "Landed as 148e1e8 and 1482138, not 148e1e or 148E1E8 or 148e1e8:3.";
        let found: Vec<(&str, bool)> = bare(text)
            .into_iter()
            .map(|(r, l)| (&text[r], names_commit(&l)))
            .collect();
        assert_eq!(found, [("148e1e8", true), ("1482138", true)]);
    }
}
