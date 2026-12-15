mod common;

use std::time::Duration;

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle};
use x100_app::agents::{ItemShown, RunView, ThreadPane};
use x100_app::chat::Composer;
use x100_app::dock::Dock;
use x100_app::shell::Shell;
use x100_app::tabs::{Item, MainPanel};
use x100_client::{Client, ClientError};
use x100_core::action::{ActionState, AskMeAbout, Decision, Request};
use x100_core::fold::ProjectState;
use x100_core::id::{ActionId, ProjectId};
use x100_core::message::Route;
use x100_core::project::SettingChange;
use x100_core::tool::{TaskOp, ToolCall};
use x100_proto::{ChangeProjectSetting, CreateProject, ErrorCode, ProjectSource, RpcError};

const MANY: &str = r##"
[harness]
name = "fake-many-held"

[[model]]
model = "fake-one"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Launch Fernleaf" }
steps = [
  { call = { schedule = { when = { once = { at = 1900000000000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Note 1 for the waitlist page." } } } } },
  { call = { schedule = { when = { once = { at = 1900000000000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Note 2 for the waitlist page." } } } } },
  { call = { schedule = { when = { once = { at = 1900000000000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Note 3 for the waitlist page." } } } } },
  { call = { schedule = { when = { once = { at = 1900000000000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Note 4 for the waitlist page." } } } } },
  { call = { schedule = { when = { once = { at = 1900000000000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Note 5 for the waitlist page." } } } } },
  { call = { schedule = { when = { once = { at = 1900000000000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Note 6 for the waitlist page." } } } } },
  { call = { schedule = { when = { once = { at = 1900000000000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Note 7 for the waitlist page." } } } } },
  { call = { schedule = { when = { once = { at = 1900000000000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Note 8 for the waitlist page." } } } } },
  { call = { schedule = { when = { once = { at = 1900000000000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Note 9 for the waitlist page." } } } } },
  { call = { schedule = { when = { once = { at = 1900000000000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Note 10 for the waitlist page." } } } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

const SCRIPT: &str = r##"
[harness]
name = "fake-held"

[[model]]
model = "fake-one"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Launch Fernleaf" }
steps = [
  { call = { schedule = { when = { once = { at = 1900000000000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Fernleaf it is: a waitlist page for a plant shop." } } } } },
  { call = { task = { raise = { title = "Launch Fernleaf", ask = "A waitlist page.", attachments = [], specs = ["specs/request.md#request"] } } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

const SHARE: f32 = 0.4;

const SECOND: Duration = Duration::from_secs(1);

struct Open {
    run: Run,
    client: Client,
    window: WindowHandle<Shell>,
    vcx: VisualTestContext,
    stack: Stacked,
}

fn open_stacked() -> Open {
    let mut run = Run::scripted(STACK_SCRIPT);
    let client = run.client();
    let stack = run.stacked(&client);
    let (window, vcx) = run.open(client.clone());
    let mut o = Open {
        run,
        client,
        window,
        vcx,
        stack,
    };
    o.shows(1, 3);
    o
}

fn at(n: usize, m: usize) -> &'static str {
    leak(format!("dock-at-{n}-of-{m}"))
}

impl Open {
    fn shows(&mut self, n: usize, m: usize) {
        let what = format!("the dock shows {n} of {m}");
        pump_until(&mut self.vcx, &what, |vcx| bounds(vcx, at(n, m)).is_some());
    }

    fn drawn(&mut self, selector: &'static str) -> bool {
        bounds(&mut self.vcx, selector).is_some()
    }

    fn item(&mut self, id: impl std::fmt::Display) -> bool {
        self.drawn(leak(format!("dock-item-{id}")))
    }

    fn composer(&self) -> Entity<Composer> {
        selected_composer(self.window, &self.vcx)
    }

    fn dock(&self) -> Entity<Dock> {
        self.vcx.read(|cx| {
            self.window
                .read(cx)
                .unwrap()
                .project(self.project())
                .unwrap()
                .chat
                .read(cx)
                .dock()
                .clone()
        })
    }

    fn main(&self) -> Entity<MainPanel> {
        self.vcx.read(|cx| {
            self.window
                .read(cx)
                .unwrap()
                .project(self.project())
                .unwrap()
                .main
                .clone()
        })
    }

    fn project(&self) -> ProjectId {
        self.stack.project
    }

    fn state(&self) -> x100_core::fold::ProjectState {
        self.client.project(self.project()).expect("the project")
    }

    fn type_in_composer(&mut self) {
        click(&mut self.vcx, "composer-input");
    }

    fn decided(&self, action: ActionId, to: ActionState) {
        let (client, project) = (self.client.clone(), self.project());
        self.run
            .rt
            .block_on(client.wait_for(WAIT, move |s| {
                (s.projects.get(&project)?.action(action)?.state == to).then_some(())
            }))
            .unwrap_or_else(|_| panic!("{action} did not become {to:?}"));
    }
}

#[test]
fn an_approval_a_question_and_an_approval_stack_in_one_dock_with_a_count_and_arrows() {
    let mut o = open_stacked();
    assert!(o.drawn("dock-kind-approval"));
    let first = o.stack.first;
    assert!(o.item(first), "the oldest shows first");
    assert!(
        o.drawn("dock-prev-off"),
        "there is nothing before the first"
    );
    assert!(o.drawn("dock-next"));

    click(&mut o.vcx, "dock-next");
    o.shows(2, 3);
    assert!(o.drawn("dock-kind-question"));
    let question = o.stack.question;
    assert!(o.item(question));
    assert!(o.drawn("question-option-1"), "the options are in the dock");

    click(&mut o.vcx, "dock-next");
    o.shows(3, 3);
    let last = o.stack.last;
    assert!(o.item(last));
    assert!(o.drawn("dock-next-off"), "there is nothing after the last");

    click(&mut o.vcx, "dock-next-off");
    assert!(bounds(&mut o.vcx, at(3, 3)).is_some(), "it did not move");

    click(&mut o.vcx, "dock-prev");
    click(&mut o.vcx, "dock-prev");
    o.shows(1, 3);
    assert!(o.drawn("dock-prev-off"));
}

#[test]
fn deciding_the_first_of_three_shows_the_next_and_the_last_decision_empties_the_dock() {
    let mut o = open_stacked();
    let first = o.stack.first;
    click(&mut o.vcx, "dock-approve");
    o.decided(first, ActionState::CarriedOut);
    o.shows(1, 2);
    assert!(o.drawn("dock-kind-question"), "the question is next");
    assert!(
        o.state().held_actions().all(|a| a.action.id != first),
        "the daemon holds it no longer"
    );

    o.type_in_composer();
    o.vcx.executor().advance_clock(SECOND);
    o.vcx.simulate_keystrokes("2");
    let question = o.stack.question;
    let (client, project) = (o.client.clone(), o.project());
    pump_for(&mut o.vcx, &client, ("the number is stored", WAIT), |s| {
        let reply = s.projects.get(&project)?.messages().find(|m| {
            m.message.route == Route::BuilderToLead && m.message.in_reply_to == Some(question)
        })?;
        assert_eq!(reply.message.body, "Later");
        Some(())
    });
    pump_until(&mut o.vcx, "the last approval is next", |vcx| {
        bounds(vcx, at(1, 1)).is_some()
    });
    assert!(o.drawn("dock-kind-approval"));
    let last = o.stack.last;
    assert!(o.item(last));

    click(&mut o.vcx, "dock-deny");
    o.decided(last, ActionState::Denied);
    assert!(
        o.state()
            .jobs()
            .all(|j| !format!("{j:?}").contains("specs/brief.md#launch")),
        "the denied job was never scheduled"
    );
    assert!(!o.drawn("dock-error"), "no error was shown");
    pump_until(&mut o.vcx, "the dock is gone", |vcx| {
        bounds(vcx, "dock").is_none()
    });
}

#[test]
fn a_new_hold_while_the_question_is_shown_changes_only_the_count_and_keeps_the_draft_and_focus() {
    let mut o = open_stacked();
    click(&mut o.vcx, "dock-next");
    o.shows(2, 3);
    let composer = o.composer();
    composer.update(&mut o.vcx, |c, cx| c.set_text("half an answer", cx));
    click(&mut o.vcx, "composer-input");
    o.run.at(&o.client, START + Duration::from_secs(180));
    let (client, project) = (o.client.clone(), o.project());
    o.run
        .rt
        .block_on(client.send_chat(project, "Third round", vec![], None))
        .expect("the third message is sent");
    o.shows(2, 4);
    assert!(o.item(o.stack.question), "the question is still shown");
    o.vcx.read(|cx| {
        assert_eq!(composer.read(cx).input_text(cx), "half an answer");
    });
    o.vcx.simulate_input("!");
    o.vcx.read(|cx| {
        assert_eq!(
            composer.read(cx).input_text(cx),
            "half an answer!",
            "focus is still in the composer"
        );
    });
}

#[test]
fn an_item_decided_elsewhere_leaves_the_dock_with_no_error_and_what_was_shown_stays() {
    let mut o = open_stacked();
    click(&mut o.vcx, "dock-next");
    click(&mut o.vcx, "dock-next");
    o.shows(3, 3);
    let (client, project) = (o.client.clone(), o.project());
    let last = o.stack.last;
    o.run
        .rt
        .block_on(client.decide_action(project, last, Decision::Denied))
        .expect("denied elsewhere, as MCP's decide does");
    o.shows(2, 2);
    assert!(o.item(o.stack.question));
    assert!(!o.drawn("dock-error"), "no error is shown");

    let first = o.stack.first;
    o.run
        .rt
        .block_on(client.decide_action(project, first, Decision::Approved))
        .expect("approved elsewhere");
    o.shows(1, 1);
    assert!(o.item(o.stack.question), "the question stays on screen");
    assert!(!o.drawn("dock-error"));
}

#[test]
fn a_click_on_approve_for_an_item_denied_elsewhere_leaves_the_dock_and_changes_nothing() {
    let mut o = open_stacked();
    let (client, project, first) = (o.client.clone(), o.project(), o.stack.first);
    o.run
        .rt
        .block_on(client.decide_action(project, first, Decision::Denied))
        .expect("denied elsewhere");
    let button = bounds(&mut o.vcx, "dock-approve").expect("the dock has not seen it yet");
    o.vcx
        .simulate_click(button.center(), gpui::Modifiers::none());
    pump(&mut o.vcx);
    o.shows(1, 2);
    assert_eq!(o.state().action(first).unwrap().state, ActionState::Denied);
}

#[test]
fn a_wrong_state_answer_leaves_the_card_with_no_error_and_any_other_error_shows() {
    let mut o = open_stacked();
    let (dock, first) = (o.dock(), o.stack.first);
    let wrong = ClientError::Rpc(RpcError::new(ErrorCode::WrongState, "already decided"));
    dock.update(&mut o.vcx, |d, cx| d.decided(first, Err(wrong), cx));
    pump(&mut o.vcx);
    assert!(o.item(first), "the item is still shown");
    assert!(!o.drawn("dock-error"), "wrong state is silent");
    assert!(o.drawn("dock-approve"), "the buttons are as they were");

    let broken = ClientError::Rpc(RpcError::new(ErrorCode::Internal, "the daemon broke"));
    dock.update(&mut o.vcx, |d, cx| d.decided(first, Err(broken), cx));
    pump(&mut o.vcx);
    assert!(o.drawn("dock-error"), "any other error is shown");
}

#[test]
fn after_a_failed_decision_approve_is_live_and_a_second_click_decides() {
    let mut o = open_stacked();
    let first = o.stack.first;
    o.run.daemon.stop();
    click(&mut o.vcx, "dock-approve");
    pump_until(&mut o.vcx, "the failure is shown", |vcx| {
        bounds(vcx, "dock-error").is_some()
    });
    assert!(
        o.drawn("dock-approve") && o.drawn("dock-deny"),
        "the buttons come back"
    );
    o.run.daemon.restart(START);
    let (client, project) = (o.client.clone(), o.project());
    o.run.rt.block_on(async {
        let until = std::time::Instant::now() + WAIT;
        while client
            .request(x100_proto::GetProject { project })
            .await
            .is_err()
        {
            assert!(
                std::time::Instant::now() < until,
                "the daemon never came back"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    });
    click(&mut o.vcx, "dock-approve");
    o.decided(first, ActionState::CarriedOut);
}

#[test]
fn a_plain_message_with_an_approval_on_screen_goes_to_the_lead_and_the_approval_stays_held() {
    let mut o = open_stacked();
    let (composer, first) = (o.composer(), o.stack.first);
    composer.update(&mut o.vcx, |c, cx| c.set_text("Use the green one", cx));
    click(&mut o.vcx, "composer-input");
    o.vcx.simulate_keystrokes("enter");
    let (client, project) = (o.client.clone(), o.project());
    pump_for(&mut o.vcx, &client, ("the message is stored", WAIT), |s| {
        let sent = s.projects.get(&project)?.messages().find(|m| {
            m.message.route == Route::BuilderToLead && m.message.body == "Use the green one"
        })?;
        assert_eq!(sent.message.in_reply_to, None, "an ordinary message");
        Some(())
    });
    assert_eq!(o.state().action(first).unwrap().state, ActionState::Held);
    assert!(
        o.state().open_questions().next().is_some(),
        "the question was not answered by it"
    );
    o.shows(1, 3);
}

#[test]
fn alt_y_right_after_moving_to_an_item_does_nothing_until_a_second_has_passed() {
    let mut o = open_stacked();
    o.type_in_composer();
    o.vcx.executor().advance_clock(SECOND);
    o.vcx.simulate_keystrokes("alt-down");
    o.shows(2, 3);
    o.vcx.simulate_keystrokes("alt-up");
    o.shows(1, 3);
    press(&mut o.vcx, "alt-y");
    std::thread::sleep(Duration::from_millis(200));
    pump(&mut o.vcx);
    let first = o.stack.first;
    assert_eq!(
        o.state().action(first).unwrap().state,
        ActionState::Held,
        "the item had been on screen before, but it came back just now"
    );
    o.vcx.executor().advance_clock(SECOND);
    o.vcx.simulate_keystrokes("alt-y");
    o.decided(first, ActionState::CarriedOut);
}

#[test]
fn alt_y_does_nothing_while_the_approval_is_folded() {
    let mut o = open_stacked();
    click(&mut o.vcx, "dock-fold");
    o.vcx.executor().advance_clock(SECOND);
    press(&mut o.vcx, "alt-y");
    std::thread::sleep(Duration::from_millis(200));
    pump(&mut o.vcx);
    let first = o.stack.first;
    assert_eq!(o.state().action(first).unwrap().state, ActionState::Held);
    click(&mut o.vcx, "dock-fold");
    o.vcx.executor().advance_clock(SECOND);
    o.vcx.simulate_keystrokes("alt-y");
    o.decided(first, ActionState::CarriedOut);
}

#[test]
fn a_held_alt_y_approves_one_item_and_the_next_waits_for_a_fresh_press() {
    let mut o = open_stacked();
    let (first, last) = (o.stack.first, o.stack.last);
    click(&mut o.vcx, "dock-next");
    o.shows(2, 3);
    click(&mut o.vcx, "question-option-1");
    o.shows(2, 2);
    o.type_in_composer();
    press(&mut o.vcx, "alt-up");
    o.shows(1, 2);

    o.vcx.executor().advance_clock(SECOND);
    o.vcx.simulate_keystrokes("alt-y");
    o.decided(first, ActionState::CarriedOut);
    o.shows(1, 1);
    assert!(o.item(last), "the next approval is on screen");
    keep_holding(&mut o.vcx, "alt-y");
    assert_eq!(o.state().action(last).unwrap().state, ActionState::Held);

    let_go(&mut o.vcx, "alt-y");
    repeat_marked_as_held(&mut o.vcx, "alt-y");
    pump(&mut o.vcx);
    std::thread::sleep(Duration::from_millis(200));
    pump(&mut o.vcx);
    assert_eq!(
        o.state().action(last).unwrap().state,
        ActionState::Held,
        "a press the platform marks as held is never the first"
    );

    let_go(&mut o.vcx, "alt-y");
    o.vcx.simulate_keystrokes("alt-y");
    o.decided(last, ActionState::CarriedOut);
}

#[test]
fn approve_and_deny_say_their_keys_in_the_platforms_form() {
    assert_eq!(
        x100_app::dock::alt_key("Y"),
        if cfg!(target_os = "macos") {
            "\u{2325}Y"
        } else {
            "Alt+Y"
        }
    );
    assert!(x100_app::dock::alt_key("N").ends_with('N'));
}

#[test]
fn alt_arrows_move_and_alt_y_and_alt_n_decide_the_approval_on_screen() {
    let mut o = open_stacked();
    o.type_in_composer();
    o.vcx.simulate_keystrokes("alt-down");
    o.shows(2, 3);
    o.vcx.simulate_keystrokes("alt-down");
    o.shows(3, 3);
    o.vcx.simulate_keystrokes("alt-up");
    o.shows(2, 3);

    o.vcx.executor().advance_clock(SECOND);
    o.vcx.simulate_keystrokes("alt-y");
    o.vcx.simulate_keystrokes("alt-n");
    pump(&mut o.vcx);
    assert_eq!(
        o.state().held_actions().count(),
        2,
        "Alt+Y and Alt+N do nothing on a question"
    );
    o.shows(2, 3);

    o.vcx.simulate_keystrokes("alt-up");
    o.shows(1, 3);
    o.vcx.executor().advance_clock(SECOND);
    let first = o.stack.first;
    o.vcx.simulate_keystrokes("alt-y");
    o.decided(first, ActionState::CarriedOut);
    o.shows(1, 2);

    o.vcx.simulate_keystrokes("alt-down");
    o.shows(2, 2);
    o.vcx.executor().advance_clock(SECOND);
    let last = o.stack.last;
    o.vcx.simulate_keystrokes("alt-n");
    o.decided(last, ActionState::Denied);
    o.shows(1, 1);
}

#[test]
fn alt_y_in_the_first_second_after_an_item_appears_does_nothing() {
    let mut o = open_stacked();
    o.type_in_composer();
    o.vcx.executor().advance_clock(SECOND / 2);
    press(&mut o.vcx, "alt-y");
    std::thread::sleep(Duration::from_millis(200));
    pump(&mut o.vcx);
    let first = o.stack.first;
    assert_eq!(o.state().action(first).unwrap().state, ActionState::Held);
    o.shows(1, 3);

    o.vcx.executor().advance_clock(SECOND / 2);
    o.vcx.simulate_keystrokes("alt-y");
    o.decided(first, ActionState::CarriedOut);
}

#[test]
fn a_digit_answers_the_question_on_screen_not_the_oldest_and_types_when_the_composer_has_text() {
    let mut run = Run::scripted(include_str!(
        "../../x100-orch/tests/scripts-single/questions.toml"
    ));
    let client = run.client();
    let project = run
        .rt
        .block_on(client.request(x100_proto::CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Project".into(),
            },
            settings: None,
        }))
        .unwrap()
        .project;
    run.rt.block_on(seed_request(&client, project));
    run.rt
        .block_on(client.send_chat(project, "Ask me three things", vec![], None))
        .unwrap();
    let cards = run.rt.block_on(until(&client, project, "three cards", |p| {
        let cards = questions_in_stack_order(p);
        (cards.len() == 3).then_some(cards)
    }));
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the first card", |vcx| {
        bounds(vcx, at(1, 3)).is_some()
    });
    click(&mut vcx, "dock-next");
    pump_until(&mut vcx, "the second card", |vcx| {
        bounds(vcx, at(2, 3)).is_some()
    });
    click(&mut vcx, "composer-input");
    let composer = selected_composer(window, &vcx);
    composer.update(&mut vcx, |c, cx| c.set_text("a draft", cx));
    press(&mut vcx, "2");
    assert_eq!(vcx.read(|cx| composer.read(cx).input_text(cx)), "a draft2");
    assert!(
        !client
            .project(project)
            .unwrap()
            .messages()
            .any(|m| m.message.route == Route::BuilderToLead && m.message.in_reply_to.is_some()),
        "with text in the composer a digit only types"
    );
    composer.update(&mut vcx, |c, cx| c.set_text("", cx));
    vcx.simulate_keystrokes("2");
    let second = cards[1].id;
    pump_for(
        &mut vcx,
        &client,
        ("the second card is answered", WAIT),
        |s| {
            let reply = s.projects.get(&project)?.messages().find(|m| {
                m.message.route == Route::BuilderToLead && m.message.in_reply_to == Some(second)
            })?;
            assert_eq!(reply.message.body, "Later");
            Some(())
        },
    );
    assert!(
        client
            .project(project)
            .unwrap()
            .open_questions()
            .any(|m| m.message.id == cards[0].id),
        "the oldest is still open"
    );
}

#[test]
fn the_answer_button_on_a_questions_post_selects_it_in_the_dock_and_a_digit_answers_it() {
    let mut run = Run::scripted(include_str!(
        "../../x100-orch/tests/scripts-single/questions.toml"
    ));
    let client = run.client();
    let project = run
        .rt
        .block_on(client.request(x100_proto::CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Project".into(),
            },
            settings: None,
        }))
        .unwrap()
        .project;
    run.rt.block_on(seed_request(&client, project));
    run.rt
        .block_on(client.send_chat(project, "Ask me three things", vec![], None))
        .unwrap();
    let cards = run.rt.block_on(until(&client, project, "three cards", |p| {
        let cards = questions_in_stack_order(p);
        (cards.len() == 3).then_some(cards)
    }));
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the first card is on screen", |vcx| {
        bounds(vcx, at(1, 3)).is_some()
    });
    let third_button = leak(format!("answer-{}", cards[2].id));
    pump_until_drawn_scrolling_up(&mut vcx, "thread-list-chat", third_button);
    click(&mut vcx, third_button);
    pump_until(&mut vcx, "the third question is shown", |vcx| {
        bounds(vcx, at(3, 3)).is_some()
    });
    assert!(bounds(&mut vcx, leak(format!("dock-item-{}", cards[2].id))).is_some());
    let _ = window;
    vcx.simulate_keystrokes("1");
    let third = cards[2].id;
    pump_for(
        &mut vcx,
        &client,
        ("the third card is answered", WAIT),
        |s| {
            let reply = s.projects.get(&project)?.messages().find(|m| {
                m.message.route == Route::BuilderToLead && m.message.in_reply_to == Some(third)
            })?;
            assert_eq!(reply.message.body, "Ready");
            Some(())
        },
    );
}

#[test]
fn a_held_command_of_two_hundred_lines_scrolls_inside_a_dock_that_keeps_its_share() {
    let mut run = Run::scripted(STACK_SCRIPT);
    let client = run.client();
    let project = run
        .rt
        .block_on(client.request(x100_proto::CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Fernleaf".into(),
            },
            settings: None,
        }))
        .unwrap()
        .project;
    run.rt
        .block_on(client.send_chat(project, "Hello there", vec![], None))
        .unwrap();
    run.settle(&client, project);
    let action = run.holding_a_command(&client, project, 200);
    let client = run.client();
    let (_window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the command is in the dock", |vcx| {
        bounds(vcx, leak(format!("dock-item-{action}"))).is_some()
            && bounds(vcx, "dock-detail-0").is_some()
    });
    let dock = bounds(&mut vcx, "dock").expect("the dock is drawn");
    let composer = bounds(&mut vcx, "composer-input").expect("the composer is drawn");
    let window_height = gpui::px(900.);
    assert!(
        dock.size.height <= window_height * SHARE,
        "the dock takes {:?} of {window_height:?}",
        dock.size.height
    );
    assert!(
        composer.bottom() <= window_height && composer.top() >= dock.bottom(),
        "the composer stays below the dock and inside the window: {composer:?} {dock:?}"
    );
    let approve = bounds(&mut vcx, "dock-approve").expect("Approve is drawn");
    assert!(
        approve.top() >= dock.top() && approve.bottom() <= dock.bottom(),
        "Approve is visible without scrolling: {approve:?} {dock:?}"
    );
    let header = bounds(&mut vcx, "dock-header").unwrap();
    let body = bounds(&mut vcx, "dock-body").expect("the body is drawn");
    let hidden = bounds(&mut vcx, "dock-detail-199");
    assert!(
        hidden.is_none_or(|b| b.top() > body.bottom()),
        "the last line starts below the body's edge: {hidden:?} {body:?}"
    );

    for _ in 0..40 {
        vcx.simulate_event(gpui::ScrollEvent {
            position: body.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-300.))),
            ..Default::default()
        });
        pump(&mut vcx);
    }
    let last = bounds(&mut vcx, "dock-detail-199").expect("the last line is drawn");
    assert!(
        last.bottom() <= body.bottom() && last.top() >= body.top(),
        "scrolling brings the last line into view: {last:?} {body:?}"
    );
    assert_eq!(bounds(&mut vcx, "dock-header"), Some(header));
    assert_eq!(bounds(&mut vcx, "dock-approve"), Some(approve));
    assert_eq!(bounds(&mut vcx, "dock"), Some(dock));
    assert_eq!(bounds(&mut vcx, "composer-input"), Some(composer));
}

#[test]
fn ten_held_actions_are_one_card_in_a_dock_that_keeps_its_share_of_the_chat() {
    let mut run = Run::scripted(MANY);
    let client = run.client();
    let project = run
        .rt
        .block_on(async {
            let project = client
                .request(x100_proto::CreateProject {
                    source: x100_proto::ProjectSource::New {
                        name: "Fernleaf".into(),
                    },
                    settings: None,
                })
                .await?
                .project;
            client
                .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ()))
                .await?;
            client
                .request(x100_proto::ChangeProjectSetting {
                    project,
                    change: x100_core::project::SettingChange::AskMeAbout(
                        x100_core::action::AskMeAbout::EveryDecision,
                    ),
                })
                .await?;
            client
                .send_chat(project, "Launch Fernleaf\nA landing page.", vec![], None)
                .await?;
            Ok::<_, x100_client::ClientError>(project)
        })
        .expect("the project");
    run.rt
        .block_on(client.wait_for(WAIT, |s| {
            (s.projects.get(&project)?.held_actions().count() == 10).then_some(())
        }))
        .expect("ten calls are held");
    let (_window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the dock reads 1 of 10", |vcx| {
        bounds(vcx, at(1, 10)).is_some()
    });
    let dock = bounds(&mut vcx, "dock").expect("the dock is drawn");
    let composer = bounds(&mut vcx, "composer-input").expect("the composer is drawn");
    assert!(dock.size.height <= gpui::px(900.) * SHARE);
    assert!(composer.top() >= dock.bottom() && composer.bottom() <= gpui::px(900.));
    assert!(
        bounds(&mut vcx, "dock-approve").is_some(),
        "one card, one Approve"
    );
}

#[test]
fn the_chevron_folds_the_card_to_its_header_and_the_fold_is_kept_per_item() {
    let mut o = open_stacked();
    let chat = bounds(&mut o.vcx, "chat-thread").expect("the thread is drawn");
    let open = bounds(&mut o.vcx, "dock").unwrap();
    assert!(o.drawn("dock-body") && o.drawn("dock-approve"));

    click(&mut o.vcx, "dock-fold");
    assert!(!o.drawn("dock-body"), "folded, the body is gone");
    assert!(!o.drawn("dock-approve"), "folded, the actions are gone");
    assert!(o.drawn("dock-header"), "the header stays");
    let folded = bounds(&mut o.vcx, "dock").unwrap();
    assert!(folded.size.height < open.size.height);
    let taller = bounds(&mut o.vcx, "chat-thread").unwrap();
    assert!(
        taller.size.height > chat.size.height,
        "the chat gains the height: {taller:?} {chat:?}"
    );

    click(&mut o.vcx, "dock-next");
    o.shows(2, 3);
    assert!(o.drawn("question-option-1"), "the next item is not folded");
    click(&mut o.vcx, "dock-prev");
    o.shows(1, 3);
    assert!(!o.drawn("dock-body"), "the first item is still folded");
    click(&mut o.vcx, "dock-fold");
    assert!(o.drawn("dock-body"));
}

#[test]
fn an_approval_names_its_time_and_the_open_in_chat_link_of_a_held_row_in_an_agents_thread_selects_it()
 {
    let mut o = open_stacked();
    assert!(o.drawn("dock-time"), "the time is on the card");
    let key = x100_client::stack::items(&o.state(), &Default::default())
        .into_iter()
        .find_map(|i| i.approval().and_then(|a| a.run.clone()))
        .expect("a held call names its run");
    let main = o.main();
    main.update(&mut o.vcx, |m, cx| {
        m.follow(x100_app::tabs::Open::Run(key), cx)
    });
    let pane: Entity<ThreadPane> = o.vcx.read(|cx| {
        let run = main
            .read(cx)
            .shown_view::<RunView>()
            .expect("the run's tab");
        run.read(cx).pane().clone()
    });
    let held_row = |vcx: &VisualTestContext| -> Option<usize> {
        let shown: Vec<ItemShown> = vcx.read(|cx| pane.read(cx).items_shown(cx));
        shown.iter().rposition(|i| {
            i.kind == "action"
                && i.text.contains("tool schedule ")
                && i.text.ends_with("held for you")
        })
    };
    pump_until(&mut o.vcx, "the held row is in the lead's thread", |vcx| {
        held_row(vcx).is_some()
    });
    let i = held_row(&o.vcx).unwrap();
    o.type_in_composer();
    o.vcx.simulate_keystrokes("alt-up");
    o.shows(1, 3);
    let link = leak(format!("open-in-chat-{i}"));
    pump_until_drawn_scrolling_up(&mut o.vcx, "thread-list-run", link);
    click(&mut o.vcx, link);
    o.shows(3, 3);
    let last = o.stack.last;
    assert!(o.item(last), "the link selected the held post");
}

fn held_call(s: &ProjectState, f: impl Fn(&ToolCall) -> bool) -> Option<x100_core::id::ActionId> {
    s.held_actions()
        .find(|a| matches!(&a.action.request, Request::Tool { call, .. } if f(call)))
        .map(|a| a.action.id)
}

fn asking_every_decision(run: &Run, client: &x100_client::Client) -> x100_core::id::ProjectId {
    let project = run
        .rt
        .block_on(async {
            let project = client
                .request(CreateProject {
                    source: ProjectSource::New {
                        name: "Fernleaf".into(),
                    },
                    settings: None,
                })
                .await?
                .project;
            client
                .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ()))
                .await?;
            Ok::<_, x100_client::ClientError>(project)
        })
        .expect("the project is created");
    run.rt
        .block_on(client.request(ChangeProjectSetting {
            project,
            change: SettingChange::AskMeAbout(AskMeAbout::EveryDecision),
        }))
        .expect("the level is set");
    run.rt.block_on(seed_request(client, project));
    run.rt
        .block_on(client.send_chat(
            project,
            "Launch Fernleaf\nA landing page for Fernleaf, a plant shop, with a waitlist.",
            vec![],
            None,
        ))
        .expect("the first message is sent");
    project
}

#[test]
fn holds_in_the_lead_chat_stay_outside_its_work_group_through_approval_and_denial() {
    let mut run = Run::scripted(SCRIPT);
    let client = run.client();
    let project = asking_every_decision(&run, &client);
    let held_ids = run
        .rt
        .block_on(client.wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            let job = held_call(p, |c| matches!(c, ToolCall::Schedule { .. }))?;
            let raise = held_call(p, |c| matches!(c, ToolCall::Task(TaskOp::Raise { .. })))?;
            Some((job, raise))
        }))
        .expect("two calls are held");
    let (window, mut vcx) = run.open(client.clone());
    let lead_chat = |vcx: &mut VisualTestContext| {
        vcx.read(|cx| {
            window
                .read(cx)
                .unwrap()
                .project(project)?
                .chat
                .read(cx)
                .thread()
        })
    };
    pump_until(&mut vcx, "the lead's chat is drawn", |vcx| {
        lead_chat(vcx).is_some()
    });
    let pane = lead_chat(&mut vcx).unwrap();

    let action = |shown: &[ItemShown], tool: &str| {
        shown
            .iter()
            .filter(|i| i.kind == "action" && i.text.contains(&format!("tool {tool} ")))
            .map(|i| i.text.clone())
            .collect::<Vec<_>>()
    };
    let held = |s: &[ItemShown], tool: &str| {
        let rows = action(s, tool);
        rows.len() == 1 && rows[0].ends_with("held for you")
    };
    shows(&mut vcx, &pane, "both holds show as their own rows", |s| {
        held(s, "schedule") && held(s, "task")
    });
    let shown = items(&vcx, &pane);
    assert!(
        shown
            .iter()
            .filter(|i| i.kind == "work")
            .all(|i| !i.text.contains("held")),
        "{shown:#?}"
    );
    assert!(
        shown.iter().all(|i| !(i.kind == "separator"
            && (i.text.ends_with("started") || i.text.ends_with("ended")))),
        "an ordinary turn draws no separator: {shown:#?}"
    );

    let (job, raise) = held_ids;
    run.rt
        .block_on(client.decide_action(project, job, Decision::Approved))
        .expect("approved");
    shows(&mut vcx, &pane, "the approval shows", |s| {
        let rows = action(s, "schedule");
        rows.len() == 1 && !rows[0].ends_with("held for you") && held(s, "task")
    });
    run.rt
        .block_on(client.decide_action(project, raise, Decision::Denied))
        .expect("denied");
    shows(
        &mut vcx,
        &pane,
        "the denial shows beside the approval",
        |s| {
            let (jobs, raises) = (action(s, "schedule"), action(s, "task"));
            jobs.len() == 1
                && !jobs[0].ends_with("held for you")
                && raises.len() == 1
                && raises[0].ends_with("denied")
        },
    );
}

fn items(vcx: &VisualTestContext, pane: &Entity<ThreadPane>) -> Vec<ItemShown> {
    vcx.read(|cx| pane.read(cx).items_shown(cx))
}

fn shows(
    vcx: &mut VisualTestContext,
    pane: &Entity<ThreadPane>,
    what: &str,
    mut done: impl FnMut(&[ItemShown]) -> bool,
) {
    let until = std::time::Instant::now() + WAIT;
    loop {
        open_folds(vcx, pane);
        let shown = items(vcx, pane);
        if done(&shown) {
            return;
        }
        assert!(
            std::time::Instant::now() < until,
            "timed out waiting until {what}: {shown:#?}"
        );
    }
}

#[test]
fn the_open_in_chat_link_is_not_drawn_in_the_chat_it_would_point_at() {
    let mut o = open_stacked();
    let pane: Entity<ThreadPane> = o.vcx.read(|cx| {
        o.window
            .read(cx)
            .unwrap()
            .project(o.project())
            .unwrap()
            .chat
            .read(cx)
            .thread()
            .expect("the lead chat")
    });
    pump_until(&mut o.vcx, "the held row is in the chat", |vcx| {
        vcx.read(|cx| {
            pane.read(cx)
                .items_shown(cx)
                .iter()
                .any(|i| i.kind == "action" && i.text.ends_with("held for you"))
        })
    });
    let rows: Vec<usize> = o.vcx.read(|cx| {
        pane.read(cx)
            .items_shown(cx)
            .iter()
            .enumerate()
            .filter(|(_, i)| i.kind == "action" && i.text.ends_with("held for you"))
            .map(|(n, _)| n)
            .collect()
    });
    assert!(!rows.is_empty());
    for n in rows {
        assert!(!o.drawn(leak(format!("open-in-chat-{n}"))), "row {n}");
    }
}

#[test]
fn the_thread_link_opens_the_agents_run_in_a_tab_of_its_own() {
    let mut o = open_stacked();
    assert!(o.drawn("dock-thread"));
    click(&mut o.vcx, "dock-thread");
    let main = o.main();
    pump_until(&mut o.vcx, "the run opens", |vcx| {
        vcx.read(|cx| matches!(main.read(cx).shown_item(), Some(Item::Run(_))))
            && bounds(vcx, "thread-list-run").is_some()
    });
}
