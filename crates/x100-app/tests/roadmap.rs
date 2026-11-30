//! The Tasks tab as a living roadmap, against a real daemon on the fake harness, without a display:
//! a scripted project leaves a task in each status the run can hold, and the tab shows those in
//! progress and planned and none finished until the finished ones are opened; a branch collapses
//! and opens; a task opens to its thread, and a comment left there reaches its owner, whose answer
//! joins the thread. A thousand tasks and a thread of five hundred entries open with only what is
//! in view laid out.

mod common;

use std::time::{Duration, Instant};

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle};
use x100_app::shell::Shell;
use x100_app::tabs::{MainPanel, Tab};
use x100_app::tasks::TasksView;
use x100_app::thread::ThreadView;
use x100_client::Client;
use x100_client::roadmap::{Folding, Roadmap, Row, Status, What, Who};
use x100_core::comment::{Said, Target};
use x100_core::control::StopTarget;
use x100_core::fold::ProjectState;
use x100_core::id::{ProjectId, TaskId};
use x100_core::party::Party;
use x100_core::task::{Phase, TaskState};
use x100_proto::CreateProject;

const SCRIPT: &str = include_str!("../screenshots/roadmap.toml");

struct Open {
    run: Run,
    client: Client,
    project: ProjectId,
    window: WindowHandle<Shell>,
    vcx: VisualTestContext,
}

fn task(s: &ProjectState, title: &str) -> TaskId {
    s.tasks()
        .find(|t| t.task.title == title)
        .unwrap_or_else(|| panic!("no task {title}"))
        .task
        .id
}

/// The scripted Fernleaf shop, settled, with Deploy stopped by the builder, and the window open.
fn shop() -> Open {
    let mut run = Run::scripted(SCRIPT);
    let client = run.client();
    run.long_waits(&client);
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
                    && p.agent(deploy.state.assignment()?.assignee)?
                        .waits
                        .values()
                        .next()
                        .is_some())
                .then_some(())
            })
            .await
            .expect("the shop's stories reach where the script leaves them");
        project
    });
    run.settle(&client, project);
    let deploy = task(&client.project(project).unwrap(), "Deploy");
    run.rt
        .block_on(client.request(x100_proto::StopWork {
            project,
            target: StopTarget::Task(deploy),
        }))
        .expect("Deploy is stopped");
    run.settle(&client, project);
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Team").is_some()
    });
    Open {
        run,
        client,
        project,
        window,
        vcx,
    }
}

impl Open {
    fn state(&self) -> ProjectState {
        self.client.project(self.project).expect("the project")
    }

    fn open<V: 'static>(&mut self, tab: Tab) -> Entity<V> {
        click(&mut self.vcx, leak(format!("tab-{}", tab.name())));
        let main: Entity<MainPanel> = self.vcx.read(|cx| {
            self.window
                .read(cx)
                .unwrap()
                .project(self.project)
                .unwrap()
                .main
                .clone()
        });
        self.vcx
            .read(|cx| main.read(cx).tab_view::<V>(tab))
            .expect("the tab's view")
    }

    fn click(&mut self, selector: String) {
        click(&mut self.vcx, leak(selector));
    }
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn rows(vcx: &VisualTestContext, tasks: &Entity<TasksView>) -> Vec<Row> {
    vcx.read(|cx| {
        tasks
            .read(cx)
            .rows()
            .iter()
            .filter_map(|r| r.read(cx).shown().cloned())
            .collect()
    })
}

fn titles(rows: &[Row]) -> Vec<(usize, String, Status)> {
    rows.iter()
        .map(|r| (r.depth, r.title.clone(), r.status))
        .collect()
}

fn number(rows: &[Row], title: &str) -> usize {
    rows.iter()
        .find(|r| r.title == title)
        .unwrap_or_else(|| panic!("no row {title} in {:?}", titles(rows)))
        .number
}

fn owned(rows: &[(usize, &str, Status)]) -> Vec<(usize, String, Status)> {
    rows.iter()
        .map(|(d, t, s)| (*d, (*t).to_owned(), *s))
        .collect()
}

/// What the tab shows while finished work is folded away: every task that is not finished, and a
/// finished one with a follow-up open under it.
const FOLDED: [(usize, &str, Status); 7] = [
    (0, "Launch the Fernleaf shop", Status::InProgress),
    (1, "Landing page", Status::Done),
    (2, "Add a newsletter link", Status::NewIdea),
    (1, "Waitlist form", Status::InReview { failed: true }),
    (1, "Deploy", Status::Stopped),
    (0, "Checkout", Status::NewIdea),
    (0, "Reviews", Status::NewIdea),
];

#[test]
fn the_tab_shows_work_in_progress_and_planned_and_finished_work_only_once_opened() {
    let mut o = shop();
    let tasks = o.open::<TasksView>(Tab::Tasks);
    o.vcx.run_until_parked();
    pump_until(&mut o.vcx, "the roadmap is drawn", |vcx| {
        titles(&rows(vcx, &tasks)) == owned(&FOLDED)
    });
    let shown = rows(&o.vcx, &tasks);
    assert_eq!(
        shown,
        Roadmap::read(&o.state(), &Folding::default()).rows,
        "the rows are the client's roadmap"
    );
    assert!(
        shown.iter().all(|r| r.branch != Phase::Done),
        "nothing finished is in sight: {:?}",
        titles(&shown)
    );
    assert_eq!(
        o.vcx
            .read(|cx| tasks.read(cx).finished_words().map(str::to_owned)),
        Some("2 finished, folded away".to_owned()),
        "the landing page's own step, and the copy accepted as failed"
    );
    let epic = &shown[0];
    assert_eq!(
        epic.needs_words().as_deref(),
        Some("Needs you"),
        "the chief's question"
    );
    assert_eq!(epic.needs_you_below, 1, "the stopped Deploy");

    o.click("finished".into());
    pump_until(&mut o.vcx, "the finished work shows in place", |vcx| {
        titles(&rows(vcx, &tasks))
            == owned(&[
                (0, "Launch the Fernleaf shop", Status::InProgress),
                (1, "Landing page", Status::Done),
                (2, "Build the landing page", Status::Done),
                (2, "Add a newsletter link", Status::NewIdea),
                (1, "Waitlist form", Status::InReview { failed: true }),
                (1, "Launch copy", Status::Failed),
                (1, "Deploy", Status::Stopped),
                (0, "Checkout", Status::NewIdea),
                (0, "Reviews", Status::NewIdea),
            ])
    });
    o.click("finished".into());
    pump_until(&mut o.vcx, "and folds away again", |vcx| {
        titles(&rows(vcx, &tasks)) == owned(&FOLDED)
    });
}

#[test]
fn a_branch_collapses_with_its_roll_up_and_what_needs_the_builder_and_opens_again() {
    let mut o = shop();
    let tasks = o.open::<TasksView>(Tab::Tasks);
    pump_until(&mut o.vcx, "the roadmap is drawn", |vcx| {
        titles(&rows(vcx, &tasks)) == owned(&FOLDED)
    });
    let open = rows(&o.vcx, &tasks);
    let landing = number(&open, "Landing page");
    o.click(format!("task-fold-{landing}"));
    pump_until(&mut o.vcx, "the story is collapsed", |vcx| {
        !rows(vcx, &tasks)
            .iter()
            .any(|r| r.title == "Add a newsletter link")
    });
    let epic = number(&open, "Launch the Fernleaf shop");
    o.click(format!("task-fold-{epic}"));
    pump_until(&mut o.vcx, "the epic is collapsed", |vcx| {
        titles(&rows(vcx, &tasks))
            == owned(&[
                (0, "Launch the Fernleaf shop", Status::InProgress),
                (0, "Checkout", Status::NewIdea),
                (0, "Reviews", Status::NewIdea),
            ])
    });
    let closed = rows(&o.vcx, &tasks);
    assert!(closed[0].collapsed);
    assert_eq!(
        closed[0].below, open[0].below,
        "a collapsed branch keeps its roll-up"
    );
    assert_eq!(
        closed[0].below.map(|b| b.words()).as_deref(),
        Some("2 of 6 done, 1 failed")
    );
    assert_eq!(
        closed[0].needs_you_below, 1,
        "the stopped Deploy is under it"
    );

    o.click(format!("task-fold-{epic}"));
    pump_until(
        &mut o.vcx,
        "the epic opens with the story still collapsed",
        |vcx| {
            let now = rows(vcx, &tasks);
            now.iter().any(|r| r.title == "Deploy")
                && !now.iter().any(|r| r.title == "Add a newsletter link")
        },
    );
    o.click(format!("task-fold-{landing}"));
    pump_until(&mut o.vcx, "and the story opens", |vcx| {
        titles(&rows(vcx, &tasks)) == owned(&FOLDED)
    });
}

#[test]
fn a_task_opens_to_its_thread_and_a_comment_left_there_reaches_its_owner() {
    let mut o = shop();
    let tasks = o.open::<TasksView>(Tab::Tasks);
    pump_until(&mut o.vcx, "the roadmap is drawn", |vcx| {
        titles(&rows(vcx, &tasks)) == owned(&FOLDED)
    });
    let landing = number(&rows(&o.vcx, &tasks), "Landing page");
    o.click(format!("task-row-{landing}"));
    let thread: Entity<ThreadView> = {
        pump_until(&mut o.vcx, "the thread opens", |vcx| {
            vcx.read(|cx| tasks.read(cx).thread().is_some())
        });
        o.vcx.read(|cx| tasks.read(cx).thread().cloned()).unwrap()
    };
    let said = |vcx: &VisualTestContext| -> Vec<(String, String)> {
        vcx.read(|cx| {
            thread
                .read(cx)
                .shown()
                .map(|t| {
                    t.entries
                        .iter()
                        .map(|e| {
                            let what = match &e.what {
                                What::Asked { body, .. } => format!("asked: {body}"),
                                What::Comment { body, .. } => format!("said: {body}"),
                                What::Report { summary, .. } => format!("reported: {summary}"),
                                What::Recording { name, .. } => format!("recorded: {name}"),
                                What::Check { words, .. } => format!("checked: {words}"),
                                What::Remade { words } => format!("remade: {words}"),
                            };
                            (e.who.name().to_owned(), what)
                        })
                        .collect()
                })
                .unwrap_or_default()
        })
    };
    assert_eq!(
        said(&o.vcx),
        [
            (
                "Chief".to_owned(),
                "asked: The shop's front page, with the plants of the month.".to_owned()
            ),
            (
                "Site".to_owned(),
                "reported: The landing page is up.".to_owned()
            ),
        ]
    );
    let shown = o.vcx.read(|cx| thread.read(cx).shown().cloned()).unwrap();
    assert!(shown.finished);
    assert!(
        shown.about.starts_with("Story \u{b7} T-"),
        "{}",
        shown.about
    );
    assert!(
        shown
            .reaches_words()
            .starts_with("This work is finished. A comment reaches Site"),
        "{}",
        shown.reaches_words()
    );
    assert!(
        rows(&o.vcx, &tasks)
            .iter()
            .any(|r| r.title == "Landing page"),
        "the tree stays beside the thread"
    );

    o.click("thread-input".into());
    o.vcx.simulate_input("Make the hero bigger, please.");
    o.click("thread-send".into());
    let story = task(&o.state(), "Landing page");
    let site = o
        .state()
        .agents()
        .find(|a| a.role == "Site")
        .map(|a| a.id)
        .unwrap();
    let (client, project) = (o.client.clone(), o.project);
    let answer = pump_for(
        &mut o.vcx,
        &client,
        ("Site answers in the thread", WAIT),
        move |s| {
            let p = s.projects.get(&project)?;
            let thread = p.thread(Target::Task(story))?;
            let asked = thread
                .iter()
                .filter_map(|e| e.comment())
                .find(|c| c.by == Party::Builder && c.body == "Make the hero bigger, please.")?;
            thread
                .iter()
                .filter_map(|e| e.comment())
                .find(|c| c.in_reply_to == Some(asked.id))
                .map(|c| (c.by, c.body.clone()))
        },
    );
    assert_eq!(
        answer,
        (
            Party::Agent(site),
            "The story is finished, so a bigger hero is new work: the chief will hand it out."
                .to_owned()
        ),
        "the comment reached Site, the story's owner, and its answer joined the thread"
    );
    pump_until(
        &mut o.vcx,
        "the thread shows the comment and the answer",
        |vcx| said(vcx).len() == 4,
    );
    let shown = o.vcx.read(|cx| thread.read(cx).shown().cloned()).unwrap();
    assert_eq!(shown.entries[2].who, Who::Builder);
    assert!(
        matches!(&shown.entries[3].who, Who::Agent { id, .. } if *id == site),
        "{:?}",
        shown.entries[3]
    );
    assert!(
        o.vcx
            .read(|cx| thread.read(cx).input().read(cx).text().is_empty()),
        "the box is empty once the daemon has the comment"
    );
    assert!(
        o.state()
            .thread(Target::Task(story))
            .unwrap()
            .iter()
            .any(|e| matches!(&e.said, Said::Comment(c) if c.by == Party::Builder)),
        "the comment is in the log"
    );
}

/// A thousand tasks five levels deep (raised by the chief) and a thread of five hundred comments.
/// The tab and the thread each lay out only what is in view.
#[test]
fn a_thousand_tasks_and_a_thread_of_five_hundred_lay_out_only_what_is_in_view() {
    const TASKS: usize = 1_000;
    const COMMENTS: usize = 500;
    let mut script = String::from(
        r##"
[harness]
name = "fake-large"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "PROJECT: not set up yet" }
steps = [
  { call = { set_up_project = { name = "Large", intent = "Large tree.", brief = "Build large tree." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "A task for you: Build large tree" }
steps = [
  { call = { write_spec = { spec = "brd", status = "draft", body = "# BRD\n## Checkout\n- BRD-1: Checkout flow\n" } } },
  { call = { raise_task = { title = "Checkout", ask = "Top.", attachments = [], serves = { spec = "brd", section = "Checkout" } } }, save = "top" },
"##,
    );
    for i in 0..TASKS {
        let depth = i % 5;
        let parent = if depth == 0 {
            "top".to_owned()
        } else {
            format!("d{}", depth - 1)
        };
        script.push_str(&format!(
            "  {{ call = {{ raise_task = {{ title = \"Task {i}\", ask = \"Do it.\", attachments = [], parent = \"{{{{{parent}.task}}}}\" }} }}, save = \"d{depth}\" }},\n"
        ));
    }
    script.push_str(
        r#"  { call = { schedule = { when = { once = { at = 1795000000000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Current task}}", progress = { note = "Planned.", done = 10 } } } },
]

[[turn]]
repeat = true
steps = [{ text = "Noted." }]
"#,
    );
    let mut run = Run::scripted(&script);
    let client = run.client();
    run.long_waits(&client);
    let made = Instant::now();
    let (project, top) = run.rt.block_on(async {
        let project = client
            .request(CreateProject {
                dir: None,
                settings: None,
            })
            .await
            .expect("the project is created")
            .project;
        until(&client, project, "the client holds it", |p| {
            p.project().map(|_| ())
        })
        .await;
        client
            .send_chat(project, "Build large tree", vec![], None)
            .await
            .expect("sent");
        until(&client, project, "all tasks raised", |p| {
            (p.tasks().count() >= TASKS + 2).then_some(())
        })
        .await;
        let top = task(&client.project(project).unwrap(), "Checkout");
        client
            .request(x100_proto::PauseProject { project })
            .await
            .expect("paused");
        let mut batch = tokio::task::JoinSet::new();
        for i in 0..COMMENTS {
            let client = client.clone();
            batch.spawn(async move {
                client
                    .comment(project, Target::Task(top), format!("Comment {i}"), None)
                    .await
            });
        }
        while let Some(done) = batch.join_next().await {
            done.expect("the task ran").expect("the comment is taken");
        }
        until(&client, project, "the client holds them", |p| {
            (p.tasks().count() >= TASKS + 2 && p.thread(Target::Task(top))?.len() >= COMMENTS)
                .then_some(())
        })
        .await;
        (project, top)
    });
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Team").is_some()
    });
    let mut o = Open {
        run,
        client,
        project,
        window,
        vcx,
    };
    eprintln!(
        "made {TASKS} tasks and {COMMENTS} comments in {:?}",
        made.elapsed()
    );

    let state = o.state();
    let read = Instant::now();
    let map = Roadmap::read(&state, &Folding::default());
    let roadmap_took = read.elapsed();
    assert!(map.rows.len() > TASKS, "{} rows", map.rows.len());
    assert_eq!(map.rows.iter().map(|r| r.depth).max(), Some(5));

    // The window takes in the events it was sent while the test made them, before it is timed.
    let caught_up = Instant::now();
    pump(&mut o.vcx);
    eprintln!(
        "the window took in the new events in {:?}",
        caught_up.elapsed()
    );
    let opened = Instant::now();
    let tasks = o.open::<TasksView>(Tab::Tasks);
    pump_until(&mut o.vcx, "the tab lists every row", |vcx| {
        vcx.read(|cx| tasks.read(cx).rows().len()) == map.rows.len()
    });
    let tab_took = opened.elapsed();
    let laid = o.vcx.read(|cx| tasks.read(cx).laid_out());
    assert!(laid > 0 && laid < 40, "{laid} rows were laid out");
    let refreshed = Instant::now();
    o.vcx
        .update(|_, cx| tasks.update(cx, |t, cx| t.toggle_finished(cx)));
    eprintln!(
        "one refresh of {} rows took {:?}",
        map.rows.len(),
        refreshed.elapsed()
    );

    let number = map.rows.iter().find(|r| r.id == top).unwrap().number;
    let opened = Instant::now();
    o.click(format!("task-row-{number}"));
    pump_until(&mut o.vcx, "the thread opens", |vcx| {
        vcx.read(|cx| {
            tasks.read(cx).thread().is_some_and(|t| {
                t.read(cx)
                    .shown()
                    .is_some_and(|s| s.entries.len() > COMMENTS)
            })
        })
    });
    o.vcx.run_until_parked();
    let thread_took = opened.elapsed();
    let thread = o.vcx.read(|cx| tasks.read(cx).thread().cloned()).unwrap();
    let laid = o.vcx.read(|cx| thread.read(cx).laid_out());
    assert!(laid > 0 && laid < 60, "{laid} entries were laid out");
    eprintln!(
        "roadmap of {} rows worked out in {roadmap_took:?}; the tab drawn in {tab_took:?}; a \
         thread of {} entries opened in {thread_took:?}",
        map.rows.len(),
        COMMENTS + 1,
    );
    // A debug build on a loaded machine: generous, to catch a tree laid out whole.
    assert!(roadmap_took < Duration::from_secs(2), "{roadmap_took:?}");
}

/// A recording's card in Files draws its first frame, decoded alone, under the GIF, so it shows
/// while GPUI decodes every frame (`first_frame.rs` measures the two). GPUI's test executor
/// finishes that decoding before it parks, so the order itself is not observable here. One of the
/// README's recordings stands in for one the browser made, attached as comment evidence in a task
/// thread so its first frame renders inline.
#[test]
fn a_recordings_card_draws_its_first_frame() {
    let mut o = shop();
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/media/tabs.gif"
    ))
    .expect("the recording");
    let file = o
        .run
        .rt
        .block_on(
            o.client
                .upload_file(o.project, "tabs.gif", "image/gif", bytes),
        )
        .expect("the file is held");
    let task = o
        .state()
        .tasks()
        .find(|t| t.task.title == "Add a newsletter link")
        .expect("the task")
        .task
        .id;
    o.run
        .rt
        .block_on(o.client.comment_with_evidence(
            o.project,
            Target::Task(task),
            "Recorded the walkthrough.",
            None,
            vec![x100_core::evidence::EvidenceDraft {
                kind: x100_core::evidence::EvidenceKind::BrowserRecording {
                    of: "index.html".into(),
                    steps: vec![],
                },
                summary: "Tabs walkthrough".into(),
                file: Some(file.id),
                captured_on: None,
            }],
        ))
        .expect("evidence comment posted");
    let tasks = o.open::<TasksView>(Tab::Tasks);
    o.vcx
        .update(|_, cx| tasks.update(cx, |t, cx| t.open_task(task, cx)));
    let first = leak(format!("first-frame-{}", file.id));
    pump_until(&mut o.vcx, "the first frame is drawn", |vcx| {
        bounds(vcx, first).is_some()
    });
    let session = o
        .vcx
        .read(|cx| o.window.read(cx).unwrap().session().clone());
    let still = o
        .vcx
        .read(|cx| session.read(cx).still(file.id))
        .expect("the first frame");
    assert_eq!(still.frame_count(), 1);
    let size = still.size(0);
    assert_eq!((size.width.0, size.height.0), (960, 617));
    let card = bounds(&mut o.vcx, leak(format!("recording-{}", file.id))).expect("the card");
    let drawn = bounds(&mut o.vcx, first).unwrap();
    assert!(
        card.contains(&drawn.center()),
        "the first frame is drawn in the card"
    );
}

#[test]
fn task_rows_have_no_stop_button_show_their_workers_and_open_over_the_whole_panel() {
    let mut o = shop();
    let tasks = o.open::<TasksView>(Tab::Tasks);
    pump_until(&mut o.vcx, "the roadmap is drawn", |vcx| {
        titles(&rows(vcx, &tasks)) == owned(&FOLDED)
    });

    // No Stop buttons on task rows, no top "X finished, folded away" row, funnel filter icon
    // present, and Workers column displays worker icons.
    let shown_rows = rows(&o.vcx, &tasks);
    assert!(bounds(&mut o.vcx, "finished-count").is_none());
    assert!(bounds(&mut o.vcx, "finished").is_some());
    for r in &shown_rows {
        assert!(
            bounds(&mut o.vcx, leak(format!("stop-task-{}", r.number))).is_none(),
            "no Stop button on task {}",
            r.title
        );
    }
    let epic = shown_rows
        .iter()
        .find(|r| r.title == "Launch the Fernleaf shop")
        .expect("epic row");
    assert!(
        !epic.workers.is_empty(),
        "Workers column populated for active tasks"
    );
    assert!(bounds(&mut o.vcx, leak(format!("task-workers-{}", epic.number))).is_some());

    // Clicking a task opens its detail covering the full panel (hiding the task list behind it),
    // with no "A comment reaches..." line.
    o.click(format!("task-row-{}", epic.number));
    pump_until(&mut o.vcx, "full-panel task detail opens", |vcx| {
        bounds(vcx, "thread-title").is_some()
    });
    assert!(
        bounds(&mut o.vcx, leak(format!("task-row-{}", epic.number))).is_none(),
        "task detail covers the entire panel"
    );
    assert!(
        bounds(&mut o.vcx, "thread-reaches").is_none(),
        "thread-reaches caption was removed"
    );

    // Close the current task detail and verify back-to-list works.
    o.click("thread-close".into());
    pump_until(&mut o.vcx, "back to task list", |vcx| {
        bounds(vcx, leak(format!("task-row-{}", epic.number))).is_some()
    });
}

/// The evidence viewer opens from a task's thread, on the recording's card and on a text file's
/// name, steps with the arrow keys over the thread's files and stops at either end, and closes
/// with Esc, a click on the backdrop and ×.
#[test]
fn the_viewer_opens_from_a_task_thread_steps_with_the_arrows_and_closes_three_ways() {
    let mut o = shop();
    let session = o
        .vcx
        .read(|cx| o.window.read(cx).unwrap().session().clone());
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/media/tabs.gif"
    ))
    .expect("the recording");
    let gif = o
        .run
        .rt
        .block_on(
            o.client
                .upload_file(o.project, "tabs.gif", "image/gif", bytes),
        )
        .expect("the file is held")
        .id;
    let notes = o
        .run
        .rt
        .block_on(o.client.upload_file(
            o.project,
            "notes.txt",
            "text/plain",
            b"step one\nstep two\n".to_vec(),
        ))
        .expect("the file is held")
        .id;
    let task = task(&o.state(), "Add a newsletter link");
    let (_, gif_ev) = o
        .run
        .rt
        .block_on(o.client.comment_with_evidence(
            o.project,
            Target::Task(task),
            "Recorded the walkthrough.",
            None,
            vec![x100_core::evidence::EvidenceDraft {
                kind: x100_core::evidence::EvidenceKind::BrowserRecording {
                    of: "index.html".into(),
                    steps: vec![],
                },
                summary: "Tabs walkthrough".into(),
                file: Some(gif),
                captured_on: None,
            }],
        ))
        .expect("evidence comment posted");
    let (_, notes_ev) = o
        .run
        .rt
        .block_on(o.client.comment_with_evidence(
            o.project,
            Target::Task(task),
            "The notes from the run.",
            None,
            vec![x100_core::evidence::EvidenceDraft {
                kind: x100_core::evidence::EvidenceKind::Artifact {
                    media_type: "text/plain".into(),
                },
                summary: "Notes".into(),
                file: Some(notes),
                captured_on: None,
            }],
        ))
        .expect("evidence comment posted");
    let tasks = o.open::<TasksView>(Tab::Tasks);
    o.vcx
        .update(|_, cx| tasks.update(cx, |t, cx| t.open_task(task, cx)));

    let position = |o: &Open| {
        o.vcx
            .read(|cx| session.read(cx).viewing().map(|v| v.position()))
    };
    let shown = |o: &Open| {
        o.vcx
            .read(|cx| session.read(cx).viewing().map(|v| v.current().file))
    };
    let first = leak(format!("first-frame-{gif}"));
    pump_until(&mut o.vcx, "the recording is drawn", |vcx| {
        bounds(vcx, first).is_some()
    });

    // The recording's card opens the viewer on it, first of the thread's two files.
    click(&mut o.vcx, first);
    pump_until(&mut o.vcx, "the viewer opens on the recording", |vcx| {
        vcx.read(|cx| session.read(cx).viewing().is_some())
    });
    assert_eq!(position(&o), Some((1, 2)));
    assert_eq!(shown(&o), Some(gif));
    assert!(
        bounds(&mut o.vcx, "viewer").is_some(),
        "the overlay is drawn"
    );

    // The arrows go through the thread's files and stop at both ends.
    o.vcx.simulate_keystrokes("right");
    pump(&mut o.vcx);
    assert_eq!(position(&o), Some((2, 2)));
    assert_eq!(shown(&o), Some(notes));
    o.vcx.simulate_keystrokes("right");
    pump(&mut o.vcx);
    assert_eq!(position(&o), Some((2, 2)), "no wrap past the last file");
    o.vcx.simulate_keystrokes("left");
    pump(&mut o.vcx);
    assert_eq!(position(&o), Some((1, 2)));

    // Back on the text file, the viewer reads it and shows it as scrollable monospace.
    o.vcx.simulate_keystrokes("right");
    pump_until(&mut o.vcx, "the text is shown", |vcx| {
        bounds(vcx, "viewer-text").is_some()
    });

    // Esc closes.
    o.vcx.simulate_keystrokes("escape");
    pump_until(&mut o.vcx, "Esc closes the viewer", |vcx| {
        vcx.read(|cx| session.read(cx).viewing().is_none())
    });
    assert!(bounds(&mut o.vcx, "viewer").is_none());

    // A text file's name, with no picture, opens it too; a click on the backdrop closes it.
    let name = leak(format!("viewer-open-ev-name-{}", notes_ev[0]));
    click(&mut o.vcx, name);
    pump_until(&mut o.vcx, "the name opens the viewer", |vcx| {
        vcx.read(|cx| session.read(cx).viewing().is_some())
    });
    assert_eq!(shown(&o), Some(notes));
    o.vcx.simulate_click(
        gpui::point(gpui::px(5.), gpui::px(5.)),
        gpui::Modifiers::none(),
    );
    pump_until(&mut o.vcx, "a click outside closes the viewer", |vcx| {
        vcx.read(|cx| session.read(cx).viewing().is_none())
    });

    // × closes too.
    click(&mut o.vcx, name);
    pump_until(&mut o.vcx, "the viewer opens again", |vcx| {
        vcx.read(|cx| session.read(cx).viewing().is_some())
    });
    click(&mut o.vcx, "viewer-close");
    pump_until(&mut o.vcx, "× closes the viewer", |vcx| {
        vcx.read(|cx| session.read(cx).viewing().is_none())
    });
    assert!(bounds(&mut o.vcx, "viewer").is_none());
    let _ = gif_ev;
}

/// The session the window holds, for reading what the viewer shows.
fn session_of(o: &Open) -> Entity<x100_app::session::Session> {
    o.vcx
        .read(|cx| o.window.read(cx).unwrap().session().clone())
}

/// The viewer's state, from its own view: the frame on show from 1, how many there are, and
/// whether a GIF is playing. `None` while nothing is decoded.
fn frame_state(o: &Open) -> Option<(usize, usize, bool)> {
    frame_of(&o.window, &o.vcx)
}

fn frame_of(window: &WindowHandle<Shell>, vcx: &VisualTestContext) -> Option<(usize, usize, bool)> {
    vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .viewer()
            .and_then(|v| v.read(cx).frame_state())
    })
}

/// Closes the viewer, which is open, three ways: Esc, a click on the dark backdrop, and ×. Each
/// time after the first it is opened again from `open`, the place that opened it.
fn closes_three_ways(o: &mut Open, open: &'static str) {
    let session = session_of(o);
    let is_open = |vcx: &VisualTestContext, s: &Entity<x100_app::session::Session>| {
        vcx.read(|cx| s.read(cx).viewing().is_some())
    };
    assert!(is_open(&o.vcx, &session), "the viewer is open");

    o.vcx.simulate_keystrokes("escape");
    pump_until(&mut o.vcx, "Esc closes the viewer", |vcx| {
        !is_open(vcx, &session)
    });

    click(&mut o.vcx, open);
    pump_until(&mut o.vcx, "the viewer opens again", |vcx| {
        is_open(vcx, &session)
    });
    o.vcx.simulate_click(
        gpui::point(gpui::px(5.), gpui::px(5.)),
        gpui::Modifiers::none(),
    );
    pump_until(&mut o.vcx, "a click outside closes the viewer", |vcx| {
        !is_open(vcx, &session)
    });

    click(&mut o.vcx, open);
    pump_until(&mut o.vcx, "the viewer opens again", |vcx| {
        is_open(vcx, &session)
    });
    click(&mut o.vcx, "viewer-close");
    pump_until(&mut o.vcx, "× closes the viewer", |vcx| {
        !is_open(vcx, &session)
    });
    assert!(bounds(&mut o.vcx, "viewer").is_none());
}

/// A small PNG, made here so a test can attach a picture without a fixture file.
fn picture() -> Vec<u8> {
    let mut out = Vec::new();
    image::RgbaImage::from_pixel(8, 8, image::Rgba([40, 200, 120, 255]))
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .expect("a PNG");
    out
}

/// A picture that a comment carries as evidence opens the viewer on the task's files, where the
/// arrow keys go, and closes three ways.
#[test]
fn the_viewer_opens_from_a_comments_picture_steps_and_closes_three_ways() {
    let mut o = shop();
    let session = session_of(&o);
    let pic = o
        .run
        .rt
        .block_on(
            o.client
                .upload_file(o.project, "shot.png", "image/png", picture()),
        )
        .expect("the file is held")
        .id;
    let task = task(&o.state(), "Add a newsletter link");
    let (_, ev) = o
        .run
        .rt
        .block_on(o.client.comment_with_evidence(
            o.project,
            Target::Task(task),
            "Here is the page.",
            None,
            vec![x100_core::evidence::EvidenceDraft {
                kind: x100_core::evidence::EvidenceKind::Artifact {
                    media_type: "image/png".into(),
                },
                summary: "The page".into(),
                file: Some(pic),
                captured_on: None,
            }],
        ))
        .expect("evidence comment posted");
    let tasks = o.open::<TasksView>(Tab::Tasks);
    o.vcx
        .update(|_, cx| tasks.update(cx, |t, cx| t.open_task(task, cx)));

    // The comment's media is the viewer's place to open from.
    let media = leak(format!("viewer-open-ev-{}", ev[0]));
    pump_until(&mut o.vcx, "the comment's picture is drawn", |vcx| {
        bounds(vcx, media).is_some()
    });
    click(&mut o.vcx, media);
    pump_until(&mut o.vcx, "the viewer opens on the picture", |vcx| {
        vcx.read(|cx| session.read(cx).viewing().is_some())
    });

    // Its place is among the task's files, in the thread's order, and the arrows go through them.
    let state = o.state();
    let thread = x100_client::roadmap::Thread::read(&state, Target::Task(task)).expect("the task");
    let list = x100_client::viewer::thread_items(&thread.title, &thread.entries);
    let at = list.iter().position(|i| i.file == pic).expect("listed") + 1;
    let position = |o: &Open| {
        o.vcx
            .read(|cx| session.read(cx).viewing().map(|v| v.position()))
    };
    assert_eq!(position(&o), Some((at, list.len())));
    if at > 1 {
        o.vcx.simulate_keystrokes("left");
        pump(&mut o.vcx);
        assert_eq!(position(&o), Some((at - 1, list.len())));
        o.vcx.simulate_keystrokes("right");
        pump(&mut o.vcx);
    }
    o.vcx.simulate_keystrokes("right");
    pump(&mut o.vcx);
    if at < list.len() {
        assert_eq!(position(&o), Some((at + 1, list.len())));
    } else {
        assert_eq!(position(&o), Some((at, list.len())), "no wrap at the end");
    }
    o.vcx.simulate_keystrokes("left");
    pump(&mut o.vcx);
    assert_eq!(position(&o), Some((at, list.len())));

    closes_three_ways(&mut o, media);
}

/// A file's own thread holds no entry for the file, so the viewer opened from its preview lists
/// the project's files, and the arrows go through them. It closes three ways.
#[test]
fn a_files_own_thread_opens_the_viewer_on_the_project_files() {
    let mut o = shop();
    let session = session_of(&o);
    let notes = o
        .run
        .rt
        .block_on(o.client.upload_file(
            o.project,
            "notes.txt",
            "text/plain",
            b"one\ntwo\n".to_vec(),
        ))
        .expect("the file is held")
        .id;
    let pic = o
        .run
        .rt
        .block_on(
            o.client
                .upload_file(o.project, "shot.png", "image/png", picture()),
        )
        .expect("the file is held")
        .id;

    let tasks = o.open::<TasksView>(Tab::Tasks);
    o.vcx.update(|_, cx| {
        tasks.update(cx, |t, cx| {
            t.show_thread(x100_core::comment::Target::File(pic), cx)
        })
    });
    let preview = leak(format!("viewer-open-file-{pic}"));
    pump_until(
        &mut o.vcx,
        "the file's own thread shows its preview",
        |vcx| bounds(vcx, preview).is_some(),
    );
    click(&mut o.vcx, preview);
    pump_until(
        &mut o.vcx,
        "the viewer opens from the file's thread",
        |vcx| vcx.read(|cx| session.read(cx).viewing().is_some()),
    );

    let list = x100_client::viewer::project_items(&o.state());
    let at = list.iter().position(|i| i.file == pic).expect("listed") + 1;
    let n = list.len();
    assert!(n >= 2, "the project holds the files uploaded here: {n}");
    let shown = |o: &Open| {
        o.vcx.read(|cx| {
            session
                .read(cx)
                .viewing()
                .map(|v| (v.position(), v.current().file))
        })
    };
    assert_eq!(shown(&o), Some(((at, n), pic)));
    o.vcx.simulate_keystrokes("left");
    pump(&mut o.vcx);
    let before = list
        .iter()
        .position(|i| i.file == pic)
        .expect("listed")
        .saturating_sub(1);
    assert_eq!(shown(&o).map(|(_, f)| f), Some(list[before].file));
    assert!(shown(&o).is_some_and(|(_, f)| f != pic || at == 1));
    assert!(
        list.iter().any(|i| i.file == notes),
        "the text file is listed too"
    );

    closes_three_ways(&mut o, preview);
}

/// A GIF decoded frame by frame: Play and Pause, the frame steps, Space and the comma and period
/// keys, and the picture changing as the frame does. Each step is read from the viewer itself.
#[test]
fn a_gif_plays_pauses_and_steps_one_frame_at_a_time() {
    let mut o = shop();
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/media/tabs.gif"
    ))
    .expect("the recording");
    let gif = o
        .run
        .rt
        .block_on(
            o.client
                .upload_file(o.project, "tabs.gif", "image/gif", bytes),
        )
        .expect("the file is held")
        .id;
    let task = task(&o.state(), "Add a newsletter link");
    o.run
        .rt
        .block_on(o.client.comment_with_evidence(
            o.project,
            Target::Task(task),
            "Recorded the walkthrough.",
            None,
            vec![x100_core::evidence::EvidenceDraft {
                kind: x100_core::evidence::EvidenceKind::BrowserRecording {
                    of: "index.html".into(),
                    steps: vec![],
                },
                summary: "Tabs walkthrough".into(),
                file: Some(gif),
                captured_on: None,
            }],
        ))
        .expect("evidence comment posted");
    let tasks = o.open::<TasksView>(Tab::Tasks);
    o.vcx
        .update(|_, cx| tasks.update(cx, |t, cx| t.open_task(task, cx)));
    let first = leak(format!("first-frame-{gif}"));
    pump_until(&mut o.vcx, "the recording is drawn", |vcx| {
        bounds(vcx, first).is_some()
    });
    click(&mut o.vcx, first);
    // Space is pressed before the frames are decoded: the GIF plays once they are here.
    o.vcx.simulate_keystrokes("space");
    let window = o.window;
    pump_until(&mut o.vcx, "the GIF is decoded and shown", |vcx| {
        frame_of(&window, vcx).is_some()
    });
    let (_, frames, playing) = frame_state(&o).expect("decoded");
    assert!(frames > 2, "a walkthrough has frames: {frames}");
    assert!(
        playing,
        "a play asked for while it decoded starts when it is ready"
    );
    click(&mut o.vcx, "viewer-play");
    pump(&mut o.vcx);
    assert_eq!(frame_state(&o).map(|f| f.2), Some(false), "pause stops it");
    assert!(bounds(&mut o.vcx, "viewer-frame-image").is_some());

    // Frame steps pause the GIF, move one frame, and stop at either end.
    click(&mut o.vcx, "viewer-frame-next");
    pump(&mut o.vcx);
    assert_eq!(frame_state(&o), Some((2, frames, false)));
    click(&mut o.vcx, "viewer-frame-back");
    pump(&mut o.vcx);
    assert_eq!(frame_state(&o), Some((1, frames, false)));
    click(&mut o.vcx, "viewer-frame-back");
    pump(&mut o.vcx);
    assert_eq!(
        frame_state(&o),
        Some((1, frames, false)),
        "no step before the first"
    );
    o.vcx.simulate_keystrokes(".");
    pump(&mut o.vcx);
    assert_eq!(
        frame_state(&o),
        Some((2, frames, false)),
        "the period steps forward"
    );
    o.vcx.simulate_keystrokes(",");
    pump(&mut o.vcx);
    assert_eq!(
        frame_state(&o),
        Some((1, frames, false)),
        "the comma steps back"
    );

    // Play moves the GIF on by its frames' delays, and Pause holds it where it is.
    click(&mut o.vcx, "viewer-play");
    pump(&mut o.vcx);
    assert_eq!(frame_state(&o).map(|f| f.2), Some(true));
    let mut moved = None;
    for _ in 0..500 {
        o.vcx.executor().advance_clock(Duration::from_millis(10));
        pump(&mut o.vcx);
        if let Some(now) = frame_state(&o).filter(|f| f.0 != 1) {
            moved = Some(now);
            break;
        }
    }
    let moved = moved.expect("a playing GIF moves on");
    assert!(moved.2, "it keeps playing");
    click(&mut o.vcx, "viewer-play");
    pump(&mut o.vcx);
    let held = frame_state(&o).expect("decoded");
    assert!(!held.2, "Pause stops it");
    o.vcx.executor().advance_clock(Duration::from_secs(5));
    pump(&mut o.vcx);
    assert_eq!(
        frame_state(&o),
        Some(held),
        "a paused GIF stays on its frame"
    );

    // Space plays and pauses too.
    o.vcx.simulate_keystrokes("space");
    pump(&mut o.vcx);
    assert_eq!(frame_state(&o).map(|f| f.2), Some(true));
    o.vcx.simulate_keystrokes("space");
    pump(&mut o.vcx);
    assert_eq!(frame_state(&o).map(|f| f.2), Some(false));

    closes_three_ways(&mut o, first);
}

/// The video on show, from the viewer's own state: the frame on show, how many there are, and
/// whether it plays. `None` unless ffmpeg is playing it.
fn video_of(o: &Open) -> Option<(usize, usize, bool)> {
    let window = o.window;
    o.vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .viewer()
            .and_then(|v| v.read(cx).video_state())
    })
}

fn video_path(o: &Open) -> std::path::PathBuf {
    o.vcx.read(|cx| {
        o.window
            .read(cx)
            .unwrap()
            .viewer()
            .and_then(|v| v.read(cx).video_path().map(std::path::Path::to_owned))
            .expect("the video holds a private copy")
    })
}

/// Lets the window and the decoder run: the GPUI clock moves on, and a moment passes for ffmpeg.
fn run_a_moment(o: &mut Open, by: Duration) {
    o.vcx.executor().advance_clock(by);
    std::thread::sleep(Duration::from_millis(15));
    pump(&mut o.vcx);
}

/// Waits until the video on show is in the state `want` names. A restart waits on a timer in the
/// window, so the GPUI clock moves on while it waits.
fn video_reaches(o: &mut Open, what: &str, want: impl Fn(Option<(usize, usize, bool)>) -> bool) {
    for _ in 0..600 {
        if want(video_of(o)) {
            return;
        }
        run_a_moment(o, Duration::from_millis(10));
    }
    panic!("{what}: {:?}", video_of(o));
}

/// A video needs ffmpeg on this machine. A machine without it names it, or lists it in X100_SKIP
/// and then skips, as the other tests that need a tool do.
fn needs_ffmpeg() -> bool {
    if x100_app::video::installed().is_some() {
        return true;
    }
    available::missing("ffmpeg", "both ffmpeg and ffprobe are required");
    false
}

/// An uploaded video plays through ffmpeg in the viewer: it starts paused on its first frame,
/// plays as its rate says, pauses, steps a frame each way, and its local copy is gone once the
/// viewer closes. It closes three ways.
#[test]
fn a_video_plays_through_ffmpeg_pauses_steps_and_leaves_no_copy_behind() {
    if !needs_ffmpeg() {
        return;
    }
    let mut o = shop();
    let session = session_of(&o);
    let clip = o
        .run
        .rt
        .block_on(
            o.client.upload_file(
                o.project,
                "clip.mp4",
                "video/mp4",
                std::fs::read(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/tests/fixtures/clip.mp4"
                ))
                .expect("the fixture"),
            ),
        )
        .expect("the file is held")
        .id;
    let task = task(&o.state(), "Add a newsletter link");
    let (_, ev) = o
        .run
        .rt
        .block_on(o.client.comment_with_evidence(
            o.project,
            Target::Task(task),
            "The clip.",
            None,
            vec![x100_core::evidence::EvidenceDraft {
                kind: x100_core::evidence::EvidenceKind::Artifact {
                    media_type: "video/mp4".into(),
                },
                summary: "The clip".into(),
                file: Some(clip),
                captured_on: None,
            }],
        ))
        .expect("evidence comment posted");
    // A second item after the clip: the arrow keys move from one to the other.
    let walkthrough = o
        .run
        .rt
        .block_on(
            o.client.upload_file(
                o.project,
                "tabs.gif",
                "image/gif",
                std::fs::read(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../docs/media/tabs.gif"
                ))
                .expect("the recording"),
            ),
        )
        .expect("the file is held")
        .id;
    o.run
        .rt
        .block_on(o.client.comment_with_evidence(
            o.project,
            Target::Task(task),
            "And the walkthrough.",
            None,
            vec![x100_core::evidence::EvidenceDraft {
                kind: x100_core::evidence::EvidenceKind::BrowserRecording {
                    of: "index.html".into(),
                    steps: vec![],
                },
                summary: "Walkthrough".into(),
                file: Some(walkthrough),
                captured_on: None,
            }],
        ))
        .expect("evidence comment posted");
    let tasks = o.open::<TasksView>(Tab::Tasks);
    o.vcx
        .update(|_, cx| tasks.update(cx, |t, cx| t.open_task(task, cx)));
    let name = leak(format!("viewer-open-ev-name-{}", ev[0]));
    pump_until(&mut o.vcx, "the clip's name is drawn", |vcx| {
        bounds(vcx, name).is_some()
    });
    click(&mut o.vcx, name);
    pump_until(&mut o.vcx, "the viewer opens on the clip", |vcx| {
        vcx.read(|cx| session.read(cx).viewing().is_some())
    });

    // The first frame comes from ffmpeg, and the clip starts paused on it.
    let mut tries = 0;
    while video_of(&o).is_none_or(|(shown, _, _)| shown == 0) {
        run_a_moment(&mut o, Duration::from_millis(10));
        tries += 1;
        assert!(
            tries < 800,
            "ffmpeg shows no first frame: {:?}",
            video_of(&o)
        );
    }
    let (shown, total, playing) = video_of(&o).expect("playing");
    assert_eq!(shown, 1, "it starts on its first frame");
    assert_eq!(total, 20, "2 seconds at 10 frames a second");
    assert!(!playing);
    assert!(bounds(&mut o.vcx, "viewer-video-frame").is_some());
    let copy = video_path(&o);
    assert!(
        copy.is_file(),
        "ffmpeg reads a local copy: {}",
        copy.display()
    );

    // Play moves the frames on as the clip's rate says; each frame is a new picture.
    click(&mut o.vcx, "viewer-play");
    pump(&mut o.vcx);
    assert_eq!(video_of(&o).map(|v| v.2), Some(true));
    let mut moved = 0;
    for _ in 0..400 {
        run_a_moment(&mut o, Duration::from_millis(50));
        moved = video_of(&o).map_or(0, |v| v.0);
        if moved >= 4 {
            break;
        }
    }
    assert!(moved >= 4, "a playing clip moves on: frame {moved}");

    // Pause holds the frame it is on.
    click(&mut o.vcx, "viewer-play");
    pump(&mut o.vcx);
    let held = video_of(&o).expect("playing");
    assert!(!held.2, "pause stops it");
    run_a_moment(&mut o, Duration::from_secs(2));
    assert_eq!(video_of(&o), Some(held), "a paused clip stays on its frame");

    // A frame step each way moves one frame, and a step back from the first stays there.
    click(&mut o.vcx, "viewer-frame-next");
    video_reaches(&mut o, "the next frame is shown", |s| {
        s.is_some_and(|s| s.0 == held.0 + 1)
    });
    click(&mut o.vcx, "viewer-frame-back");
    video_reaches(&mut o, "the frame before is shown", |s| {
        s.is_some_and(|s| s.0 == held.0)
    });
    for expected in (1..held.0).rev() {
        click(&mut o.vcx, "viewer-frame-back");
        video_reaches(&mut o, "a step back lands", |s| {
            s.is_some_and(|s| s.0 == expected)
        });
    }
    click(&mut o.vcx, "viewer-frame-back");
    run_a_moment(&mut o, Duration::from_millis(300));
    assert_eq!(
        video_of(&o).map(|v| v.0),
        Some(1),
        "no step before the first frame"
    );

    // Right moves to the walkthrough: the video stops and its local copy goes. Left brings the
    // clip back, from its first frame.
    o.vcx.simulate_keystrokes("right");
    for _ in 0..200 {
        if video_of(&o).is_none() {
            break;
        }
        run_a_moment(&mut o, Duration::from_millis(10));
    }
    assert_eq!(video_of(&o), None, "the video stops when the item changes");
    pump_until(&mut o.vcx, "the copy goes with the change", |_| {
        !copy.exists()
    });
    o.vcx.simulate_keystrokes("left");
    video_reaches(&mut o, "the clip is back on its first frame", |s| {
        s.is_some_and(|s| s.0 == 1)
    });

    let reopened_copy = video_path(&o);
    assert_ne!(reopened_copy, copy, "reopening uses a new private copy");

    // Esc closes the viewer, and the local copy goes with it.
    o.vcx.simulate_keystrokes("escape");
    pump_until(&mut o.vcx, "Esc closes the viewer", |vcx| {
        vcx.read(|cx| session.read(cx).viewing().is_none())
    });
    pump_until(&mut o.vcx, "the local copy is removed", |_| {
        !reopened_copy.exists()
    });

    // The same clip opens again from its name, and closes three ways.
    click(&mut o.vcx, name);
    pump_until(&mut o.vcx, "the viewer opens on the clip again", |vcx| {
        vcx.read(|cx| session.read(cx).viewing().is_some())
    });
    closes_three_ways(&mut o, name);
}

/// A machine without ffmpeg shows the video by name, with Save and Open, and plays nothing. The
/// viewer plays it again on a machine with the tools.
#[test]
fn a_video_without_ffmpeg_is_shown_by_name_with_save_and_open() {
    let mut o = shop();
    let session = session_of(&o);
    let real = x100_app::video::installed();
    o.vcx.update(|_, cx| {
        session.update(cx, |s, _| s.set_video_tool(None));
    });
    let clip = o
        .run
        .rt
        .block_on(
            o.client.upload_file(
                o.project,
                "clip.mp4",
                "video/mp4",
                std::fs::read(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/tests/fixtures/clip.mp4"
                ))
                .expect("the fixture"),
            ),
        )
        .expect("the file is held")
        .id;
    let task = task(&o.state(), "Add a newsletter link");
    let (_, ev) = o
        .run
        .rt
        .block_on(o.client.comment_with_evidence(
            o.project,
            Target::Task(task),
            "The clip, again.",
            None,
            vec![x100_core::evidence::EvidenceDraft {
                kind: x100_core::evidence::EvidenceKind::Artifact {
                    media_type: "video/mp4".into(),
                },
                summary: "The clip".into(),
                file: Some(clip),
                captured_on: None,
            }],
        ))
        .expect("evidence comment posted");
    let tasks = o.open::<TasksView>(Tab::Tasks);
    o.vcx
        .update(|_, cx| tasks.update(cx, |t, cx| t.open_task(task, cx)));
    let name = leak(format!("viewer-open-ev-name-{}", ev[0]));
    pump_until(&mut o.vcx, "the clip's name is drawn", |vcx| {
        bounds(vcx, name).is_some()
    });
    click(&mut o.vcx, name);
    pump_until(&mut o.vcx, "the viewer opens on the clip", |vcx| {
        vcx.read(|cx| session.read(cx).viewing().is_some())
    });
    pump(&mut o.vcx);
    assert_eq!(video_of(&o), None, "nothing plays without ffmpeg");
    assert!(
        bounds(&mut o.vcx, "viewer-play").is_none(),
        "no play control"
    );
    assert!(bounds(&mut o.vcx, "viewer-save").is_some(), "Save is there");
    assert!(bounds(&mut o.vcx, "viewer-open").is_some(), "Open is there");

    // With the tools back, the same clip plays.
    o.vcx.update(|_, cx| {
        session.update(cx, |s, _| s.set_video_tool(real.clone()));
    });
    if real.is_some() {
        o.vcx.simulate_keystrokes("escape");
        pump_until(&mut o.vcx, "Esc closes the viewer", |vcx| {
            vcx.read(|cx| session.read(cx).viewing().is_none())
        });
        click(&mut o.vcx, name);
        pump_until(&mut o.vcx, "the clip opens with the tools", |vcx| {
            vcx.read(|cx| session.read(cx).viewing().is_some())
        });
        let mut tries = 0;
        while video_of(&o).is_none_or(|(shown, _, _)| shown == 0) {
            run_a_moment(&mut o, Duration::from_millis(10));
            tries += 1;
            assert!(tries < 800, "ffmpeg shows no first frame");
        }
    }
}
