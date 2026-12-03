//! The app's window against a real daemon running the Fernleaf script, without a display: with no
//! project, the CEO and the box for the first message, which creates the project as it is sent;
//! a new project shown as "Untitled" until its CEO names it; "+ New project" and the
//! existing-folder control; the Team tab following the state, opening agents, the drivers list, the
//! tabs' dots, rows redrawn only when their own agent changes, and a new client seeing the same.

mod common;

use std::path::Path;

use common::*;
use gpui::{
    Entity, ExternalPaths, FileDropEvent, Modifiers, MouseButton, VisualTestContext, WindowHandle,
    point, px,
};
use x100_app::platform::FileDialog;
use x100_app::shell::Shell;
use x100_app::tabs::{MainPanel, Tab};
use x100_app::team::TeamView;
use x100_client::Client;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, ProjectId};
use x100_core::message::Route;

/// A one-pixel PNG, to attach as an image.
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

fn team(
    window: WindowHandle<Shell>,
    vcx: &VisualTestContext,
    project: ProjectId,
) -> Entity<TeamView> {
    let main = main_panel(window, vcx, project);
    vcx.read(|cx| main.read(cx).team().clone())
}

fn state(client: &Client, project: ProjectId) -> ProjectState {
    client
        .project(project)
        .expect("the client holds the project")
}

fn role(p: &ProjectState, name: &str) -> AgentId {
    p.agents()
        .find(|a| a.role == name)
        .unwrap_or_else(|| panic!("no agent {name}"))
        .id
}

fn table_rows(vcx: &mut VisualTestContext, project: &ProjectState) -> Vec<String> {
    let (rows, _) = x100_client::team_view::hierarchy(project, false);
    rows.into_iter()
        .map(|row| {
            let role = project.agent(row.agent).unwrap().role.clone();
            let selector = Box::leak(format!("agent-{role}").into_boxed_str());
            assert!(
                bounds(vcx, selector).is_some(),
                "{role} missing from the chief table"
            );
            role
        })
        .collect()
}

fn open_agent(vcx: &mut VisualTestContext, row: &'static str) {
    if bounds(vcx, row).is_none() && bounds(vcx, "idle-agents").is_some() {
        click(vcx, "idle-agents");
    }
    click(vcx, row);
}

#[test]
fn the_first_message_creates_the_project_and_the_team_tab_follows_the_organisation() {
    let mut run = Run::start();
    let client = run.client();
    run.long_waits(&client);
    let (window, mut vcx) = run.open(client.clone());

    // No project: the CEO and the box for the first message straight away, no form, no panel.
    pump_until(&mut vcx, "the message box is drawn", |vcx| {
        bounds(vcx, "composer-input").is_some()
    });
    assert!(
        bounds(&mut vcx, "tab-Team").is_none(),
        "the main panel is hidden"
    );
    assert!(bounds(&mut vcx, "new-project-path").is_none(), "no form");

    // "+" opens the system's file dialog. Cancelled, it adds nothing and says nothing.
    let files = run.daemon.dir.path().join("attach");
    std::fs::create_dir_all(&files).unwrap();
    std::fs::write(files.join("sketch.png"), PNG).unwrap();
    std::fs::write(files.join("notes.md"), "# Notes\nForest greens, maybe.\n").unwrap();
    run.cx.update(|cx| cx.set_global(FileDialog::System));
    let composer = vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .start()
            .expect("the start of a new project")
            .read(cx)
            .composer()
            .clone()
    });
    click(&mut vcx, "add-files");
    assert!(run.cx.did_prompt_for_paths(), "the file dialog opened");
    run.cx.simulate_path_prompt_response(|_| None);
    pump(&mut vcx);
    assert!(vcx.read(|cx| composer.read(cx).pending().is_empty()));
    assert!(bounds(&mut vcx, "composer-error").is_none(), "no error");
    assert!(bounds(&mut vcx, "attach-path").is_none(), "no path field");

    // Two files chosen there, kept in the dialog's order until the project exists.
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
        vcx.read(|cx| composer.read(cx).pending() == chosen.as_slice())
    });
    assert!(
        client.with_state(|s| s.projects.is_empty()),
        "nothing is created before the first message"
    );

    // The first message, typed and sent with Enter, creates the project.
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
                    .find(|m| m.message.route == Route::BuilderToCeo)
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
    // The chief is given each file by its id, to pass on (tsk_01M8JSPG12S5G1Y1P6Z1SRF5FP).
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
    let ceo = state(&client, project).project().unwrap().ceo;
    let packs: Vec<String> = run
        .rt
        .block_on(client.request(x100_proto::ReadTranscript {
            project,
            agent: ceo,
            after: None,
            limit: 10_000,
        }))
        .expect("the CEO's transcript")
        .entries
        .into_iter()
        .filter_map(|e| match e.entry.item {
            x100_core::transcript::Item::StartPack { text } => Some(text),
            _ => None,
        })
        .collect();
    assert!(
        packs.iter().any(|s| s.contains(&line)),
        "the CEO's start pack names the files by their ids, {line:?}: {packs:#?}"
    );
    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Team").is_some()
    });

    // Dragging the divider between chat and the main panel resizes both panels, and double-click
    // resets it to the default share.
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

    let team = team(window, &vcx, project);
    let p = state(&client, project);
    assert!(table_rows(&mut vcx, &p).len() > 1);

    // Tabs: the BRD and the tasks changed while Team was open, so their tabs show a dot until
    // opened.
    let main = main_panel(window, &vcx, project);
    let unseen = vcx.read(|cx| main.read(cx).unseen().clone());
    assert!(
        unseen.contains(&Tab::Specs) && unseen.contains(&Tab::Tasks),
        "{unseen:?}"
    );
    assert!(!unseen.contains(&Tab::Team));
    click(&mut vcx, "tab-Specs");
    let (open, unseen) = vcx.read(|cx| (main.read(cx).open_tab(), main.read(cx).unseen().clone()));
    assert_eq!(open, Tab::Specs);
    assert!(
        !unseen.contains(&Tab::Specs) && unseen.contains(&Tab::Tasks),
        "{unseen:?}"
    );
    click(&mut vcx, "tab-Team");

    // Dragging the sidebar resize handle widens the sidebar, and double-clicking resets it.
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

    // A reply from another client updates this window's chief table.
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
    pump_until(&mut vcx, "the newly working agent is listed", |vcx| {
        bounds(vcx, "agent-Marketing").is_some()
    });

    // The top level: the CEO large over its leads, no head in the corner.
    assert!(!vcx.read(|cx| team.read(cx).drilled()));
    assert!(bounds(&mut vcx, "drill-head").is_none());

    // Opening agents: Tech runs Backend and Frontend; Backend runs Migrations; Migrations runs
    // none, so its live output takes the place of rows. Each is a drilldown: its head and name in
    // the top row's corner, with the agents above it back to the CEO beside them.
    let p = state(&client, project);
    open_agent(&mut vcx, "agent-Tech");
    assert_eq!(vcx.read(|cx| team.read(cx).focus()), Some(role(&p, "Tech")));

    assert_eq!(corner_name(&vcx, &team), "Tech");
    assert!(bounds(&mut vcx, "crumb-0").is_some() && bounds(&mut vcx, "crumb-1").is_none());
    // Unified detail view: parent breadcrumbs sit at the top, focused agent centered below, no Stop button.
    assert!(
        bounds(&mut vcx, "stop-agent").is_none(),
        "Stop button was removed from the Team view"
    );
    let crumb = bounds(&mut vcx, "crumb-0").expect("Chief breadcrumb at top");
    let head = bounds(&mut vcx, "head").expect("focused agent centered below breadcrumbs");
    assert!(crumb.bottom() <= head.top() + gpui::px(4.));
    assert!(bounds(&mut vcx, "thread-strip").is_none());
    assert!(bounds(&mut vcx, "thread-input").is_some());
    click(&mut vcx, "crumb-0");
    open_agent(&mut vcx, "agent-Backend");

    assert_eq!(
        p.trail(role(&p, "Backend")),
        [role(&p, "Chief"), role(&p, "Tech"), role(&p, "Backend")]
    );
    assert!(bounds(&mut vcx, "crumb-1").is_some() && bounds(&mut vcx, "crumb-2").is_none());
    click(&mut vcx, "crumb-0");
    open_agent(&mut vcx, "agent-Migrations");
    assert_eq!(
        vcx.read(|cx| team.read(cx).threads().map(|o| o.read(cx).agent())),
        Some(role(&p, "Migrations"))
    );
    assert_eq!(corner_name(&vcx, &team), "Migrations");
    assert!(bounds(&mut vcx, "crumb-2").is_some());
    // Everything under the top row is its output: no big head, task line or driver pill.
    assert_drilldown_fills_the_view(&mut vcx);
    // Back along the trail to Tech, then to the CEO.
    click(&mut vcx, "crumb-1");
    assert_eq!(vcx.read(|cx| team.read(cx).focus()), Some(role(&p, "Tech")));
    click(&mut vcx, "crumb-0");
    assert_eq!(vcx.read(|cx| team.read(cx).focus()), None);
}

/// The name in a drilldown's corner.
fn corner_name(vcx: &VisualTestContext, team: &Entity<TeamView>) -> String {
    vcx.read(|cx| {
        let header = team.read(cx).header().expect("the agent opened");
        header.read(cx).shown().expect("its model").name.clone()
    })
}

/// The focused sub-worker renders centered like the chief view, with breadcrumbs at the top,
/// no Stop button, and its expanded work log below.
fn assert_drilldown_fills_the_view(vcx: &mut VisualTestContext) {
    let crumb = bounds(vcx, "crumb-0").expect("breadcrumbs at top");
    let head = bounds(vcx, "head").expect("centered agent head");
    let name = bounds(vcx, "drill-name").expect("agent name under head");
    let output = bounds(vcx, "thread-list").expect("the thread list");
    let composer = bounds(vcx, "thread-input").expect("the worker composer");
    assert!(bounds(vcx, "stop-agent").is_none(), "no stop button");
    assert!(
        crumb.bottom() <= head.top() + gpui::px(4.),
        "{crumb:?} {head:?}"
    );
    assert!(
        name.top() >= head.bottom() - gpui::px(2.),
        "{name:?} {head:?}"
    );
    assert!(
        name.bottom() <= output.top() + gpui::px(4.),
        "{name:?} {output:?}"
    );
    let window = vcx.update(|window, _| window.viewport_size());
    assert!(
        output.bottom() <= composer.top() && window.height - composer.bottom() < gpui::px(64.),
        "{output:?} in {window:?}"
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
    pump_until(&mut vcx, "the team is drawn", |vcx| {
        bounds(vcx, "team-table").is_some()
    });
    let seen = table_rows(&mut vcx, &state(&client, project));
    let sidebar = |window: WindowHandle<Shell>, vcx: &VisualTestContext| {
        vcx.read(|cx| {
            let shell = window.read(cx).unwrap();
            shell.sidebar().read(cx).lines(cx)
        })
    };
    let listed = sidebar(window, &vcx);

    // Everything the app held goes: the window, its views and the client.
    vcx.update(|window, _| window.remove_window());
    pump(&mut vcx);
    drop(client);

    let client = run.client();
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the project is selected", |vcx| {
        vcx.read(|cx| window.read(cx).unwrap().session().read(cx).selected()) == Some(project)
    });
    assert_eq!(sidebar(window, &vcx), listed);
    pump_until(&mut vcx, "the team is drawn", |vcx| {
        bounds(vcx, "team-table").is_some()
    });
    assert_eq!(table_rows(&mut vcx, &state(&client, project)), seen);
    assert!(bounds(&mut vcx, "tab-Team").is_some(), "past the first run");
}

/// What the sidebar lists, by name, and the window's title.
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

/// A stand-in for PowerShell running Windows' file dialog, answering as it does: one Windows path
/// a line for the files chosen, nothing when cancelled, and failing where there is no dialog.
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
fn a_new_project_is_named_when_its_ceo_sets_it_up_and_another_waits_for_its_message() {
    let mut run = Run::start();
    let client = run.client();
    run.long_waits(&client);
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the message box is drawn", |vcx| {
        bounds(vcx, "composer-input").is_some()
    });

    let dir = run.daemon.dir.path().to_path_buf();
    let composer = vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .start()
            .expect("the start of a new project")
            .read(cx)
            .composer()
            .clone()
    });
    let pending = |vcx: &mut VisualTestContext| vcx.read(|cx| composer.read(cx).pending().to_vec());
    let dialog_closes = |vcx: &mut VisualTestContext| {
        pump_until(vcx, "the dialog closes", |vcx| {
            bounds(vcx, "choosing-files").is_none()
        })
    };

    // Under WSL "+" opens Windows' file dialog through PowerShell. Cancelled, it adds nothing and
    // says nothing.
    run.cx
        .update(|cx| cx.set_global(powershell(&dir, "cancelled", "exit 0")));
    click(&mut vcx, "add-files");
    dialog_closes(&mut vcx);
    assert!(!run.cx.did_prompt_for_paths(), "not the system's dialog");
    assert!(pending(&mut vcx).is_empty(), "nothing added");
    assert!(bounds(&mut vcx, "composer-error").is_none(), "no error");
    assert!(bounds(&mut vcx, "attach-path").is_none(), "no path field");

    // The files it gives, as Windows paths, are read at their WSL paths, in its order.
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
    assert_eq!(pending(&mut vcx), [note.clone(), sketch.clone()]);

    // With no dialog to open, "+" opens a field for a file's path in its place, saying why, and
    // Enter adds the file.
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

    // Files dragged in from the desktop: the box says it takes them, and a drop on it adds them.
    let dropped = dir.join("dropped.txt");
    std::fs::write(&dropped, "dropped\n").unwrap();
    let on_box = bounds(&mut vcx, "composer-input").unwrap().center();
    assert!(bounds(&mut vcx, "drop-files").is_none());
    // Straight after typing the path, which GPUI alone would not let a drop follow.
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

    // "hi" creates a project, shown as "Untitled" while the CEO only answers: not "New project",
    // which is what the control under the list says.
    send(&mut vcx, "hi there");
    let project = pump_for(&mut vcx, &client, ("the CEO answers", WAIT), |s| {
        s.projects.iter().find_map(|(id, p)| {
            p.messages()
                .any(|m| m.message.route == Route::CeoToBuilder)
                .then_some(*id)
        })
    });
    pump_until(&mut vcx, "the new project is listed and selected", |vcx| {
        let selected = vcx.read(|cx| window.read(cx).unwrap().session().read(cx).selected());
        selected == Some(project)
            && listed(window, vcx) == (vec!["Untitled".into()], "x100 \u{b7} Untitled".into())
    });
    assert!(!state(&client, project).project().unwrap().is_set_up());

    // Before the chief forms a team its table and controls are already available.
    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Team").is_some()
    });
    let team = team(window, &vcx, project);
    pump_until(&mut vcx, "the chief table is drawn", |vcx| {
        bounds(vcx, "team-table").is_some()
    });
    assert_eq!(vcx.read(|cx| team.read(cx).focus()), None);
    assert_eq!(corner_name(&vcx, &team), "Chief");
    assert!(bounds(&mut vcx, "crumb-0").is_none());
    assert!(bounds(&mut vcx, "stop-agent").is_none());

    // The brief: the CEO sets the project up, and the name follows everywhere.
    send(
        &mut vcx,
        "Launch Fernleaf\nA landing page for Fernleaf, a plant shop, with a waitlist.",
    );
    pump_until(&mut vcx, "the project takes its name", |vcx| {
        listed(window, vcx) == (vec!["Fernleaf".into()], "x100 \u{b7} Fernleaf".into())
    });

    click(&mut vcx, "pane-Skills");
    pump_until(&mut vcx, "the chief's skills pane is visible", |vcx| {
        bounds(vcx, "agent-pane").is_some()
    });
    assert!(bounds(&mut vcx, "team-table").is_some());
    // "+ New project" opens the start of another, which exists only once its message is sent.
    click(&mut vcx, "new-project");
    pump_until(&mut vcx, "the start of a new project", |vcx| {
        let selected = vcx.read(|cx| window.read(cx).unwrap().session().read(cx).selected());
        selected.is_none() && bounds(vcx, "composer-input").is_some()
    });
    assert_eq!(
        listed(window, &vcx),
        (vec!["Fernleaf".into()], "x100".into())
    );
    assert_eq!(
        client.with_state(|s| s.projects.len()),
        1,
        "nothing created"
    );

    // On an existing folder: chosen via the folder picker under the box, then the first message
    // starts it there.
    let shop = run.daemon.dir.path().join("shop");
    std::fs::create_dir_all(&shop).unwrap();
    std::fs::write(shop.join("README.md"), "# Shop\n").unwrap();
    run.cx.update(|cx| cx.set_global(FileDialog::System));
    click(&mut vcx, "open-folder");
    assert!(run.cx.did_prompt_for_paths(), "the folder dialog opened");
    run.cx.simulate_path_prompt_response({
        let shop = shop.clone();
        move |_| Some(vec![shop])
    });
    pump_until(&mut vcx, "the folder is named", |vcx| {
        bounds(vcx, "no-folder").is_some()
    });
    send(&mut vcx, "hi there");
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
    assert!(listed(window, &vcx).0.contains(&"Untitled".to_owned()));
}
