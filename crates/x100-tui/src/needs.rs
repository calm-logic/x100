//! What needs the builder, across every project: the list, its count and mark in the title line,
//! and the builder's controls, pause, stop and start again, from wherever they apply.

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use x100_client::waiting::{self, Across, Item, Watch};
use x100_client::words;
use x100_core::action::Decision;
use x100_core::control::StopTarget;
use x100_core::fold::{Act, Stuck, WaitingKind};
use x100_core::id::ProjectId;
use x100_proto::{
    PauseProject, ResumeProject, StartWorkAgain, StopEverything, StopWork, TryHarnessAgain,
};

use crate::app::{App, Tab, Where};
use crate::page::{BAD, BOLD, DIM, WARN, clip};

/// The list across projects as last worked out, and how much of it the builder has not seen.
#[derive(Default)]
pub struct Needs {
    across: Across,
    watch: Watch,
    pub items: Vec<Item>,
    /// Items added since the builder last looked at the list: the mark beside the count.
    pub unseen: usize,
    pub sel: usize,
    /// Stopping everything asks for the key a second time.
    pub confirm: bool,
}

impl App {
    /// Works the list out again after a change. Called for every change, since any project's
    /// log can add to it; a project whose log did not move costs nothing.
    pub fn refresh_needs(&mut self) {
        let items = self
            .client
            .with_state(|s| self.needs.across.update(&s.projects, &s.daemon));
        let added = self.needs.watch.added(&items).len();
        if matches!(self.at, Where::Needs) {
            self.needs.unseen = 0;
        } else {
            self.needs.unseen += added;
        }
        self.needs.sel = self.needs.sel.min(items.len().saturating_sub(1));
        self.needs.items = items;
    }

    /// The title line's part: how many items wait, marked when some are new.
    pub fn needs_span(&self) -> Span<'static> {
        let n = self.needs.items.len();
        let mark = if self.needs.unseen > 0 { " *" } else { "" };
        let style = if self.needs.unseen > 0 {
            BAD.add_modifier(Modifier::BOLD)
        } else if n > 0 {
            WARN
        } else {
            DIM
        };
        Span::styled(format!(" · Needs you {n}{mark} (Ctrl-W)"), style)
    }

    pub fn open_needs(&mut self) {
        self.at = Where::Needs;
        self.needs.unseen = 0;
        self.needs.confirm = false;
        self.saved();
    }

    pub(crate) fn key_needs(&mut self, key: KeyEvent) {
        let n = self.needs.items.len();
        let confirm = std::mem::take(&mut self.needs.confirm);
        let item = self.needs.items.get(self.needs.sel).cloned();
        match key.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Esc | KeyCode::Char('p') => {
                self.at = Where::Projects;
                self.saved();
            }
            KeyCode::Up | KeyCode::Char('k') => self.needs.sel = self.needs.sel.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => {
                self.needs.sel = (self.needs.sel + 1).min(n.saturating_sub(1))
            }
            KeyCode::Char('X') if confirm => {
                let client = self.client.clone();
                self.spawn(async move {
                    client.request(StopEverything {}).await?;
                    Ok("Stopped everything: every project is paused. Resume one to go on".into())
                });
            }
            KeyCode::Char('X') => {
                self.needs.confirm = true;
                self.info("Press X again to stop every project's work now");
            }
            KeyCode::Char('a') => self.decide_item(item, Decision::Approved),
            KeyCode::Char('x') => self.cancel_report(item),
            KeyCode::Char('d') => self.decide_item(item, Decision::Denied),
            KeyCode::Char('b') => {
                if let Some(Item {
                    project: Some(project),
                    waiting,
                }) = item
                    && let WaitingKind::Merge { task, .. } | WaitingKind::Check { task, .. } =
                        waiting.kind
                {
                    let client = self.client.clone();
                    self.spawn(async move {
                        client.send_back(project, task, "").await?;
                        Ok("Sent back to its assignee".into())
                    });
                }
            }
            KeyCode::Char('g') => {
                if let Some(Item {
                    project: Some(project),
                    waiting,
                }) = item
                    && let WaitingKind::Check { task, .. } = waiting.kind
                {
                    let client = self.client.clone();
                    self.spawn(async move {
                        client.check_again(project, task).await?;
                        Ok("The check runs again".into())
                    });
                }
            }
            KeyCode::Char('s') => {
                if let Some(Item {
                    project: Some(project),
                    waiting:
                        x100_core::fold::Waiting {
                            kind: WaitingKind::Stopped { target },
                            ..
                        },
                }) = item
                {
                    self.start_again(project, target);
                }
            }
            KeyCode::Char('r') => {
                if let Some(Item {
                    project: Some(project),
                    waiting,
                }) = item
                    && waiting.kind == WaitingKind::Paused
                {
                    self.pause(project, false);
                }
            }
            KeyCode::Char('m') => {
                if let Some(Item {
                    project: Some(project),
                    waiting,
                }) = item
                    && matches!(waiting.kind, WaitingKind::AfterMerge { .. })
                {
                    let client = self.client.clone();
                    self.spawn(async move {
                        let running = client
                            .request(x100_proto::RunAfterMerge { project })
                            .await?;
                        Ok(format!(
                            "The after-merge command runs on main at {}",
                            &running.commit.0[..running.commit.0.len().min(10)]
                        ))
                    });
                }
            }
            KeyCode::Char('t') => {
                if let Some(WaitingKind::Harness { harness, .. }) = item.map(|i| i.waiting.kind) {
                    let client = self.client.clone();
                    self.spawn(async move {
                        client.request(TryHarnessAgain { harness }).await?;
                        Ok("It will be tried with the next work that needs it".into())
                    });
                }
            }
            KeyCode::Enter => {
                if let Some(item) = item {
                    self.go_to(&item);
                }
            }
            _ => {}
        }
    }

    /// Cancels a report the builder reviews.
    fn cancel_report(&mut self, item: Option<Item>) {
        let Some(Item {
            project: Some(project),
            waiting,
        }) = item
        else {
            return;
        };
        let WaitingKind::Stuck {
            why:
                Stuck::GaveUp {
                    task,
                    builders: true,
                    ..
                },
            ..
        } = waiting.kind
        else {
            return self.fail("Only a report you review is cancelled");
        };
        let client = self.client.clone();
        self.spawn(async move {
            let verdict = x100_proto::ReportVerdict::Cancel {
                reason: "Cancelled by the builder.".into(),
            };
            client.review_report(project, task, verdict).await?;
            Ok("Cancelled".into())
        });
    }

    fn decide_item(&mut self, item: Option<Item>, decision: Decision) {
        let Some(Item {
            project: Some(project),
            waiting,
        }) = item
        else {
            return;
        };
        // A report the builder reviews is approved through its review, not a held action.
        if decision == Decision::Approved
            && let WaitingKind::Stuck {
                why:
                    Stuck::GaveUp {
                        task,
                        builders: true,
                        ..
                    },
                ..
            } = waiting.kind
        {
            let client = self.client.clone();
            self.spawn(async move {
                let verdict = x100_proto::ReportVerdict::Approve;
                client.review_report(project, task, verdict).await?;
                Ok("Approved".into())
            });
            return;
        }
        let (WaitingKind::Held { action, .. } | WaitingKind::Merge { action, .. }) = waiting.kind
        else {
            return self.fail("Only a held action or merge is approved or denied");
        };
        let client = self.client.clone();
        self.spawn(async move {
            client.decide_action(project, action, decision).await?;
            Ok(match decision {
                Decision::Approved => "Approved".into(),
                Decision::Denied => "Denied".into(),
            })
        });
    }

    /// Opens the project where the item is handled: the chat to answer, the Budget tab to raise
    /// a budget, the agent it concerns, or the Held tab. A blocked harness is in no one project:
    /// the line says what to do, and `t` tries it again.
    fn go_to(&mut self, item: &Item) {
        let Some(project) = item.project else {
            return;
        };
        self.open_project(project);
        let tab = match &item.waiting.kind {
            WaitingKind::Held { .. } => Tab::Held,
            WaitingKind::Merge { task, .. } | WaitingKind::Check { task, .. } => {
                self.open_review(*task);
                return;
            }
            WaitingKind::Question { .. }
            | WaitingKind::Stuck {
                why: Stuck::Unanswered { .. },
                ..
            } => Tab::Chat,
            WaitingKind::Budget { .. } => Tab::Budget,
            WaitingKind::Stopped {
                target: StopTarget::Task(_),
            } => Tab::Tasks,
            WaitingKind::Stuck { .. } | WaitingKind::Stopped { .. } => Tab::Team,
            WaitingKind::Paused | WaitingKind::Harness { .. } => Tab::Chat,
            WaitingKind::AfterMerge { .. } => Tab::Settings,
        };
        self.set_tab(tab);
        if let (Tab::Team, Some(agent)) = (tab, item.waiting.agent()) {
            self.open_agent(agent);
        }
    }

    pub(crate) fn pause(&mut self, project: ProjectId, pause: bool) {
        let client = self.client.clone();
        self.spawn(async move {
            if pause {
                client.request(PauseProject { project }).await?;
                Ok("Paused: no turn starts until you resume (P)".into())
            } else {
                client.request(ResumeProject { project }).await?;
                Ok("Resumed".into())
            }
        });
    }

    pub(crate) fn stop(&mut self, project: ProjectId, target: StopTarget) {
        let client = self.client.clone();
        self.info("Stopping…");
        self.spawn(async move {
            client.request(StopWork { project, target }).await?;
            Ok("Stopped: its drivers have ended and its work is kept. S starts it again".into())
        });
    }

    pub(crate) fn start_again(&mut self, project: ProjectId, target: StopTarget) {
        let client = self.client.clone();
        self.spawn(async move {
            client.request(StartWorkAgain { project, target }).await?;
            Ok("Started again".into())
        });
    }

    /// S on a task or an agent: stops it, or starts it again if a stop of its own holds it.
    pub(crate) fn stop_or_start(&mut self, project: ProjectId, target: StopTarget) {
        let stopped = self
            .client
            .project(project)
            .is_some_and(|p| p.stops().contains_key(&target));
        if stopped {
            self.start_again(project, target);
        } else {
            self.stop(project, target);
        }
    }

    pub(crate) fn draw_needs(&mut self, frame: &mut Frame, area: Rect) {
        let rows = Layout::vertical([
            Constraint::Length(2),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .split(area);
        let n = self.needs.items.len();
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled("x100 · Needs you", BOLD),
                Span::styled(format!(" · {n} waiting across every project"), DIM),
            ])),
            rows[0],
        );
        let width = rows[1].width as usize;
        let mut lines = Vec::new();
        self.client.with_state(|s| {
            for (i, item) in self.needs.items.iter().enumerate() {
                let p = item.project.and_then(|p| s.projects.get(&p));
                let acts: Vec<&str> = item.waiting.acts().iter().map(|a| key_of(*a)).collect();
                let text = format!(
                    "{:<16} {:<14} {}  · since {} · {}",
                    waiting::label(&item.waiting),
                    clip(&waiting::place(p), 14),
                    waiting::title(p, &s.daemon, &item.waiting),
                    words::moment(item.waiting.since),
                    acts.join(" ")
                );
                let style = if i == self.needs.sel {
                    Style::new().add_modifier(Modifier::REVERSED)
                } else {
                    Style::new()
                };
                lines.push(Line::styled(clip(&text, width), style));
                if let Some(detail) = waiting::detail(p, &s.daemon, &item.waiting) {
                    for l in detail.lines() {
                        lines.push(Line::styled(clip(&format!("    {l}"), width), DIM));
                    }
                }
            }
        });
        if lines.is_empty() {
            lines.push(Line::styled("Nothing waits for you.", DIM));
        }
        frame.render_widget(Paragraph::new(lines), rows[1]);
        self.footer(frame, rows[2]);
    }
}

/// The footer's keys: the selected item's own first, so a narrow terminal still shows them, then
/// what holds for every item.
pub(crate) fn hints(app: &App) -> String {
    let item = app.needs.items.get(app.needs.sel);
    let mut keys: Vec<&str> = item.map_or_else(Vec::new, |i| {
        i.waiting.acts().iter().map(|a| key_of(*a)).collect()
    });
    if item.is_some_and(|i| i.project.is_some()) && !keys.iter().any(|k| k.starts_with("Enter")) {
        keys.push("Enter opens");
    }
    keys.extend(["X stop everything", "Esc back"]);
    keys.join(" · ")
}

/// The key that does `a` from the list, as its hint reads.
fn key_of(a: Act) -> &'static str {
    match a {
        Act::Review => "Enter review",
        Act::Approve => "a approve",
        Act::Deny => "d deny",
        Act::SendBack => "b send back",
        Act::CheckAgain => "g check again",
        Act::Answer => "Enter answer",
        Act::RaiseBudget => "Enter budget",
        Act::LookAtAgent => "Enter look",
        Act::StartAgain => "s start again",
        Act::Resume => "r resume",
        Act::TryAgain => "t try again",
        Act::RunAfterMerge => "m run again",
        Act::Cancel => "x cancel",
    }
}
