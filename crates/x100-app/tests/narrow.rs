mod common;

use common::*;
use gpui::{Bounds, Modifiers, MouseButton, Pixels, VisualTestContext, point, px, size};
use x100_core::id::{MessageId, ProjectId};
use x100_core::message::Route;
use x100_proto::CreateProject;

const QUESTIONS: &str = include_str!("../../x100-orch/tests/scripts-single/questions.toml");
const LONG_MODEL: &str = "fake-one-preview-with-a-name-far-longer-than-the-box";
const CHAT: f32 = 220.;

#[track_caller]
fn drawn(vcx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    bounds(vcx, selector).unwrap_or_else(|| panic!("nothing drawn as {selector}"))
}

fn inside(vcx: &mut VisualTestContext, outer: &'static str, inner: &'static str) {
    let (o, i) = (drawn(vcx, outer), drawn(vcx, inner));
    assert!(
        i.left() >= o.left()
            && i.right() <= o.right()
            && i.top() >= o.top()
            && i.bottom() <= o.bottom(),
        "{inner} {i:?} is outside {outer} {o:?}"
    );
}

fn in_window(vcx: &mut VisualTestContext, selector: &'static str) {
    let room = vcx.update(|window, _| window.viewport_size());
    let b = drawn(vcx, selector);
    assert!(
        b.left() >= px(0.)
            && b.top() >= px(0.)
            && b.right() <= room.width
            && b.bottom() <= room.height,
        "{selector} {b:?} is outside a window of {room:?}"
    );
}

#[track_caller]
fn narrowest_chat(vcx: &mut VisualTestContext) {
    let from = drawn(vcx, "chat-resize-handle").center();
    let to = point(px(0.), from.y);
    vcx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    pump(vcx);
    let width = f32::from(drawn(vcx, "chat-panel").size.width);
    assert!((width - CHAT).abs() <= 2., "the chat is {width} wide");
}

fn three_questions() -> (Run, x100_client::Client, ProjectId, Vec<MessageId>) {
    let mut run = Run::scripted(&QUESTIONS.replace("fake-one", LONG_MODEL));
    run.cx = real_text();
    let client = run.client();
    let (project, asked) = run.rt.block_on(async {
        let project = client
            .request(CreateProject {
                source: x100_proto::ProjectSource::New {
                    name: "Project".into(),
                },
                settings: None,
            })
            .await
            .unwrap()
            .project;
        seed_request(&client, project).await;
        client
            .send_chat(project, "Ask me three things", vec![], None)
            .await
            .unwrap();
        let asked = until(&client, project, "three decision cards", |p| {
            let cards = questions_in_stack_order(p);
            (cards.len() == 3).then(|| cards.iter().map(|c| c.id).collect())
        })
        .await;
        (project, asked)
    });
    (run, client, project, asked)
}

fn builder_said(
    vcx: &mut VisualTestContext,
    client: &x100_client::Client,
    project: ProjectId,
    body: &str,
) -> Option<MessageId> {
    pump_for(vcx, client, ("the message is stored", WAIT), |s| {
        s.projects
            .get(&project)?
            .messages()
            .find(|m| m.message.route == Route::BuilderToLead && m.message.body == body)
            .map(|m| m.message.in_reply_to)
    })
}

#[test]
fn a_220px_chat_keeps_send_the_model_list_and_the_questions_controls_in_reach() {
    let (mut run, client, project, asked) = three_questions();
    let (_window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the first option is visible", |vcx| {
        bounds(vcx, "question-option-1").is_some()
    });

    for (width, height) in [(1500., 900.), (900., 560.)] {
        vcx.simulate_resize(size(px(width), px(height)));
        pump(&mut vcx);
        for narrow in [false, true] {
            if narrow {
                narrowest_chat(&mut vcx);
            }
            click(&mut vcx, "model-picker");
            in_window(&mut vcx, "model-picker-popover");
            inside(&mut vcx, "model-picker-popover", "model-fix-subagents");
            let beside = drawn(&mut vcx, "composer-input").center();
            vcx.simulate_click(point(px(2.), beside.y), Modifiers::none());
            pump(&mut vcx);
            assert!(bounds(&mut vcx, "model-picker-popover").is_none());
        }
        click(&mut vcx, "model-picker");
        click(&mut vcx, leak(format!("model-option-{LONG_MODEL}")));
        let beside = drawn(&mut vcx, "composer-input").center();
        vcx.simulate_click(point(px(2.), beside.y), Modifiers::none());
        pump(&mut vcx);

        click(&mut vcx, "composer-input");
        vcx.simulate_input("x");
        pump(&mut vcx);
        for control in ["model-picker", "send", "composer-maximize", "send-apart"] {
            inside(&mut vcx, "chat-panel", control);
        }
        let (model, send) = (drawn(&mut vcx, "model-picker"), drawn(&mut vcx, "send"));
        assert!(model.right() <= send.left(), "{model:?} covers {send:?}");
        icon_with_tip(&mut vcx, "send", "Send the answer");
        for control in ["dock-fold", "dock-next"] {
            inside(&mut vcx, "dock", control);
        }
        let (dock, option) = (
            drawn(&mut vcx, "dock"),
            drawn(&mut vcx, "question-option-1"),
        );
        assert!(option.left() >= dock.left() && option.right() <= dock.right());
        vcx.simulate_keystrokes("alt-down");
        pump(&mut vcx);
        for control in ["answer-instead", "send-apart", "composer-input"] {
            inside(&mut vcx, "chat-panel", control);
        }
        vcx.simulate_keystrokes("alt-up backspace");
        pump(&mut vcx);
    }

    vcx.executor()
        .advance_clock(x100_app::dock::DECIDE_AFTER * 2);
    vcx.simulate_keystrokes("2");
    assert_eq!(
        builder_said(&mut vcx, &client, project, "Later"),
        Some(asked[0]),
        "a number still answers the card in a narrow chat"
    );
    vcx.simulate_resize(size(px(900.), px(900.)));
    let question = client.with_state(|s| {
        let asked = s.projects[&project].message(asked[0]).unwrap();
        leak(format!("answers: {}", asked.message.body))
    });
    pump_until(&mut vcx, "the answer names its question", |vcx| {
        bounds(vcx, question).is_some()
    });
    inside(&mut vcx, "chat-panel", question);
    assert!(
        drawn(&mut vcx, question).size.height < px(24.),
        "the question takes one line"
    );
}

#[test]
fn a_held_merges_actions_wrap_inside_a_220px_dock_and_keep_their_words_and_keys() {
    let (mut run, client, project, _) = held_merge();
    run.cx = real_text();
    let (_window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the dock holds the merge", |vcx| {
        bounds(vcx, "dock-kind-merge").is_some()
    });
    let actions = ["dock-review", "dock-approve", "dock-deny"];
    vcx.simulate_resize(size(px(1500.), px(900.)));
    pump(&mut vcx);
    let tops = actions.map(|a| drawn(&mut vcx, a).center().y);
    assert!(tops.iter().all(|y| *y == tops[0]), "one row: {tops:?}");

    vcx.simulate_resize(size(px(900.), px(900.)));
    pump(&mut vcx);
    narrowest_chat(&mut vcx);
    let placed = actions.map(|a| {
        inside(&mut vcx, "dock", a);
        drawn(&mut vcx, a)
    });
    for (i, a) in placed.iter().enumerate() {
        for b in &placed[i + 1..] {
            assert!(!a.intersects(b), "{a:?} covers {b:?}");
        }
    }
    let held = |client: &x100_client::Client| {
        client.with_state(|s| s.projects[&project].held_actions().count())
    };
    let before = held(&client);
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    click(&mut vcx, "composer-input");
    vcx.simulate_keystrokes("alt-y");
    pump_until(&mut vcx, "Alt and Y approve it", |_| held(&client) < before);
}
