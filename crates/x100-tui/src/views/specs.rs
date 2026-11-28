//! The Specs tab: BRD, PRD and ADD, each with its author, revision, status and commentable items.

use x100_client::roadmap;
use x100_client::words;
use x100_core::comment::Target as CommentTarget;
use x100_core::spec::{SpecKind, SpecStatus};

use super::Ctx;
use crate::page::{ACCENT, BOLD, DIM, Page, Target, clip, span, spans};

pub const KINDS: [SpecKind; 3] = [SpecKind::Brd, SpecKind::Prd, SpecKind::Add];

pub fn page(c: &Ctx, open: SpecKind) -> Page {
    let mut page = Page::new();
    page.line(spans(
        KINDS
            .iter()
            .flat_map(|k| {
                let style = if *k == open { ACCENT.patch(BOLD) } else { DIM };
                [
                    span(format!(" {} ", words::spec_abbreviation(*k)), style),
                    span(" ", Default::default()),
                ]
            })
            .collect(),
    ));
    page.styled(
        "Left and right switch document · Enter opens an item's thread · c comments.",
        DIM,
    );
    page.blank();
    match c.p.spec(open) {
        None => {
            page.text(format!(
                "No {} has been written yet.",
                words::spec_name(open)
            ));
        }
        Some(s) => {
            let s = &s.spec;
            page.styled(
                format!(
                    "{} · by {} · revision {} · {}",
                    words::spec_name(open),
                    super::role(c.p, s.author),
                    s.revision,
                    match s.status {
                        SpecStatus::Draft => "Draft",
                        SpecStatus::Approved => "Approved",
                    }
                ),
                BOLD,
            );
            page.blank();
            for line in s.body.lines() {
                page.paragraph(line, "", c.width);
            }
            let items = roadmap::spec_items(c.p, open);
            if !items.is_empty() {
                page.blank();
                page.styled("SPEC ITEMS", BOLD);
                for item in items {
                    let CommentTarget::SpecItem { spec, item: key } = item.target else {
                        continue;
                    };
                    let prefix = match &item.marker {
                        Some(m) => format!("  {m} "),
                        None => "  - ".to_owned(),
                    };
                    let mut meta = Vec::new();
                    if let Some(sec) = &item.section {
                        meta.push(sec.clone());
                    }
                    if item.removed {
                        meta.push("removed".into());
                    }
                    if !item.linked_tasks.is_empty() {
                        meta.push(item.linked_tasks.join(", "));
                    }
                    match item.comments {
                        0 => {}
                        1 => meta.push("1 comment".into()),
                        n => meta.push(format!("{n} comments")),
                    }
                    let suffix = if meta.is_empty() {
                        String::new()
                    } else {
                        format!("  [{}]", meta.join(" · "))
                    };
                    page.row(
                        spans(vec![
                            span(prefix, DIM),
                            span(
                                clip(
                                    &item.text,
                                    c.width.saturating_sub(suffix.chars().count() + 6).max(16),
                                ),
                                Default::default(),
                            ),
                            span(suffix, DIM),
                        ]),
                        Target::SpecItem { spec, item: key },
                    );
                }
            }
            let linked = roadmap::tasks_for_spec(c.p, open);
            if !linked.is_empty() {
                page.blank();
                page.styled("LINKED TASKS", BOLD);
                for task in linked {
                    page.styled(
                        format!("  {} · {} ({})", task.code, task.title, task.status.label()),
                        Default::default(),
                    );
                    page.paragraph(&task.targets.join(" · "), "    ", c.width);
                }
            }
        }
    }
    let legacy = [
        x100_core::id::SpecDocId::legacy(SpecKind::Brd),
        x100_core::id::SpecDocId::legacy(SpecKind::Prd),
        x100_core::id::SpecDocId::legacy(SpecKind::Add),
    ];
    let docs: Vec<_> =
        c.p.spec_docs()
            .filter(|d| !legacy.contains(&d.doc.id))
            .collect();
    if !docs.is_empty() {
        page.blank();
        page.styled("SPECIFICATION DOCUMENTS", BOLD);
        for doc in docs {
            page.styled(
                format!(
                    "  {} · by {} · rev {} · {:?}",
                    doc.doc.title,
                    super::role(c.p, doc.doc.author),
                    doc.doc.revision,
                    doc.doc.status
                ),
                BOLD,
            );
            for spec in c.p.specs_in_doc(doc.doc.id) {
                let tax = match &spec.spec.subcategory {
                    Some(sub) => format!("{} / {}", spec.spec.category, sub),
                    None => spec.spec.category.clone(),
                };
                let code = spec
                    .spec
                    .code
                    .as_deref()
                    .map(|c| format!("{c} "))
                    .unwrap_or_default();
                page.text(format!("    {code}{} [{tax}]", spec.spec.title));
            }
        }
    }
    page
}
