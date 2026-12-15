use x100_client::ClientError;
use x100_core::file::FileRef;
use x100_core::fold::ProjectState;
use x100_core::id::{MessageId, ProjectId};
use x100_core::time::Timestamp;

use crate::app::{App, ProjectUi, Tab};
use crate::input::Input;
use crate::msg::Msg;
use crate::page::clip;
use crate::stack::DECIDE_AFTER;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum To {
    #[default]
    Lead,
    Question(MessageId),
}

impl From<Option<MessageId>> for To {
    fn from(question: Option<MessageId>) -> To {
        question.map_or(To::Lead, To::Question)
    }
}

impl To {
    fn question(self) -> Option<MessageId> {
        match self {
            To::Lead => None,
            To::Question(id) => Some(id),
        }
    }
}

#[derive(Debug, Default)]
pub struct Draft {
    pub input: Input,
    pub files: Vec<FileRef>,
    pub to: Option<To>,
}

impl Draft {
    pub fn is_empty(&self) -> bool {
        self.input.is_empty() && self.files.is_empty()
    }

    pub(crate) fn edit(&mut self, on_screen: To, change: impl FnOnce(&mut Draft)) {
        let was_empty = self.is_empty();
        change(self);
        match (was_empty, self.is_empty()) {
            (true, false) => _ = self.to.get_or_insert(on_screen),
            (false, true) => self.to = None,
            _ => {}
        }
    }
}

#[derive(Debug, Default)]
pub struct Outgoing {
    pub sending: usize,
    pub uploading: usize,
    pub came_back: Option<Timestamp>,
}

impl Outgoing {
    pub(crate) fn busy(&self) -> bool {
        self.sending + self.uploading > 0
    }
}

impl ProjectUi {
    pub(crate) fn addressee(&self) -> To {
        self.draft.to.unwrap_or(self.stack.on_screen)
    }

    pub(crate) fn edit_draft(&mut self, change: impl FnOnce(&mut Draft)) {
        self.draft.edit(self.stack.on_screen, change);
    }

    pub(crate) fn readdress(&mut self) {
        let on_screen = self.stack.on_screen;
        let next = if self.addressee() == on_screen {
            To::Lead
        } else {
            on_screen
        };
        self.draft.to = Some(next).filter(|to| !self.draft.is_empty() || *to != on_screen);
    }
}

pub(crate) fn title(p: Option<&ProjectState>, to: To, waiting: usize, width: usize) -> String {
    let unsent = match waiting {
        0 => String::new(),
        n => format!(" \u{b7} {n} unsent, back after this one"),
    };
    let Some(id) = to.question() else {
        return format!("Message the project lead{unsent}");
    };
    let question = p.and_then(|p| p.message(id));
    let (word, keys) = if question.is_some_and(|m| m.is_answered_question()) {
        ("Already answered", "Ctrl-T sends it elsewhere")
    } else {
        ("Answering", "Ctrl-T sends a message instead")
    };
    let asked = question.map_or("", |m| m.message.body.lines().next().unwrap_or_default());
    let around = format!("{word}:  \u{b7} {keys}{unsent}");
    let asked = clip(asked, width.saturating_sub(around.chars().count()).max(12));
    format!("{word}: {asked} \u{b7} {keys}{unsent}")
}

impl App {
    pub(crate) fn unsent(&self, project: ProjectId) -> usize {
        self.unsent.iter().filter(|(p, _)| *p == project).count()
    }

    pub(crate) fn bring_back(&mut self) {
        let Some(ui) = self.project_ui().filter(|ui| ui.draft.is_empty()) else {
            return;
        };
        let project = ui.id;
        let Some(at) = self.unsent.iter().position(|(p, _)| *p == project) else {
            return;
        };
        let (_, draft) = self.unsent.remove(at);
        let now = self.clock.now();
        if let Some(ui) = self.project_ui_mut() {
            ui.draft = draft;
            ui.out.came_back = Some(now);
        }
    }

    pub(crate) fn just_came_back(&self) -> bool {
        self.project_ui().is_some_and(|ui| {
            let since = ui.out.came_back.map(|at| self.clock.now().since(at));
            ui.tab == Tab::Chat && ui.prompt.is_none() && since.is_some_and(|s| s < DECIDE_AFTER)
        })
    }

    pub(crate) fn send_draft(&mut self) {
        let lost = self.client.stale().is_some();
        let Some(ui) = self.project_ui() else { return };
        let project = ui.id;
        if ui.out.uploading > 0 {
            return self.fail("A file is still uploading: send when it is attached");
        }
        if lost {
            return self.fail("Not sent: the connection to the daemon is lost");
        }
        let text = ui.draft.input.text().trim();
        if text.is_empty() && ui.draft.files.is_empty() {
            return;
        }
        let to = ui.addressee().question();
        let answer = match self.client.project(project) {
            Some(p) => {
                x100_client::questions::terminal_answer(&p, to, text, !ui.draft.files.is_empty())
            }
            None => Err("This project is not here. Your draft is kept.".into()),
        };
        let (reply, body) = match answer {
            Ok(answer) => answer,
            Err(why) => return self.fail(why),
        };
        let Some(ui) = self.project_ui_mut() else {
            return;
        };
        let draft = std::mem::take(&mut ui.draft);
        ui.out.sending += 1;
        ui.off.insert(Tab::Chat, 0);
        let files = draft.files.iter().map(|f| f.id).collect();
        let (client, tx) = (self.client.clone(), self.tx.clone());
        self.handle.spawn(async move {
            let result = client.send_chat(project, body, files, reply).await;
            let _ = tx.send(Msg::Sent {
                project,
                draft: Box::new(draft),
                result: result.map(drop),
            });
        });
    }

    pub(crate) fn sent(
        &mut self,
        project: ProjectId,
        draft: Draft,
        result: Result<(), ClientError>,
    ) {
        if let Some(ui) = self.project_ui_mut().filter(|ui| ui.id == project) {
            ui.out.sending = ui.out.sending.saturating_sub(1);
        }
        if let Err(e) = result {
            self.unsent.push((project, draft));
            self.fail(if e.refused() {
                format!("Not sent: {e}")
            } else {
                format!("It may not have been sent: {e}. Read the chat before you send it again")
            });
        }
        self.bring_back();
    }

    pub(crate) fn upload(&mut self, project: ProjectId, to: To, path: &str) {
        if let Some(ui) = self.project_ui_mut() {
            ui.out.uploading += 1;
        }
        let path = std::path::PathBuf::from(path);
        let (client, tx) = (self.client.clone(), self.tx.clone());
        self.handle.spawn(async move {
            let name = path
                .file_name()
                .map_or_else(|| "file".into(), |n| n.to_string_lossy().into_owned());
            let result = match tokio::fs::read(&path).await {
                Err(e) => Err(format!("{}: {e}", path.display())),
                Ok(data) => {
                    let media = x100_client::words::media_type(&name);
                    let file = client.upload_file(project, name, media, data).await;
                    file.map_err(|e| e.to_string())
                }
            };
            let _ = tx.send(Msg::Uploaded {
                project,
                to,
                result,
            });
        });
    }

    pub(crate) fn uploaded(&mut self, project: ProjectId, to: To, result: Result<FileRef, String>) {
        let ui = self.project_ui_mut().filter(|ui| ui.id == project);
        let file = match result {
            Ok(file) => file,
            Err(why) => {
                if let Some(ui) = ui {
                    ui.out.uploading = ui.out.uploading.saturating_sub(1);
                }
                return self.fail(why);
            }
        };
        let name = file.name.clone();
        match ui {
            Some(ui) => {
                ui.out.uploading = ui.out.uploading.saturating_sub(1);
                ui.draft.edit(to, |d| d.files.push(file));
            }
            None => {
                let mut draft = Draft::default();
                draft.edit(to, |d| d.files.push(file));
                self.unsent.push((project, draft));
            }
        }
        self.info(format!("Attached {name}"));
    }
}
