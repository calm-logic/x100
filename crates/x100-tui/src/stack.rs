use std::time::Duration;

use ratatui::text::Line;
use x100_client::stack::{self, Body, Item};
use x100_client::words;
use x100_core::action::{Decision, Risk};
use x100_core::fold::Key;
use x100_core::time::Timestamp;
use x100_proto::ErrorCode;

use crate::app::App;
use crate::draft::To;
use crate::msg::Msg;
use crate::page::{BAD, BOLD, DIM, Page, WARN, span, spans};

pub const DECIDE_AFTER: Duration = Duration::from_secs(1);

pub struct Dock {
    pub header: Line<'static>,
    pub body: Vec<Line<'static>>,
}

pub fn dock(
    item: &Item,
    at: (usize, usize),
    width: usize,
    now: Timestamp,
    draft_elsewhere: bool,
) -> Dock {
    let word = match &item.body {
        Body::Question(_) => "Decision",
        Body::Approval(_) => item.heading(),
    };
    let zone = words::local_zone();
    let header = spans(vec![
        span(format!("{word} \u{b7} {} of {}", at.0, at.1), BOLD),
        span(
            format!("  since {}", words::when(item.since, now, &zone)),
            DIM,
        ),
    ]);
    let mut page = Page::new();
    match &item.body {
        Body::Question(card) => {
            page.paragraph(&card.numbered(), "", width);
            page.text(if draft_elsewhere {
                "Ctrl-T makes what you have typed the answer to this question."
            } else {
                "Answer with an option number or write your own answer."
            });
        }
        Body::Approval(a) => {
            let task = a
                .task
                .as_ref()
                .map_or(String::new(), |(_, t)| format!(" \u{b7} {t}"));
            page.paragraph(&format!("{} wants to {}{task}", a.name, a.what), "", width);
            for line in &a.details {
                page.paragraph(line, "  ", width);
            }
            let style = if a.risk == Some(Risk::High) {
                BAD
            } else {
                WARN
            };
            let flagged = match a.risk {
                Some(risk) => format!("{} \u{b7} {}", words::risk(risk), a.kind),
                None => "Flagged".into(),
            };
            page.styled(flagged, style);
            if !a.why.is_empty() {
                page.paragraph(&a.why, "", width);
            }
        }
    }
    Dock {
        header,
        body: page.items.into_iter().map(|i| i.line).collect(),
    }
}

pub fn rows_for(body: usize, share: usize) -> (usize, usize) {
    let cap = share.max(3);
    if body < cap {
        return (1 + body, body);
    }
    (cap, cap.saturating_sub(2))
}

impl App {
    pub(crate) fn dock_lines(&mut self, width: usize, avail: usize) -> Vec<Line<'static>> {
        let items = self.refresh_stack();
        let now = self.clock.now();
        let drafted = self.drafts().and_then(|d| d.open.to);
        let Some(ui) = self.project_ui_mut() else {
            return Vec::new();
        };
        let Some(at) = stack::position(&items, ui.stack.shown) else {
            ui.stack.hint = None;
            ui.stack.on_screen = To::Lead;
            return Vec::new();
        };
        let item = &items[at];
        ui.stack.on_screen = stack::reply_target(&items, ui.stack.shown).into();
        ui.stack.hint = Some(match &item.body {
            Body::Question(_) => "Alt+\u{2191}/\u{2193} next",
            Body::Approval(a) if a.merge => {
                "Alt+\u{2191}/\u{2193} next \u{b7} Alt+Y approve \u{b7} Alt+N send back"
            }
            Body::Approval(_) => {
                "Alt+\u{2191}/\u{2193} next \u{b7} Alt+Y approve \u{b7} Alt+N deny"
            }
        });
        let elsewhere = drafted.is_some_and(|to| to != ui.stack.on_screen);
        let mut card = dock(item, (at + 1, items.len()), width, now, elsewhere);
        let (height, visible) = rows_for(card.body.len(), avail * 2 / 5);
        let height = height.min(avail.saturating_sub(2).max(1));
        let visible = visible.min(height.saturating_sub(1));
        let scroll = ui.stack.scroll.min(card.body.len().saturating_sub(visible));
        ui.stack.scroll = scroll;
        ui.stack.visible = visible.max(1);
        if scroll > 0 {
            card.header
                .push_span(span(format!("  \u{2191} {scroll} lines above"), DIM));
        }
        let below = card.body.len().saturating_sub(scroll + visible);
        let mut lines = vec![card.header];
        lines.extend(card.body.into_iter().skip(scroll).take(visible));
        if height > visible + 1 || below > 0 {
            lines.push(if below > 0 {
                Line::styled(format!("\u{2193} {below} more lines"), DIM)
            } else {
                Line::default()
            });
        }
        lines
    }

    pub(crate) fn stack_items(&self) -> Vec<Item> {
        let Some(ui) = self.project_ui() else {
            return Vec::new();
        };
        self.client.with_state(|s| {
            s.projects.get(&ui.id).map_or_else(Vec::new, |p| {
                stack::items_in(p, &s.daemon, self.conversation())
            })
        })
    }

    pub(crate) fn refresh_stack(&mut self) -> Vec<Item> {
        let items = self.stack_items();
        let now = self.clock.now();
        let Some(ui) = self.project_ui_mut() else {
            return items;
        };
        let shown = stack::settle(&items, ui.stack.shown, &ui.stack.before);
        if shown != ui.stack.shown {
            ui.stack.shown = shown;
            ui.stack.appeared = Some(now);
            ui.stack.scroll = 0;
        }
        ui.stack.before = items.iter().map(|i| i.key).collect();
        items
    }

    fn show_in_stack(&mut self, items: &[Item], key: Key) {
        let now = self.clock.now();
        let Some(ui) = self.project_ui_mut() else {
            return;
        };
        if ui.stack.shown != Some(key) {
            ui.stack.shown = Some(key);
            ui.stack.on_screen = stack::reply_target(items, Some(key)).into();
            ui.stack.appeared = Some(now);
            ui.stack.scroll = 0;
        }
    }

    pub(crate) fn stack_key(&mut self, key: ratatui::crossterm::event::KeyEvent) -> bool {
        use ratatui::crossterm::event::{KeyCode, KeyModifiers};
        if !key.modifiers.contains(KeyModifiers::ALT)
            || key.modifiers.contains(KeyModifiers::CONTROL)
        {
            return false;
        }
        let items = self.refresh_stack();
        if items.is_empty() {
            return false;
        }
        let page = self.project_ui().map_or(5, |ui| ui.stack.visible.max(1)) as isize;
        match key.code {
            KeyCode::Up => self.move_in_stack(&items, -1),
            KeyCode::Down => self.move_in_stack(&items, 1),
            KeyCode::PageUp => self.scroll_dock(-page),
            KeyCode::PageDown => self.scroll_dock(page),
            KeyCode::Char('y' | 'Y') => self.decide_shown(&items, Decision::Approved),
            KeyCode::Char('n' | 'N') => self.decide_shown(&items, Decision::Denied),
            _ => return false,
        }
        true
    }

    fn move_in_stack(&mut self, items: &[Item], by: isize) {
        let Some(ui) = self.project_ui() else { return };
        if let Some(key) = stack::step(items, ui.stack.shown, by) {
            self.show_in_stack(items, key);
        }
    }

    fn scroll_dock(&mut self, by: isize) {
        let Some(ui) = self.project_ui_mut() else {
            return;
        };
        ui.stack.scroll = ui.stack.scroll.saturating_add_signed(by);
    }

    fn decide_shown(&mut self, items: &[Item], decision: Decision) {
        let Some(ui) = self.project_ui() else { return };
        let (project, shown, appeared) = (ui.id, ui.stack.shown, ui.stack.appeared);
        let Some(approval) = stack::shown(items, shown).and_then(Item::approval) else {
            return;
        };
        let seen = appeared.is_some_and(|at| self.clock.now().since(at) >= DECIDE_AFTER);
        if !seen {
            return;
        }
        let (action, merge) = (approval.action, approval.merge);
        let (client, tx) = (self.client.clone(), self.tx.clone());
        let word = match (decision, merge) {
            (Decision::Approved, _) => "Approved",
            (Decision::Denied, true) => "Sent back",
            (Decision::Denied, false) => "Denied",
        };
        self.handle.spawn(async move {
            match client.decide_action(project, action, decision).await {
                Ok(()) => {
                    let _ = tx.send(Msg::Notice(word.into()));
                }
                Err(x100_client::ClientError::Rpc(e)) if e.code == ErrorCode::WrongState => {}
                Err(e) => {
                    let _ = tx.send(Msg::Notice(format!("! {e}")));
                }
            }
        });
    }
}
