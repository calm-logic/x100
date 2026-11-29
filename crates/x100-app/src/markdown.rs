//! Markdown on plain GPUI elements, for the CEO's replies and, later, the specs. Zed's own
//! `markdown` crate is GPL, so this parses with pulldown-cmark. It draws headings, paragraphs,
//! nested lists, code, tables, quotes, rules, links, emphasis and strikethrough.

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, FontStyle, FontWeight, HighlightStyle, Hsla, SharedString,
    StrikethroughStyle, UnderlineStyle, Window, div, prelude::*, px,
};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use x100_core::id::{AgentId, CommentId, EvidenceId, FileId, MessageId, SpecId, TaskId};

use crate::{select, theme};

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Inline {
    pub text: String,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    links: Vec<(Range<usize>, Link)>,
    /// Full task labels shortened to fit a table cell.
    titles: Vec<String>,
}

/// Something of the project's own that a message or a comment names by its id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ref {
    Task(TaskId),
    Agent(AgentId),
    Comment(CommentId),
    Message(MessageId),
    Spec(SpecId),
    File(FileId),
    Evidence(EvidenceId),
}

impl Ref {
    /// The ref `token` is, when it is a whole id of a kind a [`Ref`] can be.
    pub fn of(token: &str) -> Option<Ref> {
        let prefix = token.get(..3)?;
        Some(if prefix == TaskId::PREFIX {
            Ref::Task(token.parse().ok()?)
        } else if prefix == AgentId::PREFIX {
            Ref::Agent(token.parse().ok()?)
        } else if prefix == CommentId::PREFIX {
            Ref::Comment(token.parse().ok()?)
        } else if prefix == MessageId::PREFIX {
            Ref::Message(token.parse().ok()?)
        } else if prefix == SpecId::PREFIX {
            Ref::Spec(token.parse().ok()?)
        } else if prefix == FileId::PREFIX {
            Ref::File(token.parse().ok()?)
        } else if prefix == EvidenceId::PREFIX {
            Ref::Evidence(token.parse().ok()?)
        } else {
            return None;
        })
    }

    const PREFIXES: [&str; 7] = [
        TaskId::PREFIX,
        AgentId::PREFIX,
        CommentId::PREFIX,
        MessageId::PREFIX,
        SpecId::PREFIX,
        FileId::PREFIX,
        EvidenceId::PREFIX,
    ];
}

/// How a [`Ref`] is drawn in place of its id: by name, in its own colour.
#[derive(Debug, Clone, PartialEq)]
pub struct Named {
    pub name: String,
    pub color: Hsla,
}

/// What clicking a [`Ref`] does.
pub type OnRef = Rc<dyn Fn(Ref, &mut Window, &mut App)>;

#[derive(Debug, Clone, PartialEq)]
enum Link {
    Url(String),
    Ref(Ref),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Heading(u8, Inline),
    Paragraph(Inline),
    Item {
        depth: usize,
        marker: String,
        body: Inline,
    },
    Code(String),
    Table {
        head: Vec<Inline>,
        rows: Vec<Vec<Inline>>,
    },
    Quote(Inline),
    Rule,
}

/// A parsed document, drawn on every render without parsing again.
#[derive(Debug, Clone, PartialEq)]
pub struct Markdown {
    blocks: Vec<Block>,
}

/// Where an inline style started, by kind, so nested styles close in the right order.
enum Open {
    Strong(usize),
    Emphasis(usize),
    Strike(usize),
    Link(usize, String),
}

struct Builder<'a> {
    /// Names the ids a message mentions; `None` leaves every id as written.
    name: Option<&'a dyn Fn(Ref) -> Option<Named>>,
    blocks: Vec<Block>,
    cur: Inline,
    open: Vec<Open>,
    /// The next number of each open list, `None` for bullets.
    lists: Vec<Option<u64>>,
    /// The marker of the item whose text is being gathered.
    item: Option<String>,
    code: Option<String>,
    /// Head, rows, and whether the head is still being read.
    table: Option<(Vec<Inline>, Vec<Vec<Inline>>, bool)>,
    quote: usize,
}

impl Builder<'_> {
    fn flush_item(&mut self) {
        if let Some(marker) = self.item.take() {
            self.blocks.push(Block::Item {
                depth: self.lists.len().saturating_sub(1),
                marker,
                body: std::mem::take(&mut self.cur),
            });
        }
    }

    fn close(&mut self, matches: impl Fn(&Open) -> bool) {
        let Some(at) = self.open.iter().rposition(matches) else {
            return;
        };
        let end = self.cur.text.len();
        let style = match self.open.remove(at) {
            Open::Strong(s) => (s, bold()),
            Open::Emphasis(s) => (
                s,
                HighlightStyle {
                    font_style: Some(FontStyle::Italic),
                    ..Default::default()
                },
            ),
            Open::Strike(s) => (
                s,
                HighlightStyle {
                    strikethrough: Some(StrikethroughStyle {
                        thickness: px(1.),
                        color: None,
                    }),
                    ..Default::default()
                },
            ),
            Open::Link(s, url) => {
                self.cur.links.push((s..end, Link::Url(url)));
                (
                    s,
                    HighlightStyle {
                        color: Some(theme::link().into()),
                        underline: Some(UnderlineStyle {
                            thickness: px(1.),
                            color: Some(theme::link().into()),
                            wavy: false,
                        }),
                        ..Default::default()
                    },
                )
            }
        };
        self.cur.highlights.push((style.0..end, style.1));
    }

    /// The ref an id names and how to draw it, when `token` is a whole id the project knows.
    fn named(&self, token: &str) -> Option<(Ref, Named)> {
        let name = self.name?;
        let found = Ref::of(token)?;
        Some((found, name(found)?))
    }

    /// Adds text outside any link, putting each id the project knows by its name.
    fn text(&mut self, text: &str) {
        if self.name.is_none() || self.open.iter().any(|o| matches!(o, Open::Link(..))) {
            self.cur.text.push_str(text);
            return;
        }
        let mut rest = text;
        while let Some((before, token, after)) = next_id(rest) {
            self.cur.text.push_str(before);
            match self.named(token) {
                Some((found, mut named)) => {
                    if self.table.is_some() && matches!(found, Ref::Task(_)) {
                        let (number, title) =
                            named.name.split_once(' ').unwrap_or(("", &named.name));
                        if title.chars().count() > 28 {
                            self.cur.titles.push(named.name.clone());
                            named.name =
                                format!("{number} {}…", title.chars().take(27).collect::<String>());
                        }
                    }
                    let s = self.cur.text.len();
                    self.cur.text.push_str(&named.name);
                    let end = self.cur.text.len();
                    self.cur.links.push((s..end, Link::Ref(found)));
                    self.cur.highlights.push((
                        s..end,
                        HighlightStyle {
                            color: Some(named.color),
                            font_weight: Some(FontWeight::MEDIUM),
                            underline: Some(UnderlineStyle {
                                thickness: px(1.),
                                color: Some(named.color.opacity(0.45)),
                                wavy: false,
                            }),
                            ..Default::default()
                        },
                    ));
                }
                None => self.cur.text.push_str(token),
            }
            rest = after;
        }
        self.cur.text.push_str(rest);
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Start(Tag::CodeBlock(_)) => self.code = Some(String::new()),
            Event::End(TagEnd::CodeBlock) => {
                if let Some(text) = self.code.take() {
                    self.blocks.push(Block::Code(text.trim_end().to_owned()));
                }
            }
            Event::Text(t) if self.code.is_some() => {
                self.code.get_or_insert_default().push_str(&t);
            }
            Event::Start(Tag::List(start)) => {
                // A nested list starts inside an item: that item's own text comes first.
                self.flush_item();
                self.lists.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                self.lists.pop();
            }
            Event::Start(Tag::Item) => {
                self.item = Some(match self.lists.last_mut() {
                    Some(Some(n)) => {
                        *n += 1;
                        format!("{}.", *n - 1)
                    }
                    _ => "•".to_owned(),
                });
            }
            Event::End(TagEnd::Item) => self.flush_item(),
            Event::Start(Tag::Table(_)) => self.table = Some((Vec::new(), Vec::new(), true)),
            Event::End(TagEnd::Table) => {
                if let Some((head, rows, _)) = self.table.take() {
                    self.blocks.push(Block::Table { head, rows });
                }
            }
            Event::End(TagEnd::TableHead) => {
                if let Some(t) = self.table.as_mut() {
                    t.2 = false;
                }
            }
            Event::Start(Tag::TableRow) => {
                if let Some(t) = self.table.as_mut() {
                    t.1.push(Vec::new());
                }
            }
            Event::End(TagEnd::TableCell) => {
                let cell = std::mem::take(&mut self.cur);
                if let Some(t) = self.table.as_mut() {
                    if t.2 {
                        t.0.push(cell);
                    } else if let Some(row) = t.1.last_mut() {
                        row.push(cell);
                    }
                }
            }
            Event::Start(Tag::BlockQuote(_)) => self.quote += 1,
            Event::End(TagEnd::BlockQuote(_)) => self.quote = self.quote.saturating_sub(1),
            Event::End(TagEnd::Heading(level)) => {
                let n = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    _ => 4,
                };
                self.blocks
                    .push(Block::Heading(n, std::mem::take(&mut self.cur)));
            }
            Event::End(TagEnd::Paragraph) => {
                if self.item.is_some() {
                    // A loose list item: its paragraphs stay together.
                    self.cur.text.push('\n');
                } else {
                    let body = std::mem::take(&mut self.cur);
                    self.blocks.push(if self.quote > 0 {
                        Block::Quote(body)
                    } else {
                        Block::Paragraph(body)
                    });
                }
            }
            Event::Start(Tag::Strong) => self.open.push(Open::Strong(self.cur.text.len())),
            Event::End(TagEnd::Strong) => self.close(|o| matches!(o, Open::Strong(_))),
            Event::Start(Tag::Emphasis) => self.open.push(Open::Emphasis(self.cur.text.len())),
            Event::End(TagEnd::Emphasis) => self.close(|o| matches!(o, Open::Emphasis(_))),
            Event::Start(Tag::Strikethrough) => self.open.push(Open::Strike(self.cur.text.len())),
            Event::End(TagEnd::Strikethrough) => self.close(|o| matches!(o, Open::Strike(_))),
            Event::Start(Tag::Link { dest_url, .. }) => self
                .open
                .push(Open::Link(self.cur.text.len(), dest_url.to_string())),
            Event::End(TagEnd::Link) => self.close(|o| matches!(o, Open::Link(..))),
            Event::Code(t) if self.named(&t).is_some() => self.text(&t),
            Event::Code(t) => {
                let s = self.cur.text.len();
                self.cur.text.push_str(&t);
                self.cur.highlights.push((
                    s..self.cur.text.len(),
                    HighlightStyle {
                        color: Some(theme::code().into()),
                        background_color: Some(theme::raised().into()),
                        ..Default::default()
                    },
                ));
            }
            Event::Text(t) => self.text(&t),
            Event::SoftBreak => self.cur.text.push(' '),
            Event::HardBreak => self.cur.text.push('\n'),
            Event::Rule => self.blocks.push(Block::Rule),
            _ => {}
        }
    }
}

/// The first id in `text` with a prefix a [`Ref`] can have, as the text before it, the id and the
/// text after it. An id is the prefix, `_` and a 26-letter ULID, standing as a word of its own.
fn next_id(text: &str) -> Option<(&str, &str, &str)> {
    const ULID: usize = 26;
    let bytes = text.as_bytes();
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut from = 0;
    while let Some(at) = text[from..].find('_').map(|i| from + i) {
        from = at + 1;
        let Some(start) = at.checked_sub(3) else {
            continue;
        };
        let prefix = &text[start..at];
        let end = at + 1 + ULID;
        if !Ref::PREFIXES.contains(&prefix)
            || (start > 0 && word(bytes[start - 1]))
            || end > text.len()
            || !bytes[at + 1..end].iter().all(u8::is_ascii_alphanumeric)
            || (end < text.len() && word(bytes[end]))
        {
            continue;
        }
        return Some((&text[..start], &text[start..end], &text[end..]));
    }
    None
}

impl Markdown {
    pub fn parse(source: &str) -> Self {
        Self::build(source, None)
    }

    /// Parses `source`, drawing each task and agent id it mentions by the name `name` gives it,
    /// as a link. An id `name` does not know stays as written.
    pub fn parse_naming(source: &str, name: &dyn Fn(Ref) -> Option<Named>) -> Self {
        Self::build(source, Some(name))
    }

    fn build(source: &str, name: Option<&dyn Fn(Ref) -> Option<Named>>) -> Self {
        let mut b = Builder {
            name,
            blocks: Vec::new(),
            cur: Inline::default(),
            open: Vec::new(),
            lists: Vec::new(),
            item: None,
            code: None,
            table: None,
            quote: 0,
        };
        let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
        for event in Parser::new_ext(source, options) {
            b.event(event);
        }
        // Loose items end their text with the paragraph break they were given.
        for block in &mut b.blocks {
            if let Block::Item { body, .. } = block {
                let trimmed = body.text.trim_end_matches('\n').len();
                body.text.truncate(trimmed);
            }
        }
        Self { blocks: b.blocks }
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// Draws the document. `id` must be unique in the window: links need ids of their own.
    pub fn render(&self, id: &SharedString) -> AnyElement {
        self.draw(id, None, list_item)
    }

    /// Draws the document, with `on_ref` called when a named id is clicked.
    pub fn render_with_refs(&self, id: &SharedString, on_ref: OnRef) -> AnyElement {
        self.draw(id, Some(on_ref), list_item)
    }

    /// Draws the document, letting the caller wrap or decorate each Markdown list item
    /// (for example, to make spec items clickable inline with unread indicators).
    pub fn render_with_items(
        &self,
        id: &SharedString,
        render_item: impl FnMut(usize, usize, &str, &Inline, AnyElement) -> AnyElement,
    ) -> AnyElement {
        self.draw(id, None, render_item)
    }

    fn draw(
        &self,
        id: &SharedString,
        on_ref: Option<OnRef>,
        mut render_item: impl FnMut(usize, usize, &str, &Inline, AnyElement) -> AnyElement,
    ) -> AnyElement {
        let mut n = 0u64;
        let mut item_idx = 0usize;
        let mut next = || {
            n += 1;
            ElementId::NamedInteger(id.clone(), n)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .children(self.blocks.iter().map(|block| -> AnyElement {
                match block {
                    Block::Heading(level, body) => div()
                        .mt(px(4.))
                        .text_size(px(match level {
                            1 => 20.,
                            2 => 17.5,
                            _ => 15.5,
                        }))
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::text())
                        .child(inline(next(), body, on_ref.as_ref()))
                        .into_any_element(),
                    Block::Paragraph(body) => div()
                        .child(inline(next(), body, on_ref.as_ref()))
                        .into_any_element(),
                    Block::Quote(body) => div()
                        .pl(px(10.))
                        .text_color(theme::muted())
                        .child(inline(next(), body, on_ref.as_ref()))
                        .into_any_element(),
                    Block::Item {
                        depth,
                        marker,
                        body,
                    } => {
                        let idx = item_idx;
                        item_idx += 1;
                        let body_el = inline(next(), body, on_ref.as_ref());
                        render_item(idx, *depth, marker, body, body_el)
                    }
                    Block::Code(text) => div()
                        .p(px(8.))
                        .rounded(px(8.))
                        .bg(theme::raised())
                        .font_family(theme::MONO)
                        .text_size(px(theme::SMALL))
                        .text_color(theme::text())
                        .child(select::text(text.clone()))
                        .into_any_element(),
                    Block::Table { head, rows } => {
                        let row = |cells: Vec<AnyElement>, header: bool| {
                            div()
                                .flex()
                                .when(header, |d| d.font_weight(FontWeight::BOLD))
                                .children(cells.into_iter().map(|c| {
                                    div().flex_1().min_w_0().px(px(8.)).py(px(4.)).child(c)
                                }))
                        };
                        let head = head
                            .iter()
                            .map(|c| inline(next(), c, on_ref.as_ref()))
                            .collect();
                        let mut table = div()
                            .flex()
                            .flex_col()
                            .bg(theme::raised())
                            .rounded(px(6.))
                            .child(row(head, true));
                        for cells in rows {
                            table = table.child(row(
                                cells
                                    .iter()
                                    .map(|c| inline(next(), c, on_ref.as_ref()))
                                    .collect(),
                                false,
                            ));
                        }
                        table.into_any_element()
                    }
                    Block::Rule => div().h(px(1.)).bg(theme::line()).into_any_element(),
                }
            }))
            .into_any_element()
    }
}

fn list_item(_: usize, depth: usize, marker: &str, _: &Inline, body: AnyElement) -> AnyElement {
    div()
        .flex()
        .pl(px(14. * depth as f32))
        .gap(px(6.))
        .child(
            div()
                .flex_none()
                .min_w(px(14.))
                .text_color(theme::muted())
                .child(select::text(marker.to_owned())),
        )
        .child(div().flex_1().min_w_0().child(body))
        .into_any_element()
}

fn bold() -> HighlightStyle {
    HighlightStyle {
        font_weight: Some(FontWeight::BOLD),
        ..Default::default()
    }
}

/// `StyledText` takes highlights that do not overlap, so nested styles are cut at every boundary
/// and merged.
fn flatten(highlights: &[(Range<usize>, HighlightStyle)]) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut cuts: Vec<usize> = highlights
        .iter()
        .flat_map(|(r, _)| [r.start, r.end])
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    cuts.windows(2)
        .filter_map(|w| {
            let (a, b) = (w[0], w[1]);
            highlights
                .iter()
                .filter(|(r, _)| r.start <= a && b <= r.end)
                .map(|(_, h)| *h)
                .reduce(|s, h| s.highlight(h))
                .map(|style| (a..b, style))
        })
        .collect()
}

fn inline(id: ElementId, body: &Inline, on_ref: Option<&OnRef>) -> AnyElement {
    let text = select::styled(body.text.clone(), flatten(&body.highlights));
    if body.links.is_empty() {
        return text.into_any_element();
    }
    let ranges: Vec<_> = body.links.iter().map(|(r, _)| r.clone()).collect();
    let links: Vec<_> = body.links.iter().map(|(_, l)| l.clone()).collect();
    let on_ref = on_ref.cloned();
    let linked = text.on_click(id.clone(), ranges, move |ix, window, cx| match &links[ix] {
        Link::Url(url) => cx.open_url(url),
        Link::Ref(found) => {
            if let Some(on_ref) = &on_ref {
                on_ref(*found, window, cx);
            }
        }
    });
    if body.titles.is_empty() {
        return linked.into_any_element();
    }
    let title = body.titles.join("\n");
    div()
        .id(id)
        .tooltip(move |_, cx| cx.new(|_| RefTooltip(title.clone())).into())
        .child(linked)
        .into_any_element()
}

struct RefTooltip(String);

impl gpui::Render for RefTooltip {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(420.))
            .p(px(8.))
            .rounded(px(6.))
            .bg(theme::raised())
            .text_color(theme::text())
            .text_size(px(theme::SMALL))
            .child(self.0.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWNER_TASK: &str = "tsk_01M8M2JXY274QR5KTTFTFE7453";
    const OWNER_AGENT: &str = "agt_01M8JPKRMJ67SMZFAEM4B5K6S2";
    const OWNER_LABEL: &str = "T-123 Task timeline with every event and its full context";

    fn owner_text(source: &str) -> Markdown {
        Markdown::parse_naming(source, &|found| {
            let label = match found {
                Ref::Task(t) if t.to_string() == OWNER_TASK => OWNER_LABEL,
                Ref::Agent(a) if a.to_string() == OWNER_AGENT => "Tasks worker",
                _ => return None,
            };
            Some(Named {
                name: label.into(),
                color: theme::link().into(),
            })
        })
    }

    fn owner_paragraph(source: &str, expected: &str) {
        let md = owner_text(source);
        let Block::Paragraph(body) = &md.blocks()[0] else {
            panic!("a paragraph")
        };
        assert_eq!(body.text, expected);
        assert_eq!(body.links.len(), 1);
        let (range, link) = &body.links[0];
        assert!(matches!(link, Link::Ref(_)));
        assert!(!body.text[range.clone()].contains("_01M8"));
    }

    #[test]
    fn the_owners_table_cell_keeps_the_number_and_shortens_the_title_with_its_full_label() {
        let md = owner_text(&format!(
            "| Task | State |\n| --- | --- |\n| ({OWNER_TASK}) | Open |"
        ));
        let Block::Table { rows, .. } = &md.blocks()[0] else {
            panic!("a table")
        };
        let cell = &rows[0][0];
        assert_eq!(cell.text, "(T-123 Task timeline with every ev…)");
        assert_eq!(cell.titles, [OWNER_LABEL]);
        assert_eq!(cell.links.len(), 1);
        assert_eq!(
            &cell.text[cell.links[0].0.clone()],
            "T-123 Task timeline with every ev…"
        );
    }

    #[test]
    fn the_owners_mention_at_the_start_of_a_line_keeps_its_at_and_colon() {
        owner_paragraph(&format!("@{OWNER_AGENT}:"), "@Tasks worker:");
    }

    #[test]
    fn a_reply_quote_names_the_owners_mention_too() {
        let md = owner_text(&format!("> @{OWNER_AGENT}: see the table below."));
        let Block::Quote(body) = &md.blocks()[0] else {
            panic!("a quote")
        };
        assert_eq!(body.text, "@Tasks worker: see the table below.");
        assert_eq!(body.links.len(), 1);
    }

    #[test]
    fn the_owners_id_in_a_list_item_is_named_and_linked() {
        let md = owner_text(&format!("- ({OWNER_TASK})"));
        let Block::Item { body, .. } = &md.blocks()[0] else {
            panic!("a list item")
        };
        assert_eq!(body.text, format!("({OWNER_LABEL})"));
        assert_eq!(body.links.len(), 1);
    }

    #[test]
    fn the_owners_id_in_bold_keeps_its_link_and_style() {
        let md = owner_text(&format!("**{OWNER_TASK}**"));
        let Block::Paragraph(body) = &md.blocks()[0] else {
            panic!("a paragraph")
        };
        assert_eq!(body.text, OWNER_LABEL);
        assert_eq!(body.links.len(), 1);
        assert!(
            flatten(&body.highlights)
                .iter()
                .all(|(_, h)| h.font_weight == Some(FontWeight::BOLD))
        );
    }

    #[test]
    fn the_owners_parenthesized_id_keeps_its_parentheses() {
        owner_paragraph(&format!("({OWNER_TASK})"), &format!("({OWNER_LABEL})"));
    }

    #[test]
    fn the_owners_id_at_the_end_of_a_line_keeps_its_punctuation() {
        owner_paragraph(
            &format!("See {OWNER_TASK}."),
            &format!("See {OWNER_LABEL}."),
        );
    }

    #[test]
    fn the_owners_unknown_id_stays_plain_in_a_table_cell() {
        let unknown = "tsk_01JC6Q4ZB0Q1V7XK4N5W1D8M3Z";
        let md = owner_text(&format!("| Task |\n| --- |\n| ({unknown}) |"));
        let Block::Table { rows, .. } = &md.blocks()[0] else {
            panic!("a table")
        };
        assert_eq!(rows[0][0].text, format!("({unknown})"));
        assert!(rows[0][0].links.is_empty());
    }

    #[test]
    fn the_owners_id_alone_in_backticks_is_a_link_and_code_with_other_words_stays_code() {
        let md = owner_text(&format!("`{OWNER_TASK}` and `cargo test {OWNER_TASK}`"));
        let Block::Paragraph(body) = &md.blocks()[0] else {
            panic!("a paragraph")
        };
        assert_eq!(
            body.text,
            format!("{OWNER_LABEL} and cargo test {OWNER_TASK}")
        );
        assert_eq!(body.links.len(), 1);
    }

    fn texts(md: &Markdown) -> Vec<String> {
        md.blocks()
            .iter()
            .map(|b| match b {
                Block::Heading(n, i) => format!("h{n} {}", i.text),
                Block::Paragraph(i) => format!("p {}", i.text),
                Block::Item {
                    depth,
                    marker,
                    body,
                } => format!("{depth}{marker} {}", body.text),
                Block::Code(t) => format!("code {t}"),
                Block::Table { head, rows } => format!("table {}x{}", head.len(), rows.len()),
                Block::Quote(i) => format!("> {}", i.text),
                Block::Rule => "---".into(),
            })
            .collect()
    }

    #[test]
    fn nested_lists_keep_their_depth_and_numbers() {
        let md = Markdown::parse("1. one\n   - inner **bold**\n2. two\n\n> said\n\n---\n");
        assert_eq!(
            texts(&md),
            ["01. one", "1• inner bold", "02. two", "> said", "---"]
        );
    }

    #[test]
    fn nested_styles_are_merged_not_overlapped() {
        let md = Markdown::parse("**bold *both* bold** [link](https://x100.dev) `code`");
        let Block::Paragraph(p) = &md.blocks()[0] else {
            panic!("a paragraph");
        };
        let flat = flatten(&p.highlights);
        assert!(flat.windows(2).all(|w| w[0].0.end <= w[1].0.start));
        let both = p.text.find("both").unwrap();
        let style = flat.iter().find(|(r, _)| r.start == both).unwrap().1;
        assert_eq!(style.font_weight, Some(FontWeight::BOLD));
        assert_eq!(style.font_style, Some(FontStyle::Italic));
        assert_eq!(p.links.len(), 1);
    }

    #[test]
    fn task_and_agent_ids_are_put_by_name_as_links() {
        let task: TaskId = "tsk_01JC6Q4ZB0Q1V7XK4N5W1D8M3E".parse().unwrap();
        let agent: AgentId = "agt_01JC6Q4ZB0Q1V7XK4N5W1D8M3F".parse().unwrap();
        let name = |r: Ref| -> Option<Named> {
            let name = match r {
                Ref::Task(t) if t == task => "Fix the login",
                Ref::Agent(a) if a == agent => "Tech lead",
                _ => return None,
            };
            Some(Named {
                name: name.into(),
                color: theme::link().into(),
            })
        };
        let md = Markdown::parse_naming(
            "Gave tsk_01JC6Q4ZB0Q1V7XK4N5W1D8M3E to `agt_01JC6Q4ZB0Q1V7XK4N5W1D8M3F`; \
             tsk_01JC6Q4ZB0Q1V7XK4N5W1D8M3G is unknown and xtsk_01JC6Q4ZB0Q1V7XK4N5W1D8M3E is no id.",
            &name,
        );
        let Block::Paragraph(p) = &md.blocks()[0] else {
            panic!("a paragraph")
        };
        assert_eq!(
            p.text,
            "Gave Fix the login to Tech lead; tsk_01JC6Q4ZB0Q1V7XK4N5W1D8M3G is unknown and \
             xtsk_01JC6Q4ZB0Q1V7XK4N5W1D8M3E is no id."
        );
        let linked: Vec<_> = p
            .links
            .iter()
            .map(|(r, l)| (&p.text[r.clone()], l.clone()))
            .collect();
        assert_eq!(
            linked,
            [
                ("Fix the login", Link::Ref(Ref::Task(task))),
                ("Tech lead", Link::Ref(Ref::Agent(agent))),
            ]
        );
    }

    #[test]
    fn every_kind_of_id_a_comment_names_is_put_by_name_as_a_link() {
        let id = |prefix: &str, last: char| format!("{prefix}_01JC6Q4ZB0Q1V7XK4N5W1D8M3{last}");
        let (task, agent, comment, message, spec, file, evidence) = (
            id("tsk", 'A'),
            id("agt", 'B'),
            id("cmt", 'C'),
            id("msg", 'D'),
            id("spc", 'E'),
            id("fil", 'F'),
            id("evi", 'G'),
        );
        let name = |r: Ref| -> Option<Named> {
            let name = match r {
                Ref::Task(_) => "T-004 Fix the login",
                Ref::Agent(_) => "Tech",
                Ref::Comment(_) => "comment by Tech",
                Ref::Message(_) => "the chief's message",
                Ref::Spec(_) => "PRD-92 Ids as links",
                Ref::File(_) => "sketch.png",
                Ref::Evidence(_) => "Screenshot evidence",
            };
            Some(Named {
                name: name.into(),
                color: theme::link().into(),
            })
        };
        let unknown = id("tsk", 'Z');
        let source = format!(
            "@{agent} see {comment} on {task}, answering {message}. It serves {spec}; \
             {file} and {evidence} show it. {unknown} is gone, `{task}` alone is a link, and \
             `cargo test {task}` is code."
        );
        let known = |r: Ref| match r {
            Ref::Task(t) if t.to_string() == unknown => None,
            r => name(r),
        };
        let md = Markdown::parse_naming(&source, &known);
        let Block::Paragraph(p) = &md.blocks()[0] else {
            panic!("a paragraph")
        };
        assert_eq!(
            p.text,
            format!(
                "@Tech see comment by Tech on T-004 Fix the login, answering the chief's message. \
                 It serves PRD-92 Ids as links; sketch.png and Screenshot evidence show it. \
                 {unknown} is gone, T-004 Fix the login alone is a link, and cargo test {task} is \
                 code."
            ),
            "each id by its name, an @ mention as @ and the name, an unknown id and an id inside \
             code as written"
        );
        let linked: Vec<_> = p
            .links
            .iter()
            .map(|(r, l)| (&p.text[r.clone()], l.clone()))
            .collect();
        let of = |s: &str| Link::Ref(Ref::of(s).expect("an id"));
        assert_eq!(
            linked,
            [
                ("Tech", of(&agent)),
                ("comment by Tech", of(&comment)),
                ("T-004 Fix the login", of(&task)),
                ("the chief's message", of(&message)),
                ("PRD-92 Ids as links", of(&spec)),
                ("sketch.png", of(&file)),
                ("Screenshot evidence", of(&evidence)),
                ("T-004 Fix the login", of(&task)),
            ],
            "the unknown id and the code are no links"
        );
        let code = p.text.find("cargo test").unwrap();
        assert!(
            flatten(&p.highlights)
                .iter()
                .any(|(r, h)| r.start == code && h.background_color.is_some()),
            "an id among other code is drawn as code"
        );
    }

    #[test]
    fn tables_and_code() {
        let md = Markdown::parse("| a | b |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn x() {}\n```\n");
        assert_eq!(texts(&md), ["table 2x1", "code fn x() {}"]);
    }
}
