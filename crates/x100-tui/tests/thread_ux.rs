mod common;

use common::*;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use x100_core::action::{AskMeAbout, Decision, Request};
use x100_core::fold::ProjectState;
use x100_core::id::{ActionId, ProjectId};
use x100_core::message::Route;
use x100_core::project::SettingChange;
use x100_core::tool::{TaskOp, ToolCall};
use x100_proto::ChangeProjectSetting;
use x100_tui::app::Tab;
use x100_tui::page::Target;
use x100_tui::remember::Remember;

const SCRIPT: &str = include_str!("../../x100-orch/tests/scripts/fernleaf.toml");

const FIRST_WORDS: &str = "  { text = \"Fernleaf it is: a waitlist page for a plant shop.\" },";

const A_JOB_FIRST: &str = r#"  { call = { schedule = { when = { once = { at = 1900000000000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Look at the waitlist page again." } } } } },"#;

const HEARS_A_DECISION: &str = r#"[[turn]]
when = { input_contains = "Your held action was" }
repeat = true
steps = [{ text = "Heard." }]

"#;

const AFTER_THE_RAISE: &str = r#"  { call = { task = { update = { task = "{{launch.task}}""#;

fn stops_after_two_calls() -> String {
    assert!(SCRIPT.contains(FIRST_WORDS));
    let script = SCRIPT.replacen(FIRST_WORDS, A_JOB_FIRST, 1);
    let from = script
        .find(AFTER_THE_RAISE)
        .expect("the first turn goes on");
    let to = from + script[from..].find("\n]").expect("the first turn ends");
    let first = script.find("[[turn]]").expect("the script has turns");
    format!(
        "{}{HEARS_A_DECISION}{}{}",
        &script[..first],
        &script[first..from],
        &script[to + 1..]
    )
}

struct Held {
    run: Run,
    project: ProjectId,
    screen: Screen,
    job: ActionId,
    raise: ActionId,
}

fn held_call(s: &ProjectState, f: impl Fn(&ToolCall) -> bool) -> Option<ActionId> {
    s.held_actions()
        .find(|a| matches!(&a.action.request, Request::Tool { call, .. } if f(call)))
        .map(|a| a.action.id)
}

fn held() -> Held {
    let run = Run::scripted(&stops_after_two_calls(), &[]);
    let project = run.fernleaf_project();
    run.rt
        .block_on(run.client.request(ChangeProjectSetting {
            project,
            change: SettingChange::AskMeAbout(AskMeAbout::EveryDecision),
        }))
        .expect("the level is set");
    let mut screen = run.tui(Remember::none());
    screen.tui.app.open_project(project);
    screen.tui.app.set_tab(Tab::Chat);
    run.rt
        .block_on(run.client.send_chat(project, BRIEF, vec![], None))
        .expect("the first message is sent");
    let (job, raise) = run
        .rt
        .block_on(run.client.wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            let job = held_call(p, |c| matches!(c, ToolCall::Schedule { .. }))?;
            let raise = held_call(p, |c| matches!(c, ToolCall::Task(TaskOp::Raise { .. })))?;
            Some((job, raise))
        }))
        .expect("two calls are held");
    Held {
        run,
        project,
        screen,
        job,
        raise,
    }
}

#[test]
fn holds_stay_outside_the_closed_group_through_approval_and_denial() {
    let mut h = held();
    let text = h
        .screen
        .wait_for("both holds are in the lead's thread", |s| {
            s.matches("held for you").count() == 2
        });
    capture("thread-held", &text);
    assert!(
        text.lines()
            .filter(|l| l.contains("held for you"))
            .all(|l| l.trim_start().starts_with("◆ x100 · tool ")),
        "{text}"
    );
    assert!(!text.contains("Turn 1 started"), "{text}");
    for (id, decision) in [(h.job, Decision::Approved), (h.raise, Decision::Denied)] {
        h.run
            .rt
            .block_on(h.run.client.decide_action(h.project, id, decision))
            .expect("decided");
    }
    let text = h.screen.wait_open("the decisions show", |s| {
        s.contains("◆ x100 · tool task · denied")
            && s.contains("◆ x100 · tool schedule · ")
            && !s.contains("held for you")
    });
    capture("thread-decided", &text);
}

#[test]
fn a_message_in_the_lead_chat_shows_its_time_and_copies_with_ctrl_y() {
    let mut h = held();
    h.screen
        .wait_for("the brief is shown", |s| s.contains("Launch Fernleaf"));
    let p = h.run.client.project(h.project).unwrap();
    let brief = p
        .messages()
        .find(|m| m.message.route == Route::BuilderToLead)
        .expect("the brief");
    let when = x100_client::words::when(
        brief.at,
        x100_core::time::Timestamp::from_millis(
            u64::try_from(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_millis(),
            )
            .unwrap(),
        ),
        &x100_client::words::local_zone(),
    );
    let text = h.screen.text();
    let header = text
        .lines()
        .position(|l| l.trim() == when)
        .unwrap_or_else(|| panic!("no header line says {when:?}:\n{text}"));
    assert!(
        text.lines()
            .nth(header + 1)
            .is_some_and(|l| l == "      Launch Fernleaf"),
        "{text}"
    );
    assert!(!text.contains("You "), "{text}");

    let target = Target::Message(brief.message.body.clone());
    assert!(h.screen.select(&target), "the brief can be selected");
    h.screen
        .tui
        .app
        .key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL));
    assert_eq!(
        h.screen.tui.app.copies,
        std::slice::from_ref(&brief.message.body)
    );
    let text = h.screen.text();
    assert!(text.contains("Copied the message"), "{text}");
    capture("thread-copied", &text);
    assert_eq!(
        x100_tui::clipboard::osc52(&h.screen.tui.app.copies[0]),
        format!(
            "\x1b]52;c;{}\x07",
            "TGF1bmNoIEZlcm5sZWFmCkEgbGFuZGluZyBwYWdlIGZvciBGZXJubGVhZiwgYSBwbGFudCBzaG9wLCB3aXRoIGEgd2FpdGxpc3Qu"
        )
    );
}
