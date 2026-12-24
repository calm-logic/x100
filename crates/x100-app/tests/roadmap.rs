mod common;

use std::time::{Duration, Instant};

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle};
use x100_app::shell::Shell;
use x100_app::tabs::{self, MainPanel, Tab};
use x100_app::tasks::{Menu, TasksView};
use x100_app::thread::ThreadView;
use x100_client::Client;
use x100_client::roadmap::{Folding, Roadmap, Row, Status, What, Who};
use x100_client::task_view::{Field, Form};
use x100_core::comment::{Comment, Said, Target};
use x100_core::control::StopTarget;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{CommentId, ProjectId, TaskId};
use x100_core::party::{Actor, Party};
use x100_core::task::{Opening, Phase, ReviewState, Task, TaskState};
use x100_core::task_history::Range;
use x100_core::task_search::TaskFilter;
use x100_core::time::Timestamp;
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

fn shop() -> Open {
    let mut run = Run::scripted(SCRIPT);
    let client = run.client();
    run.long_waits(&client);
    let project = run.rt.block_on(async {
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
        review_every_part(&client, project).await;
        client
            .send_chat(project, "Launch the Fernleaf shop", vec![], None)
            .await
            .expect("the first message is sent");
        until(
            &client,
            project,
            "the shop's stories reach where the script leaves them",
            |p| {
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
            },
        )
        .await;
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
        bounds(vcx, "tab-Tasks").is_some()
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

    fn thread(&self) -> Option<Entity<ThreadView>> {
        self.vcx.read(|cx| {
            let project = self.window.read(cx).unwrap().project(self.project)?;
            project.main.read(cx).shown_view::<ThreadView>()
        })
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

const ALL_ROWS: [(usize, &str, Status); 9] = [
    (0, "Launch the Fernleaf shop", Status::InProgress),
    (1, "Landing page", Status::Done),
    (2, "Build the landing page", Status::Done),
    (2, "Add a newsletter link", Status::Open),
    (
        1,
        "Waitlist form",
        Status::InReview {
            review: ReviewState::Requested,
            failed: true,
        },
    ),
    (1, "Launch copy", Status::Failed),
    (1, "Deploy", Status::Stopped),
    (0, "Checkout", Status::Pending),
    (0, "Reviews", Status::Pending),
];

const FOLDED: [(usize, &str, Status); 7] = [
    (0, "Launch the Fernleaf shop", Status::InProgress),
    (1, "Landing page", Status::Done),
    (2, "Add a newsletter link", Status::Open),
    (
        1,
        "Waitlist form",
        Status::InReview {
            review: ReviewState::Requested,
            failed: true,
        },
    ),
    (1, "Deploy", Status::Stopped),
    (0, "Checkout", Status::Pending),
    (0, "Reviews", Status::Pending),
];

#[test]
fn the_roadmap_draws_and_filters_a_settled_project() {
    let mut o = shop();
    let checks = [
        (
            "the_status_filter_can_hide_finished_work",
            the_status_filter_can_hide_finished_work as fn(&mut Open),
        ),
        (
            "a_branch_collapses_with_its_roll_up_and_what_needs_the_builder_and_opens_again",
            a_branch_collapses_with_its_roll_up_and_what_needs_the_builder_and_opens_again
                as fn(&mut Open),
        ),
        (
            "task_rows_have_no_stop_button_show_their_workers_and_open_over_the_whole_panel",
            task_rows_have_no_stop_button_show_their_workers_and_open_over_the_whole_panel
                as fn(&mut Open),
        ),
        (
            "the_filter_button_filters_and_its_pill_clears_the_filter",
            the_filter_button_filters_and_its_pill_clears_the_filter as fn(&mut Open),
        ),
        (
            "search_filters_the_rows_as_it_is_typed_and_escape_clears_it",
            search_filters_the_rows_as_it_is_typed_and_escape_clears_it as fn(&mut Open),
        ),
        (
            "timeline_and_chart_hide_the_header_and_filter_from_the_icon",
            timeline_and_chart_hide_the_header_and_filter_from_the_icon as fn(&mut Open),
        ),
    ];
    for (i, (name, check)) in checks.into_iter().enumerate() {
        if i != 0 {
            o.vcx.update(|window, _| window.remove_window());
            (o.window, o.vcx) = o.run.open(o.client.clone());
            pump_until(&mut o.vcx, "the main panel opens", |vcx| {
                bounds(vcx, "tab-Tasks").is_some()
            });
        }
        eprintln!("checking {name}");
        let tasks = o.open::<TasksView>(Tab::Tasks);
        let all = Roadmap::read(&o.state(), &Folding::everything()).rows;
        pump_until(&mut o.vcx, "all tasks including done are shown", |vcx| {
            rows(vcx, &tasks) == all
        });
        assert!(bounds(&mut o.vcx, "tasks-pill-status").is_none());
        o.vcx
            .update(|_, cx| tasks.update(cx, |t, cx| t.toggle_finished(cx)));
        check(&mut o);
    }
}

fn the_status_filter_can_hide_finished_work(o: &mut Open) {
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
        Roadmap::read(&o.state(), &Folding::default())
            .finished_words()
            .as_deref(),
        Some("2 finished, folded away"),
        "the landing page's own step, and the copy accepted as failed"
    );
    assert!(
        bounds(&mut o.vcx, "tasks-pill-status").is_some(),
        "the work not finished is a status filter, shown on its column"
    );
    let epic = &shown[0];
    assert_eq!(
        epic.needs_words().as_deref(),
        Some("Open for you"),
        "the project lead's question"
    );
    assert_eq!(
        epic.needs_you_below, 2,
        "the stopped Deploy, and the Waitlist form reported failed and not yet reviewed"
    );

    o.click("tasks-pill-clear-status".into());
    pump_until(&mut o.vcx, "the finished work shows in place", |vcx| {
        titles(&rows(vcx, &tasks))
            == owned(&[
                (0, "Launch the Fernleaf shop", Status::InProgress),
                (1, "Landing page", Status::Done),
                (2, "Build the landing page", Status::Done),
                (2, "Add a newsletter link", Status::Open),
                (
                    1,
                    "Waitlist form",
                    Status::InReview {
                        review: ReviewState::Requested,
                        failed: true,
                    },
                ),
                (1, "Launch copy", Status::Failed),
                (1, "Deploy", Status::Stopped),
                (0, "Checkout", Status::Pending),
                (0, "Reviews", Status::Pending),
            ])
    });
    assert!(bounds(&mut o.vcx, "tasks-pill-status").is_none());
}

fn a_branch_collapses_with_its_roll_up_and_what_needs_the_builder_and_opens_again(o: &mut Open) {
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
                (0, "Checkout", Status::Pending),
                (0, "Reviews", Status::Pending),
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
        closed[0].needs_you_below, 2,
        "the stopped Deploy and the failed Waitlist form are under it"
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
        titles(&rows(vcx, &tasks)) == owned(&ALL_ROWS)
    });
    let landing = number(&rows(&o.vcx, &tasks), "Landing page");
    o.click(format!("task-row-{landing}"));
    let thread = o.thread().expect("the task's tab");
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
                                What::Size { words } => format!("size: {words}"),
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
                "Launch the Fernleaf shop".to_owned(),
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
        .find(|a| a.name == "Site")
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
            "The story is finished, so a bigger hero is new work: the project lead will hand it out."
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

#[test]
fn a_thousand_tasks_and_a_thread_of_five_hundred_lay_out_only_what_is_in_view() {
    const TASKS: usize = 1_000;
    const COMMENTS: usize = 500;
    const LARGE: &str = r##"
[harness]
name = "fake-large"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "A message from the builder." }
steps = [
  { call = { task = { raise = { title = "Build large tree", ask = "Build large tree.", attachments = [], specs = ["specs/request.md#request"] } } }, save = "requested" },
  { call = { task = { raise = { title = "Checkout", ask = "Top.", attachments = [], specs = ["specs/request.md#request"] } } } },
  { text = "On it." },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Planned.", done = 10 } } } },
]

[[turn]]
repeat = true
steps = [{ text = "Noted." }]
"##;
    let mut run = Run::scripted(LARGE);
    let client = run.client();
    run.long_waits(&client);
    let made = Instant::now();
    let project = run.rt.block_on(async {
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
        until(&client, project, "the client holds it", |p| {
            p.project().map(|_| ())
        })
        .await;
        seed_request(&client, project).await;
        client
            .send_chat(project, "Build large tree", vec![], None)
            .await
            .expect("sent");
        until(&client, project, "the Checkout root is raised", |p| {
            p.tasks().find(|t| t.task.title == "Checkout").map(|_| ())
        })
        .await;
        project
    });
    run.settle(&client, project);
    let top = task(&client.project(project).unwrap(), "Checkout");
    run.rt
        .block_on(client.request(x100_proto::PauseProject { project }))
        .expect("paused");
    let mut parents = [top; 5];
    let mut events = Vec::with_capacity(TASKS + COMMENTS);
    for i in 0..TASKS {
        let depth = i % parents.len();
        let parent = if depth == 0 { top } else { parents[depth - 1] };
        let id = TaskId::from_u128(1 + i as u128);
        parents[depth] = id;
        events.push((
            Actor::Builder,
            ProjectEvent::TaskOpened {
                task: Task {
                    id,
                    title: format!("Task {i}"),
                    ask: "Do it.".into(),
                    part: None,
                    conversation: None,
                    raised_by: Party::Builder,
                    attachments: vec![],
                    parent: Some(parent),
                    specs: vec![],
                    codebases: vec![],
                },
                opening: Opening::Raised,
            },
        ));
    }
    for i in 0..COMMENTS {
        events.push((
            Actor::Builder,
            ProjectEvent::Commented(Comment {
                id: CommentId::from_u128(1 + i as u128),
                on: Target::Task(top),
                by: Party::Builder,
                body: format!("Comment {i}"),
                in_reply_to: None,
                at: None,
                mentions: vec![],
                evidence: vec![],
                attachments: vec![],
            }),
        ));
    }
    run.seed_events(project, START, events);
    let client = run.client();
    run.rt.block_on(until(
        &client,
        project,
        "the client holds the scale fixture",
        |p| {
            (p.tasks().count() == TASKS + 2 && p.thread(Target::Task(top))?.len() >= COMMENTS)
                .then_some(())
        },
    ));
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Tasks").is_some()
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
    let thread = o.thread().expect("the task's tab");
    pump_until(&mut o.vcx, "the thread opens", |vcx| {
        vcx.read(|cx| {
            let shown = thread.read(cx).shown();
            shown.is_some_and(|s| s.entries.len() > COMMENTS)
        })
    });
    o.vcx.run_until_parked();
    let thread_took = opened.elapsed();
    let laid = o.vcx.read(|cx| thread.read(cx).laid_out());
    assert!(laid > 0 && laid < 60, "{laid} entries were laid out");
    eprintln!(
        "roadmap of {} rows worked out in {roadmap_took:?}; the tab drawn in {tab_took:?}; a \
         thread of {} entries opened in {thread_took:?}",
        map.rows.len(),
        COMMENTS + 1,
    );
    assert!(roadmap_took < Duration::from_secs(2), "{roadmap_took:?}");
}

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
    let main = o.vcx.read(|cx| {
        o.window
            .read(cx)
            .unwrap()
            .project(o.project)
            .unwrap()
            .main
            .clone()
    });
    main.update(&mut o.vcx, |m, cx| m.follow(tabs::Open::Task(task), cx));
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
    for is_open in [true, false] {
        o.click("evidence-more".into());
        pump_until(&mut o.vcx, "the recording's details follow", |vcx| {
            bounds(vcx, "evidence-details").is_some() == is_open
        });
    }
}

fn task_rows_have_no_stop_button_show_their_workers_and_open_over_the_whole_panel(o: &mut Open) {
    let tasks = o.open::<TasksView>(Tab::Tasks);
    pump_until(&mut o.vcx, "the roadmap is drawn", |vcx| {
        titles(&rows(vcx, &tasks)) == owned(&FOLDED)
    });

    let shown_rows = rows(&o.vcx, &tasks);
    assert!(bounds(&mut o.vcx, "finished-count").is_none());
    assert!(bounds(&mut o.vcx, "finished").is_none());
    assert!(bounds(&mut o.vcx, "tasks-head-status").is_none());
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
        "the task has workers despite having no Agents column"
    );
    assert!(bounds(&mut o.vcx, leak(format!("task-agents-{}", epic.number))).is_none());
    assert!(bounds(&mut o.vcx, leak(format!("task-status-{}", epic.number))).is_some());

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

    o.click("tab-Tasks".into());
    pump_until(&mut o.vcx, "back to task list", |vcx| {
        bounds(vcx, leak(format!("task-row-{}", epic.number))).is_some()
    });
}

#[test]
fn clicking_an_open_menu_anchor_dismisses_it_and_another_anchor_switches_menus() {
    let mut o = shop();
    let tasks = o.open::<TasksView>(Tab::Tasks);
    for anchor in ["tasks-filter", "tasks-form"] {
        o.click(anchor.into());
        assert!(bounds(&mut o.vcx, "tasks-popover").is_some(), "{anchor}");
        o.click(anchor.into());
        assert_eq!(o.vcx.read(|cx| tasks.read(cx).menu()), None, "{anchor}");
        assert!(bounds(&mut o.vcx, "tasks-popover").is_none(), "{anchor}");
    }
    o.click("tasks-filter".into());
    assert_eq!(o.vcx.read(|cx| tasks.read(cx).menu()), Some(Menu::Fields));
    o.click("tasks-form".into());
    assert_eq!(o.vcx.read(|cx| tasks.read(cx).menu()), Some(Menu::Form));
    o.click("tasks-form-timeline".into());
    o.click("tasks-filter".into());
    o.click("tasks-field-level".into());
    assert!(bounds(&mut o.vcx, "tasks-menu-level").is_some());
    o.click("tasks-filter".into());
    assert!(bounds(&mut o.vcx, "tasks-popover").is_none());
    o.click("tasks-filter".into());
    o.click("tasks-field-level".into());
    o.click("tasks-choice-level-0".into());
    o.click("tasks-pill-level".into());
    assert!(bounds(&mut o.vcx, "tasks-popover").is_none());
    o.click("tasks-pill-level".into());
    assert!(bounds(&mut o.vcx, "tasks-menu-level").is_some());
    o.click("tasks-pill-clear-level".into());
    assert!(bounds(&mut o.vcx, "tasks-pill-level").is_none());
    assert!(bounds(&mut o.vcx, "tasks-popover").is_none());
}

fn filter_of(vcx: &VisualTestContext, tasks: &Entity<TasksView>) -> TaskFilter {
    vcx.read(|cx| tasks.read(cx).filter().clone())
}

fn the_filter_button_filters_and_its_pill_clears_the_filter(o: &mut Open) {
    let tasks = o.open::<TasksView>(Tab::Tasks);
    pump_until(&mut o.vcx, "the roadmap is drawn", |vcx| {
        titles(&rows(vcx, &tasks)) == owned(&FOLDED)
    });
    assert!(bounds(&mut o.vcx, "tasks-pill-assignee").is_none());
    o.click("tasks-filter".into());
    o.click("tasks-field-assignee".into());
    pump_until(&mut o.vcx, "the Agents popover opens", |vcx| {
        bounds(vcx, "tasks-menu-assignee").is_some()
    });
    assert_eq!(
        o.vcx.read(|cx| tasks.read(cx).menu()),
        Some(Menu::Field(Field::Assignee))
    );
    let state = o.state();
    let deploy = state.task(task(&state, "Deploy")).unwrap();
    let role = state
        .agent(deploy.state.assignment().unwrap().assignee)
        .unwrap()
        .name
        .clone();
    let choices = Field::Assignee.choices(&state, &TaskFilter::default(), Timestamp::EPOCH);
    let at = choices.iter().position(|c| c.label == role).unwrap();
    o.click(format!("tasks-choice-assignee-{at}"));
    pump_until(&mut o.vcx, "only the role's tasks are listed", |vcx| {
        let shown = rows(vcx, &tasks);
        !shown.is_empty()
            && shown.iter().filter(|r| !r.context).all(|r| {
                state
                    .task(r.id)
                    .and_then(|t| t.state.assignment())
                    .and_then(|a| state.agent(a.assignee))
                    .is_some_and(|a| a.name == role)
            })
            && shown.len() < FOLDED.len()
    });
    assert_eq!(filter_of(&o.vcx, &tasks).assignee, vec![role.clone()]);
    assert!(bounds(&mut o.vcx, "tasks-pill-assignee").is_some());
    assert!(
        bounds(&mut o.vcx, "tasks-pill-status").is_some(),
        "two columns filter at once, each with its pill"
    );
    o.click(format!("tasks-choice-assignee-{at}"));
    pump_until(&mut o.vcx, "a second click turns it off", |vcx| {
        titles(&rows(vcx, &tasks)) == owned(&FOLDED)
    });
    o.click(format!("tasks-choice-assignee-{at}"));
    o.vcx
        .update(|_, cx| tasks.update(cx, |t, cx| t.close_menu(cx)));
    pump_until(&mut o.vcx, "the popover closes", |vcx| {
        bounds(vcx, "tasks-menu-assignee").is_none()
    });
    o.click("tasks-pill-clear-assignee".into());
    pump_until(&mut o.vcx, "the pill's x clears the column", |vcx| {
        titles(&rows(vcx, &tasks)) == owned(&FOLDED)
    });
    assert!(filter_of(&o.vcx, &tasks).assignee.is_empty());
    assert!(bounds(&mut o.vcx, "tasks-pill-assignee").is_none());
}

fn search_filters_the_rows_as_it_is_typed_and_escape_clears_it(o: &mut Open) {
    let tasks = o.open::<TasksView>(Tab::Tasks);
    pump_until(&mut o.vcx, "the roadmap is drawn", |vcx| {
        titles(&rows(vcx, &tasks)) == owned(&FOLDED)
    });
    o.click("tasks-search".into());
    pump_until(&mut o.vcx, "the search field opens", |vcx| {
        bounds(vcx, "tasks-search-field").is_some()
    });
    icon_with_tip(&mut o.vcx, "tasks-search-close", "Close the search");
    o.vcx.simulate_input("NEWSLETTER");
    pump_until(&mut o.vcx, "only the match and what it is under", |vcx| {
        titles(&rows(vcx, &tasks))
            == owned(&[
                (0, "Launch the Fernleaf shop", Status::InProgress),
                (1, "Landing page", Status::Done),
                (2, "Add a newsletter link", Status::Open),
            ])
    });
    let shown = rows(&o.vcx, &tasks);
    assert_eq!(
        shown.iter().map(|r| r.context).collect::<Vec<_>>(),
        vec![true, true, false],
        "the epic and the story are context"
    );
    assert_eq!(
        filter_of(&o.vcx, &tasks).query.as_deref(),
        Some("NEWSLETTER")
    );
    o.vcx.simulate_keystrokes("escape");
    pump_until(&mut o.vcx, "Escape clears the search", |vcx| {
        titles(&rows(vcx, &tasks)) == owned(&FOLDED) && bounds(vcx, "tasks-search-field").is_none()
    });
    assert_eq!(filter_of(&o.vcx, &tasks).query, None);
}

fn timeline_and_chart_hide_the_header_and_filter_from_the_icon(o: &mut Open) {
    let tasks = o.open::<TasksView>(Tab::Tasks);
    pump_until(&mut o.vcx, "the roadmap is drawn", |vcx| {
        titles(&rows(vcx, &tasks)) == owned(&FOLDED)
    });
    assert!(bounds(&mut o.vcx, "tasks-header").is_none());
    assert!(bounds(&mut o.vcx, "tasks-filter").is_some());
    o.click("tasks-form".into());
    pump_until(&mut o.vcx, "the form dropdown opens", |vcx| {
        bounds(vcx, "tasks-form-timeline").is_some()
    });
    o.click("tasks-form-timeline".into());
    pump_until(&mut o.vcx, "the timeline is drawn", |vcx| {
        bounds(vcx, "timeline").is_some() && bounds(vcx, "tasks-header").is_none()
    });
    assert_eq!(o.vcx.read(|cx| tasks.read(cx).form()), Form::Timeline);
    assert!(bounds(&mut o.vcx, "tasks-filter").is_some());
    assert!(
        bounds(&mut o.vcx, "tasks-pill-status").is_some(),
        "the status filter the view opened with is a pill in the row"
    );
    let (epic, story) = o.vcx.read(|cx| {
        let tree = &tasks.read(cx).timeline().unwrap().tree;
        assert_eq!(tree[0].title, "Launch the Fernleaf shop");
        assert_eq!(tree[1].title, "Landing page");
        assert_eq!((tree[0].depth, tree[1].depth), (0, 1));
        (tree[0].number, tree[1].number)
    });
    let span = leak(format!("timeline-span-{epic}"));
    let child = leak(format!("timeline-span-{story}"));
    let parent_bar = bounds(&mut o.vcx, span).unwrap();
    let child_bar = bounds(&mut o.vcx, child).unwrap();
    assert!(parent_bar.bottom() < child_bar.top());
    assert!(parent_bar.left() <= child_bar.left() && parent_bar.right() >= child_bar.right());
    o.click("timeline-workers".into());
    pump_until(&mut o.vcx, "the worker lanes are available", |vcx| {
        bounds(vcx, "timeline-lane-not-assigned").is_some()
    });
    let lanes: Vec<String> = o.vcx.read(|cx| {
        tasks
            .read(cx)
            .timeline()
            .unwrap()
            .lanes
            .iter()
            .map(|l| l.name.clone())
            .collect()
    });
    assert!(lanes.len() >= 2, "a lane per worker: {lanes:?}");
    o.click("timeline-tree".into());
    pump_until(&mut o.vcx, "return to the task tree", |vcx| {
        bounds(vcx, span).is_some() && bounds(vcx, "timeline-lane-not-assigned").is_none()
    });
    o.click("tasks-filter".into());
    pump_until(&mut o.vcx, "the list of fields opens", |vcx| {
        bounds(vcx, "tasks-field-status").is_some() && bounds(vcx, "tasks-field-opened").is_some()
    });
    o.click("tasks-field-level".into());
    pump_until(&mut o.vcx, "the level's filter opens", |vcx| {
        bounds(vcx, "tasks-menu-level").is_some()
    });
    o.click("tasks-choice-level-0".into());
    pump_until(&mut o.vcx, "only epics are laid out", |vcx| {
        vcx.read(|cx| {
            tasks.read(cx).timeline().is_some_and(|tl| {
                tl.lanes
                    .iter()
                    .flat_map(|l| &l.lines)
                    .filter(|l| l.bar.is_some())
                    .all(|l| l.depth == 0)
            })
        }) && bounds(vcx, "tasks-pill-level").is_some()
    });
    o.vcx
        .update(|_, cx| tasks.update(cx, |t, cx| t.close_menu(cx)));
    o.click("tasks-pill-clear-level".into());
    pump_until(&mut o.vcx, "the level's pill clears it", |vcx| {
        bounds(vcx, "tasks-pill-level").is_none()
    });

    o.click("tasks-form".into());
    pump_until(&mut o.vcx, "the form dropdown opens", |vcx| {
        bounds(vcx, "tasks-form-chart").is_some()
    });
    o.click("tasks-form-chart".into());
    pump_until(&mut o.vcx, "the chart is drawn", |vcx| {
        bounds(vcx, "chart-plot").is_some() && bounds(vcx, "tasks-header").is_none()
    });
    assert!(bounds(&mut o.vcx, "tasks-filter").is_some());
    o.click("chart-range-24h".into());
    pump_until(&mut o.vcx, "the range is a day in hours", |vcx| {
        vcx.read(|cx| {
            tasks
                .read(cx)
                .series()
                .and_then(|s| s.as_ref().ok())
                .is_some_and(|s| s.range == Range::Day && s.buckets.len() == 24)
        })
    });
    let open_now = o.vcx.read(|cx| {
        let s = tasks.read(cx).series().unwrap().as_ref().unwrap().clone();
        s.buckets.last().unwrap().total()
    });
    let open = Roadmap::read(&o.state(), &Folding::default())
        .rows
        .iter()
        .filter(|r| !r.context)
        .count();
    assert_eq!(
        open_now as usize, open,
        "the last bar counts what the view's filter passes now"
    );
    o.click("tasks-form".into());
    pump_until(&mut o.vcx, "the form dropdown opens", |vcx| {
        bounds(vcx, "tasks-form-table").is_some()
    });
    o.click("tasks-form-kanban".into());
    pump_until(&mut o.vcx, "kanban respects the open filter", |vcx| {
        bounds(vcx, "kanban-in_progress").is_some() && bounds(vcx, "kanban-done").is_none()
    });
    o.click("tasks-pill-clear-status".into());
    pump_until(&mut o.vcx, "kanban includes finished tasks", |vcx| {
        bounds(vcx, "kanban-done").is_some()
    });
    o.click("tasks-form".into());
    o.click("tasks-form-table".into());
    pump_until(
        &mut o.vcx,
        "the table returns with the filter button",
        |vcx| bounds(vcx, "tasks-header").is_none() && bounds(vcx, "tasks-filter").is_some(),
    );
}
