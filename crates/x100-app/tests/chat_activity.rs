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
