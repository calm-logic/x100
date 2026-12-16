use std::collections::HashMap;

use x100_client::ClientError;
use x100_core::file::FileRef;
use x100_core::fold::ProjectState;
use x100_core::id::{MessageId, ProjectId};
use x100_core::message::ChatTarget;
use x100_core::time::Timestamp;

use crate::app::{App, Tab, Then};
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
    pub(crate) token: Option<u64>,
    pub(crate) uploading: usize,
}

impl Draft {
    pub fn is_empty(&self) -> bool {
        self.input.is_empty() && self.files.is_empty() && self.uploading == 0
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

    pub(crate) fn attached(&self) -> Option<String> {
        let mut said = Vec::new();
        if !self.files.is_empty() {
            let names: Vec<_> = self.files.iter().map(|f| format!("[{}]", f.name)).collect();
            said.push(format!("Attached: {}", names.join(" ")));
        }
        match self.uploading {
            0 => {}
            1 => said.push("Uploading a file".into()),
            n => said.push(format!("Uploading {n} files")),
        }
        (!said.is_empty()).then(|| said.join(" \u{b7} "))
    }
}

#[derive(Default)]
pub(crate) struct ProjectDrafts {
    selected: ChatTarget,
    conversations: HashMap<ChatTarget, Drafts>,
}

#[derive(Debug, Default)]
pub struct Drafts {
    pub open: Draft,
    pub(crate) waiting: Vec<Draft>,
    pub(crate) sending: usize,
    came_back: Option<Timestamp>,
    hold_send: Option<Timestamp>,
}

impl Drafts {
    fn bring_back(&mut self, now: Timestamp) {
        if self.open.is_empty() && !self.waiting.is_empty() {
            self.open = self.waiting.remove(0);
            self.came_back = Some(now);
        }
    }

    fn finish_upload(&mut self, token: u64, file: &mut Option<FileRef>, now: Timestamp) -> bool {
        let open = self.open.token == Some(token);
        let Some(draft) = std::iter::once(&mut self.open)
            .chain(&mut self.waiting)
            .find(|d| d.token == Some(token))
        else {
            return false;
        };
        if open && file.is_none() {
            self.hold_send = Some(now);
        }
        draft.edit(To::Lead, |d| {
            d.uploading = d.uploading.saturating_sub(1);
            d.files.extend(file.take());
        });
        self.bring_back(now);
        true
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
    pub(crate) fn conversation(&self) -> ChatTarget {
        self.project_ui()
            .and_then(|ui| self.drafts.get(&ui.id))
            .map_or(ChatTarget::Primary, |d| d.selected)
    }

    pub(crate) fn switch_conversation(&mut self, new: bool) {
        let Some(project) = self.project_ui().map(|ui| ui.id) else {
            return;
        };
        let Some(p) = self.client.project(project) else {
            return;
        };
        let conversations = p.conversations();
        if conversations.is_empty() {
            return self.info("Send the first message before starting another conversation");
        }
        let current = self.conversation();
        if current == ChatTarget::New && self.drafts().is_some_and(|d| d.sending > 0) {
            return self.info("Starting the new conversation");
        }
        let next = if new {
            ChatTarget::New
        } else {
            conversations
                .iter()
                .position(|c| c.target == current)
                .and_then(|i| conversations.get(i + 1))
                .map_or(ChatTarget::Primary, |c| c.target)
        };
        if current == next {
            return self.info("Ctrl-N starts another conversation");
        }
        self.drafts.entry(project).or_default().selected = next;
        if let Some(ui) = self.project_ui_mut() {
            ui.stack = Default::default();
            ui.off.remove(&Tab::Chat);
            ui.sel.remove(&Tab::Chat);
            ui.held.remove(&Tab::Chat);
            ui.anchored = None;
            ui.restoring = None;
        }
        self.reopen_drafts();
    }

    pub fn drafts(&self) -> Option<&Drafts> {
        let drafts = self.drafts.get(&self.project_ui()?.id)?;
        drafts.conversations.get(&drafts.selected)
    }

    pub fn drafts_mut(&mut self) -> Option<&mut Drafts> {
        let project = self.project_ui()?.id;
        let drafts = self.drafts.entry(project).or_default();
        Some(drafts.conversations.entry(drafts.selected).or_default())
    }

    fn on_screen(&self) -> To {
        self.project_ui().map_or(To::Lead, |ui| ui.stack.on_screen)
    }

    pub(crate) fn addressee(&self) -> To {
        self.drafts()
            .and_then(|d| d.open.to)
            .unwrap_or(self.on_screen())
    }

    pub(crate) fn edit_draft(&mut self, change: impl FnOnce(&mut Draft)) {
        let (on_screen, now) = (self.on_screen(), self.clock.now());
        if let Some(d) = self.drafts_mut() {
            d.open.edit(on_screen, change);
            d.bring_back(now);
        }
    }

    pub(crate) fn readdress(&mut self) {
        let on_screen = self.on_screen();
        let next = if self.addressee() == on_screen {
            To::Lead
        } else {
            on_screen
        };
        if let Some(d) = self.drafts_mut() {
            d.open.to = Some(next).filter(|to| !d.open.is_empty() || *to != on_screen);
        }
    }

    pub(crate) fn clear_draft(&mut self) {
        let now = self.clock.now();
        if let Some(d) = self.drafts_mut() {
            d.open = Draft::default();
            d.hold_send = None;
            d.bring_back(now);
        }
    }

    pub(crate) fn reopen_drafts(&mut self) {
        let now = self.clock.now();
        if let Some(d) = self.drafts_mut()
            && !d.open.is_empty()
        {
            d.hold_send = Some(now);
        }
    }

    pub(crate) fn protect_draft(&self, sending: bool) -> bool {
        let Some(ui) = self.project_ui() else {
            return false;
        };
        if ui.tab != Tab::Chat || ui.prompt.is_some() || ui.shown_file().is_some() {
            return false;
        }
        let Some(d) = self.drafts() else { return false };
        let now = self.clock.now();
        let recent = |at| now.since(at) < DECIDE_AFTER;
        d.came_back.is_some_and(recent) || (sending && d.hold_send.is_some_and(recent))
    }

    pub(crate) fn send_draft(&mut self) {
        let Some(project) = self.project_ui().map(|ui| ui.id) else {
            return;
        };
        let to = self.addressee().question();
        let Some(drafts) = self.drafts() else { return };
        let target = self.conversation();
        if target == ChatTarget::New && drafts.sending > 0 {
            return self.info("Starting the new conversation");
        }
        let draft = &drafts.open;
        if draft.uploading > 0 {
            return self.fail("A file is still uploading: send when it is attached");
        }
        if self.client.stale().is_some() {
            return self.fail("Not sent: the connection to the daemon is lost");
        }
        let text = draft.input.text().trim();
        if text.is_empty() && draft.files.is_empty() {
            return;
        }
        let answer = match self.client.project(project) {
            Some(p) if to.is_some_and(|id| p.message_target(id) != target) => {
                Err("The question is in another conversation. Your draft is kept.".into())
            }
            Some(p) => {
                x100_client::questions::terminal_answer(&p, to, text, !draft.files.is_empty())
            }
            None => Err("This project is not here. Your draft is kept.".into()),
        };
        let (reply, body) = match answer {
            Ok(answer) => answer,
            Err(why) => return self.fail(why),
        };
        let Some(drafts) = self.drafts_mut() else {
            return;
        };
        let draft = std::mem::take(&mut drafts.open);
        drafts.sending += 1;
        if let Some(ui) = self.project_ui_mut() {
            ui.off.insert(Tab::Chat, 0);
        }
        let files = draft.files.iter().map(|f| f.id).collect();
        let (client, tx) = (self.client.clone(), self.tx.clone());
        self.handle.spawn(async move {
            let result = client
                .send_chat_in(project, body, files, reply, None, target)
                .await;
            let _ = tx.send(Msg::Sent {
                project,
                target,
                draft: Box::new(draft),
                result,
            });
        });
    }

    pub(crate) fn sent(
        &mut self,
        project: ProjectId,
        target: ChatTarget,
        draft: Draft,
        result: Result<MessageId, ClientError>,
    ) {
        let now = self.clock.now();
        let project_drafts = self.drafts.entry(project).or_default();
        let target = match (target, &result) {
            (ChatTarget::New, Ok(id)) => {
                let conversation = ChatTarget::Thread(*id);
                let drafts = project_drafts
                    .conversations
                    .remove(&target)
                    .unwrap_or_default();
                project_drafts.conversations.insert(conversation, drafts);
                project_drafts.selected = conversation;
                conversation
            }
            _ => target,
        };
        let drafts = project_drafts.conversations.entry(target).or_default();
        drafts.sending = drafts.sending.saturating_sub(1);
        if result.is_err() {
            drafts.waiting.push(draft);
        }
        drafts.bring_back(now);
        match result {
            Ok(_) => {}
            Err(e) if e.refused() => self.fail(format!("Not sent: {e}")),
            Err(e) => self.fail(format!(
                "It may not have been sent: {e}. Read the chat before you send it again"
            )),
        }
    }

    pub(crate) fn choose_file(&mut self) {
        let (to, fresh) = (self.addressee(), self.fresh_token());
        let Some(d) = self.drafts_mut() else { return };
        let token = *d.open.token.get_or_insert(fresh);
        self.ask("File to attach (a path)", Then::AttachPath(to, token));
    }

    pub(crate) fn upload(&mut self, project: ProjectId, to: To, token: u64, path: &str) {
        let Some(drafts) = self.drafts_mut() else {
            return;
        };
        if drafts.open.token != Some(token) {
            let chosen_in = Draft {
                token: Some(token),
                ..Draft::default()
            };
            let open = std::mem::replace(&mut drafts.open, chosen_in);
            drafts.came_back = None;
            drafts.hold_send = None;
            drafts.waiting.insert(0, open);
        }
        drafts.open.edit(to, |d| d.uploading += 1);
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
                draft: token,
                result,
            });
        });
    }

    pub(crate) fn uploaded(
        &mut self,
        project: ProjectId,
        token: u64,
        result: Result<FileRef, String>,
    ) {
        let now = self.clock.now();
        let (said, mut file) = match result {
            Ok(file) => (Ok(format!("Attached {}", file.name)), Some(file)),
            Err(why) => (Err(why), None),
        };
        if let Some(drafts) = self.drafts.get_mut(&project) {
            for drafts in drafts.conversations.values_mut() {
                if drafts.finish_upload(token, &mut file, now) {
                    break;
                }
            }
        }
        if let Some(file) = file {
            return self.fail(format!(
                "{} was not attached: its message was cleared",
                file.name
            ));
        }
        match said {
            Ok(text) => self.info(text),
            Err(why) => self.fail(why),
        }
    }
}
