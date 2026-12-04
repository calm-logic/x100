//! An agent's thread in text: the desktop app's thread pane, drawn as lines.
//!
//! **Decided by the owner, 2026-12-03:** the assistant's words as plain paragraphs; the work
//! between them as one summary row that opens to a row for each call, each of which opens to its
//! input and output; thinking as a row of its own; a subagent as a card that opens its thread;
//! what x100 did about an action where it happened; a turn or a driver changing as a thin rule;
//! and a foot that says what the thread waits on.

use ratatui::text::Line;
use x100_client::thread_view::{
    self as tv, Item, Separator, Shown, SubState, call_input, call_line, call_output, first_line,
};
use x100_core::thread::ThreadKey;
use x100_core::time::Timestamp;

use super::Ctx;
use crate::page::{ACCENT, BAD, DIM, GOOD, Page, Target, WARN, clip, span, spans};
use crate::thread::{ScreenState, ThreadUi};

/// The lines above the page for a thread: the runs the agent is in, and the way back from a
/// subagent's thread.
pub fn header(c: &Ctx, t: &ThreadUi) -> Vec<Line<'static>> {
    let root = t.root(c.p);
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
        let h = tv::header(c.p, c.d, info);
        out.push(spans(vec![span(clip(&h.meta, c.width), DIM)]));
    }
    if !t.path.is_empty() {
        let mut trail = vec![span("Thread ", DIM)];
        let all: Vec<ThreadKey> = root.into_iter().chain(t.path.iter().cloned()).collect();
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

fn now() -> Timestamp {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    Timestamp::from_millis(ms)
}

/// The page of the thread shown, or of its run's raw terminal.
pub fn page(c: &Ctx, t: &ThreadUi) -> Page {
    timeline(c, t, false)
}

pub(super) fn timeline(c: &Ctx, t: &ThreadUi, chief_chat: bool) -> Page {
    let mut page = Page::new();
    // A paged-up view is held to the thread it was paging, the raw terminal being another page.
    page.anchor = t
        .shown_key(c.p)
        .map(|k| format!("{k}{}", if t.raw_on { " raw" } else { "" }));
    if t.raw_on {
        raw(&mut page, t);
        return page;
    }
    let (Some(key), Some(view)) = (t.shown_key(c.p), t.view()) else {
        for row in tv::with_posts(vec![], c.p, t.agent, chief_chat) {
            item(&mut page, c, t, &row, false);
        }
        if page.items.is_empty() && !chief_chat {
            page.styled("No driver has worked for this agent yet.", DIM);
        }
        return page;
    };
    let info = t.info(&key);
    let live = info.is_some_and(tv::live);
    if key.is_child() {
        for shown in tv::items(view) {
            item(&mut page, c, t, &shown, live);
        }
    } else {
        if let Some(reason) = &t.history_error {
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
            older_unread |=
                run_view.is_none() && !run.key.is_child() && tv::is_work(c.p, &run.key);
            if let Some(run_view) = run_view {
                rows.extend(tv::run_items(c.p, run, run_view));
            }
        }
        for shown in tv::with_posts_from(rows, c.p, t.agent, chief_chat, older_unread) {
            item(&mut page, c, t, &shown, live);
        }
    }
    if let Some(info) = info {
        let foot = tv::foot(info, view);
        page.blank();
        if let Some(why) = &foot.partial {
            page.styled(format!("This capture is partial: {why}."), WARN);
        }
        if let Some(waiting) = &foot.waiting {
            page.styled(format!("{waiting} · {} agents active", foot.count()), DIM);
        }
        if t.has_terminal(c.p) && !key.is_child() {
            page.styled("R shows the raw terminal", DIM);
        }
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

/// A row of a thread that opens and folds.
struct OpenRow<'a> {
    key: &'a str,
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
        Target::Fold(row.key.to_owned()),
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

fn item(page: &mut Page, c: &Ctx, t: &ThreadUi, shown: &Shown, live: bool) {
    let w = c.width;
    let open = t.is_open(&shown.key);
    match &shown.item {
        Item::Message { text, .. } => {
            page.blank();
            message_block(page, "Agent", ACCENT, text, "", w);
        }
        Item::Input { text, .. } => {
            open_row(
                page,
                w,
                OpenRow {
                    key: &shown.key,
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
        Item::Thinking { text, .. } => {
            open_row(
                page,
                w,
                OpenRow {
                    key: &shown.key,
                    open,
                    indent: 0,
                    glyph: "◌",
                    text: &first_line(text),
                    style: DIM,
                },
            );
            if open {
                block(page, text, 2, w, DIM);
            }
        }
        Item::Work(work) => {
            let glyph = if work
                .tools
                .iter()
                .any(|t| tv::kind(&t.name) == tv::Kind::Change)
            {
                "✎"
            } else {
                "›_"
            };
            let mut text = work.summary();
            if work.errors() > 0 {
                text.push_str(&format!(" · {} failed", work.errors()));
            }
            if work.running() {
                text.push_str(" · running");
            }
            open_row(
                page,
                w,
                OpenRow {
                    key: &shown.key,
                    open,
                    indent: 0,
                    glyph,
                    text: &text,
                    style: DIM,
                },
            );
            if open {
                for call in &work.tools {
                    let key = format!("{}:call:{}", shown.key, call.call);
                    let call_open = t.is_open(&key);
                    let failed = matches!(call.result, Some((_, true)));
                    open_row(
                        page,
                        w,
                        OpenRow {
                            key: &key,
                            open: call_open,
                            indent: 2,
                            glyph: "•",
                            text: &call_line(call),
                            style: if failed { BAD } else { DIM },
                        },
                    );
                    if call_open {
                        block(page, &call_input(call), 4, w, Default::default());
                        if let Some((out, error)) = call_output(call) {
                            block(page, out, 4, w, if error { BAD } else { DIM });
                        }
                    }
                }
            }
        }
        Item::Delegated(call) => {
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
                    span(format!(" · {}", tv::sub_elapsed(sub, now())), DIM),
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
            message_block(page, &msg.author, ACCENT, &msg.text, tag, w);
            for file in &msg.files {
                page.text(format!("[{}]", file.name));
            }
        }
        Item::RunBoundary { title, .. } => {
            page.styled(clip(&format!("── {title} ──"), w), DIM);
        }
        Item::Separator(at, what) => {
            let style = match what {
                Separator::TurnEnded(x100_core::transcript::TurnEnd::Failed { .. }) => BAD,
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

pub(super) fn message_block(
    page: &mut Page,
    who: &str,
    style: ratatui::style::Style,
    body: &str,
    tag: &str,
    width: usize,
) {
    if who.chars().count() > 6 || body.is_empty() {
        page.line(spans(vec![
            span(who.to_owned(), style),
            span(tag.to_owned(), WARN),
        ]));
        if !body.is_empty() {
            page.paragraph(body, "  ", width);
        }
        return;
    }
    let mut first = true;
    for line in crate::page::wrap(body, width.saturating_sub(7).max(10)) {
        if first {
            let mut parts = vec![
                span(format!("{who:<6}"), style),
                span(" ", Default::default()),
                span(line, Default::default()),
            ];
            if !tag.is_empty() {
                parts.push(span(tag.to_owned(), WARN));
            }
            page.line(spans(parts));
            first = false;
        } else {
            page.text(format!("       {line}"));
        }
    }
}
