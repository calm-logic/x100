mod common;

use std::path::Path;

use common::*;
use gpui::{
    Entity, ExternalPaths, FileDropEvent, Modifiers, MouseButton, VisualTestContext, WindowHandle,
    point, px,
};
use x100_app::platform::FileDialog;
use x100_app::shell::Shell;
use x100_app::tabs::{Item, MainPanel, Open, Tab};
use x100_client::Client;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, ProjectId};
use x100_core::message::Route;
use x100_core::thread::ThreadKey;

const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0xf8, 0xcf, 0xc0,
    0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0xc9, 0xfe, 0x92, 0xef, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn main_panel(
    window: WindowHandle<Shell>,
    vcx: &VisualTestContext,
    project: ProjectId,
) -> Entity<MainPanel> {
    vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .project(project)
            .unwrap()
            .main
            .clone()
    })
}

fn state(client: &Client, project: ProjectId) -> ProjectState {
    client
        .project(project)
        .expect("the client holds the project")
}

fn role(p: &ProjectState, name: &str) -> AgentId {
    p.agents()
        .find(|a| a.name == name)
        .unwrap_or_else(|| panic!("no agent {name}"))
        .id
}

fn run_tabs(
    vcx: &mut VisualTestContext,
    main: &Entity<MainPanel>,
    project: &ProjectState,
) -> Vec<String> {
    let nodes = x100_client::team_view::tree(project, &Default::default());
    for node in &nodes {
        main.update(vcx, |m, cx| m.follow(Open::Run(node.key()), cx));
    }
    pump(vcx);
    let titles: Vec<String> = vcx.read(|cx| {
        let main = main.read(cx);
        let opened = main.strip().items();
        opened
            .map(|(id, _)| main.title(id).expect("a title").text.clone())
            .collect()
    });
    let labels: Vec<String> = nodes.into_iter().map(|node| node.label).collect();
    assert_eq!(titles, labels, "a tab for each run, named by its task");
    titles
}

fn latest(p: &ProjectState, name: &str) -> ThreadKey {
    let agent = role(p, name);
    ThreadKey::run(agent, p.latest_run(agent).expect("a run").run.id)
}

#[test]
fn the_first_message_starts_work_and_each_run_opens_in_a_tab_of_its_own() {
    let mut run = Run::start();
    let client = run.client();
    run.long_waits(&client);
    let (window, mut vcx) = run.open(client.clone());

    new_from_picker(&mut vcx, "Fernleaf");
    let files = run.daemon.dir.path().join("attach");
    std::fs::create_dir_all(&files).unwrap();
    std::fs::write(files.join("sketch.png"), PNG).unwrap();
    std::fs::write(files.join("notes.md"), "# Notes\nForest greens, maybe.\n").unwrap();
    run.cx.update(|cx| cx.set_global(FileDialog::System));
    let composer = selected_composer(window, &vcx);
    click(&mut vcx, "add-files");
    assert!(run.cx.did_prompt_for_paths(), "the file dialog opened");
    run.cx.simulate_path_prompt_response(|_| None);
    pump(&mut vcx);
    assert!(vcx.read(|cx| composer.read(cx).attachments().is_empty()));
    assert!(bounds(&mut vcx, "composer-error").is_none(), "no error");
    assert!(bounds(&mut vcx, "attach-path").is_none(), "no path field");

    click(&mut vcx, "add-files");
    assert!(
        run.cx.did_prompt_for_paths(),
        "the file dialog opened again"
    );
    let chosen = vec![files.join("sketch.png"), files.join("notes.md")];
    run.cx.simulate_path_prompt_response({
        let chosen = chosen.clone();
        move |_| Some(chosen)
    });
    pump_until(&mut vcx, "both files are chosen", |vcx| {
        vcx.read(|cx| composer.read(cx).attachments().len() == chosen.len())
    });
    assert!(
        client.with_state(|s| s.projects.values().all(|p| p.leases().count() == 0)),
        "no turn runs before the first message"
    );

    let dir = run
        .rt
        .block_on(client.wait_for(WAIT, |s| {
            s.projects
                .values()
                .find_map(|p| p.project()?.code_dir.clone())
        }))
        .expect("the project has its folder");
    commit_files(&dir, &[("specs/brief.md", FERNLEAF_SPEC)], "The brief");
    click(&mut vcx, "composer-input");
    vcx.simulate_input(
        "Launch Fernleaf\nA landing page for Fernleaf, a plant shop, with a waitlist.",
    );
    vcx.simulate_keystrokes("enter");
    pump(&mut vcx);
    let (project, first) = pump_for(
        &mut vcx,
        &client,
        ("the first message is sent", WAIT),
        |s| {
            s.projects.iter().find_map(|(id, p)| {
                p.messages()
                    .find(|m| m.message.route == Route::BuilderToLead)
                    .map(|m| (*id, m.message.clone()))
            })
        },
    );
    assert!(
        first.body.starts_with("Launch Fernleaf\nA landing page"),
        "{}",
        first.body
    );
    let p = state(&client, project);
    let sent: Vec<_> = first
        .attachments
        .iter()
        .map(|f| {
            let f = &p.file(*f).unwrap().file;
            (f.name.clone(), f.media_type.clone(), f.size)
        })
        .collect();
    assert_eq!(
        sent,
        [
            (
                "sketch.png".to_owned(),
                "image/png".to_owned(),
                PNG.len() as u64
            ),
            ("notes.md".to_owned(), "text/markdown".to_owned(), 30),
        ],
        "the files went with it"
    );
    run.settle(&client, project);
    let named: Vec<String> = first
        .attachments
        .iter()
        .map(|f| format!("{} ({f})", p.file(*f).unwrap().file.name))
        .collect();
    let line = format!(
        "- The builder: Launch Fernleaf\n  A landing page for Fernleaf, a plant shop, with a \
         waitlist. [attached: {}]",
        named.join(", ")
    );
    let lead = state(&client, project).project().unwrap().lead;
    let packs: Vec<String> = run
        .rt
        .block_on(x100_client::thread_view::read_agent_items(
            &client, project, lead,
        ))
        .expect("the project lead's threads")
        .into_iter()
        .filter_map(|e| match e.body {
            x100_core::thread::ItemBody::Input {
                kind:
                    x100_core::thread::InputKind::StartPack
                    | x100_core::thread::InputKind::InitialContext,
                text,
                ..
            } => Some(text),
            _ => None,
        })
        .collect();
    assert!(
        packs.iter().any(|s| s.contains(&line)),
        "the project lead's start pack names the files by their ids, {line:?}: {packs:#?}"
    );
    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Tasks").is_some()
    });

    let chat_before = bounds(&mut vcx, "chat-panel").expect("chat panel");
    let handle = bounds(&mut vcx, "chat-resize-handle").expect("resize handle");
    let drag_start = handle.center();
    let drag_right = point(drag_start.x + px(120.), drag_start.y);
    vcx.simulate_mouse_down(drag_start, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(drag_right, Some(MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_up(drag_right, MouseButton::Left, Modifiers::none());
    pump(&mut vcx);
    let chat_wider = bounds(&mut vcx, "chat-panel").expect("wider chat panel");
    assert!(
        chat_wider.size.width > chat_before.size.width + px(80.),
        "dragging right should widen chat: {chat_before:?} -> {chat_wider:?}"
    );
    let handle_moved = bounds(&mut vcx, "chat-resize-handle").expect("moved resize handle");
    let drag_left = point(handle_moved.center().x - px(200.), handle_moved.center().y);
    vcx.simulate_mouse_down(handle_moved.center(), MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(drag_left, Some(MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_up(drag_left, MouseButton::Left, Modifiers::none());
    pump(&mut vcx);
    let chat_narrower = bounds(&mut vcx, "chat-panel").expect("narrower chat panel");
    assert!(
        chat_narrower.size.width < chat_before.size.width - px(40.),
        "dragging left should narrow chat: {chat_before:?} -> {chat_narrower:?}"
    );
    let handle_now = bounds(&mut vcx, "chat-resize-handle").expect("resize handle");
    vcx.simulate_event(gpui::MouseDownEvent {
        position: handle_now.center(),
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    vcx.simulate_mouse_up(handle_now.center(), MouseButton::Left, Modifiers::none());
    pump(&mut vcx);
    let chat_reset = bounds(&mut vcx, "chat-panel").expect("reset chat panel");
    assert!(
        (chat_reset.size.width - chat_before.size.width).abs() < px(2.),
        "double-click should reset chat width: {chat_before:?} vs {chat_reset:?}"
    );

    let main = main_panel(window, &vcx, project);
    let unseen = vcx.read(|cx| main.read(cx).unseen().clone());
    assert!(
        unseen.contains(&Tab::Budget) && unseen.contains(&Tab::Log),
        "{unseen:?}"
    );
    assert!(!unseen.contains(&Tab::Tasks), "the tab shown at first");
    click(&mut vcx, "tab-Usage");
    let (open, unseen) = vcx.read(|cx| (main.read(cx).open_tab(), main.read(cx).unseen().clone()));
    assert_eq!(open, Some(Tab::Budget));
    assert!(
        !unseen.contains(&Tab::Budget) && unseen.contains(&Tab::Log),
        "{unseen:?}"
    );
    let p = state(&client, project);
    assert!(run_tabs(&mut vcx, &main, &p).len() > 1);

    let initial_sidebar = vcx.read(|cx| window.read(cx).unwrap().sidebar_width());
    let handle = bounds(&mut vcx, "sidebar-resize-handle").expect("sidebar resize handle");
    vcx.simulate_mouse_down(
        handle.center(),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    vcx.simulate_mouse_move(
        gpui::point(handle.center().x + gpui::px(60.), handle.center().y),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    vcx.simulate_mouse_up(
        gpui::point(handle.center().x + gpui::px(60.), handle.center().y),
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    pump(&mut vcx);
    let widened_sidebar = vcx.read(|cx| window.read(cx).unwrap().sidebar_width());
    assert!(
        widened_sidebar > initial_sidebar + 40.,
        "sidebar did not resize: {initial_sidebar} -> {widened_sidebar}"
    );
    let handle = bounds(&mut vcx, "sidebar-resize-handle").expect("sidebar resize handle");
    vcx.simulate_event(gpui::MouseDownEvent {
        position: handle.center(),
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    vcx.simulate_mouse_up(handle.center(), MouseButton::Left, Modifiers::none());
    pump(&mut vcx);
    assert!(
        (vcx.read(|cx| window.read(cx).unwrap().sidebar_width()) - initial_sidebar).abs() < 1.,
        "double-clicking the sidebar handle resets its width"
    );

    let question = state(&client, project)
        .open_questions()
        .next()
        .expect("a question")
        .message
        .id;
    run.rt
        .block_on(client.send_chat(project, "Forest greens.", vec![], Some(question)))
        .expect("the answer reached the daemon");
    run.settle(&client, project);
    let p = state(&client, project);
    let marketing = latest(&p, "Marketing");
    main.update(&mut vcx, |m, cx| m.follow(Open::Agent(marketing.agent), cx));
    let shown = |vcx: &VisualTestContext| vcx.read(|cx| main.read(cx).shown_item().cloned());
    assert_eq!(
        shown(&vcx),
        Some(Item::Run(marketing)),
        "the newly minted agent's run"
    );
    assert_run_fills_the_view(&mut vcx);
    for name in ["Tech", "Backend", "Migrations"] {
        let run = latest(&p, name);
        main.update(&mut vcx, |m, cx| m.follow(Open::Agent(run.agent), cx));
        assert_eq!(shown(&vcx), Some(Item::Run(run)));
        assert_run_fills_the_view(&mut vcx);
        assert!(bounds(&mut vcx, "stop-agent").is_none(), "no stop button");
    }
    assert_eq!(
        p.trail(role(&p, "Backend")),
        [role(&p, "Lead"), role(&p, "Tech"), role(&p, "Backend")]
    );
}

fn assert_run_fills_the_view(vcx: &mut VisualTestContext) {
    pump_until(vcx, "the run's thread is drawn", |vcx| {
        bounds(vcx, "thread-list-run").is_some() && bounds(vcx, "thread-header").is_some()
    });
    let head = bounds(vcx, "thread-header").expect("the header line");
    let output = bounds(vcx, "thread-list-run").expect("the worker thread list");
    let input = bounds(vcx, "thread-input").expect("the worker draft");
    let actions = bounds(vcx, "thread-actions").expect("the worker composer actions");
    let panel = bounds(vcx, "main-panel").expect("the main panel");
    assert!(
        head.size.height < x100_app::zoom::px(40.),
        "one line: {head:?}"
    );
    assert_eq!(
        (head.left(), head.size.width),
        (panel.left(), panel.size.width),
        "nothing is beside the run"
    );
    assert!(
        head.bottom() <= output.top() + gpui::px(4.),
        "{head:?} {output:?}"
    );
    let window = vcx.update(|window, _| window.viewport_size());
    assert!(
        output.bottom() <= input.top()
            && input.bottom() <= actions.top()
            && actions.bottom() <= window.height
            && window.height - actions.bottom() < gpui::px(32.),
        "{output:?}, {input:?}, {actions:?} in {window:?}"
    );
    assert!(output.size.height > gpui::px(180.), "{output:?}");
}

#[test]
fn a_new_client_shows_the_same_project() {
    let mut run = Run::start();
    let client = run.client();
    let project = run.fernleaf_project(&client);
    run.rt
        .block_on(client.send_chat(
            project,
            "Launch Fernleaf\nA landing page for Fernleaf, a plant shop, with a waitlist.",
            vec![],
            None,
        ))
        .expect("the first message is sent");
    run.settle(&client, project);
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Tasks").is_some()
    });
    let main = main_panel(window, &vcx, project);
    let seen = run_tabs(&mut vcx, &main, &state(&client, project));
    let sidebar = |window: WindowHandle<Shell>, vcx: &VisualTestContext| {
        vcx.read(|cx| {
            let shell = window.read(cx).unwrap();
            shell.sidebar().read(cx).lines(cx)
        })
    };
    let listed = sidebar(window, &vcx);

    vcx.update(|window, _| window.remove_window());
    pump(&mut vcx);
    drop(client);

    let client = run.client();
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the project is selected", |vcx| {
        vcx.read(|cx| window.read(cx).unwrap().session().read(cx).selected()) == Some(project)
    });
    assert_eq!(sidebar(window, &vcx), listed);
    pump_until(
        &mut vcx,
        "the main panel opens, past the first run",
        |vcx| bounds(vcx, "tab-Tasks").is_some(),
    );
    let main = main_panel(window, &vcx, project);
    assert_eq!(run_tabs(&mut vcx, &main, &state(&client, project)), seen);
}

fn listed(window: WindowHandle<Shell>, vcx: &VisualTestContext) -> (Vec<String>, String) {
    vcx.read(|cx| {
        let shell = window.read(cx).unwrap();
        let lines = shell.sidebar().read(cx).lines(cx);
        (
            lines.into_iter().map(|l| l.name).collect(),
            shell.title().to_owned(),
        )
    })
}

fn powershell(dir: &Path, name: &str, script: &str) -> FileDialog {
    let path = dir.join(name);
    program::write_program(&path, &format!("#!/bin/sh\n{script}\n"));
    FileDialog::Windows { powershell: path }
}

fn send(vcx: &mut VisualTestContext, text: &str) {
    click(vcx, "composer-input");
    vcx.simulate_input(text);
    vcx.simulate_keystrokes("enter");
    pump(vcx);
}

#[test]
fn a_project_keeps_its_chosen_name_and_another_waits_for_its_first_message() {
    let mut run = Run::start();
    let client = run.client();
    run.long_waits(&client);
    let (window, mut vcx) = run.open(client.clone());
    new_from_picker(&mut vcx, "Fernleaf");
    pump_until(&mut vcx, "the message box is drawn", |vcx| {
        bounds(vcx, "composer-input").is_some()
    });

    let dir = run.daemon.dir.path().to_path_buf();
    let composer = selected_composer(window, &vcx);
    let pending = |vcx: &mut VisualTestContext| {
        vcx.read(|cx| {
            composer
                .read(cx)
                .attachments()
                .iter()
                .map(|f| dir.join(&f.name))
                .collect::<Vec<_>>()
        })
    };
    let dialog_closes = |vcx: &mut VisualTestContext| {
        pump_until(vcx, "the dialog closes", |vcx| {
            bounds(vcx, "choosing-files").is_none()
        })
    };

    run.cx
        .update(|cx| cx.set_global(powershell(&dir, "cancelled", "exit 0")));
    click(&mut vcx, "add-files");
    dialog_closes(&mut vcx);
    assert!(!run.cx.did_prompt_for_paths(), "not the system's dialog");
    assert!(pending(&mut vcx).is_empty(), "nothing added");
    assert!(bounds(&mut vcx, "composer-error").is_none(), "no error");
    assert!(bounds(&mut vcx, "attach-path").is_none(), "no path field");

    let (note, sketch) = (dir.join("my note.md"), dir.join("sketch.png"));
    std::fs::write(&note, "# A note\n").unwrap();
    std::fs::write(&sketch, PNG).unwrap();
    let in_windows =
        |p: &Path| format!(r"\\wsl.localhost\Ubuntu{}", p.display()).replace('/', r"\");
    let answer = format!(
        r"printf '%s\r\n' '{}' '{}'",
        in_windows(&note),
        in_windows(&sketch)
    );
    run.cx
        .update(|cx| cx.set_global(powershell(&dir, "chose", &answer)));
    click(&mut vcx, "add-files");
    dialog_closes(&mut vcx);
    pump_until(&mut vcx, "files uploaded", |vcx| {
        pending(vcx) == [note.clone(), sketch.clone()]
    });

    let broken = powershell(&dir, "broken", "echo 'no interop' >&2; exit 1");
    run.cx.update(|cx| cx.set_global(broken));
    let typed = dir.join("typed.md");
    std::fs::write(&typed, "# Typed\n").unwrap();
    click(&mut vcx, "add-files");
    pump_until(&mut vcx, "the path field opens", |vcx| {
        bounds(vcx, "attach-path").is_some()
    });
    assert!(bounds(&mut vcx, "composer-error").is_some(), "saying why");
    vcx.simulate_input(&typed.display().to_string());
    vcx.simulate_keystrokes("enter");
    pump_until(&mut vcx, "the file is added", |vcx| {
        pending(vcx).last() == Some(&typed)
    });
    assert!(
        bounds(&mut vcx, "attach-path").is_none(),
        "and the field closed"
    );
    assert!(!vcx.read(|cx| composer.read(cx).typing_path()));

    let dropped = dir.join("dropped.txt");
    std::fs::write(&dropped, "dropped\n").unwrap();
    let on_box = bounds(&mut vcx, "composer-input").unwrap().center();
    assert!(bounds(&mut vcx, "drop-files").is_none());
    vcx.simulate_event(FileDropEvent::Entered {
        position: on_box,
        paths: ExternalPaths(vec![dropped.clone()].into()),
    });
    vcx.simulate_event(FileDropEvent::Pending { position: on_box });
    pump(&mut vcx);
    assert!(bounds(&mut vcx, "drop-files").is_some(), "the drop target");
    vcx.simulate_event(FileDropEvent::Submit { position: on_box });
    pump_until(&mut vcx, "the dropped file is added", |vcx| {
        pending(vcx) == [note.clone(), sketch.clone(), typed.clone(), dropped.clone()]
    });
    assert!(
        bounds(&mut vcx, "drop-files").is_none(),
        "gone after the drop"
    );

    send(&mut vcx, "hi there");
    let project = pump_for(&mut vcx, &client, ("the project lead answers", WAIT), |s| {
        s.projects.iter().find_map(|(id, p)| {
            p.messages()
                .any(|m| m.message.route == Route::LeadToBuilder)
                .then_some(*id)
        })
    });
    pump_until(&mut vcx, "the new project is listed and selected", |vcx| {
        let selected = vcx.read(|cx| window.read(cx).unwrap().session().read(cx).selected());
        selected == Some(project)
            && listed(window, vcx) == (vec!["Fernleaf".into()], "x100 \u{b7} Fernleaf".into())
    });
    assert_eq!(
        state(&client, project).project().unwrap().name(),
        "Fernleaf"
    );

    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Tasks").is_some()
    });
    let main = main_panel(window, &vcx, project);
    pump_until(&mut vcx, "the Tasks tab is shown", |vcx| {
        bounds(vcx, "tasks-bar").is_some()
    });
    let (open, runs) = vcx.read(|cx| {
        let main = main.read(cx);
        (main.open_tab(), main.strip().items().count())
    });
    assert_eq!((open, runs), (Some(Tab::Tasks), 0));
    assert!(bounds(&mut vcx, "crumb-0").is_none());
    assert!(bounds(&mut vcx, "stop-agent").is_none());

    send(
        &mut vcx,
        "Launch Fernleaf\nA landing page for Fernleaf, a plant shop, with a waitlist.",
    );
    pump_until(
        &mut vcx,
        "the sidebar and window show the chosen name",
        |vcx| listed(window, vcx) == (vec!["Fernleaf".into()], "x100 \u{b7} Fernleaf".into()),
    );

    assert!(bounds(&mut vcx, "pane-Skills").is_none());
    assert!(bounds(&mut vcx, "pane-Events").is_none());
    assert!(bounds(&mut vcx, "tasks-bar").is_some());
    click(&mut vcx, "new-project");
    pump_until(
        &mut vcx,
        "the picker opens over the current project",
        |vcx| bounds(vcx, "project-picker").is_some(),
    );
    assert_eq!(client.with_state(|s| s.projects.len()), 1);
    let shop = run.daemon.dir.path().join("shop");
    std::fs::create_dir_all(&shop).unwrap();
    std::fs::write(shop.join("README.md"), "# Shop\n").unwrap();
    run.cx.update(|cx| cx.set_global(FileDialog::System));
    click(&mut vcx, "project-source-Local folder");
    assert!(run.cx.did_prompt_for_paths(), "the folder dialog opened");
    run.cx.simulate_path_prompt_response({
        let shop = shop.clone();
        move |_| Some(vec![shop])
    });
    let started = pump_for(&mut vcx, &client, ("a project on the folder", WAIT), |s| {
        s.projects
            .iter()
            .find(|(id, _)| **id != project)
            .and_then(|(id, p)| Some((*id, p.project()?.code_dir.clone()?)))
    });
    assert_eq!(started.1, shop.canonicalize().unwrap());
    pump_until(&mut vcx, "it is listed as new and selected", |vcx| {
        let selected = vcx.read(|cx| window.read(cx).unwrap().session().read(cx).selected());
        selected == Some(started.0) && listed(window, vcx).0.len() == 2
    });
    assert!(listed(window, &vcx).0.contains(&"Shop".to_owned()));
}

fn a_project_from_elsewhere(run: &Run, client: &x100_client::Client) -> x100_core::id::ProjectId {
    run.rt
        .block_on(client.request(x100_proto::CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Orchard".into(),
            },
            settings: None,
        }))
        .unwrap()
        .project
}

#[test]
fn the_first_project_from_elsewhere_takes_the_place_of_an_untouched_picker() {
    let mut run = Run::start();
    let client = run.client();
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the picker opens with no project", |vcx| {
        bounds(vcx, "project-picker").is_some()
    });
    let project = a_project_from_elsewhere(&run, &client);
    pump_until(&mut vcx, "the project is shown", |vcx| {
        bounds(vcx, "project-Orchard").is_some() && bounds(vcx, "project-picker").is_none()
    });
    let selected = vcx.read(|cx| window.read(cx).unwrap().session().read(cx).selected());
    assert_eq!(selected, Some(project));
}

#[test]
fn a_picker_someone_has_typed_in_stays_when_a_project_comes_from_elsewhere() {
    let mut run = Run::start();
    let client = run.client();
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the picker opens with no project", |vcx| {
        bounds(vcx, "project-picker").is_some()
    });
    vcx.simulate_input("git");
    a_project_from_elsewhere(&run, &client);
    pump_until(&mut vcx, "the project is listed", |vcx| {
        bounds(vcx, "project-Orchard").is_some()
    });
    pump(&mut vcx);
    assert!(bounds(&mut vcx, "project-picker").is_some());
    let selected = vcx.read(|cx| window.read(cx).unwrap().session().read(cx).selected());
    assert_eq!(selected, None);
}
