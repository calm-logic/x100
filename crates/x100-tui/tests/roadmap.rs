//! The Tasks tab as a living roadmap in the terminal, against a real daemon on the fake harness,
//! at 80 columns: the scripted shop's work in progress and planned shows and its finished work
//! does not until `f`; a branch folds with Space, ← and →; Enter opens a task's thread, and a
//! comment left there with `c` reaches the task's owner, whose answer joins the thread. A file
//! opens to its comments the same way. A tree five levels deep still fits.

mod common;

use common::*;
use ratatui::crossterm::event::KeyCode;
use x100_core::comment::Target as On;
use x100_core::control::StopTarget;
use x100_core::fold::ProjectState;
use x100_core::id::{ProjectId, TaskId};
use x100_core::party::Party;
use x100_core::task::TaskState;
use x100_proto::CreateProject;
use x100_tui::app::Tab;
use x100_tui::page::Target;
use x100_tui::remember::Remember;

const SCRIPT: &str = include_str!("../../x100-app/screenshots/roadmap.toml");

struct Open {
    run: Run,
    project: ProjectId,
    screen: Screen,
}

fn task(s: &ProjectState, title: &str) -> TaskId {
    s.tasks()
        .find(|t| t.task.title == title)
        .unwrap_or_else(|| panic!("no task {title}"))
        .task
        .id
}

/// The scripted Fernleaf shop, settled, with Deploy stopped, on a terminal 80 columns wide.
fn shop() -> Open {
    let run = Run::scripted(SCRIPT, &[]);
    run.long_waits();
    let client = run.client.clone();
    let project = run.rt.block_on(async {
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
            .send_chat(project, "Launch the Fernleaf shop", vec![], None)
            .await
            .expect("the first message is sent");
        client
            .wait_for(WAIT, |s| {
                let p = s.projects.get(&project)?;
                let copy = p.tasks().find(|t| t.task.title == "Launch copy")?;
                let deploy = p.tasks().find(|t| t.task.title == "Deploy")?;
                p.tasks()
                    .find(|t| t.task.title == "Add a newsletter link")?;
                (matches!(copy.state, TaskState::Done(..))
                    && !p
                        .agent(deploy.state.assignment()?.assignee)?
                        .waits
                        .is_empty())
                .then_some(())
            })
            .await
            .expect("the shop's stories reach where the script leaves them");
        project
    });
    run.settle(project);
    let deploy = task(&client.project(project).unwrap(), "Deploy");
    run.rt
        .block_on(client.request(x100_proto::StopWork {
            project,
            target: StopTarget::Task(deploy),
        }))
        .expect("Deploy is stopped");
    run.settle(project);
    let mut screen = run.tui_sized(Remember::none(), 80, 50);
    screen.tui.app.open_project(project);
    screen.tui.app.set_tab(Tab::Tasks);
    Open {
        run,
        project,
        screen,
    }
}

impl Open {
    fn state(&self) -> ProjectState {
        self.run.caught_up(self.project)
    }

    fn select(&mut self, title: &str) {
        let id = task(&self.state(), title);
        assert!(
            self.screen.select(&Target::Task(id)),
            "{title} is not listed on\n{}",
            self.screen.text()
        );
    }

    fn wait(&mut self, what: &str, done: impl FnMut(&str) -> bool) -> String {
        self.screen.wait_for(&self.run.rt, what, done)
    }
}

/// The titles on the screen, top to bottom, of `titles`.
fn order<'a>(screen: &str, titles: &[&'a str]) -> Vec<&'a str> {
    let mut at: Vec<(usize, &str)> = titles
        .iter()
        .filter_map(|t| screen.find(&format!(" {t} ")).map(|i| (i, *t)))
        .collect();
    at.sort();
    at.into_iter().map(|(_, t)| t).collect()
}

/// Every task of the shop, in the tree's order.
fn titles() -> Vec<&'static str> {
    vec![
        "Launch the Fernleaf shop",
        "Landing page",
        "Build the landing page",
        "Add a newsletter link",
        "Waitlist form",
        "Launch copy",
        "Deploy",
        "Checkout",
        "Reviews",
    ]
}

fn line<'a>(screen: &'a str, title: &str) -> &'a str {
    screen
        .lines()
        .find(|l| l.contains(&format!(" {title} ")))
        .unwrap_or_else(|| panic!("no line for {title} on\n{screen}"))
}

#[test]
fn the_tab_shows_work_in_progress_and_planned_and_finished_work_only_after_f() {
    let mut o = shop();
    let text = o.screen.text();
    assert_eq!(
        order(&text, &titles()),
        [
            "Launch the Fernleaf shop",
            "Landing page",
            "Add a newsletter link",
            "Waitlist form",
            "Deploy",
            "Checkout",
            "Reviews",
        ],
        "on\n{text}"
    );
    assert!(text.contains("2 finished tasks: f shows them."), "{text}");
    assert!(line(&text, "Waitlist form").contains("Failed, in review"));
    assert!(line(&text, "Deploy").contains("Stopped"));
    assert!(line(&text, "Landing page").contains("Done"));
    assert!(
        line(&text, "Add a newsletter link").starts_with("      "),
        "set in two levels:\n{text}"
    );
    for l in text.lines() {
        assert!(l.chars().count() <= 80, "{l}");
    }

    o.screen.press(KeyCode::Char('f'));
    let text = o.screen.text();
    assert_eq!(order(&text, &titles()), titles(), "in place, on\n{text}");
    assert!(line(&text, "Launch copy").contains("Failed"));
    assert!(
        text.contains("2 finished tasks: f folds them away."),
        "{text}"
    );
    o.screen.press(KeyCode::Char('f'));
    assert!(!o.screen.text().contains(" Launch copy "));
}

#[test]
fn a_branch_folds_and_opens_with_its_roll_up_and_what_needs_the_builder() {
    let mut o = shop();
    o.select("Launch the Fernleaf shop");
    o.screen.press(KeyCode::Char(' '));
    let text = o.screen.text();
    assert_eq!(
        order(&text, &titles()),
        ["Launch the Fernleaf shop", "Checkout", "Reviews"],
        "on\n{text}"
    );
    assert!(line(&text, "Launch the Fernleaf shop").contains("▸"));
    let lines: Vec<_> = text.lines().collect();
    let at = lines
        .iter()
        .position(|l| l.contains(" Launch the Fernleaf shop "))
        .unwrap();
    assert!(
        lines[at + 1].contains("Needs you") && lines[at + 1].contains("2 of 6 done, 1 failed"),
        "the roll-up and the chief's question stay in sight: {}",
        lines[at + 1]
    );
    o.screen.press(KeyCode::Right);
    assert!(o.screen.text().contains(" Deploy "));
    o.screen.press(KeyCode::Left);
    assert!(!o.screen.text().contains(" Deploy "));
    o.screen.press(KeyCode::Char(' '));
    assert!(line(&o.screen.text(), "Launch the Fernleaf shop").contains("▾"));
}

#[test]
fn enter_opens_a_tasks_thread_and_a_comment_left_there_reaches_its_owner() {
    let mut o = shop();
    o.select("Landing page");
    o.screen.press(KeyCode::Enter);
    let text = o.screen.text();
    for said in [
        "Landing page",
        "Chief asked",
        "The shop's front page, with the plants of the month.",
        "Site reported it done",
        "The landing page is up.",
        "This work is finished. A comment reaches Site",
    ] {
        assert!(text.contains(said), "{said:?} is not on\n{text}");
    }
    assert!(
        text.find("Chief asked") < text.find("Site reported it done"),
        "oldest first:\n{text}"
    );
    o.screen.press(KeyCode::Char('c'));
    assert!(o.screen.text().contains("Comment, for Site"));
    o.screen.type_text("Make the hero bigger, please.");
    o.screen.press(KeyCode::Enter);
    let text = o.wait("Site's answer shows in the thread", |s| {
        s.contains("a bigger hero is new work")
    });
    assert!(
        text.find("Make the hero bigger, please.") < text.find("a bigger hero is new work"),
        "{text}"
    );
    let story = task(&o.state(), "Landing page");
    let site = o.state().agents().find(|a| a.role == "Site").unwrap().id;
    let s = o.state();
    let comments: Vec<_> = s
        .thread(On::Task(story))
        .unwrap()
        .iter()
        .filter_map(|e| e.comment())
        .collect();
    assert_eq!(comments.len(), 2);
    assert_eq!(comments[0].by, Party::Builder);
    assert_eq!(
        (comments[1].by, comments[1].in_reply_to),
        (Party::Agent(site), Some(comments[0].id)),
        "the story's owner answered the builder's comment"
    );
    o.screen.press(KeyCode::Esc);
    assert!(
        o.screen.text().contains("Add a newsletter link"),
        "back to the tree"
    );
}

#[test]
fn enter_opens_a_files_comments_and_c_leaves_one() {
    let mut o = shop();
    let client = o.run.client.clone();
    let file = o
        .run
        .rt
        .block_on(client.upload_file(
            o.project,
            "palette.md",
            "text/markdown",
            b"Greens\n".to_vec(),
        ))
        .expect("the file is held");
    o.run.caught_up(o.project);
    o.screen.tui.app.set_tab(Tab::Files);
    assert!(o.screen.select(&Target::File(file.id)));
    o.screen.press(KeyCode::Enter);
    let text = o.screen.text();
    assert!(
        text.contains("palette.md") && text.contains("A comment reaches Chief"),
        "{text}"
    );
    o.screen.press(KeyCode::Char('c'));
    o.screen.type_text("Use these greens.");
    o.screen.press(KeyCode::Enter);
    o.wait("the comment shows in the file's thread", |s| {
        s.contains("Use these greens.")
    });
    assert!(
        o.state()
            .thread(On::File(file.id))
            .unwrap()
            .iter()
            .filter_map(|e| e.comment())
            .any(|c| c.by == Party::Builder && c.body == "Use these greens."),
    );
}

/// Five levels under an epic at 80 columns: each level is set in two columns, the title is cut to
/// what is left, and the status stays on the line.
#[test]
fn a_tree_five_levels_deep_reads_at_80_columns() {
    let mut o = shop();
    let client = o.run.client.clone();
    let mut parent = task(&o.state(), "Checkout");
    o.run.rt.block_on(async {
        for level in 1..=5 {
            parent = client
                .raise_task(
                    o.project,
                    format!("Level {level}: a long title that says a good deal about the work"),
                    "Do it.",
                    parent,
                )
                .await
                .expect("raised");
        }
    });
    let text = o.wait("the fifth level is listed", |s| s.contains("Level 5"));
    let deepest = text.lines().find(|l| l.contains("Level 5")).unwrap();
    assert!(deepest.starts_with(&" ".repeat(10)), "{deepest}");
    assert!(deepest.contains('…'), "the title is cut: {deepest}");
    assert!(deepest.ends_with("New idea"), "{deepest}");
    assert!(deepest.chars().count() <= 80);
}
