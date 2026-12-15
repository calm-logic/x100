mod common;

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle};
use x100_app::agents::ThreadPane;
use x100_app::shell::Shell;
use x100_client::Client;
use x100_core::id::ProjectId;
use x100_core::message::Route;
use x100_proto::{CreateProject, ProjectSource};

const SCRIPT: &str = include_str!("../../x100-client/tests/data/lead_words.toml");
const BETWEEN: &str = "Looking at the pages first.";
const LAST: &str = "The footer is gone from every page.";

fn chat(
    run: &mut Run,
    client: &Client,
    project: ProjectId,
) -> (WindowHandle<Shell>, VisualTestContext, Entity<ThreadPane>) {
    run.rt
        .block_on(client.wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ())))
        .expect("the client holds the project");
    let (window, mut vcx) = run.open(client.clone());
    let session = vcx.read(|cx| window.read(cx).unwrap().session().clone());
    session.update(&mut vcx, |s, cx| s.select(project, cx));
    let mut pane = None;
    pump_until(&mut vcx, "the lead chat is open", |vcx| {
        pane = vcx.read(|cx| {
            let shell = window.read(cx).unwrap();
            shell.project(project)?.chat.read(cx).thread()
        });
        pane.is_some()
    });
    (window, vcx, pane.expect("the lead chat"))
}

fn drawn_once(vcx: &mut VisualTestContext, pane: &Entity<ThreadPane>, what: &str) {
    pump_until(vcx, what, |vcx| {
        open_folds(vcx, pane);
        let shown = vcx.read(|cx| pane.read(cx).items_shown(cx));
        let times = |words: &str| shown.iter().filter(|i| i.text.contains(words)).count();
        assert!(times(LAST) <= 1 && times(BETWEEN) <= 1, "{shown:#?}");
        times(LAST) == 1 && times(BETWEEN) == 1
    });
}

#[test]
fn what_the_lead_writes_is_drawn_once_as_it_comes_and_after_a_restart() {
    let mut run = Run::scripted(SCRIPT);
    let client = run.client();
    run.long_waits(&client);
    let project = run
        .rt
        .block_on(client.request(CreateProject {
            source: ProjectSource::New {
                name: "Words".into(),
            },
            settings: None,
        }))
        .expect("a project")
        .project;
    run.rt
        .block_on(client.send_chat(project, "Is the footer gone?", vec![], None))
        .expect("the message is sent");
    let (_window, mut vcx, pane) = chat(&mut run, &client, project);
    drawn_once(&mut vcx, &pane, "the words are drawn");
    run.settle(&client, project);
    let said: Vec<String> = client
        .project(project)
        .expect("the project")
        .messages()
        .filter(|m| m.message.route == Route::LeadToBuilder)
        .map(|m| m.message.body.clone())
        .collect();
    assert_eq!(said, [LAST]);
    drawn_once(&mut vcx, &pane, "the recorded message is drawn once");

    run.daemon.restart(START);
    let client = run.client();
    let (_window, mut vcx, pane) = chat(&mut run, &client, project);
    drawn_once(&mut vcx, &pane, "the words are drawn once after a restart");
}
