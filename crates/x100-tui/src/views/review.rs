//! A merge under review (R7), in place of the Tasks tab: what it waits on, its checks with the
//! end of a failing one's output, its evidence and report, then the diff a page at a time with
//! the builder's comments under their lines. Each line the merge would leave is a row to select:
//! `c` comments on it. The rows are `x100_client::review`'s, so the app shows the same ones.

use x100_client::review::{Review, Row, rows, summary, wrap};
use x100_core::review::LineKind;

use super::Ctx;
use crate::app::ReviewUi;
use crate::page::{ACCENT, BAD, BOLD, DIM, GOOD, Page, Target, WARN, clip, span, spans};

/// The keys that do something on the review as it is, as the page and the footer read them: Esc
/// first, so a narrow terminal cuts the others rather than the way back.
pub fn keys(m: Option<&Review>, ui: &ReviewUi) -> String {
    let mut keys = vec!["Esc back"];
    let Some(m) = m else {
        return keys.concat();
    };
    if matches!(&ui.diff, Some(Ok(_))) {
        keys.push("↑↓ line · c comment");
    }
    if m.held.is_some() {
        keys.push("a approve");
    }
    if m.can_send_back {
        keys.push("b send back");
    }
    if m.can_check_again {
        keys.push("g check again");
    }
    if matches!(&ui.diff, Some(Ok(d)) if d.pages > 1) {
        keys.push("[ ] page");
    }
    keys.join(" · ")
}

pub fn page(c: &Ctx, ui: &ReviewUi) -> Page {
    let mut page = Page::new();
    let Some(m) = Review::read(c.p, ui.task) else {
        page.text("This merge is not waiting any more: it landed or went back. Esc goes back.");
        return page;
    };
    page.styled(format!("Review · {}", m.title), BOLD);
    page.styled(m.status.clone(), WARN);
    page.styled(clip(&keys(Some(&m), ui), c.width), DIM);
    page.blank();
    page.styled("CHECKS", DIM);
    if m.checks.is_empty() {
        page.styled("  No check ran on this merge.", DIM);
    }
    for check in &m.checks {
        page.line(spans(vec![
            span(
                if check.passed { "  ✓ " } else { "  ✗ " },
                if check.passed { GOOD } else { BAD },
            ),
            span(
                clip(&check.words, c.width.saturating_sub(4)),
                Default::default(),
            ),
        ]));
        page.styled(clip(&format!("    {}", check.host), c.width), DIM);
        if !check.passed {
            let tail: Vec<&str> = check.output.lines().rev().take(8).collect();
            for line in tail.into_iter().rev() {
                page.styled(clip(&format!("    │ {line}"), c.width), DIM);
            }
        }
        if let Some((_, name)) = &check.log {
            page.styled(
                clip(
                    &format!("    The whole of it is {name}, in Files."),
                    c.width,
                ),
                DIM,
            );
        }
    }
    page.styled("EVIDENCE", DIM);
    if m.evidence.is_empty() {
        page.styled("  No recording.", DIM);
    }
    for (_, name) in &m.evidence {
        page.text(format!("  ▶ {name}"));
    }
    if let Some(report) = &m.report {
        page.styled("THE REPORT", DIM);
        page.paragraph(report, "  ", c.width);
    }
    page.blank();
    let diff = match &ui.diff {
        None => {
            page.styled("Reading the diff…", DIM);
            return page;
        }
        Some(Err(why)) => {
            page.paragraph(why, "", c.width);
            return page;
        }
        Some(Ok(d)) => d,
    };
    page.styled(summary(diff), ACCENT);
    for row in rows(c.p, diff) {
        match row {
            Row::File {
                path,
                status,
                counts,
                note,
            } => {
                page.blank();
                page.line(spans(vec![
                    span(path, BOLD),
                    span(format!("  {status} · {counts}"), DIM),
                ]));
                if let Some(note) = note {
                    page.styled(format!("  {note}"), DIM);
                }
            }
            Row::Hunk { header } => {
                page.styled(clip(&header, c.width), DIM);
            }
            Row::Line {
                path,
                kind,
                old,
                new,
                text,
            } => {
                let number =
                    |n: Option<u32>| n.map_or_else(|| "    ".to_owned(), |n| format!("{n:>4}"));
                let (mark, style) = match kind {
                    LineKind::Added => ("+", GOOD),
                    LineKind::Removed => ("-", BAD),
                    LineKind::Context => (" ", Default::default()),
                };
                let removed = kind == LineKind::Removed;
                let at = if removed { old } else { new };
                let whole = at.is_some_and(|n| ui.whole.contains(&(path.clone(), n, removed)));
                // A long line wraps under itself, its numbers and mark on its first row; every
                // row of it is the line, to comment on.
                let (pieces, hidden) = wrap(&text, c.width.saturating_sub(11), whole);
                for (k, piece) in pieces.into_iter().enumerate() {
                    let lead = if k == 0 {
                        format!("{} {} {mark}", number(old), number(new))
                    } else {
                        " ".repeat(11)
                    };
                    let line = spans(vec![span(lead, DIM), span(piece, style)]);
                    match at {
                        Some(n) => page.row(
                            line,
                            Target::Line {
                                file: path.clone(),
                                line: n,
                                removed,
                            },
                        ),
                        None => page.line(line),
                    };
                }
                if hidden > 0 {
                    let more = spans(vec![
                        span(" ".repeat(11), DIM),
                        span(
                            format!("… {hidden} more characters: Enter shows all"),
                            ACCENT,
                        ),
                    ]);
                    match at {
                        Some(n) => page.row(
                            more,
                            Target::WholeLine {
                                file: path,
                                line: n,
                                removed,
                            },
                        ),
                        None => page.line(more),
                    };
                }
            }
            Row::Comment {
                who, body, moved, ..
            } => {
                let about = match moved {
                    Some(m) => format!("{who}, {m}"),
                    None => who,
                };
                page.styled(clip(&format!("          ┃ {about}"), c.width), DIM);
                page.paragraph(&body, "          ┃ ", c.width);
            }
        }
    }
    page
}
