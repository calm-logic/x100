use x100_client::spec_files::MainAt;
use x100_core::fold::ProjectPart;
use x100_core::id::ProjectId;
use x100_core::spec::{self, SpecLink, SpecList, SpecText};

use crate::app::{App, Tab};
use crate::msg::Msg;
use crate::page::Target;

impl App {
    pub(crate) fn specs_on(&self, project: ProjectId) -> bool {
        self.client.with_state(|s| {
            s.projects
                .get(&project)
                .and_then(|p| p.project())
                .is_none_or(|p| p.settings.specs)
        })
    }

    pub(crate) fn load_specs(&self, project: ProjectId) {
        let (client, tx) = (self.client.clone(), self.tx.clone());
        self.handle.spawn(async move {
            let result = client.request(x100_proto::ListSpecs { project }).await;
            let _ = tx.send(Msg::Specs { project, result });
        });
    }

    pub(crate) fn read_spec_files(&mut self) {
        let (client, tx) = (self.client.clone(), self.tx.clone());
        let Some(ui) = self.project_ui_mut() else {
            return;
        };
        let project = ui.id;
        let Some(at) =
            client.with_state(|s| s.projects.get(&project).and_then(|p| ui.specs.files.due(p)))
        else {
            return;
        };
        self.handle.spawn(async move {
            let result = client.request(x100_proto::ListSpecs { project }).await;
            let _ = tx.send(Msg::SpecFiles {
                project,
                at,
                result,
            });
        });
    }

    pub(crate) fn spec_files_arrived(
        &mut self,
        project: ProjectId,
        at: &MainAt,
        result: Result<SpecList, x100_client::ClientError>,
    ) {
        let Some(ui) = self.project_ui_mut().filter(|u| u.id == project) else {
            return;
        };
        ui.specs.files.arrived(at, result.as_ref());
        if let Some(link) = ui.specs.waiting.take() {
            return self.open_spec_link(&link);
        }
        if ui.tab != Tab::Specs {
            return;
        }
        if self.shown(Tab::Specs) {
            self.set_tab(Tab::Specs);
        } else {
            self.set_tab(Tab::Agents);
        }
    }

    fn load_spec_file(&self, project: ProjectId, path: String) {
        let (client, tx) = (self.client.clone(), self.tx.clone());
        self.handle.spawn(async move {
            let result = client.request(x100_proto::ReadSpec { project, path }).await;
            let _ = tx.send(Msg::SpecText { project, result });
        });
    }

    pub(crate) fn specs_arrived(
        &mut self,
        project: ProjectId,
        result: Result<SpecList, x100_client::ClientError>,
    ) {
        if let Some(ui) = self.project_ui_mut().filter(|u| u.id == project) {
            ui.specs.list = Some(result.map_err(|e| e.to_string()));
        }
    }

    pub(crate) fn spec_text_arrived(
        &mut self,
        project: ProjectId,
        result: Result<SpecText, x100_client::ClientError>,
    ) {
        let Some(ui) = self.project_ui_mut().filter(|u| u.id == project) else {
            return;
        };
        let text = result.map_err(|e| e.to_string());
        let at = ui.specs.at.take();
        if let (Ok(text), Some(anchor)) = (&text, at)
            && let Some(n) = spec::heading_index(&text.text, &anchor)
        {
            ui.sel.insert(Tab::Specs, n);
            ui.off.insert(Tab::Specs, usize::MAX);
        }
        ui.specs.text = Some(text);
    }

    pub fn open_spec_link(&mut self, link: &SpecLink) {
        let Some(project) = self.project_ui().map(|ui| ui.id) else {
            return;
        };
        if !self.specs_on(project) {
            return;
        }
        if !self.shown(Tab::Specs) {
            if let Some(ui) = self.project_ui_mut()
                && ui.specs.files.reading()
            {
                ui.specs.waiting = Some(link.clone());
                return;
            }
            return self.info(x100_client::spec_files::NO_SPECS);
        }
        self.set_tab(Tab::Specs);
        if let Some(ui) = self.project_ui_mut() {
            if ui.open_thread().is_some() {
                ui.thread = None;
            }
            ui.specs.open = Some(link.path().to_owned());
            ui.specs.at = Some(link.anchor().to_owned());
            ui.specs.text = None;
            ui.sel.insert(Tab::Specs, 0);
            ui.off.insert(Tab::Specs, 0);
        }
        self.load_spec_file(project, link.path().to_owned());
    }

    pub(crate) fn specs_changed(&mut self, project: ProjectId, parts: &[ProjectPart]) {
        let Some(ui) = self.project_ui() else { return };
        if ui.id != project {
            return;
        }
        if ui.tab == Tab::Specs && !self.shown(Tab::Specs) {
            return self.set_tab(Tab::Agents);
        }
        let touched = parts
            .iter()
            .any(|p| matches!(p, ProjectPart::Specs | ProjectPart::Tasks));
        let reading_a_task = matches!(ui.open_thread(), Some(x100_core::comment::Target::Task(_)));
        if touched && reading_a_task && self.specs_on(project) {
            return self.load_specs(project);
        }
        if ui.tab == Tab::Specs && touched {
            self.load_specs(project);
            if let Some(path) = ui.specs.open.clone() {
                self.load_spec_file(project, path);
            }
        }
    }

    pub(crate) fn key_specs(&mut self, key: ratatui::crossterm::event::KeyEvent) {
        use ratatui::crossterm::event::KeyCode;
        if self.key_thread(key) {
            return;
        }
        let Some(ui) = self.project_ui() else { return };
        let project = ui.id;
        match (key.code, self.selected()) {
            (KeyCode::Esc, _) if ui.specs.open.is_some() => {
                if let Some(ui) = self.project_ui_mut() {
                    ui.specs.open = None;
                    ui.specs.at = None;
                    ui.specs.text = None;
                    ui.sel.insert(Tab::Specs, 0);
                    ui.off.insert(Tab::Specs, 0);
                }
            }
            (KeyCode::Enter, Some(Target::SpecFile(path))) => {
                if let Some(ui) = self.project_ui_mut() {
                    ui.specs.open = Some(path.clone());
                    ui.specs.text = None;
                    ui.sel.insert(Tab::Specs, 0);
                    ui.off.insert(Tab::Specs, 0);
                }
                self.load_spec_file(project, path);
            }
            (KeyCode::Enter, Some(Target::Task(task))) => {
                self.open_thread(x100_core::comment::Target::Task(task));
            }
            (KeyCode::Enter, Some(Target::SpecLink(link))) => self.open_spec_link(&link),
            _ => {}
        }
    }
}
