pub mod agent;
pub mod budget;
pub mod chat;
pub mod integrations;
pub mod log;
pub mod preview;
pub mod review;
pub mod settings;
pub mod specs;
pub mod tasks;
pub mod team;
pub mod thread;

use x100_core::fold::{DaemonState, ProjectState};

pub struct Ctx<'a> {
    pub p: &'a ProjectState,
    pub d: &'a DaemonState,
    pub width: usize,
    pub colours: crate::look::Colours,
}

pub fn role(p: &ProjectState, id: x100_core::id::AgentId) -> String {
    p.agent(id)
        .map_or_else(|| "An agent".into(), |a| a.role.clone())
}

#[cfg(test)]
mod lead_tests {
    use super::*;
    use x100_core::event::ProjectEvent;
    use x100_core::testing::fernleaf;

    #[test]
    fn no_page_says_the_retired_title_or_lead_lead_when_a_team_lead_is_named_lead() {
        let mut f = fernleaf();
        for e in &mut f.log {
            if let ProjectEvent::AgentAdded(a) = &mut e.event
                && a.role == "Marketing"
            {
                a.role = "Lead".into();
            }
        }
        let p = ProjectState::fold(&f.log).expect("the scenario folds");
        let d = DaemonState::default();
        let c = Ctx {
            p: &p,
            d: &d,
            width: 100,
            colours: crate::look::Colours::Basic,
        };
        let integrations = crate::integrations::Integrations::default();
        let folding = x100_client::roadmap::Folding::default();
        let pages = [
            ("chat", chat::page(&c, None)),
            ("team", team::page(&c)),
            ("specs", specs::page(&c, &crate::app::SpecsUi::default())),
            ("tasks", tasks::page(&c, &folding)),
            ("budget", budget::page(&c, None)),
            ("settings", settings::page(&c, &integrations)),
        ];
        for (name, page) in pages {
            let text = page.plain();
            assert!(
                !text
                    .to_lowercase()
                    .contains(x100_core::testing::RETIRED_TITLE),
                "{name}:\n{text}"
            );
            assert!(!text.contains("Lead Lead"), "{name}:\n{text}");
        }
    }
}
