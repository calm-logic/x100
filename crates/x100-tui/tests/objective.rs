//! The objective in the terminal interface, against a real daemon on the fake harness: set from
//! Settings, a refusal shown where the builder acted, three rounds climbing in the Budget tab's
//! section with the curve and the table, and the section gone once the objective is cleared.

mod common;

use common::*;
use ratatui::crossterm::event::KeyCode;
use x100_core::action::AskMeAbout;
use x100_core::harness::HarnessKind;
use x100_core::id::ProjectId;
use x100_core::money::Money;
use x100_core::objective::{RoundNo, RoundState};
use x100_core::project::Settings;
use x100_proto::CreateProject;
use x100_tui::app::Tab;
use x100_tui::page::{Setting, Target};
use x100_tui::remember::Remember;

const CLIMB: &str = include_str!("../../x100-app/screenshots/climb.toml");

/// A project on the climb's harness, set up by its chief.
fn climb(run: &Run) -> ProjectId {
    run.long_waits();
    let client = &run.client;
    let project = run.rt.block_on(async {
        let harness = client.with_state(|s| {
            s.daemon
                .harnesses()
                .find(|h| {
                    h.kind
                        == HarnessKind::Custom {
                            name: "fake-climb".into(),
                        }
                })
                .map(|h| h.id)
                .expect("the climb's harness")
        });
        let settings = Settings {
            ask_me_about: AskMeAbout::HighRiskOnly,
            budget: Money::from_dollars(50),

            review: Default::default(),
            sandbox: Default::default(),

            remote_repo: false,
            after_merge: None,
            reflection: Default::default(),
            allowed: [harness].into(),
        };
        let project = client
            .request(CreateProject {
                source: x100_proto::ProjectSource::New {
                    name: "Project".into(),
                },
                settings: Some(settings),
            })
            .await
            .expect("the project is created")
            .project;
        client
            .send_chat(
                project,
                "Climb\nRaise the number in score.txt.",
                vec![],
                None,
            )
            .await
            .expect("the first message is sent");
        client
            .wait_for(WAIT, |s| {
                s.projects
                    .get(&project)?
                    .project()?
                    .code_dir
                    .is_some()
                    .then_some(())
            })
            .await
            .expect("the chief sets the project up");
        project
    });
    run.settle(project);
    project
}

fn shows(screen: &str, what: &str) {
    assert!(screen.contains(what), "{what:?} is not on\n{screen}");
}

/// Answers the prompt on screen: what it holds is cleared first when `text` replaces it.
fn answer(screen: &mut Screen, text: Option<&str>) {
    if let Some(text) = text {
        screen.ctrl('u');
        screen.type_text(text);
    }
    screen.press(KeyCode::Enter);
}

#[test]
fn the_objective_is_set_in_settings_and_its_rounds_climb_in_the_budget_tab() {
    let run = Run::scripted(CLIMB, &[]);
    let project = climb(&run);
    let mut screen = run.tui(Remember::none());
    screen.tui.app.open_project(project);

    screen.tui.app.set_tab(Tab::Budget);
    let text = screen.text();
    shows(&text, "LEADS");
    assert!(
        !text.contains("OBJECTIVE"),
        "no objective, no section:\n{text}"
    );

    screen.tui.app.set_tab(Tab::Settings);
    let text = screen.text();
    shows(&text, "None. Enter sets one.");
    shows(&text, "X100_HIDDEN");
    assert!(screen.select(&Target::Setting(Setting::Objective)));

    // A round's budget above the project's is the daemon's to refuse, and its words show.
    screen.press(KeyCode::Enter);
    let command = "echo summary: three tests ran; cat score.txt";
    for text in [Some(command), None, None, None, Some("500"), None, None] {
        answer(&mut screen, text);
    }
    screen.wait_for("the refusal shows", |s| {
        s.contains("more than the project's whole budget")
    });
    assert!(run.client.project(project).unwrap().objective().is_none());

    // Again, within the project's budget, and with the network, which starts off. Nothing is in
    // force, so each field starts empty again.
    screen.press(KeyCode::Enter);
    for text in [
        Some(command),
        None,
        Some("higher"),
        Some("1m"),
        Some("5"),
        None,
    ] {
        answer(&mut screen, text);
    }
    let prompt = screen
        .tui
        .app
        .project_ui()
        .unwrap()
        .prompt
        .as_ref()
        .unwrap();
    assert!(prompt.title.contains("network"), "{}", prompt.title);
    assert_eq!(prompt.input.text(), "no", "the network starts off");
    shows(
        &screen.text(),
        "this machine's network, which it needs to install",
    );
    answer(&mut screen, Some("yes"));
    screen.wait_for("the command is listed", |s| s.contains(command));
    // Each round is a turn, a sandbox for its eval and the chief's report: about 40 s of this
    // machine's time each, so three of them outlast the usual wait.
    run.rt
        .block_on(run.client.wait_for(WAIT * 5, |s| {
            let p = s.projects.get(&project)?;
            (p.round(RoundNo(4)).is_some() && quiet(p)).then_some(())
        }))
        .expect("three rounds are scored and the chief stops in the fourth");

    let p = run.client.project(project).unwrap();
    let o = &p.objective().unwrap().objective;
    assert_eq!(
        (o.round_budget, o.eval_limit, o.network),
        (
            Money::from_dollars(5),
            std::time::Duration::from_secs(60),
            true
        )
    );
    let text = screen.text();
    shows(&text, &p.objective().unwrap().hidden.display().to_string());
    shows(
        &text,
        "Higher is better; the eval may take 1m; a round may spend $5.00; the eval's sandbox has \
         the machine's network",
    );

    screen.tui.app.set_tab(Tab::Budget);
    let text = screen.text();
    shows(&text, "OBJECTIVE");
    let third = p.round(RoundNo(3)).unwrap().scored().unwrap().spent;
    shows(
        &text,
        &format!(
            "Best 30, after {} spent, in round 3",
            x100_client::words::money(third)
        ),
    );
    shows(&text, "higher is better");
    shows(&text, "Round 4: ");
    for n in 1..=3u32 {
        let r = p.round(RoundNo(n)).unwrap();
        let s = r.scored().unwrap();
        let row = text
            .lines()
            .find(|l| l.trim_start().starts_with(&format!("{n} ")) && l.contains("reported"))
            .unwrap_or_else(|| panic!("no row for round {n} on\n{text}"));
        let score = (n * 10).to_string();
        for want in [
            score.as_str(),
            &x100_client::words::money(r.spent),
            &x100_client::words::money(s.spent),
        ] {
            assert!(row.contains(want), "{want:?} not in {row:?}");
        }
    }
    assert!(
        text.lines()
            .any(|l| l.trim_start().starts_with("4 ") && l.contains("Open")),
        "{text}"
    );
    assert_eq!(text.matches("three tests ran").count(), 3, "{text}");
    // The curve: Braille dots between the axis labels, the best at the top.
    assert!(
        text.lines()
            .any(|l| l.trim_start().starts_with("30 │") && l.chars().any(braille)),
        "{text}"
    );
    assert!(text.lines().any(|l| l.trim_start().starts_with("10 │")));

    // Cleared from Settings: the open round is dropped and the section goes.
    screen.tui.app.set_tab(Tab::Settings);
    assert!(screen.select(&Target::Setting(Setting::ClearObjective)));
    screen.press(KeyCode::Enter);
    answer(&mut screen, Some("y"));
    screen.wait_for("the objective is cleared", |s| {
        s.contains("None. Enter sets one.")
    });
    assert_eq!(
        run.client
            .project(project)
            .unwrap()
            .round(RoundNo(4))
            .unwrap()
            .state,
        RoundState::Dropped
    );
    screen.tui.app.set_tab(Tab::Budget);
    let text = screen.text();
    assert!(!text.contains("OBJECTIVE"), "{text}");
}

fn braille(c: char) -> bool {
    ('\u{2801}'..='\u{28ff}').contains(&c)
}
