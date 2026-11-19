//! The keys of a merge under review, and its diff read a page at a time.

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use x100_core::action::Decision;
use x100_core::comment::LineRef;
use x100_core::id::{ProjectId, TaskId};
use x100_core::review::MergeDiff;

use crate::app::{App, ReviewUi, Tab, Then};
use crate::msg::Msg;
use crate::page::Target;

impl App {
    /// Opens the review of `task`'s merge in place of the Tasks tab, and reads its first page.
    pub(crate) fn open_review(&mut self, task: TaskId) {
        let Some(ui) = self.project_ui_mut() else {
            return;
        };
        ui.tab = Tab::Tasks;
        ui.review = Some(ReviewUi {
            task,
            page: 0,
            diff: None,
            whole: Default::default(),
        });
        ui.off.insert(Tab::Tasks, 0);
        ui.sel.insert(Tab::Tasks, 0);
        let project = ui.id;
        self.read_diff(project, task, 0);
    }

    fn read_diff(&self, project: ProjectId, task: TaskId, page: usize) {
        let (client, tx) = (self.client.clone(), self.tx.clone());
        self.handle.spawn(async move {
            let result = client.merge_diff(project, task, page).await;
            let _ = tx.send(Msg::Diff {
                project,
                task,
                page,
                result,
            });
        });
    }

    pub(crate) fn diff_arrived(
        &mut self,
        project: ProjectId,
        task: TaskId,
        page: usize,
        result: Result<MergeDiff, x100_client::ClientError>,
    ) {
        let Some(ui) = self.project_ui_mut().filter(|u| u.id == project) else {
            return;
        };
        if let Some(r) = ui.review.as_mut().filter(|r| r.task == task) {
            r.page = page;
            r.diff = Some(result.map_err(|e| e.to_string()));
        }
    }

    /// Reads the diff again when the merge made ready is not the one shown: made again after a
    /// send back or on a main that moved.
    pub(crate) fn review_stale(&mut self) {
        let Some(ui) = self.project_ui() else { return };
        let Some(r) = &ui.review else { return };
        let shown = match &r.diff {
            Some(Ok(d)) => Some(d.commit.clone()),
            _ => None,
        };
        let now = self
            .client
            .project(ui.id)
            .and_then(|p| p.merge_of(r.task).and_then(|v| v.candidate.cloned()));
        if now.is_some() && now != shown && r.diff.is_some() {
            let (project, task, page) = (ui.id, r.task, r.page);
            if let Some(r) = self.project_ui_mut().and_then(|u| u.review.as_mut()) {
                r.diff = None;
            }
            self.read_diff(project, task, page);
        }
    }

    /// The review's keys. Whether one was the review's.
    pub(crate) fn key_review(&mut self, key: KeyEvent) -> bool {
        let Some(ui) = self.project_ui() else {
            return false;
        };
        let Some(r) = &ui.review else {
            return false;
        };
        let (project, task, page) = (ui.id, r.task, r.page);
        let pages = match &r.diff {
            Some(Ok(d)) => d.pages,
            _ => 0,
        };
        let commit = match &r.diff {
            Some(Ok(d)) => Some(d.commit.clone()),
            _ => None,
        };
        let model = self
            .client
            .project(project)
            .and_then(|p| x100_client::review::Review::read(&p, task));
        let client = self.client.clone();
        match key.code {
            KeyCode::Esc => {
                if let Some(ui) = self.project_ui_mut() {
                    ui.review = None;
                    ui.off.insert(Tab::Tasks, 0);
                }
            }
            KeyCode::Enter => match self.selected() {
                Some(Target::WholeLine {
                    file,
                    line,
                    removed,
                }) => {
                    if let Some(r) = self.project_ui_mut().and_then(|u| u.review.as_mut()) {
                        r.whole.insert((file, line, removed));
                    }
                }
                _ => return false,
            },
            KeyCode::Char('c') => match (self.selected(), commit) {
                (
                    Some(Target::Line {
                        file,
                        line,
                        removed,
                    }),
                    Some(commit),
                ) => self.ask(
                    &if removed {
                        format!(
                            "Comment on {file}, removed line {line}, for the agent that removed it"
                        )
                    } else {
                        format!("Comment on {file}, line {line}, for the agent that wrote it")
                    },
                    Then::LineComment {
                        task,
                        at: LineRef {
                            file,
                            line,
                            commit,
                            removed,
                        },
                    },
                ),
                _ => self.fail("Select a line of the diff to comment on"),
            },
            KeyCode::Char('a') => match model.and_then(|m| m.held) {
                Some(action) => self.spawn(async move {
                    client
                        .decide_action(project, action, Decision::Approved)
                        .await?;
                    Ok("Approved: the merge lands".into())
                }),
                None => self.fail("This merge is not held for your review"),
            },
            KeyCode::Char('b') => {
                if model.is_some_and(|m| m.can_send_back) {
                    self.ask(
                        "What to change, sent back with your comments",
                        Then::SendBack(task),
                    );
                } else {
                    self.fail("This merge is not waiting for you");
                }
            }
            KeyCode::Char('g') => {
                if model.is_some_and(|m| m.can_check_again) {
                    self.spawn(async move {
                        client.check_again(project, task).await?;
                        Ok("The check runs again".into())
                    });
                } else {
                    self.fail("Its check is not waiting for you");
                }
            }
            KeyCode::Char(']') if page + 1 < pages => self.turn_page(project, task, page + 1),
            KeyCode::Char('[') if page > 0 => self.turn_page(project, task, page - 1),
            _ => return false,
        }
        true
    }

    fn turn_page(&mut self, project: ProjectId, task: TaskId, page: usize) {
        if let Some(ui) = self.project_ui_mut() {
            ui.off.insert(Tab::Tasks, 0);
            ui.sel.insert(Tab::Tasks, 0);
        }
        self.read_diff(project, task, page);
    }
}
