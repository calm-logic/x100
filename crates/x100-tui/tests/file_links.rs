mod common;

use common::*;
use ratatui::crossterm::event::KeyCode;
use ratatui::style::Modifier;
use x100_core::repo_file::CREDENTIAL_REFUSAL;
use x100_proto::{FileFrom, FoundPath};
use x100_tui::files::FileAt;
use x100_tui::page::Target;
use x100_tui::remember::Remember;

const ECHO: &str = r##"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

const SAID: &str = "Look at src/main.rs:2, the rows in data/rows.csv, the shot docs/shot.png, \
                    the keys in web/.env and src/gone.rs";

fn at(path: &str, line: Option<u32>) -> Target {
    Target::File(FileAt {
        found: FoundPath {
            path: path.into(),
            from: FileFrom::Main,
        },
        line,
    })
}

fn links(screen: &mut Screen) -> Vec<Target> {
    screen.text();
    let width = screen.tui.app.body.0 as usize;
    let page = screen.tui.app.page(width).expect("a project is open");
    page.targets()
        .into_iter()
        .filter(|(_, t)| matches!(t, Target::File(_)))
        .map(|(_, t)| t.clone())
        .collect()
}

fn open(screen: &mut Screen, target: &Target) {
    screen.text();
    screen.press(KeyCode::Down);
    for _ in 0..80 {
        if screen.tui.app.selected().as_ref() == Some(target) {
            screen.press(KeyCode::Enter);
            return;
        }
        screen.press(KeyCode::Up);
    }
    panic!("{target:?} is never selected:\n{}", screen.text());
}

#[test]
fn a_path_in_the_chat_is_an_underlined_link_that_opens_text_a_table_a_card_or_a_refusal() {
    let run = Run::scripted(ECHO, &[]);
    run.long_waits();
    let mut screen = run.tui(Remember::in_dir(
        run.daemon.socket().parent().map(Into::into),
    ));
    screen.press(KeyCode::Enter);
    screen.type_text("Links");
    screen.press(KeyCode::Enter);
    screen.wait_for("the project is open on its chat", |s| {
        s.contains("Ctrl-A attaches")
    });
    let project = screen.tui.app.project_ui().expect("a project is open").id;
    let dir = run.rt.block_on(code_dir(&run.client, project));
    std::fs::create_dir_all(dir.join("docs")).unwrap();
    std::fs::write(dir.join("docs/shot.png"), b"\x89PNG\r\n\x1a\n0000").unwrap();
    commit_files(
        &dir,
        &[
            ("src/main.rs", "fn main() {\n    let a = 1;\n}\n"),
            (
                "data/rows.csv",
                "name,note\n\"Ada, Countess\",first\nBob,second\n",
            ),
            ("web/.env", "KEY=never\n"),
        ],
        "Files to link",
    );
    screen.type_text(SAID);
    screen.press(KeyCode::Enter);
    let main = at("src/main.rs", Some(2));
    let found = [
        main.clone(),
        at("data/rows.csv", None),
        at("docs/shot.png", None),
        at("web/.env", None),
    ];
    let until = std::time::Instant::now() + WAIT;
    while links(&mut screen) != found {
        assert!(
            std::time::Instant::now() < until,
            "the links are {:?}",
            links(&mut screen)
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    let buffer = screen.buffer();
    let text = screen.text();
    let row = text
        .lines()
        .position(|l| l.contains("src/main.rs:2"))
        .expect("the message is drawn");
    let col = text
        .lines()
        .nth(row)
        .unwrap()
        .find("src/main.rs:2")
        .unwrap();
    let cell = &buffer[(col as u16, row as u16)];
    assert!(
        cell.modifier.contains(Modifier::UNDERLINED),
        "a link is underlined"
    );
    let gone = text
        .lines()
        .position(|l| l.contains("src/gone.rs"))
        .unwrap();
    let gone_col = text.lines().nth(gone).unwrap().find("src/gone.rs").unwrap();
    assert!(
        !buffer[(gone_col as u16, gone as u16)]
            .modifier
            .contains(Modifier::UNDERLINED),
        "a path that is not there is plain text"
    );

    open(&mut screen, &main);
    let text = screen.wait_for("the file opens at its line", |s| {
        s.contains("main at ") && s.contains("let a = 1;")
    });
    assert!(text.contains("2 │     let a = 1;"), "{text}");
    assert_eq!(screen.tui.app.selected(), Some(Target::FileLine(2)));
    assert!(footer(&text).starts_with("Esc back"), "{text}");
    screen.press(KeyCode::Esc);
    let text = screen.wait_for("Esc goes back to the chat", |s| {
        s.contains("Ctrl-A attaches")
    });
    assert!(text.contains("src/main.rs:2"));

    open(&mut screen, &at("data/rows.csv", None));
    let text = screen.wait_for("a CSV opens as a table", |s| {
        s.contains("2 rows · 2 columns")
    });
    assert!(text.contains("name"), "{text}");
    assert!(text.contains("Ada, Countess │ first"), "{text}");
    screen.press(KeyCode::Esc);

    open(&mut screen, &at("docs/shot.png", None));
    let text = screen.wait_for("an image gets its kind and size", |s| {
        s.contains("Image · 12 B")
    });
    assert!(text.contains("o opens it with the system's app"), "{text}");
    screen.press(KeyCode::Esc);

    open(&mut screen, &at("web/.env", None));
    let text = screen.wait_for("a credential file is refused", |s| {
        s.contains(CREDENTIAL_REFUSAL)
    });
    assert!(!text.contains("KEY=never"), "{text}");
}
