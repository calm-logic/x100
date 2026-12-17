use std::ops::Range;
use std::rc::Rc;

use crate::zoom::px;
use gpui::{
    AnyElement, App, ElementId, FontStyle, FontWeight, HighlightStyle, Hsla, SharedString,
    StrikethroughStyle, UnderlineStyle, Window, div, prelude::*,
};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use x100_core::event::Seq;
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
    Preview,
    Task(TaskId),
    Agent(AgentId),
    Comment(CommentId),
    Message(MessageId),
    File(FileId),
    Evidence(EvidenceId),
    Run(RunId),
    Path(u32),
    Commit(u32),
    Skill(u32),
    Event(Seq),
}

impl Ref {
    fn icon(self) -> Option<&'static str> {
        use crate::chat::icons;
        Some(match self {
            Self::Preview => icons::PREVIEW,
            Self::Agent(_) => icons::AGENT,
            Self::File(_) => icons::FILE,
            Self::Path(_) => icons::SOURCE,
            Self::Commit(_) => r#"<circle cx="12" cy="12" r="4"/><path d="M5 12h3m8 0h3"/>"#,
            Self::Skill(_) => r#"<path d="M5 4h11l3 3v13H5zM9 10h6m-6 4h6"/>"#,
            Self::Event(_) => return None,
            Self::Task(_) => {
                r#"<rect x="3" y="3" width="18" height="18" rx="4"/><path d="m7 12 3 3 7-7"/>"#
            }
            Self::Message(_) => {
                r#"<rect x="2" y="5" width="20" height="14" rx="3"/><path d="m3 6 9 7 9-7"/>"#
            }
            Self::Comment(_) => {
                r#"<path d="M3 6q0-3 3-3h12q3 0 3 3v9q0 3-3 3H9l-6 4zM8 9h8m-8 4h5"/>"#
            }
            Self::Evidence(_) => {
                r#"<path d="M2 9q0-3 3-3h2l2-3h6l2 3h2q3 0 3 3v9q0 2-2 2H4q-2 0-2-2z"/><circle cx="12" cy="13" r="4"/>"#
            }
            Self::Run(_) => r#"<circle cx="12" cy="12" r="10"/><path d="m10 8 6 4-6 4z"/>"#,
        })
    }

    pub fn of(token: &str) -> Option<Ref> {
        if token == x100_client::references::PREVIEW {
            return Some(Ref::Preview);
        }
        if let Some(digits) = token.strip_prefix('#') {
            return Some(Ref::Event(Seq(digits.parse().ok()?)));
        }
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
}

#[derive(Debug, Clone, PartialEq)]
pub struct Named {
    pub name: String,
    pub color: Hsla,
    pub link: bool,
}

pub type OnRef = Rc<dyn Fn(Ref, &mut Window, &mut App)>;

pub type FindFile<'a> = &'a dyn Fn(&FileLink) -> Option<Ref>;

pub type FindSkill<'a> = &'a dyn Fn(&str) -> Option<Ref>;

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

#[derive(Default)]
struct Builder<'a> {
    name: Option<&'a dyn Fn(Ref) -> Option<Named>>,
    file: Option<FindFile<'a>>,
    skill: Option<FindSkill<'a>>,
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
            self.skills(&text[done..range.start]);
            let s = self.cur.text.len();
            self.cur.text.push_str(&text[range.clone()]);
            self.link(s, Link::Ref(found), None);
            done = range.end;
        }
        self.skills(&text[done..]);
    }

    fn skills(&mut self, text: &str) {
        let Some(skill) = self.skill else {
            self.cur.text.push_str(text);
            return;
        };
        let mut done = 0;
        for range in x100_client::references::hyphenated(text) {
            let Some(found) = skill(&text[range.clone()]) else {
                continue;
            };
            self.cur.text.push_str(&text[done..range.start]);
            let s = self.cur.text.len();
            self.cur.text.push_str(&text[range.clone()]);
            self.link(s, Link::Ref(found), None);
            done = range.end;
        }
        self.cur.text.push_str(&text[done..]);
    }

    fn events(&mut self, text: &str) {
        let mut done = 0;
        for range in x100_client::references::events(text) {
            let Some((found, named)) = self.named(&text[range.clone()]) else {
                continue;
            };
            self.plain(&text[done..range.start]);
            self.name_it(found, &named);
            done = range.end;
        }
        self.plain(&text[done..]);
    }

    fn name_it(&mut self, found: Ref, named: &Named) {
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

    fn link(&mut self, s: usize, to: Link, style: Option<HighlightStyle>) {
        let end = self.cur.text.len();
        self.cur.links.push((s..end, to));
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

    fn is_in_link(&self) -> bool {
        self.open.iter().any(|o| matches!(o, Open::Link(..)))
    }

    fn text(&mut self, text: &str) {
        if self.is_in_link() {
            self.cur.text.push_str(text);
            return;
        }
        let mut done = 0;
        for address in file_links::addresses(text) {
            self.words(&text[done..address.start]);
            done = address.end;
            let s = self.cur.text.len();
            self.cur.text.push_str(&text[address.clone()]);
            self.link(s, Link::Url(text[address].to_owned()), None);
        }
        self.words(&text[done..]);
    }

    fn words(&mut self, text: &str) {
        if self.name.is_none() {
            self.cur.text.push_str(text);
            return;
        }
        let mut rest = text;
        while let Some((before, token, after)) = x100_client::references::next(rest) {
            self.events(before);
            match self.named(token) {
                Some((found, named)) => self.name_it(found, &named),
                None => self.cur.text.push_str(token),
            }
            rest = after;
        }
        self.events(rest);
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
                    background_color: Some(theme::raised().into()),
                    ..Default::default()
                };
                let is_address = file_links::addresses(&t).first() == Some(&(0..t.len()));
                let path = file_links::target(&t).filter(|l| !l.path.is_empty());
                let skill = self.skill.and_then(|skill| skill(&t));
                let found = match path {
                    _ if self.is_in_link() => None,
                    _ if is_address => Some(Link::Url(t.to_string())),
                    _ if skill.is_some() => skill.map(Link::Ref),
                    Some(path) => self.file.and_then(|file| file(&path)).map(Link::Ref),
                    None => None,
                };
                match found {
                    Some(to) => self.link(s, to, Some(code)),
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

impl Markdown {
    pub fn parse(source: &str) -> Self {
        Self::build(source, None, None, None)
    }

    pub fn parse_naming(source: &str, name: &dyn Fn(Ref) -> Option<Named>) -> Self {
        Self::build(source, Some(name), None, None)
    }

    pub fn parse_linking(
        source: &str,
        name: &dyn Fn(Ref) -> Option<Named>,
        file: FindFile<'_>,
        skill: FindSkill<'_>,
    ) -> Self {
        Self::build(source, Some(name), Some(file), Some(skill))
    }

    fn build(
        source: &str,
        name: Option<&dyn Fn(Ref) -> Option<Named>>,
        file: Option<FindFile<'_>>,
        skill: Option<FindSkill<'_>>,
    ) -> Self {
        let mut b = Builder {
            name,
            file,
            skill,
            ..Default::default()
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

    pub fn render_blocks(&self, id: &SharedString, on_ref: OnRef) -> Vec<AnyElement> {
        self.elements(id, Some(on_ref), list_item)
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

pub(crate) fn context_text(
    shell: bool,
    id: SharedString,
    text: &str,
    name: &dyn Fn(Ref) -> Option<Named>,
    on_ref: OnRef,
) -> AnyElement {
    let mut builder = Builder {
        name: Some(name),
        ..Default::default()
    };
    builder.words(text);
    if shell
        && let Some((cwd, command)) = builder.cur.text.split_once(" $ ")
        && !cwd.contains('\n')
        && command.len() < 64 * 1024
    {
        let mut offset = cwd.len() + 3;
        let mut highlights = vec![(
            0..offset,
            HighlightStyle {
                color: Some(theme::link().into()),
                ..Default::default()
            },
        )];
        let lines: Vec<_> = command.split('\n').map(str::to_owned).collect();
        for (line, spans) in lines
            .iter()
            .zip(crate::viewer::text::highlight("command.sh", &lines))
        {
            for (r, color) in spans {
                highlights.push((
                    offset + r.start..offset + r.end,
                    HighlightStyle {
                        color: Some(color.into()),
                        ..Default::default()
                    },
                ));
            }
            offset += line.len() + 1;
        }
        highlights.append(&mut builder.cur.highlights);
        builder.cur.highlights = highlights;
    }
    inline(id.into(), &builder.cur, Some(&on_ref))
}

const ICON_SPACE: &str = "\u{2003}\u{202f}";

struct Decorated {
    text: String,
    ranges: Vec<Range<usize>>,
    icons: Vec<(usize, &'static str)>,
    styles: Vec<(Range<usize>, HighlightStyle)>,
}

fn decorated(body: &Inline) -> Decorated {
    let mut marks: Vec<_> = body
        .links
        .iter()
        .filter_map(|(span, link)| match link {
            Link::Ref(r) => Some((span.start, r.icon()?)),
            Link::Url(_) => None,
        })
        .collect();
    marks.sort_unstable_by_key(|m| m.0);
    let shift = |i: usize| i + ICON_SPACE.len() * marks.partition_point(|m| m.0 < i);
    let ranges = body
        .links
        .iter()
        .map(|(r, _)| shift(r.start)..shift(r.end))
        .collect();
    let styles = flatten(&body.highlights)
        .into_iter()
        .map(|(r, s)| (shift(r.start)..shift(r.end), s))
        .collect();
    let mut text = String::with_capacity(shift(body.text.len()));
    let mut at = 0;
    for (start, _) in &mut marks {
        text.push_str(&body.text[at..*start]);
        at = *start;
        *start = text.len();
        text.push_str(ICON_SPACE);
    }
    text.push_str(&body.text[at..]);
    Decorated {
        text,
        ranges,
        icons: marks,
        styles,
    }
}

fn inline(id: ElementId, body: &Inline, on_ref: Option<&OnRef>) -> AnyElement {
    if body.links.is_empty() {
        return select::styled(body.text.clone(), flatten(&body.highlights)).into_any_element();
    }
    let Decorated {
        text,
        ranges,
        icons,
        styles,
    } = decorated(body);
    let text = select::styled(text, styles).with_icons(icons);
    let links: Vec<_> = body.links.iter().map(|(_, l)| l.clone()).collect();
    let on_ref = on_ref.cloned();
    text.on_click(id, ranges, move |ix, window, cx| match &links[ix] {
        Link::Url(url) => crate::web::follow_link(url, window, cx),
        Link::Ref(found) => {
            if let Some(on_ref) = &on_ref {
                on_ref(*found, window, cx);
            }
        }
    })
    .into_any_element()
}

#[cfg(test)]
mod tests;
