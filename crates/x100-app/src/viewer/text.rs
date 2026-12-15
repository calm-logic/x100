use std::ops::Range;
use std::sync::OnceLock;

use gpui::{
    Context, FontWeight, HighlightStyle, Hsla, Rgba, ScrollStrategy, SharedString, Task,
    UniformListScrollHandle, Window, div, prelude::*, uniform_list,
};
use syntect::easy::HighlightLines;
use syntect::highlighting::{Theme, ThemeSet};
use syntect::parsing::SyntaxSet;

use crate::theme;
use crate::zoom::px;

pub const ROW: f32 = 19.;

type Spans = Vec<(Range<usize>, Rgba)>;

struct Highlighter {
    syntaxes: SyntaxSet,
    theme: Theme,
}

fn highlighter() -> &'static Highlighter {
    static IT: OnceLock<Highlighter> = OnceLock::new();
    IT.get_or_init(|| Highlighter {
        syntaxes: SyntaxSet::load_defaults_newlines(),
        theme: ThemeSet::load_defaults()
            .themes
            .remove("base16-ocean.dark")
            .expect("syntect's default themes hold base16-ocean.dark"),
    })
}

pub fn highlight(name: &str, lines: &[String]) -> Vec<Spans> {
    let h = highlighter();
    let extension = name.rsplit_once('.').map_or(name, |(_, e)| e);
    let syntax = h
        .syntaxes
        .find_syntax_by_extension(extension)
        .or_else(|| {
            lines
                .first()
                .and_then(|l| h.syntaxes.find_syntax_by_first_line(l))
        })
        .unwrap_or_else(|| h.syntaxes.find_syntax_plain_text());
    let mut lines_hl = HighlightLines::new(syntax, &h.theme);
    lines
        .iter()
        .map(|line| {
            let with_end = format!("{line}\n");
            let Ok(regions) = lines_hl.highlight_line(&with_end, &h.syntaxes) else {
                return Vec::new();
            };
            let mut at = 0;
            regions
                .into_iter()
                .filter_map(|(style, piece)| {
                    let start = at;
                    at += piece.len();
                    let end = at.min(line.len());
                    let c = style.foreground;
                    (start < end).then(|| {
                        (
                            start..end,
                            Rgba {
                                r: f32::from(c.r) / 255.,
                                g: f32::from(c.g) / 255.,
                                b: f32::from(c.b) / 255.,
                                a: 1.,
                            },
                        )
                    })
                })
                .collect()
        })
        .collect()
}

pub fn lines_of(text: &str) -> Vec<String> {
    text.lines().map(|l| l.replace('\t', "    ")).collect()
}

pub struct TextView {
    name: String,
    lines: Vec<String>,
    spans: Vec<Spans>,
    first_line: usize,
    marked: Option<usize>,
    scroll: UniformListScrollHandle,
    _highlight: Task<()>,
}

impl TextView {
    pub fn new(name: &str, text: &str, line: Option<u32>, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            name: name.to_owned(),
            lines: Vec::new(),
            spans: Vec::new(),
            first_line: 1,
            marked: None,
            scroll: UniformListScrollHandle::new(),
            _highlight: Task::ready(()),
        };
        view.replace(text, cx);
        view.go_to(line, cx);
        view
    }

    pub fn replace(&mut self, text: &str, cx: &mut Context<Self>) {
        self.lines = lines_of(text);
        self.spans = Vec::new();
        let (name, lines) = (self.name.clone(), self.lines.clone());
        self._highlight = cx.spawn(async move |this, cx| {
            let spans = cx
                .background_executor()
                .spawn(async move { highlight(&name, &lines) })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.spans = spans;
                cx.notify();
            });
        });
        cx.notify();
    }

    pub fn go_to(&mut self, line: Option<u32>, cx: &mut Context<Self>) {
        self.marked = line.map(|l| (l as usize).saturating_sub(1));
        if let Some(at) = self.marked {
            self.scroll
                .scroll_to_item_strict(at, ScrollStrategy::Center);
        }
        cx.notify();
    }

    pub fn marked(&self) -> Option<usize> {
        self.marked
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn highlighted(&self) -> bool {
        !self.spans.is_empty() || self.lines.is_empty()
    }

    pub fn line(&self, at: usize) -> Option<&str> {
        self.lines.get(at).map(String::as_str)
    }

    fn row(&self, at: usize, width: f32) -> gpui::AnyElement {
        let text = self.lines.get(at).cloned().unwrap_or_default();
        let highlights: Vec<(Range<usize>, HighlightStyle)> = self
            .spans
            .get(at)
            .map(|spans| {
                spans
                    .iter()
                    .map(|(r, c)| {
                        (
                            r.clone(),
                            HighlightStyle {
                                color: Some(Hsla::from(*c)),
                                ..Default::default()
                            },
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let marked = self.marked == Some(at);
        div()
            .debug_selector(move || format!("text-line-{}", at + 1))
            .h(px(ROW))
            .w_full()
            .flex()
            .items_center()
            .whitespace_nowrap()
            .when(marked, |d| d.bg(theme::selected()))
            .child(
                div()
                    .flex_none()
                    .w(px(width))
                    .pr(px(12.))
                    .flex()
                    .justify_end()
                    .text_color(if marked { theme::text() } else { theme::dim() })
                    .when(marked, |d| d.font_weight(FontWeight::BOLD))
                    .child(SharedString::from(format!("{}", at + self.first_line))),
            )
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .text_color(theme::body())
                    .child(crate::select::styled(text, highlights)),
            )
            .into_any_element()
    }
}

impl Render for TextView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let digits = self.lines.len().max(1).to_string().len() as f32;
        let width = 16. + digits * 8.5;
        uniform_list(
            "text-lines",
            self.lines.len(),
            cx.processor(move |this, range: Range<usize>, _, _| {
                range.map(|i| this.row(i, width)).collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .debug_selector(|| "text-view".into())
        .size_full()
        .py(px(6.))
        .font_family(theme::MONO)
        .text_size(px(theme::SMALL))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_is_coloured_by_kind_and_plain_text_keeps_its_lines() {
        let lines = lines_of("fn main() {\n\tlet x = \"hi\";\n}\n");
        assert_eq!(lines[1], "    let x = \"hi\";");
        let spans = highlight("main.rs", &lines);
        assert_eq!(spans.len(), 3);
        let colours: std::collections::HashSet<_> =
            spans[1].iter().map(|(_, c)| format!("{c:?}")).collect();
        assert!(
            colours.len() > 1,
            "a keyword and a string differ: {colours:?}"
        );
        let covered: usize = spans[1].iter().map(|(r, _)| r.len()).sum();
        assert_eq!(covered, lines[1].len());
        let plain = highlight("notes.unknownext", &["just words".to_owned()]);
        assert_eq!(plain[0].len(), 1);
    }
}
