use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use serde::{Deserialize, Serialize};
use unicode_general_category::{GeneralCategory, get_general_category};

use crate::git::CommitId;
use crate::id::TaskId;

pub const SPEC_DIR: &str = "specs";

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SpecLink(String);

impl SpecLink {
    pub fn parse(text: &str) -> Result<SpecLink, String> {
        let (path, anchor) = text
            .split_once('#')
            .ok_or_else(|| format!("`{text}` is not `path#anchor`: it names no heading"))?;
        if anchor.is_empty() || anchor.chars().any(|c| c.is_whitespace() || c == '#') {
            return Err(format!(
                "`{text}` names no heading: the anchor after `#` is one word, as GitHub writes it"
            ));
        }
        file_path(path).map_err(|why| format!("`{text}`: {why}"))?;
        Ok(SpecLink(text.to_owned()))
    }

    pub fn path(&self) -> &str {
        self.0.split_once('#').map_or(&self.0, |(p, _)| p)
    }

    pub fn anchor(&self) -> &str {
        self.0.split_once('#').map_or("", |(_, a)| a)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for SpecLink {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        SpecLink::parse(&text)
    }
}

impl From<SpecLink> for String {
    fn from(link: SpecLink) -> String {
        link.0
    }
}

impl std::fmt::Display for SpecLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

pub fn file_path(path: &str) -> Result<(), String> {
    if path.is_empty() || path.starts_with('/') || path.contains('\\') {
        return Err("the path is relative to the repository's root".into());
    }
    if path
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err("the path names each folder on the way, with no `.` or `..`".into());
    }
    if !path.ends_with(".md") {
        return Err("a spec is a Markdown file, ending in `.md`".into());
    }
    Ok(())
}

pub fn spec_dir(text: &str) -> Result<String, String> {
    let dir = text.trim().trim_end_matches('/');
    if dir.is_empty()
        || dir.starts_with('/')
        || dir.contains('\\')
        || dir
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == "..")
    {
        return Err(format!(
            "`{text}` is not a folder of the repository: name it from the root, like `specs` or \
             `docs/specs`"
        ));
    }
    Ok(dir.to_owned())
}

pub fn under(dir: &str, path: &str) -> bool {
    path.strip_prefix(dir)
        .and_then(|rest| rest.strip_prefix('/'))
        .is_some_and(|rest| !rest.is_empty())
        && file_path(path).is_ok()
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Heading {
    pub level: u8,
    pub text: String,
    pub anchor: String,
    pub line: usize,
}

pub fn headings(markdown: &str) -> Vec<Heading> {
    let mut out: Vec<Heading> = Vec::new();
    let mut open: Option<(u8, usize, String)> = None;
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES;
    for (event, at) in Parser::new_ext(markdown, options).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                let line = markdown[..at.start].matches('\n').count();
                open = Some((level as u8, line, String::new()));
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((level, line, text)) = open.take() {
                    push_heading(&mut out, level, line, text.trim());
                }
            }
            Event::Text(t) | Event::Code(t) => {
                if let Some((.., text)) = open.as_mut() {
                    text.push_str(&t);
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some((.., text)) = open.as_mut() {
                    text.push(' ');
                }
            }
            _ => {}
        }
    }
    out
}

fn push_heading(out: &mut Vec<Heading>, level: u8, line: usize, text: &str) {
    let base = slug(text);
    let taken = |a: &str| out.iter().any(|h| h.anchor == a);
    let anchor = match taken(&base) {
        false => base,
        true => (1..)
            .map(|n| format!("{base}-{n}"))
            .find(|a| !taken(a))
            .expect("a free number"),
    };
    out.push(Heading {
        level,
        text: text.to_owned(),
        anchor,
        line,
    });
}

pub fn slug(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            '-' => Some('-'),
            c if kept(c) => Some(c),
            _ => None,
        })
        .collect()
}

fn kept(c: char) -> bool {
    use GeneralCategory as G;
    matches!(
        get_general_category(c),
        G::UppercaseLetter
            | G::LowercaseLetter
            | G::TitlecaseLetter
            | G::ModifierLetter
            | G::OtherLetter
            | G::NonspacingMark
            | G::SpacingMark
            | G::EnclosingMark
            | G::DecimalNumber
            | G::LetterNumber
            | G::OtherNumber
            | G::ConnectorPunctuation
    )
}

pub fn find<'a>(headings: &'a [Heading], anchor: &str) -> Option<&'a Heading> {
    let wanted = anchor.to_lowercase();
    if let Some(exact) = headings.iter().find(|h| h.anchor == wanted) {
        return Some(exact);
    }
    match code_matches(headings, &wanted)[..] {
        [one] => Some(one),
        _ => None,
    }
}

pub fn heading_index(markdown: &str, anchor: &str) -> Option<usize> {
    let all = headings(markdown);
    let found = find(&all, anchor)?;
    all.iter().position(|h| h == found)
}

pub fn code_matches<'a>(headings: &'a [Heading], anchor: &str) -> Vec<&'a Heading> {
    let wanted = anchor.to_lowercase();
    headings
        .iter()
        .filter(|h| starts_with_code(&h.text, &wanted))
        .collect()
}

fn starts_with_code(text: &str, code: &str) -> bool {
    if !is_code(code) {
        return false;
    }
    let text = text.to_lowercase();
    let Some(after) = text.trim_start().strip_prefix(code) else {
        return false;
    };
    after.is_empty() || after.starts_with(['-', ':', ' '])
}

fn is_code(anchor: &str) -> bool {
    let Some((letters, digits)) = anchor.split_once('-') else {
        return false;
    };
    !letters.is_empty()
        && !digits.is_empty()
        && letters.chars().all(|c| c.is_alphabetic())
        && digits.chars().all(|c| c.is_ascii_digit())
}

pub fn nearest<'a>(headings: &'a [Heading], anchor: &str) -> Vec<&'a Heading> {
    let wanted = squashed(anchor);
    let mut scored: Vec<(usize, usize, &Heading)> = headings
        .iter()
        .enumerate()
        .map(|(n, h)| (distance(&wanted, &squashed(&h.anchor)), n, h))
        .collect();
    scored.sort_by_key(|(d, n, _)| (*d, *n));
    scored.into_iter().take(5).map(|(_, _, h)| h).collect()
}

fn squashed(text: &str) -> Vec<char> {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn distance(a: &[char], b: &[char]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut last = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let next = (last + usize::from(ca != cb))
                .min(row[j] + 1)
                .min(row[j + 1] + 1);
            last = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

pub fn offered(headings: &[Heading], anchor: &str) -> String {
    let shared = code_matches(headings, anchor);
    if shared.len() > 1 {
        let named: Vec<String> = shared
            .iter()
            .map(|h| format!("`#{}` ({})", h.anchor, h.text))
            .collect();
        return format!(
            "`#{anchor}` begins {} headings: {}. Link one by its whole anchor.",
            shared.len(),
            named.join(", ")
        );
    }
    let near: Vec<String> = nearest(headings, anchor)
        .into_iter()
        .map(|h| format!("`#{}` ({})", h.anchor, h.text))
        .collect();
    match near.is_empty() {
        true => "It has no headings.".into(),
        false => format!("Its nearest headings: {}.", near.join(", ")),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecList {
    pub dir: String,
    pub commit: Option<CommitId>,
    pub files: Vec<SpecFile>,
    pub missing: Vec<MissingLink>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecFile {
    pub path: String,
    pub headings: Vec<ListedHeading>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListedHeading {
    pub level: u8,
    pub text: String,
    pub anchor: String,
    pub tasks: Vec<TaskId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingLink {
    pub task: TaskId,
    pub link: SpecLink,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecText {
    pub path: String,
    pub commit: CommitId,
    pub text: String,
}

impl SpecList {
    pub fn is_missing(&self, task: TaskId, link: &SpecLink) -> bool {
        self.missing
            .iter()
            .any(|m| m.task == task && m.link == *link)
    }
}

pub fn listed<'a>(
    dir: &str,
    commit: Option<CommitId>,
    files: impl IntoIterator<Item = (String, String)>,
    links: impl IntoIterator<Item = (TaskId, &'a SpecLink)>,
) -> SpecList {
    let mut read: Vec<(String, Vec<Heading>, Vec<Vec<TaskId>>)> = files
        .into_iter()
        .map(|(path, text)| {
            let hs = headings(&text);
            let tasks = vec![Vec::new(); hs.len()];
            (path, hs, tasks)
        })
        .collect();
    read.sort_by(|a, b| a.0.cmp(&b.0));
    let mut missing = Vec::new();
    for (task, link) in links {
        let at = read
            .iter_mut()
            .find(|(path, ..)| path == link.path())
            .and_then(|(_, hs, tasks)| {
                let found = find(hs, link.anchor())?;
                let n = hs.iter().position(|h| h == found)?;
                Some(&mut tasks[n])
            });
        match at {
            Some(tasks) if !tasks.contains(&task) => tasks.push(task),
            Some(_) => {}
            None => missing.push(MissingLink {
                task,
                link: link.clone(),
            }),
        }
    }
    let files = read
        .into_iter()
        .map(|(path, hs, tasks)| SpecFile {
            path,
            headings: hs
                .into_iter()
                .zip(tasks)
                .map(|(h, tasks)| ListedHeading {
                    level: h.level,
                    text: h.text,
                    anchor: h.anchor,
                    tasks,
                })
                .collect(),
        })
        .collect();
    SpecList {
        dir: dir.to_owned(),
        commit,
        files,
        missing,
    }
}
