use ratatui::text::Line;
use x100_client::thread_view::{
    self as tv, Group, Item, Part, Separator, Shown, SubState, call_input, call_line, call_output,
    first_line,
};
use x100_core::thread::ThreadKey;
use x100_core::time::Timestamp;
use x100_proto::FileFrom;

use super::Ctx;
use crate::page::{ACCENT, BAD, DIM, GOOD, Page, Target, WARN, clip, span, spans};
use crate::thread::{ScreenState, ThreadUi};

pub fn header(c: &Ctx, t: &ThreadUi) -> Vec<Line<'static>> {
    let root = t.root(&t.runs(c.p));
    let mut out = Vec::new();
    if let Some(why) = t.follow_notice() {
        out.push(spans(vec![span(
            clip(
                &format!("This thread cannot be followed now ({why}). Trying again."),
                c.width,
            ),
            WARN,
        )]));
    }
    if let Some(info) = root.as_ref().and_then(|r| t.info(r)) {
        let h = tv::header(c.p, c.d, info, root.as_ref().and_then(|r| t.view_of(r)));
        out.push(spans(vec![span(
            clip(&h.line(), c.width),
            crate::page::BOLD,
        )]));
        if let Some(why) = &h.partial {
            out.push(spans(vec![span(clip(why, c.width), WARN)]));
        }
    }
    if !t.path().is_empty() {
        let mut trail = vec![span("Thread ", DIM)];
        let all: Vec<ThreadKey> = root.into_iter().chain(t.path().iter().cloned()).collect();
        for (i, key) in all.iter().enumerate() {
            if i > 0 {
                trail.push(span(" › ", DIM));
            }
            trail.push(span(thread_name(c, t, key), crate::page::BOLD));
        }
        trail.push(span("   Esc goes back", DIM));
        out.push(spans(trail));
    }
    out
}

fn thread_name(c: &Ctx, t: &ThreadUi, key: &ThreadKey) -> String {
    match t.info(key) {
        Some(i) if key.is_child() => format!(
            "Subagent · {}",
            tv::one_line(
                i.description
                    .as_deref()
                    .or(i.kind.as_deref())
                    .unwrap_or("Subagent"),
                40
            )
        ),
        Some(i) => format!("Run {}", tv::number(c.p, &i.key, t.infos())),
        None => "Thread".into(),
    }
}

pub fn page(c: &Ctx, t: &ThreadUi) -> Page {
    timeline(c, t, false)
}

pub(super) fn timeline(c: &Ctx, t: &ThreadUi, lead_chat: bool) -> Page {
    let mut page = Page::new();
    let runs = t.runs(c.p);
    page.anchor = t
        .shown_key(&runs)
        .map(|k| format!("{k}{}", if t.raw_on { " raw" } else { "" }));
    if t.raw_on {
        raw(&mut page, t);
        return page;
    }
    let (Some(key), Some(view)) = (t.shown_key(&runs), t.view()) else {
        if lead_chat {
            for row in tv::interleave_lead_chat(vec![], t.lead_view(), c.p, false) {
                item(&mut page, c, t, &row, false, FileFrom::Main);
            }
        }
        if page.items.is_empty() && !lead_chat {
            page.styled("No connection has worked for this agent yet.", DIM);
        }
        return page;
    };
    let info = t.info(&key);
    let live = info.is_some_and(tv::live);
    let from = if lead_chat {
        FileFrom::Main
    } else {
        FileFrom::Worktree { agent: key.agent }
    };
    if key.is_child() {
        for shown in tv::folded(tv::items(view), live, |k| t.is_open(k)) {
            item(&mut page, c, t, &shown, live, from);
        }
    } else {
        if let Some(reason) = t.history_error() {
            page.styled(format!("Could not load earlier turns: {reason}"), WARN);
        }
        let mut rows = Vec::new();
        let mut older_unread = false;
        for run in t.infos() {
            let run_view = if run.key == key {
                Some(view)
            } else {
                t.prior_view(&run.key)
            };
            older_unread |= run_view.is_none() && !run.key.is_child() && tv::is_work(c.p, &run.key);
            if let Some(run_view) = run_view {
                rows.extend(tv::run_items(c.p, run, run_view));
            }
        }
        let shown_rows = if lead_chat {
            tv::interleave_lead_chat(rows, t.lead_view(), c.p, older_unread)
        } else {
            rows
        };
        for shown in tv::folded(shown_rows, live, |k| t.is_open(k)) {
            item(&mut page, c, t, &shown, live, from);
        }
    }
    if info.is_some() && t.has_terminal(&runs) && !key.is_child() {
        page.blank();
        page.styled("R shows the raw terminal", DIM);
    }
    page
}

fn raw(page: &mut Page, t: &ThreadUi) {
    page.styled("Raw terminal · R goes back to the thread", DIM);
    let Some(screen) = &t.screen else {
        page.styled("This run has no terminal to show.", DIM);
        return;
    };
    if let ScreenState::Refused(why) = &screen.state {
        page.styled(why.clone(), DIM);
    }
    for row in screen.rows() {
        page.text(row.trim_end().to_owned());
    }
}

struct OpenRow<'a> {
    target: Target,
    open: bool,
    indent: usize,
    glyph: &'a str,
    text: &'a str,
    style: ratatui::style::Style,
}

fn open_row(page: &mut Page, width: usize, row: OpenRow) {
    let chevron = if row.open { "▴" } else { "▾" };
    let room = width.saturating_sub(row.indent + 6);
    page.row(
        spans(vec![
            span(" ".repeat(row.indent), DIM),
            span(format!("{} ", row.glyph), DIM),
            span(clip(row.text, room), row.style),
            span(format!(" {chevron}"), DIM),
        ]),
        row.target,
    );
}

fn block(page: &mut Page, text: &str, indent: usize, width: usize, style: ratatui::style::Style) {
    for line in crate::page::wrap(
        &tv::clip_chars(text, 4_000),
        width.saturating_sub(indent + 2).max(8),
    ) {
        page.line(spans(vec![
            span(" ".repeat(indent), DIM),
            span("│ ", DIM),
            span(line, style),
        ]));
    }
}

fn item(page: &mut Page, c: &Ctx, t: &ThreadUi, shown: &Shown, live: bool, from: FileFrom) {
    let w = c.width;
    let open = t.is_open(&shown.key);
    match &shown.item {
        Item::Message { at, text } => said(
            page,
            c,
            from,
            Said {
                at: *at,
                label: None,
                builder: false,
                tag: "",
            },
            text,
        ),
        Item::Input { text, .. } => {
            open_row(
                page,
                w,
                OpenRow {
                    target: Target::Fold(shown.key.clone()),
                    open,
                    indent: 0,
                    glyph: "↳",
                    text: &format!("Input · {}", first_line(text)),
                    style: DIM,
                },
            );
            if open {
                block(page, text, 2, w, Default::default());
            }
        }
        Item::Group(g) => group(page, t, &shown.key, g, w),
        Item::Fold(f) => open_row(
            page,
            w,
            OpenRow {
                target: Target::Toggle(f.flip.clone()),
                open: f.open,
                indent: 0,
                glyph: "≡",
                text: &f.summary,
                style: if f.failed { BAD } else { DIM },
            },
        ),
        Item::Delegated(_, Some(run)) => {
            let name = x100_client::team_view::run_label(c.p, run.run)
                .unwrap_or_else(|| run.run.to_string());
            page.row(
                spans(vec![
                    span("↗ Delegated ", DIM),
                    span(clip(&name, w.saturating_sub(16)), crate::page::BOLD),
                    span(" ›", DIM),
                ]),
                Target::Run(run.clone()),
            );
        }
        Item::Delegated(call, None) => {
            let mut text = format!("↗ Delegated {}", call_line(call));
            if call.result.is_some() {
                text.push_str(" · summary only");
            }
            page.styled(clip(&text, w), DIM);
        }
        Item::Subagent(sub) => {
            let state = tv::sub_state(sub, live);
            let colour = match state {
                SubState::Working => ACCENT,
                SubState::Done => GOOD,
                SubState::Failed => BAD,
                SubState::Unfinished => DIM,
            };
            page.row(
                spans(vec![
                    span("┃ ", DIM),
                    span("● ", colour),
                    span(
                        clip(&tv::sub_title(sub), w.saturating_sub(34)),
                        crate::page::BOLD,
                    ),
                    span(format!(" · {}", state.word()), colour),
                    span(
                        format!(" · {}", tv::sub_elapsed(sub, x100_client::words::now())),
                        DIM,
                    ),
                    span(" ›", DIM),
                ]),
                Target::Subagent(shown.key.clone()),
            );
            let what = [sub.kind.clone(), sub.model.clone()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
            if !what.is_empty() {
                page.line(spans(vec![span("┃   ", DIM), span(what, DIM)]));
            }
            if !sub.partial.is_empty() {
                page.line(spans(vec![
                    span("┃   ", DIM),
                    span(
                        format!("Partial: {}", tv::partial_words(&sub.partial)),
                        WARN,
                    ),
                ]));
            }
        }
        Item::Action(a) => {
            page.styled(clip(&format!("◆ {}", tv::action_line(a)), w), DIM);
        }
        Item::Posted(msg) => {
            let tag = if msg.question.is_some() {
                "  (asks you)"
            } else {
                ""
            };
            said(
                page,
                c,
                from,
                Said {
                    at: msg.at,
                    label: msg.label(),
                    builder: msg.builder(),
                    tag,
                },
                &msg.text,
            );
            for file in &msg.files {
                page.text(format!("[{}]", file.name));
            }
            if let Some(label) = &msg.answered {
                page.styled(format!("  Answered: {label}"), DIM);
            }
        }
        Item::Need(need) => super::card::draw(page, c, need),
        Item::RunBoundary { title, .. } => {
            page.styled(clip(&format!("── {title} ──"), w), DIM);
        }
        Item::Separator(at, what) => {
            let style = match what {
                Separator::TurnFailed(_) | Separator::Error(_) => BAD,
                _ => DIM,
            };
            page.styled(clip(&format!("── {} ──", what.words(at.turn)), w), style);
        }
        Item::Pack(_, chars) => {
            page.styled(
                clip(
                    &format!("── Started from a start pack of {chars} characters ──"),
                    w,
                ),
                DIM,
            );
        }
    }
}

fn group(page: &mut Page, t: &ThreadUi, key: &str, g: &Group, w: usize) {
    let open = t.is_open(key);
    let mut text = g.summary();
    if g.running() {
        text.push_str(" · running");
    }
    open_row(
        page,
        w,
        OpenRow {
            target: Target::Fold(key.to_owned()),
            open,
            indent: 0,
            glyph: if g.changes() { "✎" } else { "›_" },
            text: &text,
            style: if g.failures() > 0 { BAD } else { DIM },
        },
    );
    if !open {
        return;
    }
    for part in &g.parts {
        let part_key = format!("{key}:{}", part.key());
        let part_open = t.is_open(&part_key);
        let style = if part.failed() { BAD } else { DIM };
        match part {
            Part::Thinking { text, .. } => {
                open_row(
                    page,
                    w,
                    OpenRow {
                        target: Target::Fold(part_key.clone()),
                        open: part_open,
                        indent: 2,
                        glyph: "◌",
                        text: &first_line(text),
                        style,
                    },
                );
                if part_open {
                    block(page, text, 4, w, DIM);
                }
            }
            Part::Call { tool, outcome } => {
                open_row(
                    page,
                    w,
                    OpenRow {
                        target: Target::Fold(part_key.clone()),
                        open: part_open,
                        indent: 2,
                        glyph: "•",
                        text: &call_line(tool),
                        style,
                    },
                );
                if part_open {
                    block(page, &call_input(tool), 4, w, Default::default());
                    if let Some((out, error)) = call_output(tool) {
                        block(page, out, 4, w, if error { BAD } else { DIM });
                    }
                }
                if let Some(a) = outcome.as_ref().filter(|_| part_open || part.failed()) {
                    page.styled(clip(&format!("    ◆ {}", tv::outcome_line(a)), w), style);
                }
            }
            Part::Outcome(a) => {
                page.styled(clip(&format!("  ◆ {}", tv::action_line(a)), w), style);
            }
        }
    }
}

struct Said<'a> {
    at: Timestamp,
    label: Option<&'a str>,
    builder: bool,
    tag: &'a str,
}

fn said(page: &mut Page, c: &Ctx, from: FileFrom, head: Said, body: &str) {
    page.blank();
    let when = x100_client::words::when(
        head.at,
        x100_client::words::now(),
        &x100_client::words::local_zone(),
    );
    let text = match head.label {
        Some(label) => format!("{label} · {when}"),
        None => when,
    };
    let style = if head.builder { GOOD } else { ACCENT };
    message_header(page, text, style, head.tag, body);
    let indent = if head.builder { "      " } else { "  " };
    crate::files::paragraph(page, c.files, from, body, indent, c.width);
}

pub(super) fn message_header(
    page: &mut Page,
    text: String,
    style: ratatui::style::Style,
    tag: &str,
    body: &str,
) {
    let line = spans(vec![span(text, style), span(tag.to_owned(), WARN)]);
    if body.is_empty() {
        page.line(line);
    } else {
        page.row(line, Target::Message(body.to_owned()));
    }
}
