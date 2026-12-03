//! The Tasks tab as a living roadmap: the task tree, opened on what is in progress and planned,
//! with finished work folded away until `f` shows it in place; a branch collapses and opens with
//! Space, ← and →; Enter opens a task's thread. The rows are `x100_client::roadmap`'s, so the
//! desktop app shows the same ones.

use ratatui::text::Span;
use x100_client::roadmap::{Folding, Roadmap, Row, Status, Thread, What, Who};
use x100_core::comment::Target as On;
use x100_core::task::Phase;

use super::Ctx;
use crate::page::{ACCENT, BAD, BOLD, DIM, GOOD, Page, Target, WARN, cell, clip, span, spans};

/// Columns for the status, the longest being "Failed, in review".
const STATUS_W: usize = 18;

fn style(status: Status) -> ratatui::style::Style {
    match status {
        Status::InProgress | Status::Stopped => WARN,
        Status::InReview { failed: true, .. } | Status::Failed => BAD,
        Status::InReview { .. } => ACCENT,
        Status::Done => GOOD,
        Status::Open | Status::Pending | Status::Cancelled => DIM,
    }
}

pub fn page(c: &Ctx, folding: &Folding) -> Page {
    let map = Roadmap::read(c.p, folding);
    let mut page = Page::new();
    page.styled(
        match (map.finished, map.showing_finished) {
            (0, _) => "In progress and planned. Nothing is finished yet.".to_owned(),
            (_, false) => format!("In progress and planned. {}: f shows them.", words(&map)),
            (_, true) => format!("Everything. {}: f folds them away.", words(&map)),
        },
        DIM,
    );
    page.styled(
        "Enter thread · c comment · Space ← → fold · f finished",
        DIM,
    );
    page.styled(
        format!(
            "{}{}",
            cell("TASK", c.width.saturating_sub(STATUS_W)),
            "STATUS"
        ),
        DIM,
    );
    for r in &map.rows {
        row(&mut page, c.width, r);
    }
    if map.rows.is_empty() {
        page.text(if map.finished > 0 {
            "Nothing is in progress or planned."
        } else {
            "No tasks yet."
        });
    }
    page
}

fn words(map: &Roadmap) -> String {
    match map.finished {
        1 => "1 finished task".to_owned(),
        n => format!("{n} finished tasks"),
    }
}

/// A task's two lines: its place in the tree, title and status; then its number, level, what is
/// under it and what waits for the builder.
fn row(page: &mut Page, width: usize, r: &Row) {
    let indent = "  ".repeat(r.depth);
    let marker = match (r.below, r.collapsed) {
        (None, _) => "  ",
        (Some(_), false) => "▾ ",
        (Some(_), true) => "▸ ",
    };
    let live = if r.live { "● " } else { "  " };
    let lead = indent.chars().count() + 4;
    // A column between the title and the status.
    let title_w = width.saturating_sub(lead + STATUS_W + 1).max(8);
    let finished = r.branch == Phase::Done;
    page.row(
        spans(vec![
            span(format!("{indent}{marker}"), DIM),
            span(live, GOOD),
            span(
                cell(&r.title, title_w),
                if finished { DIM } else { Default::default() },
            ),
            span(" ", DIM),
            span(r.status.label(), style(r.status)),
        ]),
        Target::Task(r.id),
    );
    let mut about = vec![r.code(), r.level.label().to_owned()];
    if !r.serves.is_empty() {
        about.push(r.serves.join(", "));
    }
    if r.raised_by != "-" {
        about.push(format!("by {}", r.raised_by));
    }
    if let Some(b) = r.below {
        about.push(b.words());
    }
    if !r.signals.is_empty() {
        about.push(r.signals.join(", "));
    }
    match r.comments {
        0 => {}
        1 => about.push("1 comment".into()),
        n => about.push(format!("{n} comments")),
    }
    let pad = " ".repeat(lead);
    let room = width.saturating_sub(lead);
    let mut line = vec![span(pad, DIM)];
    let mut used = 0;
    if let Some(n) = r.needs_words() {
        used = n.chars().count() + 3;
        line.push(span(n, WARN));
        line.push(span(" · ", DIM));
    }
    line.push(span(
        clip(&about.join(" · "), room.saturating_sub(used)),
        DIM,
    ));
    page.line(spans(line));
}

/// A task's thread, oldest first: the ask, then comments, recordings and reports.
pub fn thread(c: &Ctx, on: On, runs: &[x100_core::thread::ThreadInfo]) -> Page {
    let mut page = Page::new();
    let Some(t) = Thread::read(c.p, on) else {
        page.text("This is gone from the project. Esc goes back.");
        return page;
    };
    page.styled(t.title.clone(), BOLD);
    page.styled(t.about.clone(), DIM);
    for link in &t.spec_links {
        if link.missing {
            page.styled(format!("  [{} (removed from spec)]", link.label), WARN);
        } else {
            page.styled(format!("  [{}]", link.label), DIM);
        }
    }
    if let Some(merge) = &t.merge {
        page.styled(format!("{merge} · r reviews the change"), WARN);
    }
    page.paragraph(&t.reaches_words(), "", c.width);
    // The runs that acted for the task, in the order they started: Enter opens one's thread.
    let own: Vec<_> = runs
        .iter()
        .filter(|i| !i.key.is_child() && x100_client::thread_view::is_work(c.p, &i.key))
        .collect();
    if !own.is_empty() {
        page.styled("RUNS · Enter opens its thread", DIM);
    }
    for info in own {
        page.row(
            spans(vec![
                span("  ", DIM),
                span(
                    format!(
                        "Run {} · {} · {}",
                        x100_client::thread_view::number(c.p, &info.key, runs),
                        super::role(c.p, info.key.agent),
                        x100_client::thread_view::run_state(info)
                    ),
                    ACCENT,
                ),
            ]),
            Target::Run(info.key.clone()),
        );
    }
    page.blank();
    for e in &t.entries {
        let (did, body): (&str, &str) = match &e.what {
            What::Asked { body, .. } => ("asked", body),
            What::Comment { body, .. } => ("commented", body),
            What::Report {
                failed: true,
                summary,
                ..
            } => ("reported it could not be done", summary),
            What::Report { summary, .. } => ("reported it done", summary),
            What::Recording { .. } => ("recorded the work", ""),
            What::Check { words, .. } => ("ran the check", words),
            What::Remade { words } => ("made the approved merge again", words),
            What::Size { words } => ("sized the task", words),
        };
        // The builder's comments are set in, as the chat sets in their messages.
        let indent = match e.who {
            Who::Builder => "      ",
            Who::Agent { .. } | Who::Daemon => "  ",
        };
        page.line(spans(vec![
            span(indent.to_owned(), DIM),
            span(
                e.who.name().to_owned(),
                match e.who {
                    Who::Builder => GOOD.add_modifier(ratatui::style::Modifier::BOLD),
                    Who::Agent { .. } => ACCENT.add_modifier(ratatui::style::Modifier::BOLD),
                    Who::Daemon => DIM.add_modifier(ratatui::style::Modifier::BOLD),
                },
            ),
            Span::styled(format!(" {did} · {}", e.at), DIM),
        ]));
        if let What::Comment {
            answers: Some(a), ..
        } = &e.what
        {
            page.styled(clip(&format!("{indent}↳ {a}"), c.width), DIM);
        }
        if let What::Comment { line: Some(l), .. } = &e.what {
            page.styled(clip(&format!("{indent}on {l}"), c.width), DIM);
        }
        if let What::Check {
            passed: false,
            output,
            ..
        } = &e.what
        {
            for line in output
                .lines()
                .rev()
                .take(8)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
            {
                page.styled(clip(&format!("{indent}│ {line}"), c.width), DIM);
            }
        }
        if let What::Recording { name, how, .. } = &e.what {
            page.paragraph(&format!("▶ {name}: {how}"), indent, c.width);
        }
        if !body.is_empty() {
            page.paragraph(body, indent, c.width);
        }
        if let What::Comment { evidence, .. } = &e.what {
            for ev in evidence {
                let mut line = format!("[{} · {}] {}", ev.kind, ev.environment, ev.summary);
                if let Some(detail) = &ev.detail {
                    line.push_str(&format!(" ({detail})"));
                }
                if let Some(f) = &ev.file {
                    line.push_str(&format!(" [{}]", f.name));
                }
                page.paragraph(&line, indent, c.width);
            }
        }
        page.blank();
    }
    page
}

#[cfg(test)]
mod tests {
    use x100_core::event::{Envelope, ProjectEvent, Seq};
    use x100_core::fold::{DaemonState, ProjectState};
    use x100_core::id::TaskId;
    use x100_core::testing::fernleaf;

    use super::*;

    /// Two tasks opened in the same millisecond, the second with the smaller id, are listed as
    /// the log opened them.
    #[test]
    fn tasks_opened_in_the_same_millisecond_are_listed_as_the_log_opened_them() {
        let log = fernleaf().log;
        let mut p = ProjectState::fold(&log).expect("the scenario folds");
        let last = log.last().unwrap();
        let (task, opening) = log
            .iter()
            .find_map(|e| match &e.event {
                ProjectEvent::TaskOpened { task, opening } => Some((task.clone(), opening.clone())),
                _ => None,
            })
            .unwrap();
        for (n, (id, title)) in [(u128::MAX - 1, "OPENED-FIRST"), (1, "OPENED-SECOND")]
            .into_iter()
            .enumerate()
        {
            let mut task = task.clone();
            task.id = TaskId::from_u128(id);
            task.title = title.into();
            let e = Envelope {
                seq: Seq(last.seq.0 + 1 + n as u64),
                at: last.at,
                by: last.by,
                event: ProjectEvent::TaskOpened {
                    task,
                    opening: opening.clone(),
                },
            };
            p.apply(&e).expect("the task opens");
        }
        let d = DaemonState::default();
        let c = Ctx {
            p: &p,
            d: &d,
            width: 120,
            colours: crate::look::Colours::Basic,
        };
        let text = page(&c, &Folding::default()).plain();
        let at = |title: &str| {
            text.find(title)
                .unwrap_or_else(|| panic!("{title} in\n{text}"))
        };
        assert!(at("OPENED-FIRST") < at("OPENED-SECOND"), "{text}");
    }
}
