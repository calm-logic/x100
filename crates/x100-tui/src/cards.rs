use ratatui::crossterm::event::{KeyCode, KeyEvent};
use x100_client::waiting::{self, Go};
use x100_core::fold::{Act, Waiting};
use x100_core::id::AgentId;
use x100_core::thread::ThreadKey;

use crate::app::{App, Tab};
use crate::page::Target;

const LETTERS: [(Act, char); 9] = [
    (Act::Approve, 'a'),
    (Act::Deny, 'd'),
    (Act::Cancel, 'x'),
    (Act::SendBack, 'b'),
    (Act::LookAgain, 'l'),
    (Act::CheckAgain, 'g'),
    (Act::StartAgain, 's'),
    (Act::Resume, 'r'),
    (Act::RunAfterMerge, 'm'),
];

fn letter(act: Act) -> Option<char> {
    LETTERS.iter().find(|(a, _)| *a == act).map(|(_, c)| *c)
}

fn goes(w: &Waiting) -> Option<(Act, Go)> {
    w.acts()
        .iter()
        .find_map(|a| waiting::go(w, *a).map(|go| (*a, go)))
}

pub(crate) fn keys(w: &Waiting) -> Vec<(String, Act)> {
    let enter = goes(w).map(|(a, _)| a);
    w.acts()
        .iter()
        .filter_map(|a| match letter(*a) {
            _ if Some(*a) == enter => Some(("Enter".to_owned(), *a)),
            Some(c) => Some((format!("Alt+{c}"), *a)),
            None => None,
        })
        .collect()
}

pub(crate) fn hints(w: &Waiting) -> String {
    keys(w)
        .iter()
        .map(|(key, act)| format!("{key} {}", waiting::act(*act).to_lowercase()))
        .collect::<Vec<_>>()
        .join(" · ")
}

impl App {
    pub(crate) fn selected_card(&self) -> Option<Waiting> {
        match self.selected() {
            Some(Target::Card(w)) => Some(*w),
            _ => None,
        }
    }

    pub(crate) fn card_key(&mut self, key: KeyEvent) {
        let KeyCode::Char(c) = key.code else { return };
        let Some(w) = self.selected_card() else {
            return;
        };
        let c = c.to_ascii_lowercase();
        let Some(&(act, _)) = LETTERS
            .iter()
            .find(|(a, l)| *l == c && w.acts().contains(a))
        else {
            return;
        };
        let Some(project) = self.project_ui().map(|ui| ui.id) else {
            return;
        };
        let client = self.client.clone();
        self.spawn(async move { waiting::press(&client, project, &w, act).await });
    }

    pub(crate) fn go_card(&mut self, w: &Waiting) {
        match goes(w).map(|(_, go)| go) {
            Some(Go::Review(task)) => self.open_review(task),
            Some(Go::Chat) => self.info("Write to the project lead below"),
            Some(Go::Budget) => self.set_tab(Tab::Budget),
            Some(Go::Agent(agent)) => self.open_agent(agent),
            None => {}
        }
    }

    fn open_agent(&mut self, agent: Option<AgentId>) {
        let latest = agent.and_then(|agent| {
            let p = self.client.project(self.project_ui()?.id)?;
            let run = p.latest_run(agent)?.run.id;
            Some(ThreadKey::run(agent, run))
        });
        match latest {
            Some(key) => self.open_run(key),
            None => self.set_tab(Tab::Agents),
        }
    }
}
