use x100_client::file_links::origin;
use x100_client::table::first_line;
use x100_client::words;
use x100_core::repo_file::FileKind;
use x100_proto::PathContent;

use super::Ctx;
use crate::files::FileUi;
use crate::page::{ACCENT, BAD, BOLD, DIM, LINK, Page, Target, cell, clip, span, spans};

const MAX_COLUMN: usize = 24;

pub fn page(c: &Ctx, f: &FileUi) -> Page {
    let mut page = Page::new();
    let from = match &f.read {
        Some(Ok(content)) => origin(&content.read_from, Some(c.p)),
        _ => String::new(),
    };
    page.line(spans(vec![
        span(f.at.found.path.clone(), BOLD),
        span(format!("  {from}"), DIM),
    ]));
    page.blank();
    match &f.read {
        None => {
            page.styled("Reading the file…", DIM);
        }
        Some(Err(why)) => {
            page.styled(why.clone(), BAD);
        }
        Some(Ok(content)) => match content.kind {
            FileKind::Text | FileKind::Markdown => lines(&mut page, content, f, c.width),
            FileKind::Csv | FileKind::Tsv => table(&mut page, f, c.width),
            FileKind::Html
            | FileKind::Image
            | FileKind::Pdf
            | FileKind::Video
            | FileKind::Other => card(&mut page, content),
        },
    }
    if f.more() {
        page.row(
            spans(vec![span(
                "More of the file is not shown: Enter reads the next part",
                LINK,
            )]),
            Target::FileMore,
        );
    }
    page
}

fn lines(page: &mut Page, content: &PathContent, f: &FileUi, width: usize) {
    let text = String::from_utf8_lossy(&content.data.0);
    let all: Vec<&str> = text.lines().collect();
    let gutter = all.len().to_string().len();
    for (i, line) in all.iter().enumerate() {
        let n = i as u32 + 1;
        let style = if f.at.line == Some(n) { ACCENT } else { DIM };
        let shown = clip(
            &line.replace('\t', "    "),
            width.saturating_sub(gutter + 3),
        );
        page.row(
            spans(vec![
                span(format!("{n:>gutter$} │ "), style),
                span(shown, Default::default()),
            ]),
            Target::FileLine(n),
        );
    }
}

fn table(page: &mut Page, f: &FileUi, width: usize) {
    let t = match &f.table {
        Some(Ok(t)) => t,
        Some(Err(e)) => {
            page.styled(format!("This table could not be read: {e}"), BAD);
            return;
        }
        None => return,
    };
    let widths: Vec<usize> = t
        .longest()
        .into_iter()
        .map(|w| w.clamp(3, MAX_COLUMN))
        .collect();
    let so_far = if f.more() { " so far" } else { "" };
    page.styled(
        format!("{} rows · {} columns{so_far}", t.rows.len(), t.columns()),
        DIM,
    );
    page.styled(row_text(&t.head, &widths, width), BOLD);
    page.styled(clip(&"─".repeat(width), width), DIM);
    for (i, row) in t.rows.iter().enumerate() {
        page.row(
            spans(vec![span(
                row_text(row, &widths, width),
                Default::default(),
            )]),
            Target::FileLine(i as u32 + 1),
        );
    }
}

fn row_text(cells: &[String], widths: &[usize], width: usize) -> String {
    let joined = widths
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let full = cells.get(i).map_or("", String::as_str);
            let shown = first_line(full);
            if shown.len() < full.len() {
                cell(&format!("{shown}…"), *w)
            } else {
                cell(shown, *w)
            }
        })
        .collect::<Vec<_>>()
        .join(" │ ");
    clip(joined.trim_end(), width)
}

fn card(page: &mut Page, content: &PathContent) {
    page.text(format!(
        "{} · {}",
        words::kind(&content.media_type),
        words::size(content.size)
    ));
    page.styled(
        "The terminal does not show this kind of file: o opens it with the system's app",
        DIM,
    );
}
