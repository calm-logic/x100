//! Specs: the BRD, PRD and ADD, stored as Markdown in the project and written from the log.

use serde::{Deserialize, Serialize};

use crate::id::{AgentId, SpecDocId, SpecId};

/// A first-class specification document belonging to a project (0..* per project).
/// Owned and edited exclusively by the chief; other workers read, comment, and @mention.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SpecDocument {
    pub id: SpecDocId,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub status: SpecStatus,
    pub author: Option<AgentId>,
    /// 1 for the first revision, incremented by the daemon on each update.
    pub revision: u32,
}

/// A first-class individual specification inside a [`SpecDocument`] (0..* per document).
/// Supports a free-form up-to-2-tier taxonomy (`category` and optional `subcategory`), explicit
/// `order` for reordering, and its own comment thread via `Target::Spec(SpecId)`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Specification {
    pub id: SpecId,
    pub doc: SpecDocId,
    /// Optional short requirement code such as `REQ-1` or `AUTH-2`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    pub title: String,
    pub body: String,
    /// Free-form tier-1 category within its document.
    pub category: String,
    /// Optional free-form tier-2 subcategory within `category`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subcategory: Option<String>,
    /// Sort order within its document/category.
    #[serde(default)]
    pub order: u32,
    pub status: SpecStatus,
    pub author: Option<AgentId>,
    pub revision: u32,
}

impl Specification {
    /// Deterministic id used when synthesizing first-class specs from a legacy Markdown revision.
    pub fn legacy_id(doc: SpecDocId, key: &str) -> SpecId {
        let mut h: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
        for b in doc.ulid().0.to_be_bytes().iter().chain(key.as_bytes()) {
            h ^= u128::from(*b);
            h = h.wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
        }
        SpecId::from_u128(h.max(1))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpecKind {
    /// Business requirements, owned and updated by the chief.
    Brd,
    /// Product requirements, updated by the chief (with proposals from leads).
    Prd,
    /// Architecture design, updated by the chief (with proposals from leads).
    Add,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpecStatus {
    Draft,
    Approved,
    Withdrawn,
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

/// One linkable and commentable line item in a spec's Markdown body (a numbered, lettered, or
/// bulleted list item).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SpecItem<'a> {
    /// The nearest Markdown heading above this item, if any.
    pub section: Option<&'a str>,
    /// The list marker when numbered or lettered (e.g. `1.`, `a)`, `2.1.`), or `None` for bullets.
    pub marker: Option<&'a str>,
    /// The item's text, with its list marker and optional task-list checkbox stripped.
    pub text: &'a str,
    /// Optional explicit requirement code at the start of the item, such as `BRD-1` or `PRD-02`.
    pub code: Option<&'a str>,
    /// 1-based line number in the spec's Markdown body.
    pub line: usize,
}

impl SpecItem<'_> {
    /// Stable canonical key for commenting on this spec item.
    ///
    /// Uses the explicit requirement code (e.g. `BRD-1`) when present so comment threads survive
    /// rewording; otherwise scopes the trimmed text under its section heading.
    pub fn key(&self) -> String {
        if let Some(code) = self.code {
            return code.to_owned();
        }
        let clipped = clip_key(self.text);
        match self.section {
            Some(sec) => format!("{sec} > {clipped}"),
            None => clipped,
        }
    }
}

fn clip_key(text: &str) -> String {
    let trimmed = text.trim();
    match trimmed.char_indices().nth(120) {
        Some((end, _)) => trimmed[..end].trim_end().to_owned(),
        None => trimmed.to_owned(),
    }
}

/// Why looking up a line item in a spec did not pick one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemLookupError<'a> {
    NotFound,
    Ambiguous(Vec<SpecItem<'a>>),
}

impl SpecRevision {
    /// The text of each Markdown heading, in order, skipping fenced code blocks.
    pub fn headings(&self) -> Vec<&str> {
        self.headings_at().into_iter().map(|(_, h)| h).collect()
    }

    /// Each Markdown heading with the number of its line (the first is 1), in order.
    pub fn headings_at(&self) -> Vec<(usize, &str)> {
        let mut out = Vec::new();
        let mut fence: Option<char> = None;
        for (n, line) in self.body.lines().enumerate() {
            let trimmed = line.trim_start();
            if let Some(ch) = fence_marker(trimmed) {
                match fence {
                    Some(open) if open == ch => fence = None,
                    None => fence = Some(ch),
                    _ => {}
                }
                continue;
            }
            if fence.is_some() {
                continue;
            }
            if let Some(h) = parse_heading(trimmed) {
                out.push((n + 1, h));
            }
        }
        out
    }

    /// The heading `section` names, as this revision writes it.
    pub fn section(&self, section: &str) -> Option<&str> {
        self.sections_named(section).first().map(|(_, h)| *h)
    }

    /// Every heading `section` names, with its line, so a name that two headings share is told
    /// from one that names one.
    pub fn sections_named(&self, section: &str) -> Vec<(usize, &str)> {
        let wanted = normal(section);
        self.headings_at()
            .into_iter()
            .filter(|(_, h)| normal(h) == wanted)
            .collect()
    }

    /// Every bullet or numbered line item in this revision, in order, with its nearest heading.
    pub fn items(&self) -> Vec<SpecItem<'_>> {
        let mut out = Vec::new();
        let mut fence: Option<char> = None;
        let mut current: Option<&str> = None;
        for (idx, line) in self.body.lines().enumerate() {
            let trimmed = line.trim_start();
            if let Some(ch) = fence_marker(trimmed) {
                match fence {
                    Some(open) if open == ch => fence = None,
                    None => fence = Some(ch),
                    _ => {}
                }
                continue;
            }
            if fence.is_some() {
                continue;
            }
            if let Some(h) = parse_heading(trimmed) {
                current = Some(h);
                continue;
            }
            if let Some((marker, text)) = parse_list_item(trimmed) {
                out.push(SpecItem {
                    section: current,
                    marker,
                    text,
                    code: extract_code(text),
                    line: idx + 1,
                });
            }
        }
        out
    }

    /// Resolves `query` to a single line item, optionally restricted to `section`.
    /// Matches by requirement code (such as `BRD-1`), exact normalized text, or unique substring.
    pub fn resolve_item<'a>(
        &'a self,
        section: Option<&str>,
        query: &str,
    ) -> Result<SpecItem<'a>, ItemLookupError<'a>> {
        let wanted_section = section.map(normal);
        let candidates: Vec<SpecItem<'a>> = self
            .items()
            .into_iter()
            .filter(|item| match &wanted_section {
                Some(sec) => item.section.is_some_and(|h| normal(h) == *sec),
                None => true,
            })
            .collect();
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Err(ItemLookupError::NotFound);
        }

        // 1. Exact requirement code match (e.g. "BRD-1" or "**BRD-1**: ...").
        if let Some(qcode) = extract_code(trimmed) {
            let by_code: Vec<_> = candidates
                .iter()
                .filter(|item| item.code.is_some_and(|c| c.eq_ignore_ascii_case(qcode)))
                .cloned()
                .collect();
            match by_code.len() {
                1 => return Ok(by_code.into_iter().next().unwrap()),
                n if n > 1 => return Err(ItemLookupError::Ambiguous(by_code)),
                _ => {}
            }
        }

        // 2. Exact normalized text match.
        let qnorm = normal_item(trimmed);
        if qnorm.is_empty() {
            return Err(ItemLookupError::NotFound);
        }
        let exact: Vec<_> = candidates
            .iter()
            .filter(|item| normal_item(item.text) == qnorm)
            .cloned()
            .collect();
        match exact.len() {
            1 => return Ok(exact.into_iter().next().unwrap()),
            n if n > 1 => return Err(ItemLookupError::Ambiguous(exact)),
            _ => {}
        }

        // 3. Unique prefix or substring match for longer queries.
        if qnorm.chars().count() >= 4 {
            let prefix: Vec<_> = candidates
                .iter()
                .filter(|item| normal_item(item.text).starts_with(&qnorm))
                .cloned()
                .collect();
            match prefix.len() {
                1 => return Ok(prefix.into_iter().next().unwrap()),
                n if n > 1 => return Err(ItemLookupError::Ambiguous(prefix)),
                _ => {}
            }
            let sub: Vec<_> = candidates
                .iter()
                .filter(|item| normal_item(item.text).contains(&qnorm))
                .cloned()
                .collect();
            match sub.len() {
                1 => return Ok(sub.into_iter().next().unwrap()),
                n if n > 1 => return Err(ItemLookupError::Ambiguous(sub)),
                _ => {}
            }
        }

        Err(ItemLookupError::NotFound)
    }

    /// Looks up a line item by its canonical comment key (`SpecItem::key()`), code, or exact text.
    pub fn find_item_by_key(&self, key: &str) -> Option<SpecItem<'_>> {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return None;
        }
        let items = self.items();
        if let Some(found) = items.iter().find(|i| i.key().eq_ignore_ascii_case(trimmed)) {
            return Some(found.clone());
        }
        if let Some(qcode) = extract_code(trimmed)
            && let Some(found) = items
                .iter()
                .find(|i| i.code.is_some_and(|c| c.eq_ignore_ascii_case(qcode)))
        {
            return Some(found.clone());
        }
        let qnorm = normal_item(trimmed);
        items
            .into_iter()
            .find(|i| !qnorm.is_empty() && normal_item(i.text) == qnorm)
    }

    /// Whether `item` matches at least one line item in this revision (optionally within `section`).
    pub fn has_item(&self, section: Option<&str>, item: &str) -> bool {
        let wanted_section = section.map(normal);
        let qcode = extract_code(item);
        let qnorm = normal_item(item);
        self.items().into_iter().any(|cand| {
            let in_sec = match &wanted_section {
                Some(sec) => cand.section.is_some_and(|h| normal(h) == *sec),
                None => true,
            };
            if !in_sec {
                return false;
            }
            if let (Some(qc), Some(cc)) = (qcode, cand.code)
                && qc.eq_ignore_ascii_case(cc)
            {
                return true;
            }
            !qnorm.is_empty() && normal_item(cand.text) == qnorm
        })
    }
}

fn fence_marker(trimmed: &str) -> Option<char> {
    if trimmed.starts_with("```") {
        Some('`')
    } else if trimmed.starts_with("~~~") {
        Some('~')
    } else {
        None
    }
}

fn parse_heading(trimmed: &str) -> Option<&str> {
    let text = trimmed.strip_prefix('#')?;
    let text = text.trim_start_matches('#');
    // `#tag` is not a heading: Markdown needs the space.
    (text.starts_with(char::is_whitespace) && !text.trim().is_empty()).then(|| text.trim())
}

fn parse_list_item(trimmed: &str) -> Option<(Option<&str>, &str)> {
    let (marker, rest) = if let Some(r) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
    {
        (None, r)
    } else if let Some((m, r)) = parse_ordered_marker(trimmed) {
        (Some(m), r)
    } else {
        return None;
    };
    let rest = rest.trim_start();
    let rest = rest
        .strip_prefix("[ ] ")
        .or_else(|| rest.strip_prefix("[x] "))
        .or_else(|| rest.strip_prefix("[X] "))
        .unwrap_or(rest)
        .trim();
    (!rest.is_empty()).then_some((marker, rest))
}

/// Parses numbered (`1.`, `1)`, `1.2.`, `1.2)`) or single-letter (`a.`, `a)`, `A.`, `A)`) list
/// markers followed by whitespace.
fn parse_ordered_marker(trimmed: &str) -> Option<(&str, &str)> {
    let bytes = trimmed.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    // Single ASCII letter marker: `a. `, `a) `, `A. `, `A) `.
    if bytes[0].is_ascii_alphabetic()
        && bytes.len() >= 3
        && matches!(bytes[1], b'.' | b')')
        && bytes[2].is_ascii_whitespace()
    {
        return Some((&trimmed[..2], &trimmed[3..]));
    }
    // Numeric or dotted numeric marker: `1. `, `1) `, `1.2. `, `1.2) `.
    let mut i = 0;
    let mut saw_digit = false;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            saw_digit = true;
            i += 1;
        } else if bytes[i] == b'.'
            && saw_digit
            && i + 1 < bytes.len()
            && bytes[i + 1].is_ascii_digit()
        {
            i += 1;
        } else {
            break;
        }
    }
    if !saw_digit || i >= bytes.len() {
        return None;
    }
    if matches!(bytes[i], b'.' | b')') && i + 1 < bytes.len() && bytes[i + 1].is_ascii_whitespace()
    {
        return Some((&trimmed[..=i], &trimmed[i + 2..]));
    }
    None
}

/// Extracts an explicit requirement code at the start of a line item, such as `BRD-1`, `PRD-02`,
/// `ADD-12`, `REQ-3`, `FR-1`, or `NFR-2` (2 to 8 ASCII letters, `-`, 1 to 4 ASCII digits).
pub fn extract_code(text: &str) -> Option<&str> {
    let s = text
        .trim_start()
        .trim_start_matches(['*', '_', '`', '[', '(']);
    let letters = s.bytes().take_while(u8::is_ascii_alphabetic).count();
    if !(2..=8).contains(&letters) {
        return None;
    }
    let after_letters = &s[letters..];
    if !after_letters.starts_with('-') {
        return None;
    }
    let digits = after_letters[1..]
        .bytes()
        .take_while(u8::is_ascii_digit)
        .count();
    if !(1..=4).contains(&digits) {
        return None;
    }
    let end = letters + 1 + digits;
    let tail = &s[end..];
    let boundary = tail.is_empty()
        || tail.starts_with(|c: char| {
            c.is_whitespace() || matches!(c, ':' | ']' | ')' | '*' | '_' | '`' | '.' | '-' | ',')
        });
    boundary.then_some(&s[..end])
}

/// The title of a line item: its text after the requirement code and the separator that may follow
/// it, so `BRD-1: The builder controls its team.` is titled `The builder controls its team.`. An
/// item with no code is titled by its whole text. Empty for a line that is only a code.
pub fn title_of(text: &str) -> &str {
    let text = text.trim();
    let Some(code) = extract_code(text) else {
        return text;
    };
    let (wrappers, after) = text.split_once(code).expect("the code is part of the line");
    let mut after = after;
    for opening in wrappers.chars().rev() {
        let closing = match opening {
            '(' => ')',
            '[' => ']',
            other => other,
        };
        let Some(rest) = after.strip_prefix(closing) else {
            break;
        };
        after = rest;
    }
    let title = after.trim_start();
    title
        .strip_prefix([':', '-', '–', '—', '.', ','])
        .unwrap_or(title)
        .trim_start()
}

/// Explicit codes can also be project-specific names outside the Markdown grammar.
pub fn code_only_title(title: &str, code: Option<&str>) -> bool {
    let title = title.trim();
    !title.is_empty()
        && (title_of(title).is_empty()
            || code.is_some_and(|code| title.eq_ignore_ascii_case(code.trim())))
}

/// The line items of `revision` that have no title: a line that is only a requirement code, or
/// a code and a separator with nothing after them.
pub fn untitled_items(revision: &SpecRevision) -> Vec<SpecItem<'_>> {
    revision
        .items()
        .into_iter()
        .filter(|item| title_of(item.text).is_empty())
        .collect()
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

/// A line item as it is compared: list markers and inline emphasis removed, whitespace collapsed,
/// lower case.
fn normal_item(text: &str) -> String {
    let stripped = parse_list_item(text.trim_start()).map_or(text.trim(), |(_, body)| body);
    stripped
        .replace("**", "")
        .replace("__", "")
        .replace('`', "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The part of a spec a task serves: a specific line item, a section named by its heading, or the
/// whole document. A heading is matched by its words, and a line item by its requirement code or
/// normalized text, so a revision that keeps them keeps every task's link; one that renames or
/// drops them leaves the link naming a part the spec no longer has, which [`SpecPart::found_in`]
/// tells.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SpecPart {
    pub spec: SpecKind,
    /// The heading, as the spec wrote it when the task was opened. `None` for the whole
    /// document, which is how the first task names the BRD it starts by writing.
    #[serde(default)]
    pub section: Option<String>,
    /// A specific line item (bullet or numbered requirement) in the spec, as the spec wrote it.
    /// `None` when linked to a whole section or whole document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
}

impl SpecPart {
    /// Whether `latest`, the spec's latest revision, still has this part.
    pub fn found_in(&self, latest: &SpecRevision) -> bool {
        if let Some(s) = self.section.as_deref()
            && latest.section(s).is_none()
        {
            return false;
        }
        match self.item.as_deref() {
            Some(item) => latest.has_item(self.section.as_deref(), item),
            None => true,
        }
    }

    /// Whether this link points at `item` in a spec of the same kind.
    pub fn matches_item(&self, item: &SpecItem<'_>) -> bool {
        let Some(mine) = self.item.as_deref() else {
            return false;
        };
        if let Some(sec) = self.section.as_deref()
            && item.section.is_none_or(|h| normal(h) != normal(sec))
        {
            return false;
        }
        if let (Some(mc), Some(ic)) = (extract_code(mine), item.code)
            && mc.eq_ignore_ascii_case(ic)
        {
            return true;
        }
        normal_item(mine) == normal_item(item.text)
    }

    /// A compact label for task rows and badges: e.g. `BRD-1`, `PRD: Waitlist`, or `ADD: Storage`.
    pub fn short_label(&self) -> String {
        let spec = spec_abbrev(self.spec);
        if let Some(item) = &self.item {
            if let Some(code) = extract_code(item) {
                if code.to_ascii_uppercase().starts_with(spec) {
                    return code.to_owned();
                }
                return format!("{spec} {code}");
            }
            let plain = item.replace("**", "").replace("__", "").replace('`', "");
            let trimmed = plain.trim();
            let clipped = match trimmed.char_indices().nth(36) {
                Some((end, _)) => format!("{}…", trimmed[..end].trim_end()),
                None => trimmed.to_owned(),
            };
            return format!("{spec}: {clipped}");
        }
        match &self.section {
            Some(s) => format!("{spec}: {s}"),
            None => spec.to_owned(),
        }
    }
}

fn spec_abbrev(kind: SpecKind) -> &'static str {
    match kind {
        SpecKind::Brd => "BRD",
        SpecKind::Prd => "PRD",
        SpecKind::Add => "ADD",
    }
}

impl std::fmt::Display for SpecPart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let spec = spec_abbrev(self.spec);
        match (&self.section, &self.item) {
            (Some(s), Some(i)) => write!(f, "{spec}: {s} > {i}"),
            (None, Some(i)) => write!(f, "{spec}: {i}"),
            (Some(s), None) => write!(f, "{spec}: {s}"),
            (None, None) => f.write_str(spec),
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
        let s = spec(
            "# Fernleaf\nIntro.\n\n```sh\n# not a heading\n- not an item\n```\n\n## Sign-up  flow\nText\n#tag is not one\n###\n",
        );
        assert_eq!(s.headings(), ["Fernleaf", "Sign-up  flow"]);
        assert_eq!(s.section("sign-up flow"), Some("Sign-up  flow"));
        assert_eq!(s.section("## Sign-up flow"), Some("Sign-up  flow"));
        assert_eq!(s.section("Checkout"), None);
    }

    #[test]
    fn line_items_are_parsed_and_matched_by_code_or_text() {
        let s = spec(
            "# BRD\n## Goals\n- **BRD-1**: Support teams of coding agents\n- [ ] **BRD-2**: Local-first daemon\n## Constraints\n1. Open source under MIT\n2. Native Rust desktop app\n",
        );
        let items = s.items();
        assert_eq!(items.len(), 4);
        assert_eq!(items[0].section, Some("Goals"));
        assert_eq!(items[0].code, Some("BRD-1"));
        assert_eq!(items[1].code, Some("BRD-2"));
        assert_eq!(items[2].section, Some("Constraints"));
        assert_eq!(items[2].code, None);
        assert_eq!(items[2].text, "Open source under MIT");

        let found = s.resolve_item(None, "brd-1").unwrap();
        assert_eq!(found.section, Some("Goals"));
        assert_eq!(found.text, "**BRD-1**: Support teams of coding agents");

        let found = s
            .resolve_item(Some("Constraints"), "open source under mit")
            .unwrap();
        assert_eq!(found.text, "Open source under MIT");

        let found = s.resolve_item(None, "Native Rust").unwrap();
        assert_eq!(found.text, "Native Rust desktop app");
    }

    #[test]
    fn a_revision_that_keeps_an_item_code_keeps_the_link_even_if_wording_evolves() {
        let part = SpecPart {
            spec: SpecKind::Brd,
            section: Some("Goals".into()),
            item: Some("**BRD-1**: Support teams of coding agents".into()),
        };
        assert!(part.found_in(&spec(
            "# BRD\n## Goals\n- **BRD-1**: Support hierarchical teams of coding agents\n"
        )));
        assert!(!part.found_in(&spec("# BRD\n## Goals\n- **BRD-2**: Something else\n")));
        assert_eq!(part.short_label(), "BRD-1");
    }

    #[test]
    fn a_revision_that_drops_a_heading_leaves_the_link_unfound() {
        let part = SpecPart {
            spec: SpecKind::Brd,
            section: Some("Waitlist".into()),
            item: None,
        };
        assert!(part.found_in(&spec("# BRD\n## Waitlist\n")));
        assert!(!part.found_in(&spec("# BRD\n## Launch\n")));
        let whole = SpecPart {
            spec: SpecKind::Brd,
            section: None,
            item: None,
        };
        assert!(whole.found_in(&spec("no headings at all")));
    }

    #[test]
    fn a_spec_part_stored_without_a_section_or_item_round_trips_losslessly() {
        let part: SpecPart = serde_json::from_str(r#"{"spec":"brd"}"#).unwrap();
        assert_eq!(
            part,
            SpecPart {
                spec: SpecKind::Brd,
                section: None,
                item: None,
            }
        );
        assert_eq!(part.to_string(), "BRD");
        let serialized = serde_json::to_value(&part).unwrap();
        assert!(serialized.get("item").is_none());
    }
}
