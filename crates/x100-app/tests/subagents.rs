mod common;

use common::open::{Open, settled};
use common::*;
use x100_app::agents::RunView;
use x100_app::tabs::{self, Item};
use x100_core::thread::ThreadKey;

fn show(o: &mut Open, indicator: &'static str, key: &ThreadKey) -> &'static str {
    pump_until(&mut o.vcx, "the indicator appears", |vcx| {
        bounds(vcx, indicator).is_some()
    });
    click(&mut o.vcx, indicator);
    assert!(bounds(&mut o.vcx, "subagents-menu").is_some());
    let selector = leak(format!("open-subagent-{key}"));
    let state = o.state();
    let open = state.run(key.run).unwrap().is_open()
        && state
            .live_lease_of(key.run)
            .and_then(|l| state.lease(l))
            .is_some_and(|l| l.state != x100_core::run::LeaseState::Warm);
    assert_eq!(bounds(&mut o.vcx, selector).is_some(), open);
    if !open {
        click(&mut o.vcx, "subagents-more");
    }
    assert!(bounds(&mut o.vcx, selector).is_some());
    selector
}

#[test]
fn a_subagent_opens_its_own_children_and_each_thread_keeps_its_chat() {
    let mut o = settled();
    let state = o.state();
    let (parent, child) = state
        .runs()
        .find_map(|child| {
            let parent = &state.run(child.run.parent?)?.run;
            let root = &state.run(parent.parent?)?.run;
            (state.is_lead(root.agent) && parent.task.is_some() && child.run.task.is_some()).then(
                || {
                    (
                        ThreadKey::run(parent.agent, parent.id),
                        ThreadKey::run(child.run.agent, child.run.id),
                    )
                },
            )
        })
        .expect("three levels of delegation");
    let parent_button = show(&mut o, "subagents-chat", &parent);
    let child_button = leak(format!("open-subagent-{child}"));
    assert!(bounds(&mut o.vcx, child_button).is_none());
    let indicator = bounds(&mut o.vcx, "subagents-chat").unwrap();
    let chat = bounds(&mut o.vcx, "chat-panel").unwrap();
    assert!(indicator.right() <= chat.right() && indicator.left() > chat.center().x);
    o.vcx.simulate_keystrokes("escape");
    pump(&mut o.vcx);
    assert!(bounds(&mut o.vcx, "subagents-menu").is_none());
    let button = show(&mut o, "subagents-chat", &parent);
    assert_eq!(button, parent_button);
    click(&mut o.vcx, button);
    assert_eq!(o.item(), Some(Item::Run(parent.clone())));
    pump_until(
        &mut o.vcx,
        "the task strip and the common composer appear",
        |vcx| bounds(vcx, "thread-task-run").is_some() && bounds(vcx, "thread-input").is_some(),
    );
    let task = bounds(&mut o.vcx, "thread-task-run").unwrap();
    let list = bounds(&mut o.vcx, "thread-list-run").unwrap();
    assert!(task.bottom() <= list.top() + gpui::px(1.));
    click(&mut o.vcx, "thread-input");
    o.vcx.simulate_input("Parent draft");
    let first = o.view::<RunView>();
    first.read_with(&o.vcx, |view, cx| {
        assert_eq!(view.composer().read(cx).input_text(cx), "Parent draft")
    });
    let button = show(&mut o, "subagents-run", &child);
    assert!(bounds(&mut o.vcx, parent_button).is_none());
    click(&mut o.vcx, button);
    assert_eq!(o.item(), Some(Item::Run(child.clone())));
    let second = o.view::<RunView>();
    assert_ne!(first, second);
    click(&mut o.vcx, "thread-input");
    o.vcx.simulate_input("Child draft");
    o.follow(tabs::Open::Run(parent.clone()));
    pump(&mut o.vcx);
    assert_eq!(o.view::<RunView>(), first);
    first.read_with(&o.vcx, |view, cx| {
        assert_eq!(view.draft(cx), "Parent draft")
    });
    let button = show(&mut o, "subagents-run", &child);
    click(&mut o.vcx, button);
    assert_eq!(o.view::<RunView>(), second);
    second.read_with(&o.vcx, |view, cx| assert_eq!(view.draft(cx), "Child draft"));
    assert_eq!(
        o.items()
            .iter()
            .filter(|i| matches!(i, Item::Run(_)))
            .count(),
        2
    );
    click(&mut o.vcx, "thread-task-run");
    let task = state.run(child.run).unwrap().run.task.unwrap();
    assert_eq!(o.item(), Some(Item::Task(task)));

    o.vcx.update(|_, cx| x100_app::zoom::set(cx, 2.));
    o.vcx
        .simulate_resize(gpui::size(gpui::px(900.), gpui::px(560.)));
    pump(&mut o.vcx);
    click(&mut o.vcx, "pane-lead");
    let button = show(&mut o, "subagents-chat", &parent);
    let indicator = bounds(&mut o.vcx, "subagents-chat").unwrap();
    let dock = bounds(&mut o.vcx, "dock-header").unwrap();
    assert!(indicator.bottom() <= dock.top());
    assert!(bounds(&mut o.vcx, "dock-body").unwrap().size.height >= gpui::px(44.));
    let menu = bounds(&mut o.vcx, "subagents-menu").unwrap();
    assert!(menu.top() >= gpui::px(0.) && menu.bottom() <= gpui::px(560.));
    assert!(menu.left() >= gpui::px(0.) && menu.right() <= gpui::px(900.));
    click(&mut o.vcx, button);
    assert_eq!(o.view::<RunView>(), first);
    assert_eq!(
        first.read_with(&o.vcx, |view, cx| view.draft(cx)),
        "Parent draft"
    );
    let strip = bounds(&mut o.vcx, "thread-task-run").unwrap();
    let input = bounds(&mut o.vcx, "thread-input").unwrap();
    assert!(strip.bottom() < input.top() && input.bottom() <= gpui::px(560.));
    click(&mut o.vcx, "thread-task-run");
    assert_eq!(
        o.item(),
        state.run(parent.run).unwrap().run.task.map(Item::Task)
    );
}
