mod common;

use common::*;
use gpui::{Entity, VisualTestContext};
use x100_app::team::{ItemShown, ThreadPane};
use x100_core::action::{ActionState, AskMeAbout, Decision, Request};
use x100_core::comment::PostTarget;
use x100_core::fold::ProjectState;
use x100_core::message::Route;
use x100_core::project::SettingChange;
use x100_core::tool::ToolCall;
use x100_proto::{ChangeProjectSetting, CreateProject, ProjectSource};

const SCRIPT: &str = r##"
[harness]
name = "fake-held"

[[model]]
model = "fake-one"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Launch Fernleaf" }
steps = [
  { call = { post = { to = "lead", text = "Fernleaf it is: a waitlist page for a plant shop.", attachments = [], in_reply_to = "{{input:Message}}" } } },
  { call = { write_spec = { spec = "brd", status = "draft", body = "# BRD\n## Launch\n- BRD-1: A waitlist page for Fernleaf, a plant shop." } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

const MANY: &str = r##"
[harness]
name = "fake-many-held"

[[model]]
model = "fake-one"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Lead\n", input_contains = "Launch Fernleaf" }
steps = [
  { call = { post = { to = "lead", text = "Note 1 for the waitlist page.", attachments = [], in_reply_to = "{{input:Message}}" } } },
  { call = { post = { to = "lead", text = "Note 2 for the waitlist page.", attachments = [], in_reply_to = "{{input:Message}}" } } },
  { call = { post = { to = "lead", text = "Note 3 for the waitlist page.", attachments = [], in_reply_to = "{{input:Message}}" } } },
  { call = { post = { to = "lead", text = "Note 4 for the waitlist page.", attachments = [], in_reply_to = "{{input:Message}}" } } },
  { call = { post = { to = "lead", text = "Note 5 for the waitlist page.", attachments = [], in_reply_to = "{{input:Message}}" } } },
  { call = { post = { to = "lead", text = "Note 6 for the waitlist page.", attachments = [], in_reply_to = "{{input:Message}}" } } },
  { call = { post = { to = "lead", text = "Note 7 for the waitlist page.", attachments = [], in_reply_to = "{{input:Message}}" } } },
  { call = { post = { to = "lead", text = "Note 8 for the waitlist page.", attachments = [], in_reply_to = "{{input:Message}}" } } },
  { call = { post = { to = "lead", text = "Note 9 for the waitlist page.", attachments = [], in_reply_to = "{{input:Message}}" } } },
  { call = { post = { to = "lead", text = "Note 10 for the waitlist page.", attachments = [], in_reply_to = "{{input:Message}}" } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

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
fn approve_and_deny_from_the_strip_reach_the_daemon() {
    let mut run = Run::scripted(SCRIPT);
    let client = run.client();
    let project = asking_every_decision(&run, &client);
    let (message, spec) = run
        .rt
        .block_on(client.wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            let message = held_call(p, |c| {
                matches!(
                    c,
                    ToolCall::Post {
                        to: PostTarget::Lead,
                        ..
                    }
                )
            })?;
            let spec = held_call(p, |c| matches!(c, ToolCall::WriteSpec { .. }))?;
            Some((message, spec))
        }))
        .expect("two calls are held");
    let chat_from_ceo =
        |s: &ProjectState| s.messages().any(|m| m.message.route == Route::CeoToBuilder);
    assert!(!chat_from_ceo(&client.project(project).unwrap()));

    let (window, mut vcx) = run.open(client.clone());
    let held = vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .project(project)
            .unwrap()
            .chat
            .read(cx)
            .held()
            .clone()
    });
    pump_until(&mut vcx, "both are in the strip", |vcx| {
        let shown: Vec<_> = vcx.read(|cx| held.read(cx).shown().iter().map(|h| h.id).collect());
        shown.contains(&message) && shown.contains(&spec)
    });
    let at = |vcx: &mut VisualTestContext, id| {
        vcx.read(|cx| held.read(cx).shown().iter().position(|h| h.id == id))
            .expect("in the strip")
    };

    let i = at(&mut vcx, message);
    click(&mut vcx, leak(format!("approve-{i}")));
    let state = |client: &x100_client::Client| client.project(project).unwrap();
    let c = client.clone();
    pump_until(&mut vcx, "the approved call is carried out", move |_| {
        let s = state(&c);
        s.action(message).unwrap().state == ActionState::CarriedOut && chat_from_ceo(&s)
    });
    pump_until(&mut vcx, "it leaves the strip", |vcx| {
        vcx.read(|cx| held.read(cx).shown().iter().all(|h| h.id != message))
    });

    let i = at(&mut vcx, spec);
    click(&mut vcx, leak(format!("deny-{i}")));
    let c = client.clone();
    pump_until(&mut vcx, "the denied call is dropped", move |_| {
        state(&c).action(spec).unwrap().state == ActionState::Denied
    });
    pump_until(&mut vcx, "it leaves the strip", |vcx| {
        vcx.read(|cx| held.read(cx).shown().iter().all(|h| h.id != spec))
    });
    let s = state(&client);
    assert!(
        s.spec(x100_core::spec::SpecKind::Brd).is_none(),
        "the denied specification was not written"
    );
    assert_eq!(
        vcx.read(|cx| held.read(cx).outcome(spec).cloned()),
        None,
        "no error was shown"
    );
}

#[test]
fn many_held_actions_scroll_inside_a_strip_that_keeps_its_share_of_the_chat() {
    let mut run = Run::scripted(MANY);
    let client = run.client();
    let project = asking_every_decision(&run, &client);
    run.rt
        .block_on(client.wait_for(WAIT, |s| {
            (s.projects.get(&project)?.held_actions().count() == 10).then_some(())
        }))
        .expect("ten calls are held");

    let (window, mut vcx) = run.open(client.clone());
    let held = vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .project(project)
            .unwrap()
            .chat
            .read(cx)
            .held()
            .clone()
    });
    pump_until(&mut vcx, "all ten are in the strip", |vcx| {
        vcx.read(|cx| held.read(cx).shown().len()) == 10 && bounds(vcx, "approve-9").is_some()
    });
    let strip = bounds(&mut vcx, "held-actions").expect("the strip is drawn");
    let composer = bounds(&mut vcx, "composer-input").expect("the composer is drawn");
    let window_height = gpui::px(900.);
    assert!(
        strip.size.height <= window_height * x100_app::held::HELD_SHARE,
        "the strip takes {:?} of {window_height:?}",
        strip.size.height
    );
    assert!(
        composer.bottom() <= window_height && composer.top() >= strip.bottom(),
        "the composer stays below the strip and inside the window: {composer:?} {strip:?}"
    );
    let last = bounds(&mut vcx, "approve-9").unwrap();
    assert!(
        last.top() > strip.bottom(),
        "the last card starts below the strip's edge before scrolling: {last:?} {strip:?}"
    );

    for _ in 0..20 {
        vcx.simulate_event(gpui::ScrollEvent {
            position: strip.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-200.))),
            ..Default::default()
        });
        pump(&mut vcx);
    }
    let last = bounds(&mut vcx, "approve-9").unwrap();
    assert!(
        last.bottom() <= strip.bottom() && last.top() >= strip.top(),
        "scrolling the strip brings its last card into view: {last:?} {strip:?}"
    );
    assert_eq!(bounds(&mut vcx, "held-actions"), Some(strip));
    assert_eq!(bounds(&mut vcx, "composer-input"), Some(composer));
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
            let post = held_call(p, |c| {
                matches!(
                    c,
                    ToolCall::Post {
                        to: PostTarget::Lead,
                        ..
                    }
                )
            })?;
            let spec = held_call(p, |c| matches!(c, ToolCall::WriteSpec { .. }))?;
            Some((post, spec))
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
        held(s, "post") && held(s, "write_spec")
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

    let (post, spec) = held_ids;
    run.rt
        .block_on(client.decide_action(project, post, Decision::Approved))
        .expect("approved");
    shows(&mut vcx, &pane, "the approval shows", |s| {
        let rows = action(s, "post");
        rows.len() == 1 && !rows[0].ends_with("held for you") && held(s, "write_spec")
    });
    run.rt
        .block_on(client.decide_action(project, spec, Decision::Denied))
        .expect("denied");
    shows(
        &mut vcx,
        &pane,
        "the denial shows beside the approval",
        |s| {
            let (posts, specs) = (action(s, "post"), action(s, "write_spec"));
            posts.len() == 1
                && !posts[0].ends_with("held for you")
                && specs.len() == 1
                && specs[0].ends_with("denied")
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
        pump(vcx);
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

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}
