//! Live chief activity streaming in the chat window: thoughts and tool calls from the CEO's
//! transcript stream directly into the chat view, and clicking the activity block expands its
//! details.

mod common;

use common::*;
use x100_app::chat::ActivityStep;
use x100_core::transcript::{Entry, Item};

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
                source: x100_proto::ProjectSource::New {
                    name: "Project".into(),
                },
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
                source: x100_proto::ProjectSource::New {
                    name: "Project".into(),
                },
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

    // The chief's own turn answers the builder and ends; the long turn is then played into the
    // chat step by step, so each batch arrives exactly when the test has looked at the last.
    run.settle(&client, project);
    pump_until(
        &mut vcx,
        "the chief's own turn is in the chat, ended",
        |vcx| {
            vcx.read(|cx| {
                let feed = chat.read(cx).activity();
                !feed.turns.is_empty() && feed.live_index().is_none()
            })
        },
    );
    let mut at = 0u64;
    let mut play = |vcx: &mut gpui::VisualTestContext, items: Vec<Item>| {
        for item in items {
            at += 1;
            let entry = Entry::new(
                x100_core::time::Timestamp::from_millis(1_900_000_000_000 + at),
                x100_core::id::DriverId::from_u128(7),
                item,
            );
            vcx.update(|_, cx| chat.update(cx, |c, cx| c.on_transcript(entry, cx)));
        }
        pump(vcx);
    };
    let writes = |from: usize, to: usize| -> Vec<Item> {
        (from..to)
            .flat_map(|i| {
                let call = format!("w{i}");
                [
                    Item::ToolCall {
                        call: call.clone(),
                        name: "write".into(),
                        input: serde_json::json!({ "path": format!("notes/{i}.md") }),
                    },
                    Item::ToolResult {
                        call,
                        output: format!("wrote 1 byte to notes/{i}.md"),
                        is_error: false,
                    },
                ]
            })
            .collect()
    };
    let mut first = vec![
        Item::TurnStarted,
        Item::Text {
            text: "Writing the notes.".into(),
        },
        Item::ToolCall {
            call: "bad".into(),
            name: "write".into(),
            input: serde_json::json!({ "path": "/dev/null/cannot" }),
        },
        Item::ToolResult {
            call: "bad".into(),
            output: "File exists (os error 17)".into(),
            is_error: true,
        },
    ];
    first.extend(writes(1, 30));
    play(&mut vcx, first);

    // The first batch: a thought, a write that fails, and 29 that do.
    let (turn, steps) = live(&mut vcx).expect("a live turn");
    assert_eq!(steps, 31);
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
    // The chat around it may have scrolled too, once the list reached its top.
    let list = bounds(&mut vcx, "chat-activity-details").expect("list");
    let first = bounds(&mut vcx, step(0)).expect("first step");
    assert!(
        (first.top() - list.top()).abs() < gpui::px(6.),
        "scrolled to the top: {first:?} in {list:?}"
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
    play(&mut vcx, writes(30, 40));
    assert_eq!(live(&mut vcx).map(|(_, n)| n), Some(41));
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
    play(&mut vcx, writes(40, 45));
    assert_eq!(live(&mut vcx).map(|(_, n)| n), Some(46));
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

[[turn]]
when = { input_contains = "Review the setup" }
steps = [
  { call = { message = { to = "builder", body = "Looking.", attachments = [] } } },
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
                source: x100_proto::ProjectSource::New {
                    name: "Project".into(),
                },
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

/// "Fix subagents" sits at the picker's bottom left. On Auto it is off and a click does nothing;
/// with a model picked a click turns it on, and the composer's pick carries it to the daemon with
/// the next message; Auto turns it off again.
#[test]
fn the_picker_fixes_subagents_to_a_picked_model_and_not_on_auto() {
    use x100_core::harness::ModelName;

    let mut run = Run::scripted(TWO_MODELS_SCRIPT);
    let client = run.client();
    run.long_waits(&client);
    let project = run.rt.block_on(async {
        let project = client
            .request(x100_proto::CreateProject {
                source: x100_proto::ProjectSource::New {
                    name: "Project".into(),
                },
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
    let selection = |vcx: &mut gpui::VisualTestContext| {
        vcx.read(|cx| {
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
        })
    };
    pump_until(&mut vcx, "model picker button is drawn", |vcx| {
        bounds(vcx, "model-picker").is_some()
    });
    click(&mut vcx, "model-picker");
    pump_until(&mut vcx, "the checkbox is drawn", |vcx| {
        bounds(vcx, "model-fix-subagents").is_some()
    });
    // At the bottom left: below the model list, at the popover's left edge.
    let popover = bounds(&mut vcx, "model-picker-popover").expect("popover");
    let fix = bounds(&mut vcx, "model-fix-subagents").expect("checkbox");
    let list = bounds(&mut vcx, "model-option-fake-first").expect("model row");
    assert!(
        fix.origin.y > list.origin.y + list.size.height,
        "below the models"
    );
    assert!(
        fix.origin.x - popover.origin.x < gpui::px(16.),
        "at the left edge: {fix:?} in {popover:?}"
    );
    // On Auto it cannot be turned on.
    click(&mut vcx, "model-fix-subagents");
    assert!(!selection(&mut vcx).fix_subagents, "Auto fixes nothing");

    click(&mut vcx, "model-option-fake-second");
    pump_until(&mut vcx, "the model is picked", |vcx| {
        selection(vcx).model == Some(ModelName("fake-second".into()))
    });
    click(&mut vcx, "model-fix-subagents");
    pump_until(&mut vcx, "subagents are fixed", |vcx| {
        selection(vcx).fix_subagents
    });
    assert!(
        bounds(&mut vcx, "model-picker-popover").is_some(),
        "the picker stays open"
    );
    click(&mut vcx, "model-fix-subagents");
    pump_until(&mut vcx, "subagents are free again", |vcx| {
        !selection(vcx).fix_subagents
    });
    click(&mut vcx, "model-fix-subagents");
    pump_until(&mut vcx, "subagents are fixed again", |vcx| {
        selection(vcx).fix_subagents
    });
    // Auto has no model to fix them to.
    click(&mut vcx, "model-provider-auto");
    pump_until(&mut vcx, "the Auto row is drawn", |vcx| {
        bounds(vcx, "model-option-auto").is_some()
    });
    click(&mut vcx, "model-option-auto");
    pump_until(&mut vcx, "the pick is Auto", |vcx| {
        selection(vcx).model.is_none()
    });
    assert!(!selection(&mut vcx).fix_subagents);
}
