//! The chat with the CEO: what the builder said, what the CEO answered and asked, and its reports.

use x100_client::review::Card;
use x100_core::agent::AgentState;
use x100_core::fold::ChatItem;
use x100_core::message::Route;
use x100_core::task::Outcome;

use super::Ctx;
use crate::page::{ACCENT, BAD, BOLD, DIM, GOOD, Page, WARN, span, spans};

pub fn page(c: &Ctx) -> Page {
    let mut page = Page::new();
    let files = |ids: &[x100_core::id::FileId]| -> String {
        ids.iter()
            .filter_map(|id| c.p.file(*id))
            .map(|f| format!("[{}]", f.file.name))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let started = c.p.chat().iter().any(|e| match &e.item {
        ChatItem::Message(id) => {
            c.p.message(*id)
                .is_some_and(|m| m.message.route == Route::BuilderToCeo)
        }
        ChatItem::Report { .. } => false,
    });
    if !started {
        page.text(
            "Tell the chief what you want built. Sending your first message starts the work.",
        );
    }
    for entry in c.p.chat() {
        match &entry.item {
            ChatItem::Message(id) => {
                let Some(m) = c.p.message(*id) else { continue };
                let (who, style) = match m.message.route {
                    Route::BuilderToCeo => ("You", BOLD),
                    Route::DaemonToBuilder => ("x100", WARN),
                    _ => ("Chief", ACCENT.patch(BOLD)),
                };
                let mut body = x100_client::questions::display(&m.message);
                let attached = files(&m.message.attachments);
                if !attached.is_empty() {
                    body.push('\n');
                    body.push_str(&attached);
                }
                let tag = if m.message.is_builder_question() && m.reply.is_none() {
                    "  (asks you)"
                } else {
                    ""
                };
                push_message(&mut page, who, style, &body, tag, c.width);
            }
            ChatItem::Report { task, report } => {
                let title =
                    c.p.task(*task)
                        .map_or_else(|| "a task".into(), |t| t.task.title.clone());
                let card = x100_client::review::card(
                    c.p,
                    *task,
                    entry.seq,
                    !matches!(report.outcome, Outcome::Completed),
                );
                let style = match card {
                    Card::Done => GOOD,
                    Card::Failed => BAD,
                    c if c.asks() => WARN,
                    _ => DIM,
                };
                let word = card.words().to_lowercase();
                page.line(spans(vec![
                    span("Chief report ", ACCENT.patch(BOLD)),
                    span(format!("on \u{201c}{title}\u{201d}, "), Default::default()),
                    span(word, style),
                ]));
                page.paragraph(&report.summary, "  ", c.width);
            }
        }
        page.blank();
    }
    let working =
        c.p.project()
            .and_then(|p| c.p.agent(p.ceo))
            .is_some_and(|a| a.state == AgentState::Working);
    if working {
        page.styled("The chief is working…", DIM);
    }
    let cards = x100_client::questions::cards(c.p);
    if let Some(card) = cards.first() {
        page.styled(format!("Decision · 1 of {}", cards.len()), BOLD);
        page.paragraph(&card.numbered(), "", c.width);
        page.text("Answer with an option number or write your own answer.");
    }
    page
}

fn push_message(
    page: &mut Page,
    who: &str,
    style: ratatui::style::Style,
    body: &str,
    tag: &str,
    width: usize,
) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use x100_core::event::ProjectEvent;
    use x100_core::fold::{DaemonState, ProjectState};
    use x100_core::id::MessageId;
    use x100_core::message::Message;
    use x100_core::party::Actor;
    use x100_core::testing::{LogBuilder, fernleaf};

    #[test]
    fn only_unanswered_questions_get_the_asks_you_tag() {
        let mut f = fernleaf();
        let status = "The budget is set.";
        for e in &mut f.log {
            if let ProjectEvent::MessageSent(m) = &mut e.event
                && m.id == f.budget_question
            {
                m.body = status.into();
            }
        }
        let mut log = LogBuilder::after(f.log);
        let question = "Should we keep the footer?";
        log.push(
            Actor::Agent(f.ceo),
            ProjectEvent::MessageSent(Message {
                id: MessageId::from_u128(91),
                route: Route::CeoToBuilder,
                body: question.into(),
                attachments: vec![],
                in_reply_to: None,
                question: None,
            }),
        );
        let project = ProjectState::fold(&log.finish()).unwrap();
        let rows = page(&Ctx {
            p: &project,
            d: &DaemonState::default(),
            width: 100,
            colours: crate::look::Colours::Basic,
        })
        .plain();
        let has_tag = |body| {
            rows.lines()
                .find(|line| line.contains(body))
                .unwrap()
                .ends_with("(asks you)")
        };
        let answered = project.message(f.question).unwrap();
        assert_eq!(answered.reply, Some(f.answer));
        assert!(!has_tag(answered.message.body.as_str()));
        assert!(project.message(f.budget_question).unwrap().awaited);
        assert!(!has_tag(status));
        assert!(has_tag(question), "{rows}");
    }
}
