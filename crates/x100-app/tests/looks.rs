mod common;

use std::collections::BTreeSet;

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle};
use x100_app::log::LogView;
use x100_app::shell::Shell;
use x100_app::tabs::{MainPanel, Tab};
use x100_app::team::{LookTab, TeamView};
use x100_client::{Client, Options};
use x100_core::appearance::{Appearance, Hue, Outline};
use x100_core::fold::ProjectState;
use x100_core::id::ProjectId;
use x100_proto::GetProject;

#[test]
fn the_source_picker_filters_and_explains_setup_before_opening_a_project() {
    let mut run = Run::start();
    let client = run.client();
    let (_window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "sources appear", |vcx| {
        bounds(vcx, "project-picker").is_some()
    });
    for source in [
        "project-source-New project",
        "project-source-Local folder",
        "project-source-Repository",
    ] {
        assert!(bounds(&mut vcx, source).is_some());
    }
    vcx.simulate_input("repos");
    pump(&mut vcx);
    assert!(bounds(&mut vcx, "project-source-New project").is_none());
    vcx.simulate_keystrokes("enter");
    pump(&mut vcx);
    assert!(bounds(&mut vcx, "project-source-GitHub").is_some());
    click(&mut vcx, "project-source-GitLab");
    assert!(bounds(&mut vcx, "project-picker-error").is_some());
    vcx.simulate_keystrokes("backspace");
    pump(&mut vcx);
    assert!(bounds(&mut vcx, "project-source-Local folder").is_some());
    vcx.simulate_keystrokes("escape");
    pump(&mut vcx);
    assert!(bounds(&mut vcx, "project-picker").is_none());
    click(&mut vcx, "new-project");
    new_from_picker(&mut vcx, "Arrival");
    assert!(client.with_state(|s| {
        s.projects
            .values()
            .any(|p| p.project().map(|p| p.name()) == Some("Arrival") && p.leases().count() == 0)
    }));
}

struct Open {
    run: Run,
    client: Client,
    project: ProjectId,
    window: WindowHandle<Shell>,
    vcx: VisualTestContext,
}

fn fernleaf() -> Open {
    let mut run = Run::start();
    let client = run.client();
    let project = run.fernleaf_project(&client);
    run.rt
        .block_on(client.send_chat(
            project,
            "Launch Fernleaf\nA landing page for Fernleaf, a plant shop, with a waitlist.",
            vec![],
            None,
        ))
        .expect("the first message is sent");
    run.settle(&client, project);
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Team").is_some()
    });
    Open {
        run,
        client,
        project,
        window,
        vcx,
    }
}

impl Open {
    fn state(&self) -> ProjectState {
        self.client.project(self.project).expect("the project")
    }

    fn main(&self) -> Entity<MainPanel> {
        let (window, project) = (self.window, self.project);
        self.vcx.read(|cx| {
            window
                .read(cx)
                .unwrap()
                .project(project)
                .unwrap()
                .main
                .clone()
        })
    }

    fn team(&self) -> Entity<TeamView> {
        let main = self.main();
        self.vcx.read(|cx| main.read(cx).team().clone())
    }

    fn has(&mut self, selector: String) -> bool {
        bounds(&mut self.vcx, Box::leak(selector.into_boxed_str())).is_some()
    }

    fn lead_look(&self) -> Appearance {
        let s = self.state();
        s.agent(s.project().unwrap().lead).unwrap().appearance
    }

    fn until_lead_is(&mut self, look: Appearance) {
        let (client, project) = (self.client.clone(), self.project);
        pump_until(
            &mut self.vcx,
            "the project lead's new look is in the state",
            move |_| {
                let s = client.project(project).unwrap();
                s.agent(s.project().unwrap().lead).unwrap().appearance == look
            },
        );
    }
}

#[test]
fn the_lead_is_drawn_like_its_team_leads_and_its_look_changes_from_its_page() {
    let mut o = fernleaf();
    let s = o.state();
    let lead = s.project().unwrap().lead;

    assert_eq!(o.lead_look(), Appearance::default());
    let team_leads: Vec<Appearance> = s
        .children(lead)
        .into_iter()
        .map(|a| s.agent(a).unwrap().appearance)
        .collect();
    assert_eq!(team_leads.len(), 3);
    assert!(
        team_leads
            .iter()
            .all(|l| l.hue.is_none() && l.outline != Outline::Circle)
    );
    let outlines: BTreeSet<_> = team_leads.iter().map(|l| l.outline).collect();
    assert_eq!(outlines.len(), 3, "{team_leads:?}");
    for (_, look) in s.agents().map(|a| (a.id, a.appearance)) {
        assert!(Outline::ALL.contains(&look.outline));
    }

    pump_until(&mut o.vcx, "the project lead's head is drawn", |vcx| {
        bounds(vcx, "head").is_some()
    });
    assert!(o.has(x100_app::face::selector(o.lead_look())));
    if o.has("idle-agents".into()) {
        click(&mut o.vcx, "idle-agents");
    }
    for look in &team_leads {
        assert!(o.has(x100_app::face::selector(*look)), "{look:?}");
    }

    click(&mut o.vcx, "head");
    let team = o.team();
    assert_eq!(o.vcx.read(|cx| team.read(cx).focus()), None);
    assert!(!o.vcx.read(|cx| team.read(cx).drilled()));
    assert!(o.has("look-popover".into()));
    let picker = o.vcx.read(|cx| team.read(cx).picker()).expect("open");
    assert_eq!(o.vcx.read(|cx| picker.read(cx).tab()), LookTab::Outline);
    assert!(o.has("look-outline-hexagon".into()));
    click(&mut o.vcx, "look-outline-hexagon");
    o.until_lead_is(Appearance {
        outline: Outline::Hexagon,
        hue: None,
    });
    click(&mut o.vcx, "look-tab-color");
    assert_eq!(o.vcx.read(|cx| picker.read(cx).tab()), LookTab::Color);
    let teal_hexagon = Appearance {
        outline: Outline::Hexagon,
        hue: Some(Hue::Teal),
    };
    click(&mut o.vcx, "look-color-teal");
    o.until_lead_is(teal_hexagon);
    pump_until(&mut o.vcx, "the face follows", |vcx| {
        bounds(vcx, "face-hexagon-teal").is_some()
    });
    o.vcx.simulate_keystrokes("escape");
    pump(&mut o.vcx);
    assert!(o.vcx.read(|cx| team.read(cx).picker().is_none()));
    assert!(!o.has("look-popover".into()));

    let tab = Box::leak(format!("tab-{}", Tab::Log.name()).into_boxed_str());
    click(&mut o.vcx, tab);
    let main = o.main();
    let log: Entity<LogView> = o
        .vcx
        .read(|cx| main.read(cx).tab_view::<LogView>(Tab::Log))
        .expect("the Log");
    pump_until(&mut o.vcx, "the Log has the change", |vcx| {
        vcx.read(|cx| {
            log.read(cx)
                .lines()
                .iter()
                .any(|l| l.text == "Made Lead a teal hexagon")
        })
    });
    pump_until(
        &mut o.vcx,
        "a row by the project lead shows its face",
        |vcx| bounds(vcx, "face-hexagon-teal").is_some(),
    );

    let last = o.state().seq();
    let at = o
        .run
        .rt
        .block_on(o.client.read_events_before(o.project, None, 1))
        .expect("the newest event")[0]
        .at;
    assert!(last.is_some());
    o.run.daemon.restart(at);
    let mut options = Options::new(o.run.daemon.socket(), "test-after");
    options.startup_timeout = WAIT;
    let after = o
        .run
        .rt
        .block_on(Client::connect(options))
        .expect("the daemon is back");
    let state = o
        .run
        .rt
        .block_on(after.request(GetProject { project: o.project }))
        .expect("the project");
    assert_eq!(
        state
            .agent(state.project().unwrap().lead)
            .unwrap()
            .appearance,
        teal_hexagon
    );
}

#[test]
fn the_primary_actions_are_glass_buttons() {
    let mut o = fernleaf();
    assert!(
        !o.has("primary-send".into()),
        "Send stays hidden until the composer has content"
    );
    let tab = Box::leak(format!("tab-{}", Tab::Settings.name()).into_boxed_str());
    click(&mut o.vcx, tab);
    pump_until(&mut o.vcx, "Settings is drawn", |vcx| {
        bounds(vcx, "decision-add-open").is_some()
    });
    assert!(
        !o.has("primary-decision-add-open".into()),
        "Settings buttons do not use the special glass button style"
    );
    let (window, project) = (o.window, o.project);
    let composer = o.vcx.read(|cx| {
        let chat = window
            .read(cx)
            .unwrap()
            .project(project)
            .unwrap()
            .chat
            .clone();
        chat.read(cx).composer().clone()
    });
    o.vcx
        .update(|window, cx| composer.update(cx, |c, cx| c.focus(window, cx)));
    o.vcx.simulate_input("Forest greens.");
    pump(&mut o.vcx);
    assert!(o.has("primary-send".into()), "Send in the composer");
    let before = o.state().messages().count();
    click(&mut o.vcx, "send");
    let (client, project) = (o.client.clone(), o.project);
    pump_until(&mut o.vcx, "the message reaches the daemon", move |_| {
        client.project(project).unwrap().messages().count() > before
    });
}
