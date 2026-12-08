use serde::{Deserialize, Serialize};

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
}

pub fn headings(markdown: &str) -> Vec<Heading> {
    let mut out: Vec<Heading> = Vec::new();
    let mut fence: Option<char> = None;
    for line in markdown.lines() {
        let trimmed = line.trim_start();
        if let Some(mark) = fence_mark(trimmed) {
            fence = match fence {
                Some(open) if open == mark => None,
                None => Some(mark),
                open => open,
            };
            continue;
        }
        if fence.is_some() || line.len() - trimmed.len() > 3 {
            continue;
        }
        let Some((level, text)) = heading(trimmed) else {
            continue;
        };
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
        });
    }
    out
}

fn fence_mark(trimmed: &str) -> Option<char> {
    ['`', '~']
        .into_iter()
        .find(|c| trimmed.starts_with(&String::from(*c).repeat(3)))
}

fn heading(trimmed: &str) -> Option<(u8, &str)> {
    let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    let text = rest.trim().trim_end_matches('#').trim_end();
    (!text.is_empty()).then_some((hashes as u8, text))
}

pub fn slug(text: &str) -> String {
    plain(text)
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find("](").zip(after.find(')')) {
            Some((close, end)) if close < end => {
                out.push_str(&after[..close]);
                rest = &after[end + 1..];
            }
            _ => {
                out.push('[');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.replace(['*', '`'], "")
}

pub fn find<'a>(headings: &'a [Heading], anchor: &str) -> Option<&'a Heading> {
    let wanted = anchor.to_lowercase();
    headings
        .iter()
        .find(|h| h.anchor == wanted)
        .or_else(|| headings.iter().find(|h| starts_with_code(&h.text, &wanted)))
}

fn starts_with_code(text: &str, code: &str) -> bool {
    if !is_code(code) {
        return false;
    }
    let text = plain(text).to_lowercase();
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
