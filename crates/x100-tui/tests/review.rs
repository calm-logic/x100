//! Review before merge (R7) in the terminal, against a real daemon on the fake harness: Settings
//! sets which merges wait and the check command by their keys, into main only until the builder
//! chooses every merge; the merge into main waits in the list of what needs the builder, and
//! Enter opens its review, with the check that passed and the file with the whole of its output,
//! the generated lockfile named and not shown, and the page's lines; `c` comments on a line,
//! which the worker that wrote it answers; `b` sends the merge back, and the work comes back up
//! to a new merge whose diff has the line changed and the comment on its earlier version; main
//! moves under it, so `a` lands nothing and it waits for review again, in the review, the chat's
//! card and the list; `a` on the merge made again lands it.

mod common;

use common::*;
use ratatui::crossterm::event::KeyCode;
use x100_core::action::Request;
use x100_core::comment::Target as On;
use x100_core::fold::ProjectState;
use x100_core::id::{ProjectId, TaskId};
use x100_core::party::Party;
use x100_core::task::TaskState;
use x100_proto::CreateProject;
use x100_tui::app::Tab;
use x100_tui::page::{Setting, Target};
use x100_tui::remember::Remember;

const SCRIPT: &str = include_str!("../../x100-app/screenshots/review.toml");

fn builders_task(p: &ProjectState) -> Option<TaskId> {
    p.tasks()
        .find(|t| t.task.title == "Ship the Fernleaf site")
        .map(|t| t.task.id)
}

fn held(p: &ProjectState, task: TaskId) -> bool {
    p.held_actions()
        .any(|a| a.action.request == Request::Merge { task })
}

#[test]
fn a_merge_is_reviewed_commented_on_sent_back_and_approved_in_the_terminal() {
    let run = Run::scripted(SCRIPT, &[]);
    run.long_waits();
    let client = run.client.clone();
    let project: ProjectId = run.rt.block_on(async {
        let project = client
            .request(CreateProject {
                dir: None,
                settings: None,
            })
            .await
            .expect("the project is created")
            .project;
        client
            .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ()))
            .await
            .expect("the client holds it");
        client
            .send_chat(project, "Ship the Fernleaf site", vec![], None)
            .await
            .expect("the first message is sent");
        client
            .wait_for(WAIT, |s| {
                let p = s.projects.get(&project)?;
                let chief = p.agent(p.project()?.ceo)?;
                (!chief.waits.is_empty()).then_some(())
            })
            .await
            .expect("the chief asks to be told to go");
        project
    });
    run.settle(project);
    let mut screen = run.tui_sized(Remember::none(), 220, 70);
    screen.tui.app.open_project(project);

    // Settings: merges into main wait, and a check runs first.
    screen.tui.app.set_tab(Tab::Settings);
    assert!(screen.select(&Target::Setting(Setting::MergeReview)));
    screen.press(KeyCode::Enter);
    screen.wait_for(&run.rt, "none wait", |t| {
        t.contains("Merges that wait for you  none")
    });
    screen.press(KeyCode::Enter);
    screen.wait_for(&run.rt, "merges into main wait", |t| {
        t.contains("Merges that wait for you  into main")
    });
    assert!(screen.select(&Target::Setting(Setting::Check)));
    screen.press(KeyCode::Enter);
    screen.type_text("echo 'test page::title ... ok'; echo 'test result: ok. 1 passed'");
    screen.press(KeyCode::Enter);
    screen.press(KeyCode::Enter);
    screen.wait_for(
        &run.rt,
        "the check is set, into main only until chosen",
        |t| {
            t.contains("Check before a merge")
                && t.contains("echo 'test page::title ... ok'")
                && t.contains("The check runs before     into main only")
        },
    );
    // Before every merge, so the worker's merge into Tech's branch is checked too.
    assert!(screen.select(&Target::Setting(Setting::CheckGates)));
    screen.press(KeyCode::Enter);
    screen.wait_for(&run.rt, "the check runs before every merge", |t| {
        t.contains("The check runs before     every merge")
    });

    let question = run
        .client
        .project(project)
        .and_then(|p| {
            p.chat().iter().rev().find_map(|e| match e.item {
                x100_core::fold::ChatItem::Message(m) => Some(m),
                _ => None,
            })
        })
        .expect("the chief's question");
    run.rt
        .block_on(client.send_chat(project, "Go ahead", vec![], Some(question)))
        .unwrap();
    let task = run
        .rt
        .block_on(client.wait_for(WAIT * 2, |s| {
            let p = s.projects.get(&project)?;
            let task = builders_task(p)?;
            held(p, task).then_some(task)
        }))
        .expect("the merge into main waits for review");

    // The chat's card says the report waits for review, not that it is done.
    screen.tui.app.set_tab(Tab::Chat);
    screen.wait_for(&run.rt, "the report waits for review in the chat", |t| {
        t.contains("reported · waits for your review")
    });

    // The list, and the review from it.
    screen.ctrl('w');
    let list = screen.wait_for(&run.rt, "the merge is listed", |t| {
        t.contains("Merge to review")
    });
    assert!(list.contains("and its check passed"), "{list}");
    assert!(list.contains("Enter review"), "{list}");
    screen.press(KeyCode::Enter);
    let review = screen.wait_for(&run.rt, "the review's diff is read", |t| {
        t.contains("site.html") && t.contains("<h1>Fernleaf</h1>")
    });
    assert!(
        review.contains("Review · Ship the Fernleaf site"),
        "{review}"
    );
    assert!(
        review.contains("Waits for your review to merge into main"),
        "{review}"
    );
    assert!(review.contains("✓ `echo 'test page::title"), "{review}");
    // Under the check, where the whole of its output is kept.
    let whole = run
        .client
        .project(project)
        .and_then(|p| {
            p.task(task)?.thread.iter().find_map(|e| match &e.said {
                x100_core::comment::Said::Check(r) => Some(p.file(r.log?)?.file.name.clone()),
                _ => None,
            })
        })
        .expect("the check's whole output is a file of the project");
    assert!(whole.starts_with("check-"), "{whole}");
    assert!(
        review.contains(&format!("    The whole of it is {whole}, in Files.")),
        "{review}"
    );
    assert!(review.contains("Generated by a tool"), "{review}");
    assert!(review.contains("5 files"), "{review}");

    // At 80 columns: the way back and the keys that do something now, and a long line wrapped
    // under itself, every row of it the line to comment on; a line of 3,500 characters shows
    // twelve rows and the rest on Enter.
    let mut narrow = run.tui_sized(Remember::none(), 80, 40);
    narrow.tui.app.open_project(project);
    narrow.ctrl('w');
    narrow.wait_for(&run.rt, "the merge is listed at 80 columns", |t| {
        t.contains("Merge to review")
    });
    narrow.press(KeyCode::Enter);
    let small = narrow.wait_for(&run.rt, "the review at 80 columns", |t| {
        t.contains("site.html")
    });
    let rows: Vec<&str> = small.lines().collect();
    assert!(
        rows[4].starts_with("Esc back · ↑↓ line · c comment · a approve"),
        "{small}"
    );
    assert!(rows.last().unwrap().starts_with("Esc back · "), "{small}");
    assert!(!small.contains("check again"), "no check is stuck: {small}");
    let line10 = Target::Line {
        file: "site.html".into(),
        line: 10,
        removed: false,
    };
    assert!(narrow.select(&line10));
    let at = narrow.text();
    let first = at
        .lines()
        .position(|l| l.contains("  10 +  <p>Vegetables from the valley"))
        .unwrap_or_else(|| panic!("{at}"));
    let next = at.lines().nth(first + 1).unwrap();
    assert!(
        next.starts_with("           ") && next.contains("by the river.</p>"),
        "{at}"
    );
    assert!(at.lines().all(|l| l.chars().count() <= 80));
    narrow.press(KeyCode::Down);
    assert_eq!(
        narrow.tui.app.selected(),
        Some(line10),
        "the line's second row is the line"
    );
    let bundle = Target::Line {
        file: "vendor.js".into(),
        line: 1,
        removed: false,
    };
    let whole = Target::WholeLine {
        file: "vendor.js".into(),
        line: 1,
        removed: false,
    };
    assert!(narrow.select(&whole));
    let cut = narrow.text();
    assert!(cut.contains("more characters: Enter shows all"), "{cut}");
    assert!(!cut.contains("899,900];"), "{cut}");
    narrow.press(KeyCode::Enter);
    assert!(narrow.select(&bundle));
    for _ in 0..60 {
        narrow.press(KeyCode::Down);
    }
    let end = narrow.text();
    assert!(
        end.contains("899,900];"),
        "the end of the line is shown: {end}"
    );
    assert!(!end.contains("Enter shows all"), "{end}");

    // A comment on line 9, the heading, reaches Site, which answers.
    assert!(screen.select(&Target::Line {
        file: "site.html".into(),
        line: 9,
        removed: false,
    }));
    screen.press(KeyCode::Char('c'));
    screen.type_text("Name the farm in full.");
    screen.press(KeyCode::Enter);
    let worker = run
        .rt
        .block_on(client.wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            let site = p.agents().find(|a| a.role == "Site")?.id;
            p.thread(On::Task(task))?
                .iter()
                .any(|e| {
                    e.comment()
                        .is_some_and(|c| c.by == Party::Agent(site) && c.in_reply_to.is_some())
                })
                .then_some(site)
        }))
        .expect("Site answers on the line");
    let line = run
        .client
        .project(project)
        .unwrap()
        .thread(On::Task(task))
        .unwrap()
        .iter()
        .find_map(|e| e.comment().and_then(|c| c.at.clone()))
        .unwrap();
    assert_eq!(line.writer.map(|w| w.agent), Some(worker));
    let shown = screen.wait_for(&run.rt, "the comment under its line", |t| {
        t.contains("┃ You") && t.contains("Name the farm in full.")
    });
    let at = |s: &str| shown.find(s).unwrap();
    assert!(
        at("<h1>Fernleaf</h1>") < at("Name the farm in full."),
        "{shown}"
    );

    // Sent back, the work comes up again with the line changed.
    screen.press(KeyCode::Char('b'));
    screen.type_text("Name it in full, please.");
    screen.press(KeyCode::Enter);
    let first = line.commit.clone();
    run.rt
        .block_on(client.wait_for(WAIT * 2, |s| {
            let p = s.projects.get(&project)?;
            let v = p.merge_of(task)?;
            (v.candidate != Some(&first) && held(p, task)).then_some(())
        }))
        .expect("a new merge waits for review");
    let again = screen.wait_for(&run.rt, "the new diff", |t| {
        t.contains("<h1>Fernleaf Farms</h1>")
    });
    assert!(again.contains("earlier version"), "{again}");

    // Main moves while the merge waits: the builder commits its stylesheet by hand, so the merge
    // made again no longer brings it. Approve lands nothing, and it waits for review again.
    let (dir, reviewed) = {
        let p = run.client.project(project).unwrap();
        let dir = p.project().unwrap().code_dir.clone().unwrap();
        (dir, p.merge_of(task).unwrap().candidate.cloned().unwrap())
    };
    let git = |args: &[&str]| {
        let o = std::process::Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(["-c", "user.name=b", "-c", "user.email=b@x"])
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {o:?}");
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    let css = git(&["show", &format!("{}:style.css", reviewed.0)]);
    std::fs::write(dir.join("style.css"), css).unwrap();
    git(&["add", "style.css"]);
    git(&["commit", "-qm", "The stylesheet, by hand"]);
    let moved = git(&["rev-parse", "HEAD"]);
    screen.press(KeyCode::Char('a'));
    run.rt
        .block_on(client.wait_for(WAIT * 2, |s| {
            let p = s.projects.get(&project)?;
            let v = p.merge_of(task)?;
            (v.candidate != Some(&reviewed) && held(p, task)).then_some(())
        }))
        .expect("the merge made again waits for review again");
    assert_eq!(git(&["rev-parse", "HEAD"]), moved, "nothing landed");
    let held_again = screen.wait_for(&run.rt, "the review says why it waits again", |t| {
        t.contains("Waits for your review again to merge into main: main moved 1 commit since")
    });
    assert!(!held_again.contains("style.css"), "{held_again}");
    screen.press(KeyCode::Esc);
    screen.tui.app.set_tab(Tab::Chat);
    screen.wait_for(&run.rt, "the card says it waits for review again", |t| {
        t.contains("reported · waits for your review again: main moved")
    });
    screen.ctrl('w');
    let list = screen.wait_for(&run.rt, "the merge is listed again", |t| {
        t.contains("waits for your review again to merge into main")
    });
    assert!(
        list.contains("the change differs from the one you read"),
        "{list}"
    );
    screen.press(KeyCode::Enter);
    screen.wait_for(&run.rt, "the review of the merge made again", |t| {
        t.contains("Waits for your review again")
    });

    screen.press(KeyCode::Char('a'));
    run.rt
        .block_on(client.wait_for(WAIT, |s| {
            let t = s.projects.get(&project)?.task(task)?;
            matches!(t.state, TaskState::Done(..)).then_some(())
        }))
        .expect("Approve lands the merge");
    screen.wait_for(&run.rt, "the review says it is done", |t| {
        t.contains("not waiting any more")
    });
    screen.press(KeyCode::Esc);
    screen.tui.app.set_tab(Tab::Chat);
    let chat = screen.wait_for(&run.rt, "the report is done once merged", |t| {
        t.contains("Fernleaf site\u{201d}, done")
    });
    assert!(
        chat.contains("sent back"),
        "the first report was sent back: {chat}"
    );
}
