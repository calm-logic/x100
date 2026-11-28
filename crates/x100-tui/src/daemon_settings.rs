//! Settings for every project: the daemon's own settings, a place of their own apart from any
//! project, opened with Ctrl-G from anywhere and left with Esc for where the builder was. Each row
//! says what the setting does, its value as the daemon holds it and its default. Enter asks for a
//! new value, filled with the one in force, or turns a switch over; running without a sandbox
//! asks first. `d` puts a setting back to its default. A value this interface cannot read, and the
//! daemon's refusal, show under the row they are about.

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use x100_client::ClientError;
use x100_client::daemon_settings::{self, Field, Group, Kind};
use x100_core::settings::DaemonSetting;
use x100_proto::SetDaemonSetting;

use crate::app::{App, Prompt, Then, Where};
use crate::keys::{Typed, prompt, typing};
use crate::msg::Msg;
use crate::page::{BAD, BOLD, DIM, Page, Target, WARN, cell, span, spans};

pub struct DaemonUi {
    /// The selected row, among the settings.
    pub sel: usize,
    /// The first line shown.
    off: usize,
    pub prompt: Option<Prompt>,
    /// The last refusal, the interface's or the daemon's, and the setting it is about.
    pub refused: Option<(Field, String)>,
    /// Where the builder was, to go back to.
    back: Box<Where>,
}

/// What a question on this page was asked for.
#[derive(Debug, Clone, Copy)]
pub enum Asked {
    Value(Field),
    /// Whether drivers may run without a sandbox, before it turns on.
    Unsafe(Field),
}

impl App {
    pub fn open_daemon_settings(&mut self) {
        if matches!(self.at, Where::Daemon(_)) {
            return;
        }
        let back = std::mem::replace(&mut self.at, Where::Projects);
        self.at = Where::Daemon(Box::new(DaemonUi {
            sel: 0,
            off: 0,
            prompt: None,
            refused: None,
            back: Box::new(back),
        }));
    }

    fn daemon_ui_mut(&mut self) -> Option<&mut DaemonUi> {
        match &mut self.at {
            Where::Daemon(ui) => Some(ui),
            _ => None,
        }
    }

    /// The setting selected on the page, if it is open.
    pub fn daemon_selected(&self) -> Option<Field> {
        match &self.at {
            Where::Daemon(ui) => Field::ALL.get(ui.sel).copied(),
            _ => None,
        }
    }

    pub(crate) fn key_daemon(&mut self, key: KeyEvent) {
        let Some(ui) = self.daemon_ui_mut() else {
            return;
        };
        if let Some(p) = &mut ui.prompt {
            match typing(p, key) {
                Typed::Pending => {}
                Typed::Cancelled => ui.prompt = None,
                Typed::Done(text) => {
                    if let Some(Then::Daemon(asked)) = ui.prompt.take().map(|p| p.then) {
                        self.daemon_answered(asked, text);
                    }
                }
            }
            return;
        }
        let last = Field::ALL.len() - 1;
        let field = Field::ALL[ui.sel.min(last)];
        match key.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Esc | KeyCode::Char('p') => {
                if let Where::Daemon(ui) = std::mem::replace(&mut self.at, Where::Projects) {
                    self.at = *ui.back;
                }
                self.saved();
            }
            KeyCode::Up | KeyCode::Char('k') => ui.sel = ui.sel.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => ui.sel = (ui.sel + 1).min(last),
            KeyCode::Home => ui.sel = 0,
            KeyCode::End => ui.sel = last,
            KeyCode::Enter => self.change_daemon_setting(field),
            KeyCode::Char('d') => match field.reset() {
                Some(setting) => self.send_daemon_setting(field, setting),
                None => self.refuse(
                    field,
                    "Its default is the daemon's own folder, which only the daemon names: set \
                     another folder instead"
                        .into(),
                ),
            },
            _ => {}
        }
    }

    fn change_daemon_setting(&mut self, field: Field) {
        let now = self.client.with_state(|s| {
            (
                field.is_on(s.daemon.settings()),
                field.typed(s.daemon.settings()),
            )
        });
        let asked = match now {
            (Some(false), _) if field.ask_before_on().is_some() => {
                let question = format!("{} (y/n)", field.ask_before_on().unwrap_or_default());
                Some(prompt(&question, Then::Daemon(Asked::Unsafe(field))))
            }
            (Some(on), _) => {
                if let Some(setting) = field.switched(!on) {
                    self.send_daemon_setting(field, setting);
                }
                None
            }
            (None, typed) => {
                let mut p = prompt(
                    &format!("{}: {}", field.label(), field.kind().hint()),
                    Then::Daemon(Asked::Value(field)),
                );
                p.input.insert_str(&typed);
                Some(p)
            }
        };
        if let (Some(p), Some(ui)) = (asked, self.daemon_ui_mut()) {
            ui.prompt = Some(p);
        }
    }

    pub(crate) fn daemon_answered(&mut self, asked: Asked, text: String) {
        match asked {
            Asked::Value(field) => match field.parse(&text) {
                Ok(setting) => self.send_daemon_setting(field, setting),
                Err(why) => self.refuse(field, why),
            },
            Asked::Unsafe(field) => {
                let yes = matches!(text.trim().to_ascii_lowercase().as_str(), "y" | "yes");
                if let Some(setting) = field.switched(true).filter(|_| yes) {
                    self.send_daemon_setting(field, setting);
                }
            }
        }
    }

    fn refuse(&mut self, field: Field, why: String) {
        if let Some(ui) = self.daemon_ui_mut() {
            ui.refused = Some((field, why));
        }
    }

    fn send_daemon_setting(&mut self, field: Field, setting: DaemonSetting) {
        if let Some(ui) = self.daemon_ui_mut() {
            ui.refused = None;
        }
        let (client, tx) = (self.client.clone(), self.tx.clone());
        self.handle.spawn(async move {
            let result = client.request(SetDaemonSetting { setting }).await.map(drop);
            let _ = tx.send(Msg::DaemonSetting { field, result });
        });
    }

    /// The daemon's answer to a change. What it took shows when its state does; a refusal is
    /// said in the daemon's own words, under the row.
    pub(crate) fn daemon_setting_answered(
        &mut self,
        field: Field,
        result: Result<(), ClientError>,
    ) {
        let Err(e) = result else {
            return;
        };
        let why = match &e {
            ClientError::Rpc(e) => e.message.clone(),
            other => other.to_string(),
        };
        if matches!(self.at, Where::Daemon(_)) {
            self.refuse(field, why);
        } else {
            self.fail(format!("{}: {why}", field.label()));
        }
    }

    pub(crate) fn draw_daemon(&mut self, frame: &mut Frame, area: Rect) {
        let width = area.width as usize;
        let prompt_height = match &self.at {
            Where::Daemon(ui) => ui
                .prompt
                .as_ref()
                .map_or(0, |p| crate::page::wrap(&p.title, width).len() as u16 + 1),
            _ => 0,
        };
        let rows = Layout::vertical([
            Constraint::Length(2),
            Constraint::Min(1),
            Constraint::Length(prompt_height),
            Constraint::Length(1),
        ])
        .split(area);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled("x100 · Settings for every project", BOLD),
                self.needs_span(),
            ])),
            rows[0],
        );
        let page = self.daemon_page(width);
        let body = rows[1];
        let Some(ui) = self.daemon_ui_mut() else {
            return;
        };
        let h = body.height as usize;
        let targets = page.targets();
        let line = targets.get(ui.sel).map(|(i, _)| *i).unwrap_or(0);
        let mut top = ui.off.min(page.items.len().saturating_sub(h));
        if line < top {
            top = line;
        } else if line >= top + h {
            top = line + 1 - h;
        }
        // The explanation under the first row stays in view at the top.
        if ui.sel == 0 {
            top = 0;
        }
        ui.off = top;
        let lines: Vec<Line> = page
            .items
            .iter()
            .enumerate()
            .skip(top)
            .take(h)
            .map(|(i, item)| {
                if i == line {
                    item.line
                        .clone()
                        .patch_style(Style::new().add_modifier(Modifier::REVERSED))
                } else {
                    item.line.clone()
                }
            })
            .collect();
        frame.render_widget(Paragraph::new(lines), body);
        if let Some(p) = &ui.prompt {
            let cursor = crate::draw::prompt_lines(frame, p, rows[2]);
            frame.set_cursor_position(cursor);
        }
        self.footer(frame, rows[3]);
    }

    /// The page's lines, built from the daemon's state each time it is drawn.
    pub fn daemon_page(&self, width: usize) -> Page {
        let refused = match &self.at {
            Where::Daemon(ui) => ui.refused.clone(),
            _ => None,
        };
        let (rows, models) = self.client.with_state(|s| {
            let settings = s.daemon.settings();
            (
                daemon_settings::rows(settings),
                daemon_settings::decision::shown(settings),
            )
        });
        let mut page = Page::new();
        page.paragraph(
            "x100's own settings. They hold for every project at once; a project's own \
             settings are in its Settings tab.",
            "",
            width,
        );
        for group in Group::ALL {
            page.blank().heading(group.title());
            for row in rows.iter().filter(|r| r.field.group() == group) {
                let field = row.field;
                let unsafe_on = row.on == Some(true) && field.ask_before_on().is_some();
                let default = row.default_words();
                page.row(
                    spans(vec![
                        span(format!("  {}", cell(field.label(), 42)), Style::new()),
                        span(
                            format!("{:<22} ", row.now),
                            if unsafe_on { BAD } else { BOLD },
                        ),
                        span(default, DIM),
                    ]),
                    Target::DaemonSetting(field),
                );
                for l in crate::page::wrap(field.about(), width.saturating_sub(4).max(8)) {
                    page.styled(format!("    {l}"), DIM);
                }
                if let Some((_, why)) = refused.as_ref().filter(|(f, _)| *f == field) {
                    for l in crate::page::wrap(&format!("! {why}"), width.saturating_sub(4).max(8))
                    {
                        page.styled(format!("    {l}"), BAD);
                    }
                }
            }
            if group == Group::Decision {
                use daemon_settings::decision;
                page.line(spans(vec![
                    span(format!("  {}", cell(decision::LABEL, 42)), Style::new()),
                    span(models.clone(), BOLD),
                ]));
                for l in crate::page::wrap(decision::ABOUT, width.saturating_sub(4).max(8)) {
                    page.styled(format!("    {l}"), DIM);
                }
                page.styled(
                    "  Connecting a decision model, Homebox or GitHub takes a key or a sign-in: \
                     each is in a project's Settings tab.",
                    WARN,
                );
            }
        }
        page
    }
}

/// The footer's keys on this page.
pub(crate) fn hints(app: &App) -> String {
    let switch = app
        .daemon_selected()
        .is_some_and(|f| f.kind() == Kind::Switch);
    let enter = if switch {
        "Enter turns it on or off"
    } else {
        "Enter changes"
    };
    format!("{enter} · d puts back the default · Esc back · q quits")
}
