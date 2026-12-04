//! Keys. A tab's keys act on the line selected in its page.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use x100_core::action::Decision;
use x100_core::id::AgentId;
use x100_proto::{ReplaceDriver, StopDriver};

use crate::app::{AgentMode, AgentUi, App, MemoryRead, Prompt, TABS, Tab, Then, Where};
use crate::input::Input;
use crate::msg::Msg;
use crate::page::Target;
use crate::pages::follows_end;
use crate::thread::ThreadUi;

pub(crate) enum Typed {
    Pending,
    Cancelled,
    Done(String),
}

pub(crate) fn typing(prompt: &mut Prompt, key: KeyEvent) -> Typed {
    match key.code {
        KeyCode::Esc => Typed::Cancelled,
        // Alt-Enter is a new line, as in the chat; a skill's text has several.
        KeyCode::Enter if !key.modifiers.contains(KeyModifiers::ALT) => {
            Typed::Done(prompt.input.take())
        }
        _ => {
            prompt.input.key(key);
            Typed::Pending
        }
    }
}

pub fn prompt(title: &str, then: Then) -> Prompt {
    Prompt {
        title: title.to_owned(),
        input: Input::default(),
        masked: false,
        then,
    }
}

impl App {
    pub fn key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        self.notice = None;
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.quit = true;
            return;
        }
        let typing = match &self.at {
            Where::Project(ui) => ui.prompt.is_some(),
            Where::Daemon(ui) => ui.prompt.is_some(),
            Where::New => true,
            _ => false,
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if !typing && ctrl && key.code == KeyCode::Char('w') {
            return self.open_needs();
        }
        // No box edits with Ctrl-G, so it opens the page even from the first message's box; only
        // a question being answered keeps it.
        let asking = match &self.at {
            Where::New => self.new_prompt.is_some(),
            _ => typing,
        };
        if !asking && ctrl && key.code == KeyCode::Char('g') {
            return self.open_daemon_settings();
        }
        match &self.at {
            Where::Projects => self.key_list(key),
            Where::New => self.key_new(key),
            Where::Needs => self.key_needs(key),
            Where::Daemon(_) => self.key_daemon(key),
            Where::Project(_) => self.key_project(key),
        }
    }

    pub fn paste(&mut self, text: &str) {
        match &mut self.at {
            Where::New => match &mut self.new_prompt {
                Some(p) => p.input.insert_str(text),
                None => self.new_input.insert_str(text),
            },
            Where::Project(ui) => match &mut ui.prompt {
                Some(p) => p.input.insert_str(text),
                None if ui.tab == Tab::Chat => ui.input.insert_str(text),
                None => {}
            },
            Where::Daemon(ui) => {
                if let Some(p) = &mut ui.prompt {
                    p.input.insert_str(text)
                }
            }
            Where::Projects | Where::Needs => {}
        }
    }

    /// The projects in the order they were made, as the list shows them.
    pub(crate) fn project_ids(&self) -> Vec<x100_core::id::ProjectId> {
        let mut ids: Vec<_> = self.client.with_state(|s| {
            s.projects
                .iter()
                .map(|(id, p)| (p.project().map(|x| x.created), *id))
                .collect::<Vec<_>>()
        });
        ids.sort();
        ids.into_iter().map(|(_, id)| id).collect()
    }

    fn key_list(&mut self, key: KeyEvent) {
        let ids = self.project_ids();
        match key.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('n') => {
                self.at = Where::New;
                self.saved();
            }
            KeyCode::Up | KeyCode::Char('k') => self.list_sel = self.list_sel.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => {
                self.list_sel = (self.list_sel + 1).min(ids.len().saturating_sub(1))
            }
            KeyCode::Enter => {
                if let Some(id) = ids.get(self.list_sel) {
                    self.open_project(*id);
                }
            }
            _ => {}
        }
    }

    fn key_new(&mut self, key: KeyEvent) {
        if let Some(p) = &mut self.new_prompt {
            match typing(p, key) {
                Typed::Pending => {}
                Typed::Cancelled => self.new_prompt = None,
                Typed::Done(text) => {
                    self.new_prompt = None;
                    self.new_dir = Some(text.trim().to_owned()).filter(|d| !d.is_empty());
                }
            }
            return;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => {
                if !self.project_ids().is_empty() {
                    self.at = Where::Projects;
                    self.saved();
                }
            }
            KeyCode::Char('d') if ctrl => {
                self.new_prompt = Some(prompt(
                    "Start on an existing folder (absolute path, empty for none)",
                    Then::NewProjectDir,
                ));
            }
            KeyCode::Enter if !key.modifiers.contains(KeyModifiers::ALT) => {
                let text = self.new_input.text().trim().to_owned();
                if !text.is_empty() {
                    self.start_project(text, self.new_dir.clone());
                    self.info("Starting the project…");
                }
            }
            _ => {
                self.new_input.key(key);
            }
        }
    }

    fn key_project(&mut self, key: KeyEvent) {
        let Where::Project(ui) = &mut self.at else {
            return;
        };
        if let Some(p) = &mut ui.prompt {
            match typing(p, key) {
                Typed::Pending => {}
                Typed::Cancelled => ui.prompt = None,
                Typed::Done(text) => {
                    let then = ui.prompt.take().map(|p| p.then);
                    if let Some(then) = then {
                        self.answered(then, text);
                    }
                }
            }
            return;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let chat = ui.tab == Tab::Chat;
        let mentioning =
            chat && x100_client::paths::typed_mention(ui.input.before_cursor()).is_some();
        match key.code {
            KeyCode::Char('h') if ui.tab == Tab::Log => {
                ui.log.housekeeping = !ui.log.housekeeping;
                return;
            }
            KeyCode::Char('a') if ui.tab == Tab::Log => {
                ui.log.audit = !ui.log.audit;
                return;
            }
            KeyCode::Char('o') if ctrl => {
                self.at = Where::Projects;
                self.saved();
                return;
            }
            KeyCode::Tab if mentioning => return self.complete_mention(),
            KeyCode::Tab => return self.step_tab(1),
            KeyCode::BackTab => return self.step_tab(TABS.len() - 1),
            KeyCode::Char(c @ ('1'..='9' | '0')) if !chat => {
                let i = if c == '0' {
                    9
                } else {
                    c as usize - '1' as usize
                };
                return self.set_tab(TABS[i]);
            }
            KeyCode::Char('q') if !chat => {
                self.quit = true;
                return;
            }
            KeyCode::Char('p') if !chat => {
                self.at = Where::Projects;
                self.saved();
                return;
            }
            KeyCode::Char('P') if !chat => {
                let id = ui.id;
                let paused = self.client.project(id).is_some_and(|p| p.is_paused());
                return self.pause(id, !paused);
            }
            KeyCode::Char('S') if !chat && matches!(ui.tab, Tab::Tasks | Tab::Team) => {
                let id = ui.id;
                let target = match self.selected() {
                    Some(Target::Task(t)) => x100_core::control::StopTarget::Task(t),
                    Some(Target::Agent(a)) => x100_core::control::StopTarget::Agent(a),
                    _ => {
                        return self
                            .fail("Select a task or an agent: S stops it or starts it again");
                    }
                };
                return self.stop_or_start(id, target);
            }
            _ => {}
        }
        match key.code {
            KeyCode::PageUp => return self.scroll(-(self.body.1 as isize)),
            KeyCode::PageDown => return self.scroll(self.body.1 as isize),
            _ => {}
        }
        match ui.tab {
            Tab::Chat => self.key_chat(key),
            tab => {
                if self.navigate(key) {
                    return;
                }
                match tab {
                    Tab::Held => self.key_held(key),
                    Tab::Team => self.key_team(key),
                    Tab::Specs => self.key_specs(key),
                    Tab::Tasks => self.key_tasks(key),
                    Tab::Budget => self.key_budget(key),
                    Tab::Settings => self.key_settings(key),
                    Tab::Chat | Tab::Log | Tab::Preview => {}
                }
            }
        }
    }

    fn step_tab(&mut self, by: usize) {
        let Some(ui) = self.project_ui() else { return };
        let i = TABS.iter().position(|t| *t == ui.tab).unwrap_or(0);
        self.set_tab(TABS[(i + by) % TABS.len()]);
    }

    pub fn ask(&mut self, title: &str, then: Then) {
        if let Some(ui) = self.project_ui_mut() {
            ui.prompt = Some(prompt(title, then));
        }
    }

    /// A prompt that starts with `text` in it, to change rather than retype.
    pub fn ask_with(&mut self, title: &str, then: Then, text: &str) {
        if let Some(ui) = self.project_ui_mut() {
            let mut p = prompt(title, then);
            p.input.insert_str(text);
            ui.prompt = Some(p);
        }
    }

    pub fn ask_secret(&mut self, title: &str, then: Then) {
        if let Some(ui) = self.project_ui_mut() {
            let mut p = prompt(title, then);
            p.masked = true;
            ui.prompt = Some(p);
        }
    }

    /// Moves the selection, or the view where a page has nothing to select.
    fn navigate(&mut self, key: KeyEvent) -> bool {
        let delta: isize = match key.code {
            KeyCode::Up => -1,
            KeyCode::Down => 1,
            KeyCode::Home => isize::MIN / 2,
            KeyCode::End => isize::MAX / 2,
            _ => return false,
        };
        if delta < 0 {
            self.read_older_run();
        }
        // End goes to the newest, which a run picked from a task was holding the thread off.
        if key.code == KeyCode::End
            && self.project_ui().is_some_and(|ui| {
                ui.tab == Tab::Team
                    && ui
                        .agent
                        .as_ref()
                        .is_some_and(|a| a.mode == AgentMode::Thread)
            })
        {
            self.thread_act(|t, p, d| t.follow_newest(p, d));
        }
        let width = self.body.0 as usize;
        let Some(page) = self.page(width) else {
            return false;
        };
        let count = page.targets().len();
        let Some(ui) = self.project_ui_mut() else {
            return false;
        };
        if count == 0 {
            self.scroll(delta);
        } else {
            // A page that opens on its newest row keeps its selection past the end until the
            // reader moves it.
            let at = ui.sel.entry(ui.tab).or_insert(0);
            *at = ((*at).min(count - 1) as isize + delta).clamp(0, count as isize - 1) as usize;
            ui.reveal = true;
        }
        true
    }

    fn read_older_run(&mut self) {
        if self.project_ui().is_some_and(|ui| ui.tab == Tab::Chat) {
            let client = self.client.clone();
            if let Some(ui) = self.project_ui_mut()
                && let Some(thread) = &mut ui.chief_thread
                && let Some(p) = client.project(ui.id)
            {
                thread.read_older(&p);
            }
            return;
        }
        if self.project_ui().is_some_and(|ui| {
            ui.tab == Tab::Team
                && ui
                    .agent
                    .as_ref()
                    .is_some_and(|a| a.mode == AgentMode::Thread)
        }) {
            self.thread_act(|thread, project, _| thread.read_older(project));
        }
    }

    /// Scrolls the page: down is towards newer lines in a tab that follows its end.
    pub fn scroll(&mut self, delta: isize) {
        if delta < 0 {
            self.read_older_run();
        }
        let Some(ui) = self.project_ui_mut() else {
            return;
        };
        let end = follows_end(ui);
        let off = ui.off.entry(ui.tab).or_insert(0);
        let by = if end { -delta } else { delta };
        *off = (*off as isize + by).max(0) as usize;
        let (tab, id) = (ui.tab, ui.id);
        // Reading past the last line of the Log asks for older events.
        if tab == Tab::Log {
            ui.wants_older = true;
            self.sync_log_for(id);
        }
    }

    fn key_chat(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let Where::Project(ui) = &mut self.at else {
            return;
        };
        match key.code {
            KeyCode::Enter if ui.input.is_empty() && ui.attachments.is_empty() => {
                self.open_thread_row()
            }
            KeyCode::Enter if !key.modifiers.contains(KeyModifiers::ALT) => self.send_chat(),
            KeyCode::Char('a') if ctrl => self.ask("File to attach (a path)", Then::AttachPath),
            KeyCode::Esc
                if ui.chief_thread.as_ref().is_some_and(|t| !t.path.is_empty())
                    && ui.input.is_empty() =>
            {
                self.thread_act(|t, p, d| {
                    t.back(p, d);
                })
            }
            KeyCode::Esc => {
                ui.input.clear();
                ui.attachments.clear();
            }
            KeyCode::Up | KeyCode::Down if ui.input.is_empty() => {
                self.navigate(key);
            }
            _ => {
                ui.input.key(key);
            }
        }
    }

    fn send_chat(&mut self) {
        let Where::Project(ui) = &mut self.at else {
            return;
        };
        let body = ui.input.text().trim().to_owned();
        if body.is_empty() && ui.attachments.is_empty() {
            return;
        }
        let project = ui.id;
        let unsent = body.clone();
        let has_attachments = !ui.attachments.is_empty();
        let snapshot = self.client.project(project);
        let (reply, body) = match snapshot {
            Some(p) => match x100_client::questions::terminal_answer(&p, &body, has_attachments) {
                Ok(answer) => answer,
                Err(error) => {
                    self.fail(error);
                    return;
                }
            },
            None => (None, body),
        };
        let Where::Project(ui) = &mut self.at else {
            return;
        };
        ui.input.clear();
        ui.off.insert(Tab::Chat, 0);
        let files: Vec<_> = ui.attachments.drain(..).map(|f| f.id).collect();
        let (client, tx) = (self.client.clone(), self.tx.clone());
        self.handle.spawn(async move {
            if let Err(e) = client.send_chat(project, body.clone(), files, reply).await {
                let error = e.to_string();
                let _ = tx.send(Msg::Unsent {
                    project,
                    body: unsent,
                    error,
                });
            }
        });
    }

    /// Tab after an `@` word in the message box: completes the path as a shell does, and lists
    /// what it could still be when that is more than one thing. Anywhere else Tab moves to the
    /// next tab. A path a word cannot hold, such as one with a space, goes in quotes, which close
    /// after the cursor so that Tab goes on into a folder, and the cursor passes once it is a
    /// file: what is sent names the path chosen and no shorter one.
    fn complete_mention(&mut self) {
        let Some(typed) = self
            .project_ui()
            .and_then(|ui| x100_client::paths::typed_mention(ui.input.before_cursor()))
            .map(|t| (t.path.to_owned(), t.quoted, t.chars))
        else {
            return;
        };
        let (typed, quoted, chars) = typed;
        let home = std::env::home_dir().unwrap_or_default();
        let done = x100_client::paths::complete(&typed, &home);
        let Some(mention) = x100_core::access::mention(std::path::Path::new(&done.text)) else {
            return self.fail(format!("{} cannot be named with @", done.text));
        };
        let Some(ui) = self.project_ui_mut() else {
            return;
        };
        if quoted || mention.starts_with("@\"") {
            let file = matches!(done.candidates.as_slice(), [only] if !only.folder);
            ui.input
                .replace_before_cursor(chars, &format!("@\"{}", done.text));
            ui.input.close_quote(file);
        } else {
            ui.input.replace_before_cursor(chars, &mention);
        }
        match done.candidates.len() {
            0 => self.fail(format!("Nothing at {typed}")),
            1 => self.notice = None,
            _ => {
                let names: Vec<String> = done
                    .candidates
                    .iter()
                    .take(12)
                    .map(|e| {
                        if e.folder {
                            format!("{}/", e.name)
                        } else {
                            e.name.clone()
                        }
                    })
                    .collect();
                let more = done.candidates.len().saturating_sub(names.len());
                let more = if more > 0 {
                    format!(" and {more} more")
                } else {
                    String::new()
                };
                self.info(format!("{}{more}", names.join("  ")));
            }
        }
    }

    fn key_held(&mut self, key: KeyEvent) {
        let decision = match key.code {
            KeyCode::Char('a') => Decision::Approved,
            KeyCode::Char('d') => Decision::Denied,
            _ => return,
        };
        let (Some(Target::Action(action)), Some(ui)) = (self.selected(), self.project_ui()) else {
            return;
        };
        let (project, client) = (ui.id, self.client.clone());
        let word = if decision == Decision::Approved {
            "Approved"
        } else {
            "Denied"
        };
        self.spawn(async move {
            client.decide_action(project, action, decision).await?;
            Ok(word.into())
        });
    }

    fn key_specs(&mut self, key: KeyEvent) {
        if self.key_thread(key) {
            return;
        }
        match key.code {
            KeyCode::Enter => {
                if let Some(Target::SpecItem { spec, item }) = self.selected() {
                    self.open_thread(x100_core::comment::Target::SpecItem { spec, item });
                }
                return;
            }
            KeyCode::Char('c') => {
                if let Some(Target::SpecItem { spec, item }) = self.selected() {
                    self.ask_comment(x100_core::comment::Target::SpecItem { spec, item });
                }
                return;
            }
            _ => {}
        }
        let kinds = crate::views::specs::KINDS;
        let Some(ui) = self.project_ui_mut() else {
            return;
        };
        let i = kinds.iter().position(|k| *k == ui.spec).unwrap_or(0);
        match key.code {
            KeyCode::Left => ui.spec = kinds[(i + 2) % 3],
            KeyCode::Right => ui.spec = kinds[(i + 1) % 3],
            _ => return,
        }
        ui.sel.insert(Tab::Specs, 0);
        ui.off.insert(Tab::Specs, 0);
    }

    /// The roadmap's keys, a thread's once one is open, and a review's once one is open.
    fn key_tasks(&mut self, key: KeyEvent) {
        if self.project_ui().is_some_and(|u| u.review.is_some()) {
            self.key_review(key);
            return;
        }
        if self.key_thread(key) {
            return;
        }
        let selected = match self.selected() {
            Some(Target::Task(t)) => Some(t),
            _ => None,
        };
        let Some(ui) = self.project_ui_mut() else {
            return;
        };
        let id = ui.id;
        match (key.code, selected) {
            (KeyCode::Char('f'), _) => {
                self.roadmaps.entry(id).or_default().toggle_finished();
            }
            (KeyCode::Char(' '), Some(t)) => self.roadmaps.entry(id).or_default().toggle(t),
            (KeyCode::Left, Some(t)) => {
                self.roadmaps.entry(id).or_default().collapsed.insert(t);
            }
            (KeyCode::Right, Some(t)) => {
                self.roadmaps.entry(id).or_default().collapsed.remove(&t);
            }
            (KeyCode::Enter, Some(t)) => self.open_thread(x100_core::comment::Target::Task(t)),
            (KeyCode::Char('c'), Some(t)) => self.ask_comment(x100_core::comment::Target::Task(t)),
            _ => {}
        }
    }

    /// Esc and `c` in an open thread. Whether the key was a thread's.
    fn key_thread(&mut self, key: KeyEvent) -> bool {
        let Some(on) = self.project_ui().and_then(|ui| ui.open_thread()) else {
            return false;
        };
        match key.code {
            KeyCode::Esc => {
                if let Some(ui) = self.project_ui_mut() {
                    ui.thread = None;
                    ui.off.insert(ui.tab, 0);
                }
            }
            KeyCode::Char('c') => self.ask_comment(on),
            KeyCode::Enter => {
                if let Some(Target::Run(key)) = self.selected() {
                    self.open_run(key);
                }
            }
            KeyCode::Char('r') => match on {
                x100_core::comment::Target::Task(task)
                    if self
                        .project_ui()
                        .and_then(|ui| self.client.project(ui.id))
                        .and_then(|p| x100_client::review::waits(&p, task))
                        .is_some() =>
                {
                    self.open_review(task)
                }
                _ => self.fail("This task's merge is not waiting for your review"),
            },
            _ => {}
        }
        true
    }

    fn open_thread(&mut self, on: x100_core::comment::Target) {
        let task = match &on {
            x100_core::comment::Target::Task(t) => Some(*t),
            _ => None,
        };
        if let Some(ui) = self.project_ui_mut() {
            ui.thread = Some((ui.tab, on));
            ui.task_runs.clear();
            ui.off.insert(ui.tab, 0);
            ui.sel.insert(ui.tab, 0);
        }
        if let Some(task) = task {
            self.list_task_runs(task);
        }
    }

    /// Asks the daemon which runs acted for a task, for the links under its thread's title.
    pub fn list_task_runs(&mut self, task: x100_core::id::TaskId) {
        let Some(project) = self.project_ui().map(|ui| ui.id) else {
            return;
        };
        let (client, tx) = (self.client.clone(), self.tx.clone());
        self.handle.spawn(async move {
            let result = client
                .request(x100_proto::ListThreads {
                    project,
                    agent: None,
                    task: Some(task),
                })
                .await
                .map(|l| l.threads);
            let _ = tx.send(Msg::TaskRuns {
                project,
                task,
                result,
            });
        });
    }

    /// Shows a run of an agent: the Team tab on that agent, on that run's thread.
    fn open_run(&mut self, key: x100_core::thread::ThreadKey) {
        self.set_tab(crate::app::Tab::Team);
        if let Some(ui) = self.project_ui_mut() {
            ui.agent = None;
            ui.back.clear();
        }
        self.open_agent(key.agent);
        self.set_mode(AgentMode::Thread);
        self.thread_act(move |t, p, d| t.pick_run(key, p, d));
    }

    fn ask_comment(&mut self, on: x100_core::comment::Target) {
        let reaches = self
            .project_ui()
            .and_then(|ui| self.client.project(ui.id))
            .and_then(|p| x100_client::roadmap::Thread::read(&p, on.clone()))
            .map(|t| t.reaches)
            .unwrap_or_default();
        self.ask(&format!("Comment, for {reaches}"), Then::Comment(on));
    }

    fn key_budget(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('b') => self.ask("Project budget in dollars", Then::ProjectBudget),
            KeyCode::Char('e') => {
                if let Some(Target::Lead(lead)) = self.selected() {
                    self.ask("Lead's budget in dollars", Then::LeadBudget(lead));
                }
            }
            _ => {}
        }
    }

    fn key_team(&mut self, key: KeyEvent) {
        let Some(ui) = self.project_ui() else { return };
        match (&ui.agent, key.code) {
            (None, KeyCode::Char('d')) => {
                let ui = self.project_ui_mut().expect("a project is open");
                ui.drivers = !ui.drivers;
                ui.sel.insert(Tab::Team, 0);
            }
            (None, KeyCode::Enter) if !ui.drivers => {
                if let Some(Target::Agent(id)) = self.selected() {
                    self.open_agent(id);
                }
            }
            (None, KeyCode::Char('x')) if !ui.drivers => {
                if let Some(Target::TeamChange(change)) = self.selected() {
                    self.ask(
                        &format!("Revert the change to the team at #{}? (y/n)", change.0),
                        Then::RevertTeamChange(change),
                    );
                }
            }
            (None, KeyCode::Char('s')) if ui.drivers => {
                if let Some(Target::Driver(driver)) = self.selected() {
                    let (project, client) = (ui.id, self.client.clone());
                    self.spawn(async move {
                        client.request(StopDriver { project, driver }).await?;
                        Ok("Stopped the driver; its work goes to another".into())
                    });
                }
            }
            (None, KeyCode::Char('r')) if ui.drivers => {
                if let Some(Target::Driver(driver)) = self.selected() {
                    let project = ui.id;
                    if let Some(agent) = self
                        .client
                        .project(project)
                        .and_then(|p| p.driver(driver).map(|d| d.driver.agent))
                    {
                        self.replace_driver(project, agent);
                    }
                }
            }
            // In a subagent's thread, Esc goes back to the thread that started it.
            (Some(a), KeyCode::Esc) if a.mode == AgentMode::Thread && !a.thread.path.is_empty() => {
                self.thread_act(|t, p, d| {
                    t.back(p, d);
                });
            }
            (Some(_), KeyCode::Esc) => self.close_agent(),
            (Some(a), KeyCode::Enter) if a.mode == AgentMode::Thread => self.open_thread_row(),
            (Some(a), KeyCode::Char('R')) if a.mode == AgentMode::Thread => {
                self.thread_act(|t, p, d| t.toggle_raw(p, d));
            }
            (Some(a), KeyCode::Enter) if a.mode == AgentMode::Children => match self.selected() {
                Some(Target::Agent(id)) => self.open_agent(id),
                Some(Target::IdleAgents) => {
                    if let Some(a) = self.project_ui_mut().and_then(|u| u.agent.as_mut()) {
                        a.idle_expanded = !a.idle_expanded;
                    }
                }
                _ => {}
            },
            (Some(a), KeyCode::Char('i')) if a.mode == AgentMode::Thread => {
                self.ask("Message this agent", Then::Steer(a.id))
            }
            (Some(a), KeyCode::Char(key @ ('t' | 'T'))) if a.mode == AgentMode::Thread => {
                if let Some(task) = self
                    .client
                    .project(ui.id)
                    .and_then(|p| p.row(a.id)?.task.map(|t| t.task.id))
                {
                    let on = x100_core::comment::Target::Task(task);
                    if key == 'T' {
                        self.ask_comment(on);
                    } else {
                        self.set_tab(Tab::Tasks);
                        self.open_thread(on);
                    }
                }
            }
            (Some(a), KeyCode::Char('r')) => {
                let (project, agent) = (ui.id, a.id);
                self.replace_driver(project, agent);
            }
            (Some(a), KeyCode::Char('l')) => {
                let (project, agent) = (ui.id, a.id);
                self.ask_look(project, agent);
            }
            (Some(a), KeyCode::Char('n')) if a.mode == AgentMode::Skills => {
                let agent = a.id;
                self.ask_new_skill(agent);
            }
            (Some(a), KeyCode::Char('e')) if a.mode == AgentMode::Skills => {
                let agent = a.id;
                if let Some(Target::Skill(skill)) = self.selected() {
                    self.ask_edit_skill(agent, skill);
                }
            }
            (Some(_), KeyCode::Char(c)) => {
                let mode = match c {
                    'c' => AgentMode::Children,
                    'h' => AgentMode::Thread,
                    'w' => AgentMode::Waits,
                    'm' => AgentMode::Memories,
                    'k' => AgentMode::Skills,
                    'g' => AgentMode::Events,
                    _ => return,
                };
                self.set_mode(mode);
            }
            _ => {}
        }
    }

    fn open_thread_row(&mut self) {
        match self.selected() {
            Some(Target::Subagent(call)) => self.thread_act(|t, p, d| t.open_child(&call, p, d)),
            Some(Target::Fold(key)) => self.thread_act(|t, _, _| t.toggle(&key)),
            _ => {}
        }
    }

    /// Does something to the open agent's thread, with the state it reads.
    fn thread_act(
        &mut self,
        f: impl FnOnce(&mut ThreadUi, &x100_core::fold::ProjectState, &x100_core::fold::DaemonState),
    ) {
        let client = self.client.clone();
        let Some(ui) = self.project_ui_mut() else {
            return;
        };
        let id = ui.id;
        let thread = if ui.tab == Tab::Chat {
            ui.chief_thread.as_mut()
        } else {
            ui.agent.as_mut().map(|a| &mut a.thread)
        };
        let Some(thread) = thread else { return };
        client.with_state(|s| {
            if let Some(p) = s.projects.get(&id) {
                f(thread, p, &s.daemon);
            }
        });
    }

    fn replace_driver(&mut self, project: x100_core::id::ProjectId, agent: AgentId) {
        let client = self.client.clone();
        self.spawn(async move {
            client.request(ReplaceDriver { project, agent }).await?;
            Ok("Replacing the driver; the work hands off".into())
        });
    }

    /// Opens an agent's page. Going deeper leaves the one opened before to come back to.
    pub fn open_agent(&mut self, id: AgentId) {
        let token = self.fresh_token();
        let (client, tx, handle) = (self.client.clone(), self.tx.clone(), self.handle.clone());
        let Some(ui) = self.project_ui_mut() else {
            return;
        };
        let project = ui.id;
        if let Some(prev) = ui.agent.as_ref().map(|a| a.id) {
            ui.back.push(prev);
        }
        let runs = client
            .project(project)
            .is_some_and(|p| p.project().is_some_and(|project| project.ceo != id));
        ui.agent = Some(AgentUi {
            id,
            chosen: false,
            idle_expanded: false,
            mode: if runs {
                AgentMode::Thread
            } else {
                AgentMode::Children
            },
            thread: ThreadUi::open(client, project, id, token, tx, handle),
            memories: None,
            skills: None,
        });
        ui.sel
            .insert(Tab::Team, if runs { crate::app::ON_THE_NEWEST } else { 0 });
        ui.off.insert(Tab::Team, 0);
    }

    fn close_agent(&mut self) {
        let Some(ui) = self.project_ui_mut() else {
            return;
        };
        ui.agent = None;
        match ui.back.pop() {
            Some(prev) => {
                // Opening it again pushes nothing: it was just closed.
                self.open_agent(prev);
            }
            None => {
                ui.sel.insert(Tab::Team, 0);
            }
        }
    }

    fn set_mode(&mut self, mode: AgentMode) {
        let (client, tx, handle) = (self.client.clone(), self.tx.clone(), self.handle.clone());
        let Some(ui) = self.project_ui_mut() else {
            return;
        };
        let project = ui.id;
        let Some(a) = &mut ui.agent else { return };
        a.mode = mode;
        a.chosen = true;
        let agent = a.id;
        ui.sel.insert(
            Tab::Team,
            if mode == AgentMode::Thread {
                crate::app::ON_THE_NEWEST
            } else {
                0
            },
        );
        ui.off.insert(Tab::Team, 0);
        match mode {
            AgentMode::Memories => {
                handle.spawn(async move {
                    let result = read_memory(&client, project, agent).await;
                    let _ = tx.send(Msg::Memories { agent, result });
                });
            }
            AgentMode::Skills => {
                handle.spawn(async move {
                    let result = client.list_skills(project, None).await;
                    let _ = tx.send(Msg::Skills { agent, result });
                });
            }
            _ => {}
        }
    }
}

/// An agent's two tiers of memory, and the log events their history is read from.
async fn read_memory(
    client: &x100_client::Client,
    project: x100_core::id::ProjectId,
    agent: AgentId,
) -> Result<MemoryRead, x100_client::ClientError> {
    let memories = client.list_memories(project, agent).await?;
    let (events, partial) = client
        .read_recent_events(project, x100_client::memory::HISTORY_EVENTS)
        .await?;
    Ok(MemoryRead {
        agent,
        memories,
        events,
        partial,
    })
}
