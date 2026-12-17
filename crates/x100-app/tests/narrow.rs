mod common;

use common::*;
use gpui::{
    Bounds, Modifiers, MouseButton, Pixels, ScrollDelta, ScrollEvent, VisualTestContext, point, px,
    size,
};
use x100_app::found::FileTarget;
use x100_app::tabs::{Item, Open, Tab};
use x100_app::zoom;
use x100_core::id::{MessageId, ProjectId};
use x100_core::message::Route;
use x100_proto::{CreateProject, FileFrom, FoundPath};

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

#[track_caller]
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

fn scroll_into(vcx: &mut VisualTestContext, list: &'static str, item: &'static str) {
    pump_until(vcx, item, |vcx| {
        let (list, item) = (drawn(vcx, list), drawn(vcx, item));
        if list.contains(&item.center()) {
            return true;
        }
        vcx.simulate_event(ScrollEvent {
            position: list.center(),
            delta: ScrollDelta::Pixels(point(px(0.), list.center().y - item.center().y)),
            ..Default::default()
        });
        false
    });
}

#[track_caller]
fn drag_divider(vcx: &mut VisualTestContext, selector: &'static str, x: Pixels) {
    let from = drawn(vcx, selector).center();
    let to = point(x, from.y);
    vcx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    pump(vcx);
}

#[track_caller]
fn narrowest_chat(vcx: &mut VisualTestContext) {
    drag_divider(vcx, "chat-resize-handle", px(0.));
    let width = f32::from(drawn(vcx, "chat-panel").size.width);
    assert!(
        (width - f32::from(zoom::px(CHAT))).abs() <= 2.,
        "the chat is {width} wide"
    );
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

fn resize(vcx: &mut VisualTestContext, w: f32, h: f32, z: f32) {
    vcx.simulate_resize(size(px(w), px(h)));
    vcx.update(|_, cx| zoom::set(cx, z));
    pump(vcx);
}

#[test]
fn projects_scroll_between_pinned_controls_and_open_the_current_selection() {
    let mut run = Run::start();
    run.cx = real_text();
    let client = run.client();
    run.rt.block_on(async {
        for n in 1..=12 {
            client
                .request(CreateProject {
                    source: x100_proto::ProjectSource::New {
                        name: format!("Project {n:02}"),
                    },
                    settings: None,
                })
                .await
                .unwrap();
        }
        client
            .wait_for(WAIT, |s| (s.daemon.projects().count() == 12).then_some(()))
            .await
            .unwrap();
    });
    let (window, mut vcx) = run.open(client);
    resize(&mut vcx, 900., 560., 2.);
    let (selected, last) = vcx.read(|cx| {
        let shell = window.read(cx).unwrap();
        let selected = shell.session().read(cx).selected().unwrap();
        let lines = shell.sidebar().read(cx).lines(cx);
        let current = lines.iter().find(|line| line.id == selected).unwrap();
        (current.name.clone(), lines.last().unwrap().name.clone())
    });
    let composer = selected_composer(window, &vcx);
    click(&mut vcx, "pane-projects");
    let pinned = ["new-project", "daemon-settings-open"];
    let before = pinned.map(|control| {
        in_window(&mut vcx, control);
        drawn(&mut vcx, control)
    });
    let tail = leak(format!("project-{last}"));
    assert!(drawn(&mut vcx, tail).top() >= drawn(&mut vcx, "project-list").bottom());
    scroll_into(&mut vcx, "project-list", tail);
    in_window(&mut vcx, tail);
    assert_eq!(pinned.map(|id| drawn(&mut vcx, id)), before);
    click(&mut vcx, "daemon-settings-open");
    in_window(&mut vcx, "daemon-settings-close");
    click(&mut vcx, "daemon-settings-close");

    let current = leak(format!("project-{selected}"));
    scroll_into(&mut vcx, "project-list", current);
    click(&mut vcx, current);
    assert!(bounds(&mut vcx, "project-list").is_none());
    vcx.simulate_input("draft");
    pump(&mut vcx);
    assert_eq!(vcx.read(|cx| composer.read(cx).input_text(cx)), "draft");

    click(&mut vcx, "pane-projects");
    let orb = leak(format!("project-orb-{selected}"));
    scroll_into(&mut vcx, "project-list", current);
    assert!(bounds(&mut vcx, orb).is_none());
    click(&mut vcx, current);
    in_window(&mut vcx, "composer-input");
    assert!(bounds(&mut vcx, "project-list").is_none());
    assert_eq!(vcx.read(|cx| composer.read(cx).input_text(cx)), "draft");

    click(&mut vcx, "pane-projects");
    scroll_into(&mut vcx, "project-list", tail);
    click(&mut vcx, tail);
    in_window(&mut vcx, "composer-input");
    assert!(bounds(&mut vcx, "project-list").is_none());
    assert_eq!(
        vcx.read(|cx| window.read(cx).unwrap().title().to_owned()),
        format!("x100 · {last}")
    );
}

#[test]
fn the_first_message_keeps_lead_visible_after_a_tab_opened_while_unstarted() {
    let mut run = Run::start();
    let client = run.client();
    let (window, mut vcx) = run.open(client.clone());
    resize(&mut vcx, 900., 560., 2.);
    new_from_picker(&mut vcx, "First message");
    let project = vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .session()
            .read(cx)
            .selected()
            .unwrap()
    });
    window
        .update(&mut vcx, |shell, _, cx| {
            shell.follow(project, Open::Tab(Tab::Settings), cx)
        })
        .unwrap();
    pump(&mut vcx);
    assert!(bounds(&mut vcx, "pane-tabs").is_none());
    click(&mut vcx, "composer-input");
    vcx.simulate_input("Start here");
    pump(&mut vcx);
    click(&mut vcx, "send");
    assert_eq!(builder_said(&mut vcx, &client, project, "Start here"), None);
    pump_until(&mut vcx, "the project has tabs", |vcx| {
        bounds(vcx, "pane-tabs").is_some()
    });
    in_window(&mut vcx, "chat-panel");
    assert!(bounds(&mut vcx, "main-panel").is_none());
}

#[test]
fn a_long_reply_keeps_the_caret_and_send_visible_while_editing_and_resizing() {
    let (mut run, client, project, asked) = three_questions();
    let (window, mut vcx) = run.open(client.clone());
    resize(&mut vcx, 900., 560., 2.);
    let composer = selected_composer(window, &vcx);
    let draft = (1..=20)
        .map(|n| format!("Reply detail {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    click(&mut vcx, "composer-input");
    vcx.update(|_, cx| composer.update(cx, |c, cx| c.set_text(&draft, cx)));
    pump_until(&mut vcx, "the caret is visible at the end", |vcx| {
        vcx.read(|cx| composer.read(cx).caret_is_visible(cx))
    });
    for control in [
        "dock-body",
        "composer-draft",
        "composer-actions",
        "add-files",
        "send",
    ] {
        in_window(&mut vcx, control);
    }
    let send = drawn(&mut vcx, "send");
    assert!(
        drawn(&mut vcx, "composer-draft").bottom() <= drawn(&mut vcx, "composer-actions").top()
    );

    for _ in 0..16 {
        vcx.simulate_keystrokes("up");
        pump(&mut vcx);
        assert!(vcx.read(|cx| composer.read(cx).caret_is_visible(cx)));
        assert_eq!(drawn(&mut vcx, "send"), send);
    }
    for _ in 0..16 {
        vcx.simulate_keystrokes("down");
        pump(&mut vcx);
        assert!(vcx.read(|cx| composer.read(cx).caret_is_visible(cx)));
    }
    vcx.simulate_keystrokes("end");
    vcx.simulate_input(" edited");
    pump(&mut vcx);
    let edited = format!("{draft} edited");
    for (w, h, z) in [(1400., 900., 1.5), (900., 560., 2.)] {
        resize(&mut vcx, w, h, z);
        assert_eq!(vcx.read(|cx| composer.read(cx).input_text(cx)), edited);
        assert!(vcx.read(|cx| composer.read(cx).caret_is_visible(cx)));
        in_window(&mut vcx, "send");
    }
    click(&mut vcx, "send");
    assert_eq!(
        builder_said(&mut vcx, &client, project, &format!("free-form: {edited}")),
        Some(asked[0])
    );
}

#[test]
fn zoom_and_resize_keep_the_panes_and_question_reply_reachable() {
    let (mut run, client, project, asked) = three_questions();
    let (window, mut vcx) = run.open(client.clone());

    resize(&mut vcx, 1400., 900., 1.);
    let composer = selected_composer(window, &vcx);
    drag_divider(&mut vcx, "sidebar-resize-handle", px(245.));
    narrowest_chat(&mut vcx);
    let before = drawn(&mut vcx, "chat-resize-handle");
    let sidebar = drawn(&mut vcx, "sidebar-resize-handle");
    click(&mut vcx, "composer-input");
    vcx.simulate_input("draft");
    pump(&mut vcx);

    for (w, h) in [(1400., 900.), (900., 560.)] {
        for z in [1., 1.5, 2.] {
            resize(&mut vcx, w, h, z);
            let compact = w / z < 710.;
            assert_eq!(bounds(&mut vcx, "compact-panes").is_some(), compact);
            for control in ["chat-panel", "dock-fold", "composer-input", "send"] {
                in_window(&mut vcx, control);
            }
            let (dock, input) = (drawn(&mut vcx, "dock"), drawn(&mut vcx, "composer-input"));
            assert!(dock.bottom() <= input.top(), "{dock:?} covers {input:?}");
            if compact {
                for absent in ["sidebar-panel", "main-panel", "chat-resize-handle"] {
                    assert!(bounds(&mut vcx, absent).is_none(), "{absent} is drawn");
                }
                click(&mut vcx, "pane-projects");
                for control in ["project-Project", "new-project", "daemon-settings-open"] {
                    in_window(&mut vcx, control);
                }
                assert!(bounds(&mut vcx, "chat-panel").is_none());
                click(&mut vcx, "pane-tabs");
                in_window(&mut vcx, "main-panel");
                in_window(&mut vcx, "tab-Tasks");
                click(&mut vcx, "tab-Tasks");
                assert!(bounds(&mut vcx, "chat-panel").is_none());
                click(&mut vcx, "pane-lead");
            }
            assert_eq!(vcx.read(|cx| composer.read(cx).input_text(cx)), "draft");
        }
    }

    click(&mut vcx, "pane-projects");
    vcx.simulate_keystrokes("tab");
    pump(&mut vcx);
    press(&mut vcx, "enter");
    in_window(&mut vcx, "chat-panel");
    click(&mut vcx, "pane-projects");
    click(&mut vcx, "daemon-settings-open");
    in_window(&mut vcx, "daemon-settings-modal");
    vcx.simulate_click(point(px(2.), px(2.)), Modifiers::none());
    pump(&mut vcx);
    click(&mut vcx, "new-project");
    in_window(&mut vcx, "project-source-New project");
    vcx.simulate_keystrokes("escape");
    pump(&mut vcx);

    window
        .update(&mut vcx, |shell, _, cx| {
            shell.follow(project, Open::Tab(Tab::Tasks), cx)
        })
        .unwrap();
    pump(&mut vcx);
    in_window(&mut vcx, "main-panel");
    assert!(bounds(&mut vcx, "chat-panel").is_none());
    click(&mut vcx, "pane-lead");

    let main = vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .project(project)
            .unwrap()
            .main
            .clone()
    });
    let file = FileTarget::Repo {
        project,
        found: FoundPath {
            path: "specs/request.md".into(),
            from: FileFrom::Main,
        },
        at: None,
        picked: false,
    };
    for _ in 0..2 {
        main.update(&mut vcx, |m, cx| m.follow(Open::File(file.clone()), cx));
        pump(&mut vcx);
        in_window(&mut vcx, "main-panel");
        assert!(bounds(&mut vcx, "chat-panel").is_none());
        assert_eq!(
            vcx.read(|cx| main.read(cx).shown_item().cloned()),
            Some(Item::File(file.clone()))
        );
        click(&mut vcx, "pane-lead");
        main.update(&mut vcx, |_, cx| cx.notify());
        pump(&mut vcx);
        in_window(&mut vcx, "chat-panel");
    }

    resize(&mut vcx, 1400., 900., 1.);
    assert_eq!(drawn(&mut vcx, "chat-resize-handle"), before);
    assert_eq!(drawn(&mut vcx, "sidebar-resize-handle"), sidebar);
    vcx.simulate_input(" still focused");
    pump(&mut vcx);
    assert_eq!(
        vcx.read(|cx| composer.read(cx).input_text(cx)),
        "draft still focused"
    );
    for _ in 0.."draft still focused".len() {
        vcx.simulate_keystrokes("backspace");
    }
    resize(&mut vcx, 900., 560., 2.);

    scroll_into(&mut vcx, "dock-body", "question-option-2");
    in_window(&mut vcx, "question-option-2");
    click(&mut vcx, "question-option-2");
    assert_eq!(
        builder_said(&mut vcx, &client, project, "Later"),
        Some(asked[0])
    );
    let next = leak(format!("dock-item-{}", asked[1]));
    pump_until(&mut vcx, "the second question is shown", |vcx| {
        bounds(vcx, next).is_some()
    });
    vcx.simulate_input("Use the current plan.");
    pump(&mut vcx);
    in_window(&mut vcx, "send");
    click(&mut vcx, "send");
    assert_eq!(
        builder_said(
            &mut vcx,
            &client,
            project,
            "free-form: Use the current plan."
        ),
        Some(asked[1])
    );
}

#[test]
fn the_project_picker_and_daemon_settings_fit_when_resized_and_zoomed() {
    let mut run = Run::start();
    run.cx = real_text();
    let client = run.client();
    let (_window, mut vcx) = run.open(client.clone());
    for (w, h) in [(1400., 900.), (900., 560.)] {
        for z in [1., 1.5, 2.] {
            resize(&mut vcx, w, h, z);
            if bounds(&mut vcx, "project-picker").is_none() {
                click(&mut vcx, "new-project");
            }
            for control in [
                "project-picker",
                "picker-back",
                "project-picker-input",
                "project-picker-shortcuts",
                "project-source-New project",
                "project-source-Local folder",
                "project-source-Repository",
            ] {
                in_window(&mut vcx, control);
            }
            inside(&mut vcx, "project-picker", "project-picker-shortcuts");
            inside(
                &mut vcx,
                "project-picker-sources",
                "project-source-New project",
            );

            vcx.simulate_input("repos");
            vcx.simulate_keystrokes("enter");
            pump(&mut vcx);
            inside(&mut vcx, "project-picker-sources", "project-source-GitHub");
            in_window(&mut vcx, "project-source-GitHub");
            in_window(&mut vcx, "project-source-GitLab");
            vcx.simulate_keystrokes("backspace");
            pump(&mut vcx);
            click(&mut vcx, "picker-back");
            assert!(bounds(&mut vcx, "project-picker").is_none());

            click(&mut vcx, "daemon-settings-open");
            let nav = if w / z < 720. || h / z < 360. {
                "daemon-settings-compact"
            } else {
                "daemon-settings-sidebar"
            };
            for control in [
                nav,
                "daemon-settings-modal",
                "daemon-settings-search",
                "daemon-settings-close",
                "daemon-category-agents",
                "daemon-category-app",
            ] {
                in_window(&mut vcx, control);
            }
            if nav == "daemon-settings-sidebar" {
                click(&mut vcx, "daemon-settings-search");
            }
            vcx.simulate_input("desktop notifications");
            pump(&mut vcx);
            in_window(&mut vcx, "daemon-search-clear");
            inside(
                &mut vcx,
                "daemon-settings-page",
                "daemon-desktop_notifications-switch",
            );
            click(&mut vcx, "daemon-search-clear");
            click(&mut vcx, "daemon-category-app");
            inside(
                &mut vcx,
                "daemon-settings-page",
                "daemon-desktop_notifications-switch",
            );
            if z == 2. {
                vcx.simulate_keystrokes("escape");
                pump(&mut vcx);
            } else {
                click(&mut vcx, "daemon-settings-close");
            }
            assert!(bounds(&mut vcx, "daemon-settings-modal").is_none());
        }
    }

    click(&mut vcx, "new-project");
    new_from_picker(&mut vcx, "Compact fixture");
    assert!(client.with_state(|state| {
        state
            .projects
            .values()
            .any(|p| p.project().is_some_and(|p| p.name() == "Compact fixture"))
    }));
}

#[test]
fn escape_closes_settings_from_every_category_wide_and_compact() {
    let mut run = Run::start();
    run.cx = real_text();
    let client = run.client();
    let (_window, mut vcx) = run.open(client);
    pump_until(&mut vcx, "the sidebar is drawn", |vcx| {
        bounds(vcx, "daemon-settings-open").is_some()
    });
    if bounds(&mut vcx, "project-picker").is_some() {
        click(&mut vcx, "picker-back");
    }
    for (w, h, z, form) in [
        (1400., 900., 1., "daemon-settings-sidebar"),
        (900., 560., 2., "daemon-settings-compact"),
    ] {
        resize(&mut vcx, w, h, z);
        for category in [
            "agents",
            "windows",
            "room",
            "scheduling",
            "stuck",
            "sandbox",
            "decision",
            "app",
        ] {
            let button = leak(format!("daemon-category-{category}"));
            for then in [None, Some("tab"), Some("shift-tab")] {
                click(&mut vcx, "daemon-settings-open");
                in_window(&mut vcx, form);
                click(&mut vcx, "daemon-settings-search");
                click(&mut vcx, button);
                if let Some(key) = then {
                    press(&mut vcx, key);
                }
                press(&mut vcx, "escape");
                assert!(
                    bounds(&mut vcx, "daemon-settings-modal").is_none(),
                    "Escape closes {form} from {category} after {then:?}"
                );
            }
        }
    }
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
        for control in ["model-picker", "send", "composer-resize", "send-apart"] {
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
    vcx.simulate_resize(size(px(900.), zoom::px(1100.)));
    let question = client.with_state(|s| {
        let asked = s.projects[&project].message(asked[0]).unwrap();
        leak(format!("answers: {}", asked.message.body))
    });
    pump_until(&mut vcx, "the answer names its question", |vcx| {
        bounds(vcx, question).is_some()
    });
    inside(&mut vcx, "chat-panel", question);
    assert!(
        drawn(&mut vcx, question).size.height < zoom::px(24.),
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
    assert!(
        tops.iter().all(|y| (*y - tops[0]).abs() <= px(0.5)),
        "one row: {tops:?}"
    );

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

fn short_approval(vcx: &mut VisualTestContext, kind: &'static str) {
    for zoom in [1.5, 2.] {
        resize(vcx, 900., 560., zoom);
        pump_until(vcx, "the dock shows the approval", |vcx| {
            bounds(vcx, kind).is_some()
        });
        for control in [kind, "dock-fold", "dock-body", "composer-actions"] {
            in_window(vcx, control);
        }
        inside(vcx, "dock-body", "dock-approval-request");
        let body = drawn(vcx, "dock-body");
        assert!(
            body.size.height >= px(60. * zoom),
            "the approval body is only {body:?}"
        );
    }
}

fn approval_controls(vcx: &mut VisualTestContext) {
    let body = drawn(vcx, "dock-body");
    vcx.simulate_event(ScrollEvent {
        position: body.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-4000.))),
        ..Default::default()
    });
    pump(vcx);
    inside(vcx, "dock-body", "dock-actions");
    for control in ["dock-approve", "dock-deny"] {
        in_window(vcx, control);
    }
}

#[test]
fn a_held_command_shows_its_contents_before_decision_controls_in_a_short_window() {
    let mut run = Run::scripted(STACK_SCRIPT);
    run.cx = real_text();
    let client = run.client();
    let project = run
        .rt
        .block_on(client.request(CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Short approval".into(),
            },
            settings: None,
        }))
        .unwrap()
        .project;
    run.rt
        .block_on(client.send_chat(project, "Hello there", vec![], None))
        .unwrap();
    run.settle(&client, project);
    let action = run.holding_a_command(&client, project, 24);
    let client = run.client();
    let (window, mut vcx) = run.open(client.clone());
    short_approval(&mut vcx, "dock-kind-approval");
    assert!(drawn(&mut vcx, "dock-actions").top() >= drawn(&mut vcx, "dock-body").bottom());
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    click(&mut vcx, "composer-input");
    vcx.simulate_keystrokes("alt-y");
    pump(&mut vcx);
    let is_held = || {
        client
            .project(project)
            .unwrap()
            .held_actions()
            .any(|a| a.action.id == action)
    };
    assert!(is_held(), "the hidden approval controls accepted Alt+Y");
    assert!(bounds(&mut vcx, "dock-working").is_none());

    scroll_into(&mut vcx, "dock-body", "dock-detail-0");
    in_window(&mut vcx, "dock-detail-0");
    let dock = vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .project(project)
            .unwrap()
            .chat
            .read(cx)
            .dock()
            .clone()
    });
    let error = x100_client::ClientError::Rpc(x100_proto::RpcError::new(
        x100_proto::ErrorCode::Internal,
        "A problem applying this decision. ".repeat(20),
    ));
    dock.update(&mut vcx, |d, cx| d.decided(action, Err(error), cx));
    pump(&mut vcx);
    approval_controls(&mut vcx);
    let error = drawn(&mut vcx, "dock-error");
    assert!(error.bottom() <= drawn(&mut vcx, "dock-actions").top());
    assert!(error.bottom() > drawn(&mut vcx, "dock-body").top());
    vcx.simulate_keystrokes("alt-n");
    pump_until(&mut vcx, "the visible shortcut denies the command", |_| {
        !is_held()
    });
}

#[test]
fn a_held_merge_keeps_its_review_and_decision_controls_reachable_after_the_context() {
    let (mut run, client, project, _) = held_merge();
    run.cx = real_text();
    let action = client
        .project(project)
        .unwrap()
        .held_actions()
        .find(|a| matches!(a.action.request, x100_core::action::Request::Merge { .. }))
        .unwrap()
        .action
        .id;
    let (_window, mut vcx) = run.open(client.clone());
    short_approval(&mut vcx, "dock-kind-merge");
    approval_controls(&mut vcx);
    inside(&mut vcx, "dock-body", "dock-review");
    click(&mut vcx, "dock-deny");
    pump_until(&mut vcx, "the merge is sent back", |_| {
        client
            .project(project)
            .unwrap()
            .held_actions()
            .all(|a| a.action.id != action)
    });
}
