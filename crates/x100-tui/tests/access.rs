mod common;

use std::path::PathBuf;

use common::*;
use ratatui::crossterm::event::KeyCode;
use x100_core::access::Access;
use x100_proto::CreateProject;
use x100_tui::app::Tab;
use x100_tui::page::Target;
use x100_tui::remember::Remember;

const SCRIPT: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "PICKED" }
repeat = true
steps = [
  { run = "cat %ALBUM%/inside.txt > %ALBUM%/inner/seen.txt; echo tui >> %ALBUM%/inside.txt" },
  { call = { post = { to = "lead", text = "picked", attachments = [] } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"#;

#[test]
fn paths_completed_after_at_are_granted_listed_in_settings_and_taken_back_with_x() {
    let outside = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let album = outside.path().join("album");
    std::fs::create_dir_all(album.join("inner")).unwrap();
    std::fs::write(album.join("inside.txt"), "in the album\n").unwrap();
    let album = album.canonicalize().unwrap();
    let crowd = outside.path().join("crowd");
    std::fs::create_dir_all(&crowd).unwrap();
    for n in 1..=14 {
        std::fs::write(crowd.join(format!("note-{n:02}.txt")), "").unwrap();
    }
    let home = outside.path().join("home");
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    let run = Run::scripted(
        &SCRIPT.replace("%ALBUM%", &album.display().to_string()),
        &[("HOME", home.display().to_string())],
    );
    let project = run
        .rt
        .block_on(run.client.request(CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Project".into(),
            },
            settings: None,
        }))
        .expect("the project is created")
        .project;
    run.rt
        .block_on(
            run.client
                .wait_for(WAIT, |s| s.projects.get(&project).map(|_| ())),
        )
        .unwrap();
    let mut screen = run.tui_sized(Remember::none(), 400, 40);
    screen.tui.app.open_project(project);
    screen.tui.app.set_tab(Tab::Chat);
    let typed = |screen: &mut Screen| {
        screen
            .tui
            .app
            .project_ui()
            .map(|u| u.draft.input.text().to_owned())
            .unwrap()
    };

    screen.type_text(&format!("@{}/", crowd.canonicalize().unwrap().display()));
    screen.press(KeyCode::Tab);
    let text = screen.text();
    assert!(text.contains("note-12.txt and 2 more"), "{text}");
    screen.tui.app.project_ui_mut().unwrap().draft.input.clear();

    let at = album.display().to_string();
    screen.type_text(&format!("@{at}/in"));
    screen.press(KeyCode::Tab);
    assert_eq!(typed(&mut screen), format!("@{at}/in"));
    let text = screen.text();
    assert!(text.contains("inner/  inside.txt"), "{text}");
    assert!(
        !text.contains(" more"),
        "two candidates say nothing of more: {text}"
    );
    screen.type_text("s");
    screen.press(KeyCode::Tab);
    assert_eq!(typed(&mut screen), format!("@{at}/inside.txt"));
    screen.type_text(&format!(" @{at}/inn"));
    screen.press(KeyCode::Tab);
    assert_eq!(
        typed(&mut screen),
        format!("@{at}/inside.txt @{at}/inner/"),
        "a folder that is the only candidate ends in /"
    );
    assert_eq!(
        screen.tui.app.project_ui().unwrap().tab,
        Tab::Chat,
        "Tab after @ completes and does not move to the next tab"
    );
    screen.type_text(" PICKED");
    screen.press(KeyCode::Enter);
    run.rt
        .block_on(run.client.wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            p.messages()
                .any(|m| m.message.body == "picked")
                .then_some(())
        }))
        .expect("the project lead answers");
    let granted: Vec<(PathBuf, Access)> = run
        .client
        .project(project)
        .unwrap()
        .grants()
        .map(|g| (g.grant.path.clone(), g.grant.access))
        .collect();
    assert_eq!(
        granted,
        vec![
            (album.join("inner"), Access::ReadWrite),
            (album.join("inside.txt"), Access::ReadWrite),
        ]
    );
    assert_eq!(
        std::fs::read_to_string(album.join("inner/seen.txt")).unwrap(),
        "in the album\n"
    );
    assert_eq!(
        std::fs::read_to_string(album.join("inside.txt")).unwrap(),
        "in the album\ntui\n"
    );

    let ssh = format!("@{}/.ssh look", home.display());
    screen.type_text(&ssh);
    screen.press(KeyCode::Enter);
    let text = screen.wait_for("the refusal is shown", |t| {
        t.contains("where credentials are kept")
    });
    assert!(text.contains("Not sent"), "{text}");
    assert_eq!(typed(&mut screen), ssh);

    screen.tui.app.set_tab(Tab::Settings);
    let inner = Target::Grant(album.join("inner"));
    assert!(screen.select(&inner), "the folder's row is selectable");
    let text = screen.text();
    assert!(text.contains("PATHS GIVEN TO THE AGENTS"), "{text}");
    assert!(
        text.contains("A folder, read-write, named with @ in a message"),
        "{text}"
    );
    assert!(
        text.contains("A file, read-write, named with @ in a message"),
        "{text}"
    );
    screen.press(KeyCode::Char('x'));
    screen.type_text("y");
    screen.press(KeyCode::Enter);
    run.rt
        .block_on(run.client.wait_for(WAIT, |s| {
            (s.projects.get(&project)?.grants().count() == 1).then_some(())
        }))
        .expect("the folder is taken back");
    let text = screen.wait_for("it leaves the list", |t| t.contains("Took back"));
    assert!(
        !text.contains(&format!("{}/inner ", album.display())),
        "{text}"
    );
}

#[test]
fn a_folder_with_a_space_completed_after_at_is_quoted_and_granted_as_chosen() {
    let outside = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let out = outside.path().canonicalize().unwrap();
    for (dir, file) in [
        ("my dir", "x.txt"),
        ("my", "other.txt"),
        ("solo dir", "y.txt"),
    ] {
        std::fs::create_dir_all(out.join(dir)).unwrap();
        std::fs::write(out.join(dir).join(file), "x").unwrap();
    }
    let home = out.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let run = Run::scripted(
        &SCRIPT.replace("%ALBUM%", &out.display().to_string()),
        &[("HOME", home.display().to_string())],
    );
    let project = run
        .rt
        .block_on(run.client.request(CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Project".into(),
            },
            settings: None,
        }))
        .expect("the project is created")
        .project;
    run.rt
        .block_on(
            run.client
                .wait_for(WAIT, |s| s.projects.get(&project).map(|_| ())),
        )
        .unwrap();
    let mut screen = run.tui_sized(Remember::none(), 400, 40);
    screen.tui.app.open_project(project);
    screen.tui.app.set_tab(Tab::Chat);
    let typed = |screen: &mut Screen| {
        let ui = screen.tui.app.project_ui().unwrap();
        (ui.draft.input.text().to_owned(), ui.draft.input.cursor())
    };
    let at = out.display().to_string();
    let length = |s: &str| s.chars().count();

    screen.type_text(&format!("@{at}/so"));
    screen.press(KeyCode::Tab);
    let open = format!("@\"{at}/solo dir/");
    assert_eq!(typed(&mut screen), (format!("{open}\""), length(&open)));
    screen.press(KeyCode::Tab);
    let first = format!("@\"{at}/solo dir/y.txt\"");
    assert_eq!(typed(&mut screen), (first.clone(), length(&first)));

    screen.type_text(&format!(" and @\"{at}/my d"));
    screen.press(KeyCode::Tab);
    screen.press(KeyCode::Tab);
    let both = format!("{first} and @\"{at}/my dir/x.txt\"");
    assert_eq!(typed(&mut screen), (both.clone(), length(&both)));
    let named: Vec<String> = x100_core::access::mentions(&both)
        .into_iter()
        .map(|m| m.path)
        .collect();
    assert_eq!(
        named,
        [format!("{at}/solo dir/y.txt"), format!("{at}/my dir/x.txt")],
        "what is sent names the files chosen"
    );

    screen.press(KeyCode::Enter);
    let granted = run
        .rt
        .block_on(run.client.wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            let g: Vec<PathBuf> = p.grants().map(|g| g.grant.path.clone()).collect();
            (g.len() == 2).then_some(g)
        }))
        .expect("both are granted");
    assert_eq!(
        granted,
        [out.join("my dir/x.txt"), out.join("solo dir/y.txt")],
        "and nothing shorter, such as {}/my",
        at
    );
}
