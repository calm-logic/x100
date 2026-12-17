use x100_client::roadmap::{Folding, Roadmap, Row, Status, Thread, What, Who};
use x100_client::words;
use x100_core::comment::Target as On;
use x100_core::task::Phase;

use super::Ctx;
use crate::page::{
    ACCENT, BAD, BOLD, DIM, GOOD, LINK, Page, Target, WARN, cell, clip, span, spans,
};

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

fn row(page: &mut Page, width: usize, r: &Row) {
    let indent = "  ".repeat(r.depth);
    let marker = match (r.below, r.collapsed) {
        (None, _) => "  ",
        (Some(_), false) => "▾ ",
        (Some(_), true) => "▸ ",
    };
    let live = if r.live { "● " } else { "  " };
    let lead = indent.chars().count() + 4;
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
    if !r.specs.is_empty() {
        about.push(r.specs.join(", "));
    }
    if r.raised_by != "-" {
        about.push(format!("by {}", r.raised_by));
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

pub fn thread(
    c: &Ctx,
    on: On,
    runs: &[x100_core::thread::ThreadInfo],
    specs: Option<&x100_core::spec::SpecList>,
) -> Page {
    let mut page = Page::new();
    let Some(t) = Thread::read(c.p, on.clone()) else {
        page.text("This is gone from the project. Esc goes back.");
        return page;
    };
    page.styled(t.title.clone(), BOLD);
    page.styled(t.about.clone(), DIM);
    let missing = |link: &x100_core::spec::SpecLink| match &on {
        On::Task(task) => specs.is_some_and(|l| l.is_missing(*task, link)),
        On::File(_) => false,
    };
    for link in &t.specs {
        let mut parts = vec![span("  Spec ", DIM), span(link.to_string(), LINK)];
        if missing(link) {
            parts.push(span("  main has no such heading", WARN));
        }
        page.row(spans(parts), Target::SpecLink(link.clone()));
    }
    if !t.specs.is_empty() {
        page.styled("  Enter on a spec opens it at its heading", DIM);
    }
    if let Some(merge) = &t.merge {
        for line in crate::page::wrap(&format!("{merge} · r reviews the change"), c.width.max(8)) {
            page.styled(line, WARN);
        }
    }
    page.paragraph(&t.reaches_words(), "", c.width);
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
                    [
                        Some(super::role(c.p, info.key.agent)),
                        Some(x100_client::thread_view::run_state(info).to_owned()),
                        info.started
                            .map(|at| words::when(at, words::now(), &words::local_zone())),
                    ]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · "),
                    LINK,
                ),
            ]),
            Target::Run(info.key.clone()),
        );
    }
    page.blank();
    for e in &t.entries {
        let did = match &e.what {
            What::Asked { .. } => "asked",
            What::Comment { .. } | What::Report { .. } | What::Recording { .. } => "",
            What::Check { .. } => "ran the check",
            What::Remade { .. } => "made the approved merge again",
            What::Size { .. } => "sized the task",
        };
        let body = match &e.what {
            What::Recording { .. } => "",
            what => what.text(),
        };
        let indent = match e.who {
            Who::Builder => "      ",
            Who::Agent { .. } | Who::Daemon => "  ",
        };
        let when = x100_client::words::when(
            e.at,
            x100_client::words::now(),
            &x100_client::words::local_zone(),
        );
        super::thread::message_header(
            &mut page,
            format!("{} {did} · {when}", e.who.name()),
            match e.who {
                Who::Builder | Who::Agent { .. } => BOLD,
                Who::Daemon => DIM,
            },
            "",
            body,
        );
        if let What::Comment {
            answers: Some(a), ..
        } = &e.what
        {
            page.styled(clip(&format!("{indent}↳ {a}"), c.width), DIM);
        }
        if let What::Comment { line: Some(l), .. } = &e.what {
            page.styled(clip(&format!("{indent}on {l}"), c.width), DIM);
        }
        if !body.is_empty() {
            page.paragraph(body, "  ", c.width);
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

        if let What::Comment {
            evidence,
            attachments,
            ..
        } = &e.what
        {
            for file in attachments {
                page.paragraph(&format!("{} [{}]", file.name, file.id), indent, c.width);
            }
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
        for line in &e.transitions {
            page.styled(clip(line, c.width), DIM);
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
            files: &Default::default(),
        };
        let text = page(&c, &Folding::default()).plain();
        let at = |title: &str| {
            text.find(title)
                .unwrap_or_else(|| panic!("{title} in\n{text}"))
        };
        assert!(at("OPENED-FIRST") < at("OPENED-SECOND"), "{text}");
    }

    #[test]
    fn a_task_threads_names_have_no_colour_and_its_links_have_one() {
        let f = fernleaf();
        let p = ProjectState::fold(&f.log).expect("the scenario folds");
        let d = DaemonState::default();
        let c = Ctx {
            p: &p,
            d: &d,
            width: 120,
            files: &Default::default(),
        };
        let mut links = 0;
        let mut names = 0;
        for task in p.tasks() {
            let t = Thread::read(&p, On::Task(task.task.id)).expect("the thread");
            let page = thread(&c, On::Task(task.task.id), &[], None);
            let spans: Vec<_> = page
                .items
                .iter()
                .flat_map(|i| i.line.spans.iter())
                .collect();
            for link in &t.specs {
                let drawn = spans.iter().find(|s| s.content == link.to_string());
                assert_eq!(drawn.expect("the spec link").style, LINK);
                links += 1;
            }
            for entry in &t.entries {
                let name = entry.who.name();
                let mut drawn = spans
                    .iter()
                    .filter(|s| s.content.starts_with(name) && s.content.contains(" \u{b7} "));
                let header = drawn.next().expect("the author's line");
                assert_eq!(header.style.fg, None, "{name}");
                names += 1;
            }
        }
        assert!(links > 0 && names > 0, "{links} links, {names} names");
    }
}
