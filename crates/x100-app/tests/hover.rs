mod common;

use std::time::Duration;

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle};
use x100_app::agents::{ItemShown, ThreadPane};
use x100_app::shell::Shell;
use x100_client::Client;
use x100_core::id::ProjectId;

const BRIEF: &str = "Launch Fernleaf\nA landing page for Fernleaf, a plant shop, with a waitlist.";

fn chat(
    run: &mut Run,
    client: &Client,
    project: ProjectId,
) -> (WindowHandle<Shell>, VisualTestContext, Entity<ThreadPane>) {
    let (window, mut vcx) = run.open(client.clone());
    let pane = found(&mut vcx, "the lead's chat is drawn", |vcx| {
        vcx.read(|cx| {
            window
                .read(cx)
                .unwrap()
                .project(project)?
                .chat
                .read(cx)
                .thread()
        })
    });
    (window, vcx, pane)
}

fn found<T>(
    vcx: &mut VisualTestContext,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext) -> Option<T>,
) -> T {
    let mut got = None;
    pump_until(vcx, what, |vcx| {
        got = f(vcx);
        got.is_some()
    });
    got.expect("found")
}

fn items(vcx: &VisualTestContext, pane: &Entity<ThreadPane>) -> Vec<ItemShown> {
    vcx.read(|cx| pane.read(cx).items_shown(cx))
}

#[test]
fn hovering_a_message_shows_its_time_and_a_copy_icon_without_moving_anything() {
    let mut run = Run::start();
    let client = run.client();
    let project = run.fernleaf_project(&client);
    run.rt
        .block_on(client.send_chat(project, BRIEF, vec![], None))
        .expect("the first message is sent");
    let (_window, mut vcx, pane) = chat(&mut run, &client, project);
    run.settle(&client, project);
    pump(&mut vcx);
    let shown = items(&vcx, &pane);
    let (at, source) = shown
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, i)| i.kind == "message")
        .find(|(at, _)| bounds(&mut vcx, leak(format!("hover-row-{at}"))).is_some())
        .map(|(at, i)| (at, i.text.clone()))
        .unwrap_or_else(|| panic!("no message in view has a hover row: {shown:#?}"));
    let (row, time, copy) = (
        leak(format!("hover-row-{at}")),
        leak(format!("hover-time-{at}")),
        leak(format!("hover-copy-{at}")),
    );
    let before = (
        bounds(&mut vcx, row).unwrap(),
        bounds(&mut vcx, "composer-input").expect("the composer"),
    );
    assert!(bounds(&mut vcx, time).is_some_and(|b| b.size.width > gpui::px(0.)));

    vcx.simulate_mouse_move(before.0.center(), None, gpui::Modifiers::none());
    pump(&mut vcx);
    let after = (
        bounds(&mut vcx, row).unwrap(),
        bounds(&mut vcx, "composer-input").unwrap(),
    );
    assert_eq!(before, after, "hovering moves nothing");

    let button = bounds(&mut vcx, copy).expect("the copy button");
    assert_eq!(button.size.width, button.size.height, "{button:?}");
    icon_with_tip(&mut vcx, copy, "Copy");
    click(&mut vcx, copy);
    assert_eq!(
        vcx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
        Some(source.as_str())
    );
    let id = at.to_string();
    assert!(vcx.read(|cx| pane.read(cx).copied().read(cx).shows(&id)));
    assert_eq!(
        bounds(&mut vcx, row),
        Some(after.0),
        "Copied takes the same row"
    );
    assert_eq!(
        bounds(&mut vcx, copy),
        Some(button),
        "the check takes the copy icon's place"
    );
    vcx.executor().advance_clock(Duration::from_secs(2));
    pump(&mut vcx);
    assert!(!vcx.read(|cx| pane.read(cx).copied().read(cx).shows(&id)));
}
