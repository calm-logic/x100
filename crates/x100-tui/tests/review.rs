mod common;

use common::*;
use ratatui::crossterm::event::KeyCode;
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

fn workers_task(p: &ProjectState) -> Option<TaskId> {
    p.tasks()
        .find(|t| t.task.title == "Write the page")
        .map(|t| t.task.id)
}

fn held(p: &ProjectState, task: TaskId) -> bool {
    p.held_actions()
        .any(|a| matches!(a.action.request, x100_core::action::Request::Merge { task: t, .. } if t == Some(task)))
}

fn review_from_its_task(screen: &mut Screen, task: TaskId) {
    screen.tui.app.set_tab(Tab::Chat);
    screen.wait_for("the merge waits in the dock", |t| {
        t.contains("Merge · 1 of 1")
    });
    screen.tui.app.set_tab(Tab::Tasks);
    assert!(screen.select(&Target::Task(task)), "the task is listed");
    screen.press(KeyCode::Enter);
    let page = screen.wait_for("the task says its merge waits", |t| {
        t.contains("· r reviews")
    });
    assert!(page.contains("and its check passed"), "{page}");
    screen.press(KeyCode::Char('r'));
}

#[test]
fn a_merge_is_reviewed_commented_on_sent_back_and_approved_in_the_terminal() {
    let run = Run::scripted(SCRIPT, &[]);
    run.long_waits();
    let client = run.client.clone();
    let project: ProjectId = run.rt.block_on(async {
        let project = client
            .request(CreateProject {
                source: x100_proto::ProjectSource::New {
                    name: "Project".into(),
                },
                settings: None,
            })
            .await
            .expect("the project is created")
            .project;
        client
            .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ()))
            .await
            .expect("the client holds it");
        seed_request(&client, project).await;
        client
            .send_chat(project, "Ship the Fernleaf site", vec![], None)
            .await
            .expect("the first message is sent");
        client
            .wait_for(WAIT, |s| {
                let p = s.projects.get(&project)?;
                let project_lead = p.agent(p.project()?.lead)?;
                (!project_lead.waits.is_empty()).then_some(())
            })
            .await
            .expect("the project lead asks to be told to go");
        project
    });
    run.settle(project);
    let mut screen = run.tui_sized(Remember::none(), 220, 70);
    screen.tui.app.open_project(project);

    screen.tui.app.set_tab(Tab::Settings);
    assert!(screen.select(&Target::Setting(Setting::MergeReview)));
    screen.press(KeyCode::Enter);
    screen.wait_for("review is off", |t| {
        t.contains("Review merges before landing  off")
    });
    screen.press(KeyCode::Enter);
    screen.wait_for("review is on", |t| {
        t.contains("Review merges before landing  on")
    });
    assert!(
        screen
            .text()
            .contains("Agents review                 Every part")
    );
    assert!(screen.select(&Target::Setting(Setting::AgentsReview)));
    screen.press(KeyCode::Enter);
    screen.wait_for("agents review the finished work", |t| {
        t.contains("Agents review                 The finished work")
    });
    screen.press(KeyCode::Enter);
    screen.wait_for("agents review every part again", |t| {
        t.contains("Agents review                 Every part")
    });
    assert!(screen.select(&Target::Setting(Setting::Check)));
    screen.press(KeyCode::Enter);
    screen.type_text("echo 'test page::title ... ok'; echo 'test result: ok. 1 passed'");
    screen.press(KeyCode::Enter);
    screen.press(KeyCode::Enter);
    screen.wait_for("the check is set", |t| {
        t.contains("Check before a merge") && t.contains("echo 'test page::title ... ok'")
    });

    let question = run
        .client
        .project(project)
        .and_then(|p| p.open_questions().next().map(|q| q.message.id))
        .expect("the project lead's question");
    run.rt
        .block_on(client.send_chat(project, "Go ahead", vec![], Some(question)))
        .unwrap();
    let task = run
        .rt
        .block_on(client.wait_for(WAIT * 2, |s| {
            let p = s.projects.get(&project)?;
            let task = workers_task(p)?;
            held(p, task).then_some(task)
        }))
        .expect("the worker's landing on main waits for review");

    review_from_its_task(&mut screen, task);
    let review = screen.wait_for("the review's diff is read", |t| {
        t.contains("site.html") && t.contains("<h1>Fernleaf</h1>")
    });
    assert!(review.contains("Review · Write the page"), "{review}");
    assert!(
        review.contains("Waits for your review to merge into main"),
        "{review}"
    );
    assert!(review.contains("✓ `echo 'test page::title"), "{review}");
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
    for paging in ["[ previous", "] next"] {
        assert!(
            !review.contains(paging),
            "one page offers no {paging}: {review}"
        );
    }

    let mut narrow = run.tui_sized(Remember::none(), 80, 40);
    narrow.tui.app.open_project(project);
    review_from_its_task(&mut narrow, task);
    let small = narrow.wait_for("the review at 80 columns", |t| t.contains("site.html"));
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
    assert!(cut.contains("more characters · Enter"), "{cut}");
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
    assert!(!end.contains("more characters · Enter"), "{end}");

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
            let site = p.agents().find(|a| a.name == "Site")?.id;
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
    let shown = screen.wait_for("the comment under its line", |t| {
        t.contains("┃ You") && t.contains("Name the farm in full.")
    });
    let at = |s: &str| shown.find(s).unwrap();
    assert!(
        at("<h1>Fernleaf</h1>") < at("Name the farm in full."),
        "{shown}"
    );

    screen.press(KeyCode::Char('b'));
    screen.type_text("Name it in full, please.");
    screen.press(KeyCode::Enter);
    let first = line.commit.clone();
    run.rt
        .block_on(client.wait_for(WAIT * 2, |s| {
            let p = s.projects.get(&project)?;
            let v = p.task_merge(task)?;
            (v.candidate != Some(&first) && held(p, task)).then_some(())
        }))
        .expect("a new merge waits for review");
    let again = screen.wait_for("the new diff", |t| t.contains("<h1>Fernleaf Farms</h1>"));
    assert!(again.contains("earlier version"), "{again}");

    let (dir, reviewed) = {
        let p = run.client.project(project).unwrap();
        let dir = p.project().unwrap().code_dir.clone().unwrap();
        (dir, p.task_merge(task).unwrap().candidate.cloned().unwrap())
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
            let v = p.task_merge(task)?;
            (v.candidate != Some(&reviewed) && held(p, task)).then_some(())
        }))
        .expect("the merge made again waits for review again");
    assert_eq!(git(&["rev-parse", "HEAD"]), moved, "nothing landed");
    let held_again = screen.wait_for("the review says why it waits again", |t| {
        t.contains("Waits for your review again to merge into main: main moved 1 commit since")
    });
    assert!(!held_again.contains("style.css"), "{held_again}");
    screen.press(KeyCode::Esc);
    screen.press(KeyCode::Char('r'));
    let again = screen.wait_for("the review of the merge made again", |t| {
        t.contains("Waits for your review again")
    });
    assert!(
        again.contains("the change differs from the one you read"),
        "{again}"
    );

    screen.press(KeyCode::Char('a'));
    run.rt
        .block_on(client.wait_for(WAIT, |s| {
            let t = s.projects.get(&project)?.task(task)?;
            matches!(t.state, TaskState::Done(..)).then_some(())
        }))
        .expect("Approve lands the merge");
    screen.wait_for("the review says it is done", |t| {
        t.contains("not waiting any more")
    });
    screen.press(KeyCode::Esc);
    screen.tui.app.set_tab(Tab::Chat);
    run.settle(project);
    screen.text();
    let chat = screen.tui.app.page(160).unwrap().plain();
    assert!(
        chat.contains("The Fernleaf site is ready to ship.")
            && !chat.contains("Project lead report on"),
        "{chat}"
    );
}

#[test]
fn a_diff_of_two_pages_hints_next_then_previous() {
    let script = SCRIPT.replace(
        "{ run = \"printf",
        "{ run = \"seq 1 1900 > zy-numbers.txt; seq 1 1900 > zz-numbers.txt\" },\n  { run = \"printf",
    );
    let run = Run::scripted(&script, &[]);
    run.long_waits();
    let client = run.client.clone();
    let (project, task) = run.rt.block_on(async {
        let project = client
            .request(CreateProject {
                source: x100_proto::ProjectSource::New {
                    name: "Project".into(),
                },
                settings: None,
            })
            .await
            .expect("the project is created")
            .project;
        client
            .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ()))
            .await
            .expect("the client holds it");
        seed_request(&client, project).await;
        client
            .send_chat(project, "Ship the Fernleaf site", vec![], None)
            .await
            .expect("the first message is sent");
        let question = client
            .wait_for(WAIT, |s| {
                let p = s.projects.get(&project)?;
                p.open_questions().next().map(|q| q.message.id)
            })
            .await
            .expect("the project lead asks to be told to go");
        client
            .change_setting(
                project,
                x100_core::project::SettingChange::MergeReview(Some(true)),
            )
            .await
            .expect("merges wait for review");
        let check = x100_core::review::CheckCommand {
            command: "true".into(),
            dir: "".into(),
            limit: std::time::Duration::from_secs(60),
            network: false,
        };
        client
            .change_setting(
                project,
                x100_core::project::SettingChange::Check(Some(check)),
            )
            .await
            .expect("the check is set");
        client
            .send_chat(project, "Go ahead", vec![], Some(question))
            .await
            .expect("the answer is sent");
        let task = client
            .wait_for(WAIT * 2, |s| {
                let p = s.projects.get(&project)?;
                let task = workers_task(p)?;
                held(p, task).then_some(task)
            })
            .await
            .expect("the worker's landing on main waits for review");
        (project, task)
    });
    run.settle(project);
    let mut screen = run.tui_sized(Remember::none(), 220, 70);
    screen.tui.app.open_project(project);
    review_from_its_task(&mut screen, task);
    let first = screen.wait_for("the first page offers the next", |t| t.contains("] next"));
    assert!(!first.contains("[ previous"), "{first}");
    screen.press(KeyCode::Char(']'));
    let second = screen.wait_for("the second page offers the previous", |t| {
        t.contains("[ previous") && t.contains("zz-numbers.txt")
    });
    assert!(!second.contains("] next"), "{second}");
    screen.press(KeyCode::Char('['));
    screen.wait_for("back on the first page", |t| {
        t.contains("] next") && !t.contains("[ previous")
    });
}
