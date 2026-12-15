use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use x100_client::words;

use crate::app::{App, Prompt, TABS, Tab, Where};
use crate::input::Input;
use crate::page::{ACCENT, BAD, BOLD, DIM, GOOD, Target, WARN, clip, wrap};
use crate::pages::follows_end;

fn layout(input: &Input, width: usize, masked: bool) -> (Vec<String>, (u16, u16)) {
    let width = width.max(1);
    let mut lines = vec![String::new()];
    let mut cursor = (0usize, 0usize);
    let mut row_len = 0;
    let n = input.text().chars().count();
    for (i, c) in input.text().chars().enumerate() {
        if i == input.cursor() {
            cursor = (lines.len() - 1, row_len);
        }
        if c == '\n' {
            lines.push(String::new());
            row_len = 0;
            continue;
        }
        if row_len == width {
            lines.push(String::new());
            row_len = 0;
        }
        lines
            .last_mut()
            .expect("a line")
            .push(if masked { '•' } else { c });
        row_len += 1;
    }
    if input.cursor() >= n {
        cursor = (lines.len() - 1, row_len.min(width));
    }
    (lines, (cursor.1 as u16, cursor.0 as u16))
}

fn tab_bar(app: &App) -> Line<'static> {
    let Some(ui) = app.project_ui() else {
        return Line::default();
    };
    let waiting = app.client.with_state(|s| {
        s.projects
            .get(&ui.id)
            .map_or(0, |p| x100_client::stack::items(p, &s.daemon).len())
    });
    let mut spans = Vec::new();
    for (i, tab) in TABS.iter().enumerate() {
        if !app.shown(*tab) {
            continue;
        }
        let mut name = format!("{} {}", (i + 1) % 10, tab.name());
        if *tab == Tab::Chat && waiting > 0 {
            name.push_str(&format!("({waiting})"));
        }
        if ui.dots.contains(tab) {
            name.push('•');
        }
        let style = if *tab == ui.tab {
            ACCENT.add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else if ui.dots.contains(tab) || (*tab == Tab::Chat && waiting > 0) {
            WARN
        } else {
            DIM
        };
        spans.push(Span::styled(format!(" {name} "), style));
    }
    Line::from(spans)
}

fn hints(app: &App) -> String {
    match &app.at {
        Where::Projects => {
            "Enter opens · n new project · X stop everything · Ctrl-G settings for every project · q quits"
                .into()
        }
        Where::New => {
            "Enter sends · Ctrl-D starts on a folder · Ctrl-G settings for every project · Esc back"
                .into()
        }
        Where::Daemon(_) => crate::daemon_settings::hints(app),
        Where::Project(ui) => {
            let review = ui.review.as_ref().map(|r| {
                let model = app
                    .client
                    .project(ui.id)
                    .and_then(|p| x100_client::review::Review::read(&p, r.task));
                crate::views::review::keys(model.as_ref(), r)
            });
            let card = (ui.tab == Tab::Chat)
                .then(|| app.selected_card())
                .flatten()
                .map(|w| crate::cards::hints(&w))
                .filter(|keys| !keys.is_empty());
            let tab = match ui.tab {
                _ if ui.shown_file().is_some() => {
                    "Esc back · ↑/↓ lines · PgUp/PgDn scroll · o opens with the system's app · y copies the path"
                }
                Tab::Chat if let Some(keys) = &card => keys,
                Tab::Chat => {
                    "Enter sends · Ctrl-A attaches · Ctrl-Y copies a message · PgUp/PgDn scroll"
                }
                Tab::Agents => match ui.run() {
                    Some(r) if r.waits => "Esc back · w the thread",
                    Some(_) => {
                        "Esc back · Enter opens a row, a subagent or a run · y copy · i message agent · t its task · T comment on it · w waits and jobs"
                    }
                    None if ui.leases => "d agents",
                    None => {
                        "Enter opens a run · ←/→ fold · d connections · S stop or start again · P pause"
                    }
                },
                Tab::Specs if ui.open_thread().is_some() => {
                    "c comment · y copy · ↑/↓ PgUp/PgDn scroll · Esc back"
                }
                Tab::Specs if ui.specs.open.is_some() => {
                    "↑/↓ PgUp/PgDn scroll · Esc back to the list"
                }
                Tab::Specs => {
                    "Enter reads a file or opens the task that links a heading · ↑/↓ scroll"
                }
                Tab::Tasks if let Some(keys) = &review => keys,
                Tab::Tasks if ui.open_thread().is_some() => {
                    "c comment · y copy · r review a merge waiting for you · ↑/↓ PgUp/PgDn scroll · Esc back"
                }
                Tab::Tasks => "Enter thread · c comment · Space fold · f finished · S stop",
                Tab::Budget => "b project budget · e lead budget",
                Tab::Log => "↑/↓ PgUp/PgDn scroll",
                Tab::Preview => "",
                Tab::Settings => {
                    "Enter changes or connects · c credential · v value · x remove · r range · \
                     Ctrl-G for every project"
                }
            };
            let keys = format!("{tab}  ·  Tab next · p projects · q quits");
            match ui.stack.hint.filter(|_| ui.tab == Tab::Chat) {
                Some(hint) => format!("{hint} · {keys}"),
                None => keys,
            }
        }
    }
}

impl App {
    pub fn draw(&mut self, frame: &mut Frame) {
        let mut area = frame.area();
        if let Some(stale) = self.client.stale() {
            let text = stale.says(x100_client::link::RESTART_TERMINAL);
            let lines: Vec<Line> = wrap(&text, area.width.max(1) as usize)
                .into_iter()
                .map(|l| Line::styled(l, BAD))
                .collect();
            let rows = Layout::vertical([
                Constraint::Length((lines.len() as u16).min(area.height / 2)),
                Constraint::Min(1),
            ])
            .split(area);
            frame.render_widget(Paragraph::new(lines), rows[0]);
            area = rows[1];
        }
        match &self.at {
            Where::Projects => self.draw_list(frame, area),
            Where::New => self.draw_new(frame, area),
            Where::Daemon(_) => self.draw_daemon(frame, area),
            Where::Project(_) => self.draw_project(frame, area),
        }
    }

    pub(crate) fn footer(&self, frame: &mut Frame, area: Rect) {
        let line = match &self.notice {
            Some(n) => Line::styled(
                clip(&n.text, area.width as usize),
                if n.error { BAD } else { GOOD },
            ),
            None => Line::styled(clip(&hints(self), area.width as usize), DIM),
        };
        frame.render_widget(Paragraph::new(line), area);
    }

    fn draw_list(&mut self, frame: &mut Frame, area: Rect) {
        let rows = Layout::vertical([
            Constraint::Length(2),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .split(area);
        frame.render_widget(
            Paragraph::new(Line::styled("x100 · projects", BOLD)),
            rows[0],
        );
        let ids = self.project_ids();
        let mut lines = Vec::new();
        self.client.with_state(|s| {
            for (i, id) in ids.iter().enumerate() {
                let Some(p) = s.projects.get(id) else {
                    continue;
                };
                let live = if p.is_live() { "● " } else { "  " };
                let text = format!(
                    "{live}{:<28}{}",
                    words::project_name(Some(p)),
                    words::agents(p.agent_count())
                );
                let style = if i == self.list_sel {
                    Style::new().add_modifier(Modifier::REVERSED)
                } else {
                    Style::new()
                };
                let open = match self.open.count(*id) {
                    0 => String::new(),
                    n => format!("  {n} open"),
                };
                lines.push(
                    Line::from(vec![Span::raw(text), Span::styled(open, WARN)]).patch_style(style),
                );
            }
        });
        if lines.is_empty() {
            lines.push(Line::styled("No projects yet. Press n to start one.", DIM));
        }
        frame.render_widget(Paragraph::new(lines), rows[1]);
        self.footer(frame, rows[2]);
    }

    fn draw_project(&mut self, frame: &mut Frame, area: Rect) {
        let width = area.width as usize;
        let header = self.header(width);
        let prompt_height = self
            .project_ui()
            .and_then(|u| u.prompt.as_ref())
            .map_or(0, |p| wrap(&p.title, width).len() as u16 + 1);
        let chat = matches!(self.project_ui(), Some(u) if u.tab == Tab::Chat);
        let input_height: u16 = if chat {
            let ui = self.project_ui().expect("a project is open");
            let (lines, _) = layout(&ui.draft.input, width.saturating_sub(2), false);
            (lines.len() as u16 + 2).min(7) + u16::from(!ui.draft.files.is_empty())
        } else {
            0
        };
        let fixed = 3 + header.len() as u16 + input_height + prompt_height;
        let dock = if chat {
            self.dock_lines(width, area.height.saturating_sub(fixed) as usize)
        } else {
            Vec::new()
        };
        let rows = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(header.len() as u16),
            Constraint::Min(2),
            Constraint::Length(dock.len() as u16),
            Constraint::Length(input_height),
            Constraint::Length(prompt_height),
            Constraint::Length(1),
        ])
        .split(area);

        let (name, agents, paused) = self
            .project_ui()
            .map(|ui| {
                let p = self.client.project(ui.id);
                let paused = if p.as_ref().is_some_and(|p| p.is_paused()) {
                    " · Paused (P resumes)"
                } else {
                    ""
                };
                (
                    words::project_name(p.as_ref()),
                    p.map_or(0, |p| p.agent_count()),
                    paused,
                )
            })
            .unwrap_or_default();
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(format!("x100 · {name}"), BOLD),
                Span::styled(format!(" · {}", words::agents(agents)), DIM),
                Span::styled(paused, WARN),
            ])),
            rows[0],
        );
        frame.render_widget(Paragraph::new(tab_bar(self)), rows[1]);
        frame.render_widget(Paragraph::new(header), rows[2]);

        let body = rows[3];
        self.body = (body.width, body.height);
        self.draw_body(frame, body);

        frame.render_widget(Paragraph::new(dock), rows[4]);
        let mut cursor = None;
        if chat {
            cursor = Some(self.draw_input(frame, rows[5]));
        }
        if let Some(p) = self.project_ui().and_then(|u| u.prompt.as_ref()) {
            cursor = Some(prompt_lines(frame, p, rows[6]));
        }
        if let Some(c) = cursor {
            frame.set_cursor_position(c);
        }
        self.footer(frame, rows[7]);
    }

    fn draw_body(&mut self, frame: &mut Frame, area: Rect) {
        let Some(page) = self.page(area.width as usize) else {
            return;
        };
        self.ask_files();
        let h = area.height as usize;
        let Some(ui) = self.project_ui_mut() else {
            return;
        };
        let tail = follows_end(ui);
        let len = page.items.len();
        let targets = page.targets();
        let want = keep_place(ui, &targets);
        if ui
            .sel
            .get(&ui.tab)
            .is_none_or(|s| *s < crate::app::ON_THE_NEWEST)
        {
            ui.sel.insert(ui.tab, want);
        }
        let selected_line = targets.get(want).map(|(i, _)| *i);
        let off = ui.off.entry(ui.tab).or_insert(0);
        let max_top = len.saturating_sub(h);
        let mut loading = false;
        match (tail, &page.anchor) {
            (true, Some(anchor)) => {
                match &ui.anchored {
                    Some((was, before)) if was == anchor => {
                        let restored = ui.restoring.is_some();
                        loading = ui.restoring.is_some_and(|(_, had)| len < had);
                        if !loading {
                            ui.restoring = None;
                            if !restored && *off > 0 && len > *before {
                                *off += len - *before;
                            }
                        }
                    }
                    Some((was, was_len)) => {
                        ui.places.insert(was.clone(), (*off, *was_len));
                        ui.restoring = ui.places.get(anchor).copied();
                        *off = ui.restoring.map_or(0, |(at, _)| at);
                        loading = ui.restoring.is_some_and(|(_, had)| len < had);
                    }
                    None => {}
                }
                ui.anchored = Some((anchor.clone(), len));
            }
            _ => {
                ui.anchored = None;
                ui.restoring = None;
            }
        }
        let top = if tail {
            if !loading {
                *off = (*off).min(max_top);
            }
            if std::mem::take(&mut ui.reveal)
                && let Some(line) = selected_line
            {
                let top = max_top.saturating_sub(*off);
                *off = max_top - revealed(top, line, block_end(&page, line), h).min(max_top);
            }
            max_top.saturating_sub(*off)
        } else {
            let mut top = (*off).min(max_top);
            if let Some(line) = selected_line {
                top = revealed(top, line, block_end(&page, line), h);
            }
            *off = top;
            top
        };
        let lines: Vec<Line> = page
            .items
            .iter()
            .enumerate()
            .skip(top)
            .take(h)
            .map(|(i, item)| {
                let mut line = item.line.clone();
                if Some(i) == selected_line {
                    line = line.patch_style(Style::new().add_modifier(Modifier::REVERSED));
                }
                line
            })
            .collect();
        frame.render_widget(Paragraph::new(lines), area);

        if ui.run().is_some() {
            let id = ui.id;
            let client = self.client.clone();
            if let (Some(r), Some(p)) = (
                self.project_ui_mut().and_then(|u| u.runs.last_mut()),
                client.project(id),
            ) {
                r.thread.resize(&p, area.width, area.height);
            }
        }
    }

    fn draw_input(&self, frame: &mut Frame, area: Rect) -> Position {
        let ui = self.project_ui().expect("a project is open");
        let mut area = area;
        if !ui.draft.files.is_empty() {
            let names = ui
                .draft
                .files
                .iter()
                .map(|f| format!("[{}]", f.name))
                .collect::<Vec<_>>()
                .join(" ");
            frame.render_widget(
                Paragraph::new(Line::styled(
                    clip(&format!("Attached: {names}"), area.width as usize),
                    DIM,
                )),
                Rect { height: 1, ..area },
            );
            area.y += 1;
            area.height = area.height.saturating_sub(1);
        }
        let (lines, (cx, cy)) = layout(
            &ui.draft.input,
            (area.width as usize).saturating_sub(2),
            false,
        );
        let title = crate::draft::title(
            self.client.project(ui.id).as_ref(),
            ui.addressee(),
            self.unsent(ui.id),
            (area.width as usize).saturating_sub(2),
        );
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(ACCENT)
            .title(title);
        let inner = block.inner(area);
        let skip = (cy as usize).saturating_sub(inner.height.saturating_sub(1) as usize);
        frame.render_widget(
            Paragraph::new(
                lines
                    .into_iter()
                    .skip(skip)
                    .map(Line::raw)
                    .collect::<Vec<_>>(),
            )
            .block(block),
            area,
        );
        Position::new(inner.x + cx, inner.y + cy - skip as u16)
    }
}

pub(crate) fn prompt_lines(frame: &mut Frame, p: &Prompt, area: Rect) -> Position {
    let (lines, (cx, cy)) = layout(&p.input, (area.width as usize).saturating_sub(3), p.masked);
    let shown = lines.get(cy as usize).cloned().unwrap_or_default();
    let mut text: Vec<Line> = wrap(&p.title, area.width as usize)
        .into_iter()
        .map(|l| Line::styled(l, WARN))
        .collect();
    let row = text.len() as u16;
    text.push(Line::from(vec![
        Span::styled("> ", ACCENT),
        Span::raw(shown),
    ]));
    frame.render_widget(Paragraph::new(text), area);
    Position::new(
        area.x + 2 + cx,
        area.y + row.min(area.height.saturating_sub(1)),
    )
}

fn block_end(page: &crate::page::Page, line: usize) -> usize {
    page.items
        .iter()
        .enumerate()
        .skip(line + 1)
        .take_while(|(_, item)| item.target.is_none() && item.line.width() > 0)
        .last()
        .map_or(line, |(i, _)| i)
}

fn revealed(top: usize, line: usize, end: usize, height: usize) -> usize {
    if line < top {
        return line;
    }
    if end >= top + height {
        return line.min(end + 1 - height);
    }
    top
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_drawn_as_dots() {
        let mut input = Input::default();
        input.insert_str("hunter2");
        let (lines, cursor) = layout(&input, 20, true);
        assert_eq!(lines, ["•••••••"]);
        assert_eq!(cursor, (7, 0));
    }
}

fn keep_place(ui: &mut crate::app::ProjectUi, targets: &[(usize, &Target)]) -> usize {
    let tab = ui.tab;
    let raw = ui.sel.get(&tab).copied().unwrap_or(0);
    let want = raw.min(targets.len().saturating_sub(1));
    if raw >= crate::app::ON_THE_NEWEST {
        ui.held.remove(&tab);
        return want;
    }
    let moved = match ui.held.get(&tab) {
        Some((at, target)) if *at == raw && targets.get(raw).map(|(_, t)| *t) != Some(target) => {
            targets.iter().position(|(_, t)| *t == target)
        }
        _ => None,
    };
    let want = moved.unwrap_or(want);
    if moved.is_some() {
        ui.sel.insert(tab, want);
    }
    match targets.get(want) {
        Some((_, t)) => ui.held.insert(tab, (want, (*t).clone())),
        None => ui.held.remove(&tab),
    };
    want
}

#[cfg(test)]
mod place_tests {
    use super::*;
    use crate::app::{ProjectUi, Tab};

    fn page(names: &[&str]) -> Vec<Target> {
        names.iter().map(|n| Target::Message((*n).into())).collect()
    }

    fn draw(ui: &mut ProjectUi, page: &[Target]) -> usize {
        let targets: Vec<(usize, &Target)> = page.iter().enumerate().collect();
        keep_place(ui, &targets)
    }

    #[test]
    fn a_selected_row_keeps_its_place_when_rows_above_it_fold() {
        let mut ui = ProjectUi::new(x100_core::id::ProjectId::from_u128(1), Tab::Chat);
        ui.sel.insert(Tab::Chat, 2);
        assert_eq!(draw(&mut ui, &page(&["a", "b", "card"])), 2);
        assert_eq!(
            draw(&mut ui, &page(&["fold", "card"])),
            1,
            "the two rows above folded into one, and the selection follows the card"
        );
        assert_eq!(ui.sel[&Tab::Chat], 1);
        assert_eq!(
            draw(&mut ui, &page(&["fold", "x", "y", "card"])),
            3,
            "and rows arriving above it move it down"
        );
        ui.sel.insert(Tab::Chat, 1);
        assert_eq!(
            draw(&mut ui, &page(&["fold", "x", "y", "card"])),
            1,
            "a key that moved the selection is followed, not undone"
        );
    }
}
