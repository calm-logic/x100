mod common;

use common::open::{Open, settled};
use common::*;
use gpui::{Modifiers, MouseButton, Pixels, Point, point, px};
use x100_app::found::{At, FileTarget};
use x100_app::tabs::saved::TabsFolder;
use x100_app::tabs::{self, Item, Tab, TabId};
use x100_app::tasks::TasksView;
use x100_app::viewer::{Body, FileView};
use x100_core::id::TaskId;
use x100_proto::{FileFrom, FoundPath};

fn name(id: TabId) -> &'static str {
    match id {
        TabId::Core(tab) => leak(format!("tab-{}", tab.name())),
        TabId::Item(n) => leak(format!("tab-item-{n}")),
    }
}

fn close_of(id: TabId) -> &'static str {
    leak(format!("{}-close", name(id)))
}

fn icon(tab: Tab) -> &'static str {
    leak(format!("tab-icon-{}", tab.name()))
}

fn file(o: &Open, path: &str, line: Option<u32>) -> tabs::Open {
    tabs::Open::File(FileTarget::Repo {
        project: o.project,
        found: FoundPath {
            path: path.into(),
            from: FileFrom::Main,
        },
        at: line.map(At::Line),
        picked: false,
    })
}

fn order(o: &mut Open) -> Vec<TabId> {
    pump(&mut o.vcx);
    let main = o.main();
    let tabs = o.vcx.read(|cx| main.read(cx).strip().tabs());
    let lefts: Vec<Pixels> = tabs
        .iter()
        .map(|id| {
            bounds(&mut o.vcx, name(*id))
                .unwrap_or_else(|| panic!("{id:?} is not drawn"))
                .left()
        })
        .collect();
    assert!(lefts.is_sorted(), "drawn in their order: {lefts:?}");
    tabs
}

fn shown(o: &Open) -> Option<TabId> {
    let main = o.main();
    o.vcx.read(|cx| main.read(cx).strip().shown())
}

fn open(o: &mut Open, what: tabs::Open) -> TabId {
    o.follow(what);
    pump(&mut o.vcx);
    shown(o).expect("a tab is shown")
}

fn title(o: &Open, id: TabId) -> String {
    let main = o.main();
    o.vcx
        .read(|cx| main.read(cx).title(id).expect("a title").text.clone())
}

fn middle_click(o: &mut Open, at: Point<Pixels>) {
    o.vcx.simulate_mouse_move(at, None, Modifiers::none());
    o.vcx
        .simulate_mouse_down(at, MouseButton::Middle, Modifiers::none());
    o.vcx
        .simulate_mouse_up(at, MouseButton::Middle, Modifiers::none());
    pump(&mut o.vcx);
}

fn press(o: &mut Open, id: TabId) -> Point<Pixels> {
    let at = bounds(&mut o.vcx, name(id)).unwrap();
    let at = point(at.left() + px(8.), at.center().y);
    o.vcx.simulate_mouse_move(at, None, Modifiers::none());
    o.vcx
        .simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    at
}

fn drag_to(o: &mut Open, to: Point<Pixels>) {
    o.vcx
        .simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    pump(&mut o.vcx);
}

fn release(o: &mut Open, at: Point<Pixels>) {
    o.vcx
        .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    pump(&mut o.vcx);
}

fn two_tasks(o: &Open) -> [TaskId; 2] {
    let p = o.state();
    let ids: Vec<TaskId> = p.tasks().take(2).map(|t| t.task.id).collect();
    [ids[0], ids[1]]
}

fn leave_the_text_box(o: &mut Open) {
    o.vcx.update(|window, cx| window.blur(cx));
    pump(&mut o.vcx);
}

fn specs_are_listed(o: &mut Open) {
    pump_until(&mut o.vcx, "main's specs are listed", |vcx| {
        bounds(vcx, "tab-Specs").is_some()
    });
}

fn reopen(o: &mut Open) {
    o.vcx.update(|window, _| window.remove_window());
    o.client = o.run.client();
    (o.window, o.vcx) = o.run.open(o.client.clone());
    pump_until(&mut o.vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-strip").is_some()
    });
}

#[test]
fn a_task_row_opens_the_task_in_its_own_tab_and_the_list_keeps_its_place() {
    let mut o = settled();
    click(&mut o.vcx, "tab-Tasks");
    let list = o.view::<TasksView>();
    let row = o
        .vcx
        .read(|cx| list.read(cx).rows()[0].read(cx).shown().cloned());
    let row = row.expect("the first row");
    click(&mut o.vcx, leak(format!("task-row-{}", row.number)));
    assert_eq!(o.item(), Some(Item::Task(row.id)));
    let id = shown(&o).unwrap();
    assert!(title(&o, id).ends_with(&row.title), "{}", title(&o, id));
    assert!(bounds(&mut o.vcx, "thread-list-task").is_some());

    click(&mut o.vcx, "tab-Tasks");
    assert_eq!(o.view::<TasksView>().entity_id(), list.entity_id());
    click(&mut o.vcx, leak(format!("task-row-{}", row.number)));
    assert_eq!(shown(&o), Some(id), "the same task has one tab");
    assert_eq!(o.items().len(), 1);
    let other = two_tasks(&o).into_iter().find(|t| *t != row.id).unwrap();
    let right = open(&mut o, tabs::Open::Task(other));
    click(&mut o.vcx, "tab-Tasks");
    click(&mut o.vcx, leak(format!("task-row-{}", row.number)));
    assert_eq!(shown(&o), Some(id));
    assert!(order(&mut o).ends_with(&[id, right]));
    click(&mut o.vcx, close_of(id));
    assert_eq!(shown(&o), Some(TabId::Core(Tab::Tasks)));
    assert_eq!(o.view::<TasksView>().entity_id(), list.entity_id());
    assert_eq!(o.items(), [Item::Task(other)]);
}

#[test]
fn a_file_opened_again_goes_to_its_new_line_and_two_of_one_name_say_their_folders() {
    let mut o = settled();
    let dir = o.run.rt.block_on(code_dir(&o.client, o.project));
    let long: String = (1..=400).map(|n| format!("line {n}\n")).collect();
    commit_files(
        &dir,
        &[("one/mod.rs", &long), ("two/mod.rs", "fn two() {}\n")],
        "Two of one name",
    );
    let first = file(&o, "one/mod.rs", Some(3));
    let one = open(&mut o, first);
    assert_eq!(title(&o, one), "mod.rs");
    pump_until(&mut o.vcx, "the file is drawn at its line", |vcx| {
        bounds(vcx, "text-line-3").is_some()
    });
    let view = o.view::<FileView>();
    let second = file(&o, "two/mod.rs", None);
    let two = open(&mut o, second);
    assert_eq!(
        (title(&o, one), title(&o, two)),
        ("one/mod.rs".to_owned(), "two/mod.rs".to_owned())
    );
    let again = file(&o, "one/mod.rs", Some(350));
    assert_eq!(open(&mut o, again), one);
    assert_eq!(o.view::<FileView>().entity_id(), view.entity_id());
    pump_until(&mut o.vcx, "the tab turns to the new line", |vcx| {
        bounds(vcx, "text-line-350").is_some()
    });
    assert!(bounds(&mut o.vcx, "text-line-3").is_none());
}

#[test]
fn an_open_file_shows_what_lands_on_main_where_it_was_scrolled() {
    let mut o = settled();
    let dir = o.run.rt.block_on(code_dir(&o.client, o.project));
    let lines = |word: &str| -> String { (1..=400).map(|n| format!("{word} {n}\n")).collect() };
    commit_files(&dir, &[("notes.txt", &lines("old"))], "Notes");
    let target = file(&o, "notes.txt", Some(200));
    open(&mut o, target);
    pump_until(&mut o.vcx, "the file is drawn", |vcx| {
        bounds(vcx, "text-line-200").is_some()
    });
    let at = bounds(&mut o.vcx, "text-line-200");
    commit_files(&dir, &[("notes.txt", &lines("new"))], "Newer notes");
    o.run
        .rt
        .block_on(o.client.send_chat(o.project, "It landed.", vec![], None))
        .unwrap();
    let view = o.view::<FileView>();
    pump_until(&mut o.vcx, "the new text is shown", |vcx| {
        vcx.read(|cx| match view.read(cx).body() {
            Some(Body::Text(t)) => t.read(cx).line(199) == Some("new 200"),
            _ => false,
        })
    });
    assert_eq!(bounds(&mut o.vcx, "text-line-200"), at);
}

#[test]
fn closing_retraces_visits_and_removes_the_item() {
    let mut o = settled();
    let [a, b] = two_tasks(&o);
    let first = open(&mut o, tabs::Open::Task(a));
    let second = open(&mut o, tabs::Open::Task(b));

    click(&mut o.vcx, name(first));
    let tip = format!("Close {}", title(&o, first));
    icon_with_tip(&mut o.vcx, close_of(first), &tip);
    click(&mut o.vcx, close_of(first));
    assert_eq!(shown(&o), Some(second), "the last task viewed");
    click(&mut o.vcx, close_of(second));
    assert_eq!(shown(&o), Some(TabId::Core(Tab::Tasks)));
    assert_eq!(o.items(), []);
    let main = o.main();
    assert!(o.vcx.read(|cx| main.read(cx).strip().icons().is_empty()));

    let third = open(&mut o, tabs::Open::Task(a));
    click(&mut o.vcx, "tab-Tasks");
    let at = bounds(&mut o.vcx, name(third)).unwrap().center();
    middle_click(&mut o, at);
    assert_eq!(o.items(), []);
    assert_eq!(shown(&o), Some(TabId::Core(Tab::Tasks)), "the shown stays");
}

#[test]
fn a_closed_core_tab_is_an_icon_before_pause_with_its_dot_and_a_click_brings_it_back_in_place() {
    let mut o = settled();
    let before = order(&mut o);
    click(&mut o.vcx, "tab-Tasks");
    click(&mut o.vcx, "tab-Tasks-close");
    assert!(bounds(&mut o.vcx, "tab-Tasks").is_none());
    let drawn = bounds(&mut o.vcx, icon(Tab::Tasks)).expect("its icon");
    let strip = bounds(&mut o.vcx, "tab-strip").unwrap();
    let pause = bounds(&mut o.vcx, "pause").unwrap();
    assert!(strip.right() <= drawn.left() && drawn.right() <= pause.left());
    icon_with_tip(&mut o.vcx, icon(Tab::Tasks), "Tasks");

    let [task, _] = two_tasks(&o);
    let dotted = |o: &mut Open| {
        let icon = bounds(&mut o.vcx, icon(Tab::Tasks)).unwrap();
        let dot = bounds(&mut o.vcx, "tab-changed");
        dot.is_some_and(|d| icon.contains(&d.center()))
    };
    for tab in [Tab::Specs, Tab::Budget, Tab::Log, Tab::Preview] {
        let unseen = leak(format!("tab-{}", tab.name()));
        if bounds(&mut o.vcx, unseen).is_some() {
            click(&mut o.vcx, unseen);
        }
    }
    click(&mut o.vcx, "tab-Log");
    o.run
        .rt
        .block_on(o.client.comment(
            o.project,
            x100_core::comment::Target::Task(task),
            "Something changed.",
            None,
        ))
        .unwrap();
    for _ in 0..400 {
        pump(&mut o.vcx);
        if dotted(&mut o) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(dotted(&mut o), "the icon has the dot");
    click(&mut o.vcx, icon(Tab::Tasks));
    assert_eq!(o.tab(), Some(Tab::Tasks));
    assert_eq!(order(&mut o), before, "back where it was");
    assert!(bounds(&mut o.vcx, icon(Tab::Tasks)).is_none());

    click(&mut o.vcx, "tab-Tasks-close");
    o.follow(tabs::Open::Tab(Tab::Tasks));
    assert_eq!(order(&mut o), before, "what opens it brings it back too");
}

#[test]
fn every_tab_can_be_closed_and_an_icon_brings_one_back() {
    let mut o = settled();
    let tabs = order(&mut o);
    for id in &tabs {
        click(&mut o.vcx, name(*id));
        click(&mut o.vcx, close_of(*id));
    }
    assert_eq!(order(&mut o), []);
    for hidden in ["main-panel", "chat-resize-handle", "tab-strip"] {
        assert!(bounds(&mut o.vcx, hidden).is_none(), "{hidden}");
    }
    let header = bounds(&mut o.vcx, "thread-header").unwrap();
    for id in [icon(Tab::Log), "pause"] {
        let button = bounds(&mut o.vcx, id).unwrap();
        assert!(header.contains(&button.center()));
    }
    click(&mut o.vcx, icon(Tab::Log));
    assert_eq!(order(&mut o), [TabId::Core(Tab::Log)]);
    assert!(bounds(&mut o.vcx, "main-panel").is_some());
    assert!(bounds(&mut o.vcx, "chat-resize-handle").is_some());
    o.vcx
        .simulate_resize(gpui::size(gpui::px(450.), gpui::px(500.)));
    pump(&mut o.vcx);
    click(&mut o.vcx, "tab-Log-close");
    assert!(bounds(&mut o.vcx, "pane-tabs").is_none());
    assert!(bounds(&mut o.vcx, "main-panel").is_none());
    assert!(bounds(&mut o.vcx, "chat-panel").is_some());
    assert!(bounds(&mut o.vcx, "pause").is_some());
    click(&mut o.vcx, icon(Tab::Log));
    assert!(bounds(&mut o.vcx, "main-panel").is_some());
    assert_eq!(o.tab(), Some(Tab::Log));
}

#[test]
fn a_drag_shows_its_place_and_only_moves_the_tab() {
    let mut o = settled();
    let [a, _] = two_tasks(&o);
    let item = open(&mut o, tabs::Open::Task(a));
    specs_are_listed(&mut o);
    click(&mut o.vcx, "tab-Specs");
    let before = order(&mut o);
    let first = bounds(&mut o.vcx, "tab-Specs").unwrap();

    let at = press(&mut o, item);
    drag_to(&mut o, at + point(px(2.), px(0.)));
    assert!(
        bounds(&mut o.vcx, "tab-place").is_none(),
        "a press that barely moves is not a drag"
    );
    let left = point(first.left() + px(2.), at.y);
    drag_to(&mut o, left);
    let place = bounds(&mut o.vcx, "tab-place").expect("where it would land");
    let dragged = bounds(&mut o.vcx, "tab-dragged").expect("the tab being dragged");
    assert_eq!(place.left(), first.left());
    assert_eq!(place.size.width, dragged.size.width);
    let moved = bounds(&mut o.vcx, "tab-Specs").unwrap();
    assert!(moved.left() >= place.right(), "the others make room");
    release(&mut o, left);
    let mut want = before.clone();
    want.retain(|t| *t != item);
    want.insert(0, item);
    assert_eq!(order(&mut o), want);
    assert_eq!(o.tab(), Some(Tab::Specs), "a drag does not select");
    assert!(bounds(&mut o.vcx, "tab-place").is_none());

    let tasks = TabId::Core(Tab::Tasks);
    let last = *want.last().unwrap();
    let end = bounds(&mut o.vcx, name(last)).unwrap().right() + px(60.);
    let at = press(&mut o, tasks);
    drag_to(&mut o, point(end, at.y));
    leave_the_text_box(&mut o);
    o.vcx.simulate_keystrokes("escape");
    release(&mut o, point(end, at.y));
    assert_eq!(order(&mut o), want, "Escape leaves the order as it was");
    assert_eq!(o.tab(), Some(Tab::Specs));

    let at = press(&mut o, tasks);
    drag_to(&mut o, point(end, at.y));
    release(&mut o, point(end, at.y));
    assert_eq!(
        order(&mut o).last(),
        Some(&tasks),
        "a core tab moves as well"
    );
    let at = press(&mut o, tasks);
    release(&mut o, at);
    assert_eq!(o.tab(), Some(Tab::Tasks), "a plain press selects");
}

#[test]
fn tabs_shrink_to_a_readable_width_then_scroll_with_the_shown_one_in_view() {
    let mut o = settled();
    let dir = o.run.rt.block_on(code_dir(&o.client, o.project));
    let paths: Vec<String> = (0..24)
        .map(|n| format!("notes/a-rather-long-file-name-{n}.txt"))
        .collect();
    let files: Vec<(&str, &str)> = paths.iter().map(|p| (p.as_str(), "x\n")).collect();
    commit_files(&dir, &files, "Many files");
    let first = file(&o, &paths[0], None);
    let first = open(&mut o, first);
    let wide = bounds(&mut o.vcx, name(first)).unwrap().size.width;
    let mut last = first;
    for path in &paths[1..] {
        let target = file(&o, path, None);
        last = open(&mut o, target);
        let strip = bounds(&mut o.vcx, "tab-strip").unwrap();
        let tab = bounds(&mut o.vcx, name(last)).unwrap();
        assert!(
            tab.left() >= strip.left() && tab.right() <= strip.right() + px(1.),
            "{path}: {tab:?} in {strip:?}"
        );
    }
    let least = bounds(&mut o.vcx, name(last)).unwrap().size.width;
    assert!(least < wide && least >= px(76.), "{least:?} {wide:?}");
    let strip = bounds(&mut o.vcx, "tab-strip").unwrap();
    assert!(bounds(&mut o.vcx, "tab-Tasks").unwrap().right() < strip.left());
    assert!(
        bounds(&mut o.vcx, "pause").is_some_and(|p| p.left() >= strip.right()),
        "the buttons stay"
    );

    o.follow(tabs::Open::Tab(Tab::Tasks));
    pump(&mut o.vcx);
    assert!(bounds(&mut o.vcx, "tab-Tasks").unwrap().left() >= strip.left());
}

#[test]
fn keys_close_and_turn_tabs_only_outside_a_text_box_and_reach_every_button() {
    let mut o = settled();
    let [a, _] = two_tasks(&o);
    let item = open(&mut o, tabs::Open::Task(a));
    let close = if cfg!(target_os = "macos") {
        "cmd-w"
    } else {
        "ctrl-w"
    };
    click(&mut o.vcx, "composer-input");
    for keys in [close, "ctrl-tab", "ctrl-shift-tab"] {
        o.vcx.simulate_keystrokes(keys);
        pump(&mut o.vcx);
        assert_eq!(shown(&o), Some(item), "{keys} in a text box");
    }
    leave_the_text_box(&mut o);
    let tabs = order(&mut o);
    o.vcx.simulate_keystrokes("ctrl-tab");
    assert_eq!(
        shown(&o),
        tabs.first().copied(),
        "past the last is the first"
    );
    o.vcx.simulate_keystrokes("ctrl-shift-tab");
    assert_eq!(shown(&o), Some(item));
    o.vcx.simulate_keystrokes(close);
    assert_eq!(o.items(), []);
    assert_eq!(shown(&o), tabs.first().copied());

    click(&mut o.vcx, "tab-Budget");
    leave_the_text_box(&mut o);
    let mut reached = false;
    for _ in 0..80 {
        o.vcx.simulate_keystrokes("tab");
        if !o.vcx.update(|window, _| {
            window
                .context_stack()
                .iter()
                .any(|c| c.contains("TabStrip"))
        }) {
            continue;
        }
        let key = gpui::Keystroke::parse("enter").unwrap();
        o.vcx.simulate_event(gpui::KeyDownEvent {
            keystroke: key.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        o.vcx.simulate_event(gpui::KeyUpEvent { keystroke: key });
        pump(&mut o.vcx);
        reached |= o.tab() == Some(Tab::Tasks);
        if reached {
            break;
        }
    }
    assert!(reached, "Tab and Enter show another tab without a mouse");
}

#[test]
fn other_keys_and_other_places_leave_the_tabs_alone() {
    let mut o = settled();
    let [a, _] = two_tasks(&o);
    let item = open(&mut o, tabs::Open::Task(a));
    leave_the_text_box(&mut o);
    for keys in [
        "ctrl-alt-w",
        "ctrl-alt-tab",
        "ctrl-alt-shift-tab",
        "alt-w",
        "ctrl-shift-w",
        "fn-ctrl-w",
        "fn-ctrl-tab",
        "shift-w",
    ] {
        o.vcx.simulate_keystrokes(keys);
        pump(&mut o.vcx);
        assert_eq!(shown(&o), Some(item), "{keys}");
    }
    let rows = o.state().run_rows();
    let lead = o.state().project().unwrap().lead;
    let worker = rows
        .iter()
        .find(|row| row.run.agent != lead)
        .expect("worker run");
    let key = x100_core::thread::ThreadKey::run(worker.run.agent, worker.run.id);
    let run = open(&mut o, tabs::Open::Run(key));
    pump_until(&mut o.vcx, "the run can be written to", |vcx| {
        bounds(vcx, "thread-input").is_some()
    });
    click(&mut o.vcx, "thread-input");
    o.vcx.simulate_keystrokes("ctrl-tab");
    assert_eq!(shown(&o), Some(run), "in the run's own text box");
    click(&mut o.vcx, "tab-Tasks");
    click(&mut o.vcx, "tasks-search");
    for keys in ["ctrl-tab", "ctrl-w", "tab"] {
        o.vcx.simulate_keystrokes(keys);
        pump(&mut o.vcx);
        assert_eq!(o.tab(), Some(Tab::Tasks), "{keys} in the task search");
    }
    let tabs = order(&mut o);
    click(&mut o.vcx, name(item));
    o.vcx.simulate_keystrokes("ctrl-tab");
    let next = tabs.iter().position(|t| *t == item).unwrap() + 1;
    assert_eq!(
        shown(&o),
        Some(tabs[next % tabs.len()]),
        "a press on a tab leaves the box"
    );
}

#[test]
fn a_long_strip_shows_its_open_tab_again_after_a_drag_a_cancel_and_a_second_click() {
    let mut o = settled();
    let dir = o.run.rt.block_on(code_dir(&o.client, o.project));
    let paths: Vec<String> = (0..24).map(|n| format!("notes/file-{n}.txt")).collect();
    let files: Vec<(&str, &str)> = paths.iter().map(|p| (p.as_str(), "x\n")).collect();
    commit_files(&dir, &files, "Many files");
    let mut last = None;
    for path in &paths {
        let target = file(&o, path, None);
        last = Some(open(&mut o, target));
    }
    let last = last.unwrap();
    let tabs = order(&mut o);
    let inactive = tabs[tabs.len() - 2];
    let strip = bounds(&mut o.vcx, "tab-strip").unwrap();
    let far = point(strip.left() + px(2.), strip.center().y);
    let in_view = |o: &mut Open| {
        pump(&mut o.vcx);
        bounds(&mut o.vcx, name(last))
            .is_some_and(|t| t.left() >= strip.left() && t.right() <= strip.right() + px(1.))
    };
    let pull = |o: &mut Open| {
        press(o, inactive);
        for _ in 0..80 {
            drag_to(o, far);
            o.vcx.update(|window, _| window.refresh());
        }
        assert!(!in_view(o), "the strip follows the pointer to its start");
    };
    assert!(in_view(&mut o));
    pull(&mut o);
    o.vcx.simulate_keystrokes("escape");
    assert!(in_view(&mut o), "after a cancel");
    assert_eq!(order(&mut o), tabs);
    release(&mut o, far);

    pull(&mut o);
    release(&mut o, far);
    assert!(in_view(&mut o), "after a drop");
    assert_eq!(shown(&o), Some(last));

    o.vcx.simulate_event(gpui::ScrollEvent {
        position: strip.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(4000.), px(0.))),
        ..Default::default()
    });
    assert!(!in_view(&mut o), "scrolled away by hand");
    let again = file(&o, &paths[23], None);
    o.follow(again);
    assert!(in_view(&mut o), "its link is clicked again");
}

#[test]
fn a_narrow_window_still_reaches_every_tab_icon_and_the_way_back_from_a_run() {
    let mut o = settled();
    let project = o.project;
    o.run
        .rt
        .block_on(o.client.request(x100_proto::PauseProject { project }))
        .unwrap();
    let [a, _] = two_tasks(&o);
    open(&mut o, tabs::Open::Task(a));
    let tabs = order(&mut o);
    let closed: Vec<Tab> = tabs
        .iter()
        .filter_map(|id| match id {
            TabId::Core(Tab::Tasks) | TabId::Item(_) => None,
            TabId::Core(tab) => Some(*tab),
        })
        .collect();
    let main = o.main();
    for tab in &closed {
        main.update(&mut o.vcx, |m, cx| m.close(TabId::Core(*tab), cx));
    }
    let agent = o.state().run_rows().last().unwrap().run.agent;
    for (width, zoom) in [(1400., 1.), (760., 1.), (900., 1.5), (900., 2.)] {
        o.vcx.update(|_, cx| x100_app::zoom::set(cx, zoom));
        o.vcx.simulate_resize(gpui::size(px(width), px(700.)));
        pump(&mut o.vcx);
        if bounds(&mut o.vcx, "pane-tabs").is_some() {
            click(&mut o.vcx, "pane-tabs");
        }
        o.open_agent(agent);
        let run = shown(&o).unwrap();
        let inside = |o: &mut Open, what: &'static str| {
            let b = bounds(&mut o.vcx, what).unwrap_or_else(|| panic!("{what} at {width}"));
            assert!(
                b.right() <= px(width) && b.size.width >= px(10.),
                "{what} at {width}, zoom {zoom}: {b:?}"
            );
            b
        };
        for tab in &closed {
            inside(&mut o, icon(*tab));
        }
        inside(&mut o, "lead-run");
        inside(&mut o, "pause");
        let strip = inside(&mut o, "tab-strip");
        assert!(
            strip.size.width >= px(76.),
            "a tab fits at {width}: {strip:?}"
        );
        inside(&mut o, "thread-title");
        let close = inside(&mut o, close_of(run));
        assert!(
            close.left() >= strip.left() && close.right() <= strip.right() + px(1.),
            "{close:?} in {strip:?} at {width}"
        );
        click(&mut o.vcx, close_of(run));
        assert!(!matches!(o.item(), Some(Item::Run(_))), "at {width}");
        click(&mut o.vcx, icon(closed[0]));
        assert_eq!(o.tab(), Some(closed[0]), "at {width}");
        main.update(&mut o.vcx, |m, cx| m.close(TabId::Core(closed[0]), cx));
    }
}

#[test]
fn uploads_of_one_name_and_their_discussions_are_told_apart() {
    let mut o = settled();
    let upload = |o: &Open, text: &str| {
        let data = text.as_bytes().to_vec();
        let sent = o
            .client
            .upload_file(o.project, "notes.md", "text/markdown", data);
        o.run.rt.block_on(sent).expect("the upload").id
    };
    let (first, second) = (upload(&o, "# One\n"), upload(&o, "# Two\n"));
    pump_until(&mut o.vcx, "both are known", |_| {
        o.client
            .project(o.project)
            .is_some_and(|p| p.file(first).is_some() && p.file(second).is_some())
    });
    let project = o.project;
    let upload = |file| tabs::Open::File(FileTarget::Upload { project, file });
    let names: Vec<String> = [
        upload(first),
        upload(second),
        tabs::Open::Discussion(first),
        tabs::Open::Discussion(second),
    ]
    .into_iter()
    .map(|what| {
        let id = open(&mut o, what);
        title(&o, id)
    })
    .collect();
    let [one, two, about_one, about_two] = &names[..] else {
        panic!("four tabs: {names:?}")
    };
    let mut files = [one.as_str(), two.as_str()];
    files.sort();
    assert_eq!(files, ["notes.md", "notes.md (2)"]);
    assert_eq!(*about_one, format!("About {one}"));
    assert_eq!(*about_two, format!("About {two}"));
}

#[test]
fn a_restart_keeps_order_closed_tabs_items_and_the_shown_one_and_drops_what_is_gone() {
    let mut o = settled();
    let kept = tempfile::tempdir().unwrap();
    let folder = kept.path().join("tabs");
    o.vcx
        .update(|_, cx| cx.set_global(TabsFolder::at(folder.clone())));
    let dir = o.run.rt.block_on(code_dir(&o.client, o.project));
    commit_files(
        &dir,
        &[("stays.txt", "x\n"), ("goes.txt", "x\n")],
        "Two files",
    );
    let [a, _] = two_tasks(&o);
    let task = open(&mut o, tabs::Open::Task(a));
    for path in ["goes.txt", "stays.txt"] {
        let target = file(&o, path, None);
        open(&mut o, target);
    }
    click(&mut o.vcx, "tab-Budget");
    click(&mut o.vcx, "tab-Budget-close");
    specs_are_listed(&mut o);
    let first = bounds(&mut o.vcx, "tab-Specs").unwrap();
    let at = press(&mut o, task);
    let left = point(first.left() + px(2.), at.y);
    drag_to(&mut o, left);
    release(&mut o, left);
    click(&mut o.vcx, name(task));
    let core = |o: &mut Open| -> Vec<TabId> {
        let tabs = order(o);
        tabs.into_iter()
            .filter(|t| matches!(t, TabId::Core(_)))
            .collect()
    };
    let cores = core(&mut o);

    std::fs::remove_file(dir.join("goes.txt")).unwrap();
    commit_files(&dir, &[("other.txt", "x\n")], "One file goes");
    let there = std::process::Command::new("git")
        .args(["cat-file", "-e", "HEAD:goes.txt"])
        .current_dir(&dir)
        .status()
        .unwrap();
    assert!(!there.success(), "the file is off main");

    reopen(&mut o);
    let main = o.main();
    pump_until(&mut o.vcx, "the file that went is dropped", |vcx| {
        vcx.read(|cx| main.read(cx).strip().items().count()) == 2
    });
    assert_eq!(core(&mut o), cores);
    assert_eq!(o.item(), Some(Item::Task(a)), "the shown one is shown");
    assert!(matches!(order(&mut o)[0], TabId::Item(_)), "still first");
    assert!(bounds(&mut o.vcx, icon(Tab::Budget)).is_some());
    assert!(bounds(&mut o.vcx, "thread-list-task").is_some());
    let left: Vec<String> = o
        .items()
        .iter()
        .filter_map(|i| match i {
            Item::File(FileTarget::Repo { found, .. }) => Some(found.path.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(left, ["stays.txt"]);
    let other = folder.join(format!("{}.json", o.project));
    assert!(other.is_file(), "kept per project on this machine");
    let restored = shown(&o).unwrap();
    click(&mut o.vcx, close_of(restored));
    assert!(matches!(
        o.item(),
        Some(Item::File(FileTarget::Repo { found, .. })) if found.path == "stays.txt"
    ));
    let remaining = shown(&o).unwrap();
    click(&mut o.vcx, close_of(remaining));
    assert_eq!(shown(&o), Some(TabId::Core(Tab::Tasks)));
}

#[test]
fn a_late_specs_tab_keeps_the_last_restored_file_fully_in_view() {
    let mut o = settled();
    let kept = tempfile::tempdir().unwrap();
    o.vcx
        .update(|_, cx| cx.set_global(TabsFolder::at(kept.path().to_owned())));
    let dir = o.run.rt.block_on(code_dir(&o.client, o.project));
    std::fs::remove_dir_all(dir.join("specs")).unwrap();
    let paths: Vec<_> = (0..24).map(|n| format!("notes/file-{n}.txt")).collect();
    let files: Vec<_> = paths.iter().map(|p| (p.as_str(), "x\n")).collect();
    commit_files(&dir, &files, "Files without specs");
    for path in &paths {
        let target = file(&o, path, None);
        o.follow(target);
    }
    let last = shown(&o).unwrap();

    reopen(&mut o);
    let in_view = |vcx: &mut gpui::VisualTestContext| {
        let strip = bounds(vcx, "tab-strip").unwrap();
        bounds(vcx, name(last))
            .is_some_and(|tab| tab.left() >= strip.left() && tab.right() <= strip.right() + px(1.))
    };
    pump_until(
        &mut o.vcx,
        "the restored strip has scrolled to the last file",
        in_view,
    );
    assert!(bounds(&mut o.vcx, "tab-Specs").is_none());
    assert!(
        bounds(&mut o.vcx, "tabs-back").is_some(),
        "the strip overflows"
    );
    assert_eq!(shown(&o), Some(last));

    commit_files(&dir, &[("specs/later.md", "# Later\n")], "Specs arrive");
    o.run
        .rt
        .block_on(
            o.client
                .send_chat(o.project, "Specs are on main.", vec![], None),
        )
        .unwrap();
    pump_until(&mut o.vcx, "Specs arrives before the selected tab", |vcx| {
        bounds(vcx, "tab-Specs").is_some()
    });
    assert_eq!(shown(&o), Some(last));
    assert!(in_view(&mut o.vcx), "the restored file stays fully visible");
}

#[test]
fn a_tabs_name_follows_its_task_and_a_hidden_view_is_not_drawn() {
    let mut o = settled();
    let [a, _] = two_tasks(&o);
    let rows = o.state().run_rows();
    let run = rows
        .iter()
        .find(|r| r.run.agent != rows[0].run.agent)
        .unwrap();
    let key = x100_core::thread::ThreadKey::run(run.run.agent, run.run.id);
    open(&mut o, tabs::Open::Run(key));
    let pane = o
        .view::<x100_app::agents::RunView>()
        .read_with(&o.vcx, |r, _| r.pane().clone());
    pump_until(&mut o.vcx, "the run is drawn", |vcx| {
        bounds(vcx, "thread-list-run").is_some()
    });
    let task = open(&mut o, tabs::Open::Task(a));
    let drawn = o.vcx.read(|cx| pane.read(cx).renders());
    let edits = o
        .run
        .rt
        .block_on(o.client.request(x100_proto::UpdateTasks {
            project: o.project,
            items: vec![serde_json::json!({ "task": a, "title": "A better name" })],
        }))
        .expect("the edit is taken");
    assert!(
        matches!(edits[..], [x100_proto::TaskEditResult::Applied(_)]),
        "{edits:?}"
    );
    let main = o.main();
    pump_until(&mut o.vcx, "the tab has the new name", |vcx| {
        vcx.read(|cx| {
            let title = main.read(cx).title(task);
            title.is_some_and(|t| t.text.ends_with("A better name"))
        })
    });
    for _ in 0..20 {
        o.vcx.update(|window, _| window.refresh());
        pump(&mut o.vcx);
    }
    assert_eq!(
        o.vcx.read(|cx| pane.read(cx).renders()),
        drawn,
        "a run in a tab not shown draws nothing"
    );
}

#[test]
fn at_twice_the_size_the_strip_turns_to_every_tab_and_icons_and_pause_stay_in_the_window() {
    let mut o = settled();
    let [a, b] = two_tasks(&o);
    open(&mut o, tabs::Open::Task(a));
    open(&mut o, tabs::Open::Task(b));
    pump(&mut o.vcx);
    assert!(
        bounds(&mut o.vcx, "tabs-on").is_none(),
        "no arrows where every tab fits"
    );
    o.vcx.update(|_, cx| x100_app::zoom::set(cx, 2.));
    let window = gpui::Bounds::new(point(px(0.), px(0.)), gpui::size(px(900.), px(560.)));
    o.vcx.simulate_resize(window.size);
    pump(&mut o.vcx);
    click(&mut o.vcx, "pane-tabs");
    let inside = |o: &mut Open, what: &'static str| {
        let b = bounds(&mut o.vcx, what).unwrap_or_else(|| panic!("{what} is drawn"));
        assert!(
            b.left() >= window.left() && b.right() <= window.right(),
            "{what}: {b:?}"
        );
        b
    };
    let in_strip = |o: &mut Open, id: TabId| {
        let strip = inside(o, "tab-strip");
        let tab = bounds(&mut o.vcx, name(id)).unwrap();
        tab.left() >= strip.left() - px(1.) && tab.right() <= strip.right() + px(1.)
    };
    let tabs = order(&mut o);
    let turn = |o: &mut Open, arrow: &'static str| {
        inside(o, arrow);
        click(&mut o.vcx, arrow);
        pump(&mut o.vcx);
    };
    for _ in 0..tabs.len() {
        turn(&mut o, "tabs-back");
    }
    let mut seen: Vec<TabId> = Vec::new();
    for _ in 0..tabs.len() {
        for id in &tabs {
            if !seen.contains(id) && in_strip(&mut o, *id) {
                seen.push(*id);
            }
        }
        turn(&mut o, "tabs-on");
    }
    assert_eq!(seen, tabs, "the arrows turn through every tab");
    inside(&mut o, "pause");

    let main = o.main();
    let core: Vec<Tab> = (tabs.iter())
        .filter_map(|id| match id {
            TabId::Core(tab) => Some(*tab),
            TabId::Item(_) => None,
        })
        .collect();
    assert_eq!(core.len(), 6);
    for tab in &core {
        main.update(&mut o.vcx, |m, cx| m.close(TabId::Core(*tab), cx));
    }
    pump(&mut o.vcx);
    for tab in &core {
        assert!(inside(&mut o, icon(*tab)).size.width >= px(48.), "{tab:?}");
    }
    inside(&mut o, "lead-run");
    inside(&mut o, "pause");
    assert!(inside(&mut o, "tab-strip").size.width >= px(76.));
    click(&mut o.vcx, icon(Tab::Tasks));
    assert_eq!(o.tab(), Some(Tab::Tasks));
    assert!(in_strip(&mut o, TabId::Core(Tab::Tasks)));
    inside(&mut o, "pause");
    click(&mut o.vcx, "pause");
    let (client, project) = (o.client.clone(), o.project);
    pump_until(&mut o.vcx, "the project is paused", |_| {
        client.project(project).is_some_and(|p| p.is_paused())
    });
}
