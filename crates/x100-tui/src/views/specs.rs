use x100_client::roadmap;
use x100_core::spec::{self, SpecLink, SpecList, SpecText};

use super::Ctx;
use crate::app::SpecsUi;
use crate::page::{ACCENT, BOLD, DIM, Page, Target, WARN, span, spans};

pub fn page(c: &Ctx, ui: &SpecsUi) -> Page {
    let mut page = Page::new();
    if c.p.project().is_some_and(|p| !p.settings.specs) {
        page.text("Specs are off in this project. Settings turns them on.");
        return page;
    }
    match (&ui.open, &ui.text) {
        (Some(path), Some(Ok(text))) if text.path == *path => file(&mut page, c, text),
        (Some(path), Some(Err(e))) => {
            page.styled(format!("Could not read {path}: {e}"), WARN);
        }
        (Some(path), _) => {
            page.styled(format!("Reading {path} on main…"), DIM);
        }
        (None, _) => match &ui.list {
            Some(Ok(list)) => listed(&mut page, c, list),
            Some(Err(e)) => {
                page.styled(format!("Could not list the specs: {e}"), WARN);
            }
            None => {
                page.styled("Reading the specs on main…", DIM);
            }
        },
    }
    page
}

fn short(commit: &x100_core::git::CommitId) -> &str {
    &commit.0[..commit.0.len().min(8)]
}

fn listed(page: &mut Page, c: &Ctx, list: &SpecList) {
    let at = list.commit.as_ref().map_or_else(
        || "main has no commit yet".to_owned(),
        |h| format!("main at {}", short(h)),
    );
    page.styled(format!("Spec files under {}/ on {at}", list.dir), BOLD);
    page.styled(
        "The project lead keeps them; edits land through its work like any file.",
        DIM,
    );
    page.blank();
    if list.files.is_empty() {
        page.text(format!(
            "No Markdown files under {}/ on main yet.",
            list.dir
        ));
    }
    let numbers = roadmap::task_numbers(c.p);
    let code = |t: &x100_core::id::TaskId| roadmap::task_code(numbers.get(t).copied().unwrap_or(0));
    for f in &list.files {
        page.row(
            spans(vec![span(f.path.clone(), ACCENT.patch(BOLD))]),
            Target::SpecFile(f.path.clone()),
        );
        for h in &f.headings {
            let mut parts = vec![
                span("  ".repeat(usize::from(h.level)), Default::default()),
                span(h.text.clone(), Default::default()),
                span(format!("  #{}", h.anchor), DIM),
            ];
            if !h.tasks.is_empty() {
                let codes: Vec<String> = h.tasks.iter().map(code).collect();
                parts.push(span(format!("  {}", codes.join(", ")), ACCENT));
            }
            let target = match h.tasks.first() {
                Some(task) => Target::Task(*task),
                None => Target::SpecFile(f.path.clone()),
            };
            page.row(spans(parts), target);
        }
        page.blank();
    }
    if list.missing.is_empty() {
        return;
    }
    page.styled("LINKS MAIN DOES NOT HAVE", BOLD);
    for m in &list.missing {
        page.row(
            spans(vec![
                span(format!("  {} ", code(&m.task)), WARN),
                span(m.link.to_string(), Default::default()),
            ]),
            Target::Task(m.task),
        );
    }
}

fn file(page: &mut Page, c: &Ctx, text: &SpecText) {
    page.styled(
        format!("{} on main at {}", text.path, short(&text.commit)),
        BOLD,
    );
    page.blank();
    let headings = spec::headings(&text.text);
    for (n, line) in text.text.lines().enumerate() {
        let Some(h) = headings.iter().find(|h| h.line == n) else {
            page.paragraph(line, "", c.width);
            continue;
        };
        let target = SpecLink::parse(&format!("{}#{}", text.path, h.anchor))
            .map_or_else(|_| Target::SpecFile(text.path.clone()), Target::SpecLink);
        page.row(spans(vec![span(line.to_owned(), BOLD)]), target);
    }
}
