use ratatui::text::Line;

use crate::app::{App, ProjectUi, Tab};
use crate::page::Page;
use crate::views::{self, Ctx};

pub fn follows_end(ui: &ProjectUi) -> bool {
    if ui.shown_file().is_some() {
        return false;
    }
    match ui.tab {
        Tab::Chat => true,
        Tab::Tasks if ui.review.is_some() => false,
        Tab::Tasks | Tab::Specs => ui.open_thread().is_some(),
        Tab::Agents => ui.run().is_some_and(|r| !r.waits),
        _ => false,
    }
}

impl App {
    pub fn header(&self, width: usize) -> Vec<Line<'static>> {
        let Some(ui) = self.project_ui() else {
            return Vec::new();
        };
        if ui.tab == Tab::Chat {
            return self.client.with_state(|s| {
                s.projects.get(&ui.id).map_or_else(Vec::new, |p| {
                    vec![views::chat::header(p, self.conversation(), width)]
                })
            });
        }
        let Some(run) = ui.run() else {
            return Vec::new();
        };
        self.client.with_state(|s| {
            let Some(p) = s.projects.get(&ui.id) else {
                return Vec::new();
            };
            let c = Ctx {
                p,
                d: &s.daemon,
                width,
                files: &ui.files,
            };
            views::thread::header(&c, &run.thread)
        })
    }

    pub fn page(&self, width: usize) -> Option<Page> {
        let ui = self.project_ui()?;
        Some(self.client.with_state(|s| {
            let Some(p) = s.projects.get(&ui.id) else {
                return Page::new();
            };
            let c = Ctx {
                p,
                d: &s.daemon,
                width,
                files: &ui.files,
            };
            if let Some(file) = ui.shown_file() {
                return views::file::page(&c, file);
            }
            match ui.tab {
                Tab::Chat => views::chat::page(&c, ui.lead_thread.as_ref(), self.conversation()),
                Tab::Agents => match ui.run() {
                    None if ui.leases => views::agents::leases(&c),
                    None => views::agents::page(
                        &c,
                        &self.collapsed.get(&ui.id).cloned().unwrap_or_default(),
                    ),
                    Some(r) if r.waits => views::agents::waits(&c, r.key.agent),
                    Some(r) => views::thread::page(&c, &r.thread),
                },
                Tab::Tasks if ui.review.is_some() => {
                    views::review::page(&c, ui.review.as_ref().expect("open"))
                }
                Tab::Tasks | Tab::Specs if ui.open_thread().is_some() => views::tasks::thread(
                    &c,
                    ui.open_thread().expect("open"),
                    &ui.task_runs,
                    ui.specs.list.as_ref().and_then(|l| l.as_ref().ok()),
                ),
                Tab::Specs => views::specs::page(&c, &ui.specs),
                Tab::Tasks => {
                    views::tasks::page(&c, &self.roadmaps.get(&ui.id).cloned().unwrap_or_default())
                }
                Tab::Budget => views::budget::page(
                    &c,
                    self.room.as_ref(),
                    self.tools
                        .as_ref()
                        .filter(|(project, _)| *project == ui.id)
                        .map(|(_, usage)| usage),
                ),
                Tab::Log => views::log::page(&ui.log, width),
                Tab::Preview => views::preview::page(&c),
                Tab::Settings => views::settings::page(&c, &self.integrations),
            }
        }))
    }

    pub fn selected(&self) -> Option<crate::page::Target> {
        if let Some(field) = self.daemon_selected() {
            return Some(crate::page::Target::DaemonSetting(field));
        }
        let ui = self.project_ui()?;
        let page = self.page(self.body.0 as usize)?;
        let targets = page.targets();
        let i = ui.sel.get(&ui.tab).copied().unwrap_or(0);
        targets
            .get(i.min(targets.len().saturating_sub(1)))
            .map(|(_, t)| (*t).clone())
    }
}
