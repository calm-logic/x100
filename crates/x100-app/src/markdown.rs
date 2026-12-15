use std::ops::Range;
use std::rc::Rc;

use crate::zoom::px;
use gpui::{
    AnyElement, App, ElementId, FontStyle, FontWeight, HighlightStyle, Hsla, SharedString,
    StrikethroughStyle, UnderlineStyle, Window, div, prelude::*,
};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use x100_core::id::{AgentId, CommentId, EvidenceId, FileId, MessageId, RunId, TaskId};

use x100_client::file_links::{self, FileLink};

use crate::{select, theme};

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Inline {
    pub text: String,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    links: Vec<(Range<usize>, Link)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ref {
    Task(TaskId),
    Agent(AgentId),
    Comment(CommentId),
    Message(MessageId),
    File(FileId),
    Evidence(EvidenceId),
    Run(RunId),
    Path(u32),
}

impl Ref {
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
        } else if prefix == FileId::PREFIX {
            Ref::File(token.parse().ok()?)
        } else if prefix == EvidenceId::PREFIX {
            Ref::Evidence(token.parse().ok()?)
        } else if prefix == RunId::PREFIX {
            Ref::Run(token.parse().ok()?)
        } else {
            return None;
        })
    }

    const PREFIXES: [&str; 7] = [
        TaskId::PREFIX,
        AgentId::PREFIX,
        CommentId::PREFIX,
        MessageId::PREFIX,
        FileId::PREFIX,
        EvidenceId::PREFIX,
        RunId::PREFIX,
    ];
}

#[derive(Debug, Clone, PartialEq)]
pub struct Named {
    pub name: String,
    pub color: Hsla,
    pub link: bool,
}

pub type OnRef = Rc<dyn Fn(Ref, &mut Window, &mut App)>;

pub type FindFile<'a> = &'a dyn Fn(&FileLink) -> Option<Ref>;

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

#[derive(Debug, Clone, PartialEq)]
pub struct Markdown {
    blocks: Vec<Block>,
}

enum Open {
    Strong(usize),
    Emphasis(usize),
    Strike(usize),
    Link(usize, String),
}

struct Builder<'a> {
    name: Option<&'a dyn Fn(Ref) -> Option<Named>>,
    file: Option<FindFile<'a>>,
    blocks: Vec<Block>,
    cur: Inline,
    open: Vec<Open>,
    lists: Vec<Option<u64>>,
    item: Option<String>,
    code: Option<String>,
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
                let link = match self.file_ref(&url) {
                    Some(found) => Link::Ref(found),
                    None if file_links::is_web(&url) => Link::Url(url),
                    None => return,
                };
                self.cur.links.push((s..end, link));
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

    fn named(&self, token: &str) -> Option<(Ref, Named)> {
        let name = self.name?;
        let found = Ref::of(token)?;
        Some((found, name(found)?))
    }

    fn file_ref(&self, target: &str) -> Option<Ref> {
        let file = self.file?;
        file(&file_links::target(target)?)
    }

    fn plain(&mut self, text: &str) {
        let Some(file) = self.file else {
            self.cur.text.push_str(text);
            return;
        };
        let mut done = 0;
        for (range, link) in file_links::bare(text) {
            let Some(found) = file(&link) else { continue };
            self.cur.text.push_str(&text[done..range.start]);
            let s = self.cur.text.len();
            self.cur.text.push_str(&text[range.clone()]);
            self.path_link(s, found, None);
            done = range.end;
        }
        self.cur.text.push_str(&text[done..]);
    }

    fn path_link(&mut self, s: usize, found: Ref, style: Option<HighlightStyle>) {
        let end = self.cur.text.len();
        self.cur.links.push((s..end, Link::Ref(found)));
        let link = HighlightStyle {
            color: Some(theme::link().into()),
            underline: Some(UnderlineStyle {
                thickness: px(1.),
                color: Some(Hsla::from(theme::link()).opacity(0.45)),
                wavy: false,
            }),
            ..Default::default()
        };
        self.cur
            .highlights
            .push((s..end, style.map_or(link, |s| s.highlight(link))));
    }

    fn text(&mut self, text: &str) {
        if self.name.is_none() || self.open.iter().any(|o| matches!(o, Open::Link(..))) {
            self.cur.text.push_str(text);
            return;
        }
        let mut rest = text;
        while let Some((before, token, after)) = next_id(rest) {
            self.plain(before);
            match self.named(token) {
                Some((found, named)) => {
                    let s = self.cur.text.len();
                    self.cur.text.push_str(&named.name);
                    let end = self.cur.text.len();
                    if named.link {
                        self.cur.links.push((s..end, Link::Ref(found)));
                    }
                    self.cur.highlights.push((
                        s..end,
                        HighlightStyle {
                            color: Some(named.color),
                            font_weight: Some(FontWeight::MEDIUM),
                            underline: named.link.then(|| UnderlineStyle {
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
        self.plain(rest);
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
                let code = HighlightStyle {
                    color: Some(theme::code().into()),
                    background_color: Some(theme::raised().into()),
                    ..Default::default()
                };
                let inside_link = self.open.iter().any(|o| matches!(o, Open::Link(..)));
                match self.file_ref(&t).filter(|_| !inside_link) {
                    Some(found) => self.path_link(s, found, Some(code)),
                    None => self.cur.highlights.push((s..self.cur.text.len(), code)),
                }
            }
            Event::Text(t) => self.text(&t),
            Event::SoftBreak => self.cur.text.push(' '),
            Event::HardBreak => self.cur.text.push('\n'),
            Event::Rule => self.blocks.push(Block::Rule),
            _ => {}
        }
    }
}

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
        Self::build(source, None, None)
    }

    pub fn parse_naming(source: &str, name: &dyn Fn(Ref) -> Option<Named>) -> Self {
        Self::build(source, Some(name), None)
    }

    pub fn parse_linking(
        source: &str,
        name: &dyn Fn(Ref) -> Option<Named>,
        file: FindFile<'_>,
    ) -> Self {
        Self::build(source, Some(name), Some(file))
    }

    fn build(
        source: &str,
        name: Option<&dyn Fn(Ref) -> Option<Named>>,
        file: Option<FindFile<'_>>,
    ) -> Self {
        let mut b = Builder {
            name,
            file,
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

    pub fn path_refs(&self) -> Vec<u32> {
        let mut found = Vec::new();
        let mut add = |inline: &Inline| {
            for (_, link) in &inline.links {
                if let Link::Ref(Ref::Path(id)) = link
                    && !found.contains(id)
                {
                    found.push(*id);
                }
            }
        };
        for block in &self.blocks {
            match block {
                Block::Heading(_, i) | Block::Paragraph(i) | Block::Quote(i) => add(i),
                Block::Item { body, .. } => add(body),
                Block::Table { head, rows } => {
                    head.iter().chain(rows.iter().flatten()).for_each(&mut add)
                }
                Block::Code(_) | Block::Rule => {}
            }
        }
        found
    }

    pub fn render(&self, id: &SharedString) -> AnyElement {
        self.draw(id, None, list_item)
    }

    pub fn render_with_refs(&self, id: &SharedString, on_ref: OnRef) -> AnyElement {
        self.draw(id, Some(on_ref), list_item)
    }

    pub fn render_blocks(&self, id: &SharedString) -> Vec<AnyElement> {
        self.elements(id, None, list_item)
    }

    pub fn heading_block(&self, nth: usize) -> Option<usize> {
        self.blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| matches!(b, Block::Heading(..)))
            .nth(nth)
            .map(|(i, _)| i)
    }

    fn draw(
        &self,
        id: &SharedString,
        on_ref: Option<OnRef>,
        render_item: impl FnMut(usize, usize, &str, &Inline, AnyElement) -> AnyElement,
    ) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .children(self.elements(id, on_ref, render_item))
            .into_any_element()
    }

    fn elements(
        &self,
        id: &SharedString,
        on_ref: Option<OnRef>,
        mut render_item: impl FnMut(usize, usize, &str, &Inline, AnyElement) -> AnyElement,
    ) -> Vec<AnyElement> {
        let mut n = 0u64;
        let mut item_idx = 0usize;
        let mut next = || {
            n += 1;
            ElementId::NamedInteger(id.clone(), n)
        };
        self.blocks
            .iter()
            .map(|block| -> AnyElement {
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
            })
            .collect()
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
    text.on_click(id, ranges, move |ix, window, cx| match &links[ix] {
        Link::Url(url) => cx.open_url(url),
        Link::Ref(found) => {
            if let Some(on_ref) = &on_ref {
                on_ref(*found, window, cx);
            }
        }
    })
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn file_paths_that_resolve_become_links_with_their_line_and_others_stay_text() {
        let asked = std::cell::RefCell::new(Vec::new());
        let file = |link: &FileLink| -> Option<Ref> {
            asked.borrow_mut().push((link.path.clone(), link.line));
            match link.path.as_str() {
                "src/main.rs" => Some(Ref::Path(link.line.unwrap_or(0))),
                "docs/guide.md" => Some(Ref::Path(100)),
                _ => None,
            }
        };
        let md = Markdown::parse_linking(
            "See [the guide](docs/guide.md#L4), src/main.rs:12 and `src/main.rs:3:9`; \
             src/gone.rs is not there and [x100](https://x100.dev) is a site, \
             [a spec](specs/gone.md:1), [a program](calc.exe), [a share](//host/x.exe), \
             [a drive](C:/x.exe) and [a file](file:///C:/x.exe) are none.",
            &|_| None,
            &file,
        );
        let Block::Paragraph(p) = &md.blocks()[0] else {
            panic!("a paragraph")
        };
        let linked: Vec<_> = p
            .links
            .iter()
            .map(|(r, l)| (&p.text[r.clone()], l.clone()))
            .collect();
        assert_eq!(
            linked,
            [
                ("the guide", Link::Ref(Ref::Path(100))),
                ("src/main.rs:12", Link::Ref(Ref::Path(12))),
                ("src/main.rs:3:9", Link::Ref(Ref::Path(3))),
                ("x100", Link::Url("https://x100.dev".into())),
            ]
        );
        assert!(p.text.contains("src/gone.rs is not there"));
        assert!(
            p.text
                .ends_with("a spec, a program, a share, a drive and a file are none.")
        );
        assert!(
            asked.borrow().contains(&("src/gone.rs".into(), None)),
            "a path that does not resolve was asked about and stays text"
        );
        let plain = Markdown::parse("src/main.rs:12");
        let Block::Paragraph(p) = &plain.blocks()[0] else {
            panic!("a paragraph")
        };
        assert!(p.links.is_empty(), "without a finder nothing is a link");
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
                link: true,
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
        let (task, agent, comment, message, file, evidence) = (
            id("tsk", 'A'),
            id("agt", 'B'),
            id("cmt", 'C'),
            id("msg", 'D'),
            id("fil", 'F'),
            id("evi", 'G'),
        );
        let name = |r: Ref| -> Option<Named> {
            let name = match r {
                Ref::Task(_) => "T-004 Fix the login",
                Ref::Agent(_) => "Tech",
                Ref::Comment(_) => "comment by Tech",
                Ref::Message(_) => "the project lead's message",
                Ref::File(_) => "sketch.png",
                Ref::Evidence(_) => "Screenshot evidence",
                Ref::Run(_) => "Build the waitlist",
                Ref::Path(_) => return None,
            };
            Some(Named {
                name: name.into(),
                color: theme::link().into(),
                link: true,
            })
        };
        let unknown = id("tsk", 'Z');
        let source = format!(
            "@{agent} see {comment} on {task}, answering {message}. \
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
                "@Tech see comment by Tech on T-004 Fix the login, answering the project lead's message. \
                 sketch.png and Screenshot evidence show it. \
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
                ("the project lead's message", of(&message)),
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
    fn a_run_id_is_put_by_its_name_as_a_link_to_that_run() {
        let run = "run_01JC6Q4ZB0Q1V7XK4N5W1D8M3H";
        let name = |r: Ref| -> Option<Named> {
            matches!(r, Ref::Run(_)).then(|| Named {
                name: "Build the waitlist".into(),
                color: theme::link().into(),
                link: true,
            })
        };
        let md = Markdown::parse_naming(&format!("See {run} for it."), &name);
        let Block::Paragraph(p) = &md.blocks()[0] else {
            panic!("a paragraph")
        };
        assert_eq!(p.text, "See Build the waitlist for it.");
        assert_eq!(
            p.links,
            [(4..22, Link::Ref(Ref::Run(run.parse().unwrap())))]
        );
    }

    #[test]
    fn a_name_that_is_no_link_is_named_without_a_link() {
        let agent = "agt_01JC6Q4ZB0Q1V7XK4N5W1D8M3F";
        let name = |_: Ref| -> Option<Named> {
            Some(Named {
                name: "Tech".into(),
                color: theme::text().into(),
                link: false,
            })
        };
        let md = Markdown::parse_naming(&format!("Ask {agent} first."), &name);
        let Block::Paragraph(p) = &md.blocks()[0] else {
            panic!("a paragraph")
        };
        assert_eq!(p.text, "Ask Tech first.");
        assert!(p.links.is_empty());
    }

    #[test]
    fn tables_and_code() {
        let md = Markdown::parse("| a | b |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn x() {}\n```\n");
        assert_eq!(texts(&md), ["table 2x1", "code fn x() {}"]);
    }
}
