//! Live chief activity streaming in the chat window: thoughts and tool calls from the CEO's
//! transcript stream directly into the chat view, and clicking the activity block expands its
//! details.

mod common;

use common::*;
use x100_app::chat::ActivityStep;

const ACTIVITY_SCRIPT: &str = r#"
[harness]
name = "fake-activity"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "Review the setup" }
steps = [
  { text = "Examining the codebase to inspect the layout and configuration." },
  { call = { message = { to = "builder", body = "All checked.", attachments = [] } } },
]

[[turn]]
repeat = true
steps = [{ text = "done" }]
"#;

#[test]
fn chief_thoughts_and_tool_calls_stream_into_chat_and_expand_on_click() {
    let mut run = Run::scripted(ACTIVITY_SCRIPT);
    let client = run.client();
    run.long_waits(&client);
    let project = run.rt.block_on(async {
        let project = client
            .request(x100_proto::CreateProject {
                dir: None,
                settings: None,
            })
            .await
            .expect("project created")
            .project;
        client
            .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ()))
            .await
            .expect("client holds project");
        project
    });

    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "composer is drawn", |vcx| {
        bounds(vcx, "composer-input").is_some()
    });

    run.rt
        .block_on(client.send_chat(project, "Review the setup", vec![], None))
        .expect("message sent");
    run.settle(&client, project);

    let chat = vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .project(project)
            .expect("project view")
            .chat
            .clone()
    });

    pump_until(&mut vcx, "chief activity streamed into chat", |vcx| {
        vcx.read(|cx| {
            let feed = chat.read(cx).activity();
            feed.turns.iter().any(|t| !t.steps.is_empty())
        })
    });

    let steps = vcx.read(|cx| chat.read(cx).activity().turns[0].steps.clone());
    assert!(
        steps.iter().any(
            |s| matches!(s, ActivityStep::Thought { text } if text.contains("Examining the codebase"))
        ),
        "thought streamed: {steps:?}"
    );
    assert!(
        steps
            .iter()
            .any(|s| matches!(s, ActivityStep::Tool { verb, done: true, .. } if verb == "Message")),
        "tool call streamed: {steps:?}"
    );

    // Completed turn starts collapsed; clicking the header expands into single-line step items
    // without dumping every step's full detail block.
    assert!(bounds(&mut vcx, "chat-activity-0").is_some());
    assert!(bounds(&mut vcx, "chat-activity-details").is_none());
    click(&mut vcx, "chat-activity-0-header");
    pump_until(&mut vcx, "activity step list expands on click", |vcx| {
        bounds(vcx, "chat-activity-details").is_some()
            && bounds(vcx, "chat-activity-step-0-1").is_some()
    });
    assert!(
        bounds(&mut vcx, "chat-activity-step-detail-0-1").is_none(),
        "tool step detail stays collapsed until its line is clicked"
    );

    // Clicking an individual step line expands its full formatted contents without collapsing the
    // turn.
    click(&mut vcx, "chat-activity-step-0-1");
    pump_until(&mut vcx, "step detail expands on line click", |vcx| {
        bounds(vcx, "chat-activity-step-detail-0-1").is_some()
    });
    assert!(
        bounds(&mut vcx, "chat-activity-details").is_some(),
        "turn stays expanded when toggling a step"
    );

    // Clicking the step line again collapses its detail; clicking the turn header collapses the
    // whole turn.
    click(&mut vcx, "chat-activity-step-0-1");
    pump_until(&mut vcx, "step detail collapses on second click", |vcx| {
        bounds(vcx, "chat-activity-step-detail-0-1").is_none()
    });
    click(&mut vcx, "chat-activity-0-header");
    pump_until(
        &mut vcx,
        "activity details collapse on header click",
        |vcx| bounds(vcx, "chat-activity-details").is_none(),
    );
}

/// A selector made at run time, for `bounds`, which takes the selectors written in the app.
fn sel(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn wheel(vcx: &mut gpui::VisualTestContext, at: gpui::Point<gpui::Pixels>, by: f32) {
    vcx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(by))),
        ..Default::default()
    });
    pump(vcx);
}

#[test]
fn a_long_live_list_scrolls_in_itself_follows_the_newest_and_folds_from_its_foot() {
    let mut run = Run::scripted(LONG_TURN_SCRIPT);
    let client = run.client();
    run.long_waits(&client);
    let project = run.rt.block_on(async {
        let project = client
            .request(x100_proto::CreateProject {
                dir: None,
                settings: None,
            })
            .await
            .expect("project created")
            .project;
        client
            .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ()))
            .await
            .expect("client holds project");
        project
    });

    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "composer is drawn", |vcx| {
        bounds(vcx, "composer-input").is_some()
    });
    run.rt
        .block_on(client.send_chat(project, "Review the setup", vec![], None))
        .expect("message sent");
    let chat = vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .project(project)
            .expect("project view")
            .chat
            .clone()
    });
    let live = |vcx: &mut gpui::VisualTestContext| {
        vcx.read(|cx| {
            let feed = chat.read(cx).activity();
            feed.live_index().map(|i| (i, feed.turns[i].steps.len()))
        })
    };

    // The first batch: a thought, a write that fails, and 29 that do.
    pump_until(&mut vcx, "the first batch of steps streams in", |vcx| {
        live(vcx).is_some_and(|(_, n)| n >= 31)
    });
    let (turn, steps) = live(&mut vcx).expect("a live turn");
    assert_eq!(
        steps, 31,
        "the second batch came before the test could look"
    );
    let step = |i: usize| sel(format!("chat-activity-step-{turn}-{i}"));
    let composer = bounds(&mut vcx, "composer-input").expect("composer");

    click(&mut vcx, "chat-activity-current");
    pump_until(&mut vcx, "the live list expands", |vcx| {
        bounds(vcx, "chat-activity-details").is_some()
    });

    // Past 25 steps the list scrolls inside itself, at the height of 25, and shows the newest.
    let list = bounds(&mut vcx, "chat-activity-details").expect("list");
    let tall = x100_app::chat::activity::list_height(x100_app::chat::activity::VISIBLE_STEPS);
    assert!(
        (f32::from(list.size.height) - tall).abs() < 1.,
        "the list is {:?} high, not the {tall} of 25 steps",
        list.size.height
    );
    let newest = bounds(&mut vcx, step(30)).expect("newest step");
    assert!(
        newest.bottom() <= list.bottom() + gpui::px(1.) && newest.top() >= list.top(),
        "the newest step {newest:?} is in view in {list:?}"
    );
    let first = bounds(&mut vcx, step(0)).expect("first step");
    assert!(
        first.bottom() <= list.top(),
        "the first step has scrolled out of view"
    );

    // The fold button sits under the last entry and above the box the builder writes in.
    let fold = bounds(&mut vcx, "chat-activity-live-fold").expect("fold button");
    assert!(
        fold.top() >= list.bottom(),
        "fold {fold:?} under the list {list:?}"
    );
    assert!(
        fold.bottom() <= composer.top(),
        "fold {fold:?} above the composer"
    );
    assert_eq!(
        bounds(&mut vcx, "composer-input"),
        Some(composer),
        "the composer stays where it is"
    );

    // The builder scrolls up to the top of the list: it stays there while the second batch
    // arrives.
    wheel(&mut vcx, list.center(), 4000.);
    let first = bounds(&mut vcx, step(0)).expect("first step");
    assert!(
        (first.top() - list.top()).abs() < gpui::px(6.),
        "scrolled to the top: {first:?} in {list:?}"
    );
    assert_eq!(
        live(&mut vcx).map(|(_, n)| n),
        Some(31),
        "the second batch came before the test scrolled up"
    );

    // Hovering the failed step says why it failed; clicking it says so in its details.
    let failed = bounds(&mut vcx, step(1)).expect("failed step");
    vcx.simulate_mouse_move(failed.center(), None, gpui::Modifiers::none());
    vcx.executor()
        .advance_clock(std::time::Duration::from_millis(800));
    pump_until(&mut vcx, "the failed step's reason shows on hover", |vcx| {
        bounds(vcx, "chat-activity-error-tip").is_some()
    });
    click(&mut vcx, step(1));
    pump_until(
        &mut vcx,
        "the failed step's reason shows in its details",
        |vcx| bounds(vcx, sel(format!("chat-activity-step-error-{turn}-1"))).is_some(),
    );
    let said = vcx.read(|cx| match &chat.read(cx).activity().turns[turn].steps[1] {
        ActivityStep::Tool { error, .. } => error.clone(),
        other => panic!("expected the failed write, got {other:?}"),
    });
    assert!(
        said.as_deref().is_some_and(|e| !e.is_empty()),
        "the failed step keeps the tool's error: {said:?}"
    );
    vcx.simulate_mouse_move(
        gpui::point(gpui::px(5.), gpui::px(5.)),
        None,
        gpui::Modifiers::none(),
    );
    pump(&mut vcx);

    let held = bounds(&mut vcx, step(0)).expect("first step");
    pump_until(&mut vcx, "the second batch streams in", |vcx| {
        live(vcx).is_some_and(|(_, n)| n >= 41)
    });
    pump(&mut vcx);
    assert_eq!(
        bounds(&mut vcx, step(0)),
        Some(held),
        "a list the builder scrolled up does not jump to the newest step"
    );
    let newest = bounds(&mut vcx, step(40)).expect("newest step");
    assert!(
        newest.top() >= list.bottom(),
        "the newest step is below the fold"
    );

    // Back at the foot, the list follows the newest again.
    wheel(&mut vcx, list.center(), -8000.);
    assert_eq!(
        live(&mut vcx).map(|(_, n)| n),
        Some(41),
        "the third batch came before the test scrolled down"
    );
    pump_until(&mut vcx, "the third batch streams in", |vcx| {
        live(vcx).is_some_and(|(_, n)| n >= 46)
    });
    pump(&mut vcx);
    let list = bounds(&mut vcx, "chat-activity-details").expect("list");
    let newest = bounds(&mut vcx, step(45)).expect("newest step");
    assert!(
        newest.bottom() <= list.bottom() + gpui::px(1.) && newest.top() >= list.top(),
        "the list follows the newest step {newest:?} in {list:?}"
    );
    assert_eq!(bounds(&mut vcx, "composer-input"), Some(composer));

    // The button at the foot folds the list back to its one line.
    click(&mut vcx, "chat-activity-live-fold");
    pump_until(&mut vcx, "the list folds from its foot", |vcx| {
        bounds(vcx, "chat-activity-details").is_none()
    });
    assert!(bounds(&mut vcx, "chat-activity-current").is_some());
    assert!(bounds(&mut vcx, "chat-activity-live-fold").is_none());
}

const LONG_TURN_SCRIPT: &str = r#"
[harness]
name = "fake-long-turn"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

# One long turn in three batches, with a pause before each later one so the test can scroll the
# list between them. It ends in a long sleep, so the turn stays live.
[[turn]]
when = { input_contains = "Review the setup" }
steps = [
  { text = "Writing the notes." },
  { write = "/dev/null/cannot", content = "x" },
  { write = "notes/1.md", content = "1" },
  { write = "notes/2.md", content = "2" },
  { write = "notes/3.md", content = "3" },
  { write = "notes/4.md", content = "4" },
  { write = "notes/5.md", content = "5" },
  { write = "notes/6.md", content = "6" },
  { write = "notes/7.md", content = "7" },
  { write = "notes/8.md", content = "8" },
  { write = "notes/9.md", content = "9" },
  { write = "notes/10.md", content = "10" },
  { write = "notes/11.md", content = "11" },
  { write = "notes/12.md", content = "12" },
  { write = "notes/13.md", content = "13" },
  { write = "notes/14.md", content = "14" },
  { write = "notes/15.md", content = "15" },
  { write = "notes/16.md", content = "16" },
  { write = "notes/17.md", content = "17" },
  { write = "notes/18.md", content = "18" },
  { write = "notes/19.md", content = "19" },
  { write = "notes/20.md", content = "20" },
  { write = "notes/21.md", content = "21" },
  { write = "notes/22.md", content = "22" },
  { write = "notes/23.md", content = "23" },
  { write = "notes/24.md", content = "24" },
  { write = "notes/25.md", content = "25" },
  { write = "notes/26.md", content = "26" },
  { write = "notes/27.md", content = "27" },
  { write = "notes/28.md", content = "28" },
  { write = "notes/29.md", content = "29" },
  { sleep_ms = 5000 },
  { write = "notes/30.md", content = "30" },
  { write = "notes/31.md", content = "31" },
  { write = "notes/32.md", content = "32" },
  { write = "notes/33.md", content = "33" },
  { write = "notes/34.md", content = "34" },
  { write = "notes/35.md", content = "35" },
  { write = "notes/36.md", content = "36" },
  { write = "notes/37.md", content = "37" },
  { write = "notes/38.md", content = "38" },
  { write = "notes/39.md", content = "39" },
  { sleep_ms = 5000 },
  { write = "notes/40.md", content = "40" },
  { write = "notes/41.md", content = "41" },
  { write = "notes/42.md", content = "42" },
  { write = "notes/43.md", content = "43" },
  { write = "notes/44.md", content = "44" },
  { sleep_ms = 600000 },
]

[[turn]]
repeat = true
steps = [{ text = "done" }]
"#;

const TWO_MODELS_SCRIPT: &str = r#"
[harness]
name = "fake-picker"

[[model]]
model = "fake-first"
tier = "top"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[model]]
model = "fake-second"
tier = "mid"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high"]
price = { input = 0.5, output = 2.5 }

[[turn]]
repeat = true
steps = [{ text = "done" }]
"#;

#[test]
fn hovering_another_model_before_clicking_effort_keeps_selected_model() {
    use x100_core::effort::Effort;
    use x100_core::harness::ModelName;

    let mut run = Run::scripted(TWO_MODELS_SCRIPT);
    let client = run.client();
    run.long_waits(&client);
    let project = run.rt.block_on(async {
        let project = client
            .request(x100_proto::CreateProject {
                dir: None,
                settings: None,
            })
            .await
            .expect("project created")
            .project;
        client
            .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ()))
            .await
            .expect("client holds project");
        project
    });

    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "model picker button is drawn", |vcx| {
        bounds(vcx, "model-picker").is_some()
    });

    // Open the model picker popover.
    click(&mut vcx, "model-picker");
    pump_until(&mut vcx, "model options are drawn", |vcx| {
        bounds(vcx, "model-option-fake-first").is_some()
            && bounds(vcx, "model-option-fake-second").is_some()
    });

    // Select the first model.
    click(&mut vcx, "model-option-fake-first");
    pump_until(&mut vcx, "effort options are drawn", |vcx| {
        bounds(vcx, "effort-option-high").is_some()
    });

    // Simulate moving the pointer diagonally across the second model row on the way to the
    // right-hand Effort pane.
    let second_center = bounds(&mut vcx, "model-option-fake-second")
        .expect("second model row")
        .center();
    vcx.simulate_mouse_move(second_center, None, gpui::Modifiers::none());
    vcx.run_until_parked();

    // Click High effort and verify the first (selected) model stays chosen rather than switching
    // to the hovered second model.
    click(&mut vcx, "effort-option-high");
    pump_until(
        &mut vcx,
        "model picker closes after picking effort",
        |vcx| bounds(vcx, "model-picker-popover").is_none(),
    );

    let selected = vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .project(project)
            .expect("project view")
            .chat
            .read(cx)
            .composer()
            .read(cx)
            .model_selection()
            .clone()
    });
    assert_eq!(selected.model, Some(ModelName("fake-first".into())));
    assert_eq!(selected.effort, Some(Effort::High));
}
