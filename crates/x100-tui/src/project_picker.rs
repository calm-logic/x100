//! The builder's project source menu and its keyboard controls.

use crate::app::{App, Where};
use crate::page::{ACCENT, BOLD, DIM};
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::{Block, Borders, Paragraph};
use x100_client::project_picker::{Choice, connected};

impl App {
    fn provider_connections(&self) -> (bool, bool) {
        self.integrations
            .found
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .map(connected)
            .unwrap_or_default()
    }

    pub(crate) fn key_new(&mut self, key: KeyEvent) {
        if self.picker.busy {
            return;
        }
        let shortcut = key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match key.code {
            KeyCode::Esc => {
                self.picker = Default::default();
                self.at = Where::Projects;
                self.saved();
            }
            KeyCode::Backspace if self.picker.text.is_empty() => {
                self.picker.back();
            }
            KeyCode::Backspace => {
                self.picker.text.pop();
                self.picker.selected = 0;
            }
            KeyCode::Char(c) if !shortcut => {
                self.picker.text.push(c);
                self.picker.selected = 0;
            }
            KeyCode::Tab if self.picker.input == Some(Choice::Local) => {
                let home = std::env::home_dir().unwrap_or_default();
                let path = &self.picker.text;
                let expanded = path.strip_prefix("~/").map(|rest| home.join(rest));
                let path = expanded.as_deref().and_then(|p| p.to_str()).unwrap_or(path);
                self.picker.text = x100_client::paths::complete(path, &home).text;
            }
            KeyCode::Up => self.picker.selected = self.picker.selected.saturating_sub(1),
            KeyCode::Down => {
                self.picker.selected =
                    (self.picker.selected + 1).min(self.picker.rows().len().saturating_sub(1))
            }
            KeyCode::Enter if self.picker.input.is_some() => match self.picker.source() {
                Ok(source) => self.start_project(source),
                Err(e) => self.picker.error = Some(e),
            },
            KeyCode::Enter => {
                if let Some(&choice) = self.picker.rows().get(self.picker.selected) {
                    if choice == Choice::Repository {
                        self.look_around();
                    }
                    let (gh, gl) = self.provider_connections();
                    self.picker.select(choice, gh, gl);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn draw_new(&mut self, frame: &mut Frame, area: Rect) {
        let picker = &self.picker;
        let mut lines = vec![
            Line::styled(format!("{}  {}", picker.prompt(), picker.text), BOLD),
            Line::raw(""),
        ];
        if picker.input.is_none() {
            lines.push(Line::styled(
                if picker.providers {
                    "Repository"
                } else {
                    "Sources"
                },
                DIM,
            ));
            let (gh, gl) = self.provider_connections();
            for (i, choice) in picker.rows().into_iter().enumerate() {
                let badge =
                    if (choice == Choice::GitHub && !gh) || (choice == Choice::GitLab && !gl) {
                        "  Setup Required"
                    } else {
                        ""
                    };
                lines.push(Line::styled(
                    format!(
                        "{} {}{badge}",
                        if i == picker.selected { "›" } else { " " },
                        choice.label()
                    ),
                    BOLD,
                ));
                lines.push(Line::styled(format!("   {}", choice.description()), DIM));
            }
        }
        if let Some(err) = &picker.error {
            lines.push(Line::raw(err.as_str()));
        }
        lines.push(Line::raw(""));
        lines.push(Line::styled(
            if picker.input == Some(Choice::Local) {
                "Tab Complete path   Enter Select   Backspace Back   Esc Close"
            } else {
                "↑ ↓ Navigate   Enter Select   Backspace Back   Esc Close"
            },
            DIM,
        ));
        let width = area.width.min(70);
        let height = area.height.min(lines.len() as u16 + 2);
        let modal = Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        );
        frame.render_widget(
            Paragraph::new(lines)
                .block(Block::default().borders(Borders::ALL).border_style(ACCENT)),
            modal,
        );
    }
}
