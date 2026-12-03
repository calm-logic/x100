//! The page the open tab shows, built from the state the client holds.

use ratatui::text::Line;

use crate::app::{AgentMode, App, ProjectUi, Tab};
use crate::page::{DIM, Page};
use crate::views::{self, Ctx};

/// Whether a tab shows its newest lines at the bottom and is read upwards.
pub fn follows_end(ui: &ProjectUi) -> bool {
    match ui.tab {
        Tab::Chat => true,
        // A thread is read from its newest entry, as the chat is.
        Tab::Tasks if ui.review.is_some() => false,
        Tab::Tasks | Tab::Specs => ui.open_thread().is_some(),
        Tab::Team => matches!(&ui.agent, Some(a) if a.mode == AgentMode::Thread),
        _ => false,
    }
}

impl App {
    /// The lines above the page: the trail of an open agent.
    pub fn header(&self, width: usize) -> Vec<Line<'static>> {
        let Some(ui) = self.project_ui() else {
            return Vec::new();
        };
        let (Tab::Team, Some(agent)) = (ui.tab, &ui.agent) else {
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
                colours: self.colours,
            };
            let mut lines = if agent.mode == AgentMode::Children {
                Vec::new()
            } else {
                views::team::header(&c, agent.id)
            };
            let modes = [
                (AgentMode::Children, "c agents"),
                (AgentMode::Thread, "h thread"),
                (AgentMode::Waits, "w waits and jobs"),
                (AgentMode::Memories, "m memory"),
                (AgentMode::Skills, "k skills"),
                (AgentMode::Events, "g events"),
            ];
            let bar = modes
                .iter()
                .map(|(m, name)| {
                    if *m == agent.mode {
                        format!("[{name}]")
                    } else {
                        format!(" {name} ")
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
            lines.push(Line::styled(bar, DIM));
            if agent.mode == AgentMode::Thread {
                lines.push(Line::styled("i message agent", DIM));
                if let Some(task) = c.p.row(agent.id).and_then(|row| row.task) {
                    lines.push(Line::styled(
                        format!("t open task · T message task · {}", task.task.title),
                        DIM,
                    ));
                }
                lines.extend(views::thread::header(&c, &agent.thread));
            }
            lines
        })
    }

    /// The open tab's page; `None` when no project is open.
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
                colours: self.colours,
            };
            match ui.tab {
                Tab::Chat => views::chat::page(&c, ui.chief_thread.as_ref()),
                Tab::Held => views::held::page(&c),
                Tab::Team => match &ui.agent {
                    None if ui.drivers => views::team::drivers(&c),
                    None => views::team::page(&c),
                    Some(a) => match a.mode {
                        AgentMode::Children => views::team::children(&c, a.id, a.idle_expanded),
                        AgentMode::Thread => views::thread::page(&c, &a.thread),
                        AgentMode::Waits => views::team::waits(&c, a.id),
                        AgentMode::Memories => views::agent::memories(&c, &a.memories),
                        AgentMode::Skills => views::agent::skills(&c, a.id, &a.skills),
                        AgentMode::Events => views::agent::events(&c, a.id),
                    },
                },
                Tab::Tasks if ui.review.is_some() => {
                    views::review::page(&c, ui.review.as_ref().expect("open"))
                }
                Tab::Tasks | Tab::Specs if ui.open_thread().is_some() => {
                    views::tasks::thread(&c, ui.open_thread().expect("open"), &ui.task_runs)
                }
                Tab::Specs => views::specs::page(&c, ui.spec),
                Tab::Tasks => {
                    views::tasks::page(&c, &self.roadmaps.get(&ui.id).cloned().unwrap_or_default())
                }
                Tab::Budget => views::budget::page(&c, self.room.as_ref()),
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
