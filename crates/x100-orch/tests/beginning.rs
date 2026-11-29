//! How a project begins: the builder's first message reaches a CEO whose project has no name and
//! no code, and the CEO sets the project up once it knows what it is. In-process, on the fake
//! harness and the fake clock.

mod common;

use std::path::Path;

use common::*;
use x100_core::agent::{AgentEvent, AgentState};
use x100_core::driver::{DriverState, EndReason, RetireReason, StartReason};
use x100_core::event::ProjectEvent;
use x100_core::file::{ContentHash, FileRef};
use x100_core::fold::{ChatItem, ProjectState};
use x100_core::id::FileId;
use x100_core::inbox::InboxItem;
use x100_core::message::{Message, Route};
use x100_core::party::{Actor, Party};
use x100_core::task::TaskState;
use x100_core::transcript::Item;

const SCRIPT: &str = r#"
[harness]
name = "fake-beginning"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

# A greeting tells the CEO nothing about the project, so it only answers. Each turn also writes
# text of its own, as a program narrates its work: none of it reaches the chat.
[[turn]]
when = { start_pack_contains = "PROJECT: not set up yet", input_contains = "hi there" }
steps = [
  { text = "The builder said hello. Nothing to set up yet." },
  { call = { message = { to = "builder", body = "Hello! What would you like to build?", attachments = [], in_reply_to = "{{input:Message}}" } } },
]

[[turn]]
when = { start_pack_contains = "PROJECT: not set up yet", input_contains = "todo app" }
steps = [
  { text = "Reading the brief and the sketch." },
  { call = { message = { to = "builder", body = "A todo app: setting it up.", attachments = [], in_reply_to = "{{input:Message}}" } } },
  { call = { set_up_project = { name = "Todo app", intent = "A todo list in one page.", brief = "The builder asked: \"Build me a todo app\". Build a todo app\nOne index.html with a list that survives a reload." } } },
]

# The chief forms a Tech lead and hands it the page; Tech hands it to a worker. Each accepts the
# report from below, and the chief reports.
[[turn]]
when = { input_contains = "A task for you: Write index.html" }
steps = [
  { write = "index.html", content = "<ul id=todos></ul>\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "index.html written.", no_evidence = "This test has no browser." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Build the page" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Page", charter = "Writes the page." } }, task = { new = { level = "task", produces = ["code"], title = "Write index.html", ask = "A list that survives a reload.", attachments = [] } }, effort = "low" } }, save = "page" },
  { call = { wait = { on = { report = "{{page.task}}" }, task = "{{input:Current task}}", progress = { note = "index.html delegated.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "index.html written." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The page is built." } } },
]

[[turn]]
when = { start_pack_contains = "PROJECT: Todo app", input_contains = "A task for you" }
steps = [
  { text = "Handing the page to a Tech lead." },
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds the app.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { level = "task", produces = ["code"], title = "Build the page", ask = "A list that survives a reload.", attachments = [] } }, effort = "low" } }, save = "page" },
  { call = { wait = { on = { report = "{{page.task}}" }, task = "{{input:Current task}}", progress = { note = "index.html delegated.", done = 20 } } } },
]

[[turn]]
when = { input_contains = "The page is built." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "index.html is on main." } } },
]

# A short request and a question after the work is done are answered in a line: no task.
[[turn]]
when = { input_contains = "call it Tasks" }
steps = [
  { call = { set_up_project = { name = "Tasks", intent = "A todo list in one page." } } },
  { call = { message = { to = "builder", body = "Done: it is called Tasks now.", attachments = [], in_reply_to = "{{input:Message}}" } } },
]

[[turn]]
when = { input_contains = "Where are the todos kept?" }
steps = [
  { call = { message = { to = "builder", body = "In the browser's storage, so a reload keeps them.", attachments = [], in_reply_to = "{{input:Message}}" } } },
]
"#;

const BRIEF: &str = "Build me a todo app, one page, like the sketch.";

async fn world(start: Start) -> World {
    World::new(Setup {
        start,
        ..Setup::new(SCRIPT)
    })
    .await
}

/// A file the builder uploaded, as the daemon's upload records it.
fn upload(w: &World) -> FileId {
    let file = FileId::from_u128(77);
    let added = ProjectEvent::FileAdded(FileRef {
        id: file,
        name: "sketch.png".into(),
        media_type: "image/png".into(),
        size: 3,
        hash: ContentHash("sha256:sketch".into()),
        added_by: Party::Builder,
        attached_to: None,
        evidence: None,
    });
    w.store.log.append(Actor::Builder, added).unwrap();
    file
}

fn ceo_drivers(s: &ProjectState) -> Vec<x100_core::fold::DriverRecord> {
    let ceo = s.project().unwrap().ceo;
    let a = s.agent(ceo).unwrap();
    a.drivers
        .iter()
        .map(|d| s.driver(*d).unwrap().clone())
        .collect()
}

fn nudged(w: &World) -> bool {
    w.log().iter().any(|e| {
        matches!(
            &e.event,
            ProjectEvent::Agent {
                event: x100_core::agent::AgentEvent::Delivered {
                    what: InboxItem::Nudge { .. },
                    ..
                },
                ..
            }
        )
    })
}

fn replies(s: &ProjectState) -> Vec<String> {
    s.messages()
        .filter(|m| m.message.route == Route::CeoToBuilder)
        .map(|m| m.message.body.clone())
        .collect()
}

/// Everything after the builder's brief: the project is Todo app in `<root>/todo-app`, the task
/// asks in the chief's wording, is titled in the builder's and carries the sketch, the scratch driver
/// retired, and a new driver in the worktree had a lead's worker do the work, which is on main.
fn assert_set_up_and_done(w: &World, sketch: FileId) {
    let s = w.state();
    let project = s.project().unwrap();
    assert_eq!(project.name(), Some("Todo app"));
    let code = w.projects_root().join("todo-app");
    assert_eq!(project.code_dir.as_deref(), Some(code.as_path()));
    assert!(
        code.join(".git").exists(),
        "the code directory has a repository"
    );

    let task = s
        .tasks()
        .find(|t| t.task.raised_by == Party::Builder)
        .expect("the builder's task");
    assert_eq!(
        s.tasks().count(),
        3,
        "the builder's task, Tech's part of it and the worker's"
    );
    assert_eq!(
        task.task.ask,
        "The builder asked: \"Build me a todo app\". Build a todo app\nOne index.html with a list \
         that survives a reload."
    );
    // The CEO's brief wraps the request in its own words; the title is the builder's.
    assert_eq!(
        task.task.title,
        "Build me a todo app, one page, like the sketch"
    );
    assert_eq!(task.task.attachments, vec![sketch]);
    assert!(
        matches!(task.state, TaskState::Done(..)),
        "{:?}",
        task.state
    );

    let drivers = ceo_drivers(&s);
    assert_eq!(
        drivers.len(),
        2,
        "the scratch driver and the one in the worktree"
    );
    assert_eq!(
        drivers[0].state,
        DriverState::Ended(EndReason::Retired(RetireReason::ProjectSetUp))
    );
    assert_eq!(
        drivers[1].driver.why,
        StartReason::NewTask { task: task.task.id }
    );
    assert_eq!(
        std::fs::read_to_string(code.join("index.html")).unwrap(),
        "<ul id=todos></ul>\n",
        "the work is on main"
    );
    assert!(!nudged(w), "no turn was nudged");
}

#[tokio::test(flavor = "multi_thread")]
async fn hello_gets_an_answer_and_no_task_then_a_brief_sets_the_project_up() {
    let w = world(Start::New).await;
    w.say("hi there").await;
    w.settle().await;

    let s = w.state();
    let ceo = s.project().unwrap().ceo;
    assert!(!s.project().unwrap().is_set_up());
    assert_eq!(
        s.tasks().count(),
        0,
        "a message to a new project opens no task"
    );
    assert_eq!(replies(&s), vec!["Hello! What would you like to build?"]);
    assert_eq!(s.agent(ceo).unwrap().state, AgentState::Idle);
    assert!(!nudged(&w), "a CEO with no task is not nudged");
    assert!(
        w.store.scratch().is_dir(),
        "the driver ran in the scratch directory"
    );
    assert!(!w.projects_root().exists(), "no code directory yet");

    let sketch = upload(&w);
    w.say_with(BRIEF, vec![sketch]).await;
    w.settle().await;
    assert_set_up_and_done(&w, sketch);

    // The chat holds what the builder said, what the CEO sent with `message`, and its report:
    // never the text its driver wrote along the way, which is in its transcript at full length.
    let s = w.state();
    let chat: Vec<String> = s
        .chat()
        .iter()
        .map(|c| match &c.item {
            ChatItem::Message(m) => {
                let m = &s.message(*m).unwrap().message;
                let who = if m.route == Route::BuilderToCeo {
                    "builder"
                } else {
                    "CEO"
                };
                format!("{who}: {}", m.body)
            }
            ChatItem::Report { report, .. } => format!("report: {}", report.summary),
        })
        .collect();
    assert_eq!(
        chat,
        [
            "builder: hi there".to_owned(),
            "CEO: Hello! What would you like to build?".to_owned(),
            format!("builder: {BRIEF}"),
            "CEO: A todo app: setting it up.".to_owned(),
            "report: index.html is on main.".to_owned(),
        ]
    );
    let narrated: Vec<String> = w
        .store
        .transcripts
        .read(ceo, None, 1_000)
        .unwrap()
        .into_iter()
        .filter_map(|(_, e)| match e.item {
            Item::Text { text } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(
        narrated,
        [
            "The builder said hello. Nothing to set up yet.",
            "Reading the brief and the sketch.",
            "Handing the page to a Tech lead.",
        ]
    );

    // The new driver starts from a pack with the conversation so far, its task and the project.
    let s = w.state();
    let second = ceo_drivers(&s)[1].driver.id;
    let pack = w
        .orch
        .start_pack(w.project, second)
        .expect("its start pack");
    for needed in [
        "PROJECT: Todo app\nA todo list in one page.",
        "- The builder: hi there",
        "- You: Hello! What would you like to build?",
        // The file by its id, for the chief to pass on (tsk_01M8JSPG12S5G1Y1P6Z1SRF5FP).
        &format!("- The builder: {BRIEF} [attached: sketch.png ({sketch})]"),
        "- You: A todo app: setting it up.",
        "CURRENT TASK:",
        &format!(
            "One index.html with a list that survives a reload.\nAttached: {sketch} (sketch.png)"
        ),
    ] {
        assert!(pack.contains(needed), "the pack lacks {needed:?}:\n{pack}");
    }
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clear_brief_as_the_first_message_sets_the_project_up_at_once() {
    let w = world(Start::New).await;
    let sketch = upload(&w);
    w.say_with(BRIEF, vec![sketch]).await;
    w.settle().await;
    assert_set_up_and_done(&w, sketch);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rename_and_a_question_are_answered_in_a_line_and_open_no_task() {
    let w = world(Start::New).await;
    let sketch = upload(&w);
    w.say_with(BRIEF, vec![sketch]).await;
    w.settle().await;
    let before = w.project_dir();

    let tasks = |s: &ProjectState| -> Vec<_> { s.tasks().map(|t| t.task.id).collect() };
    let before_tasks = tasks(&w.state());
    w.say("Please call it Tasks.").await;
    w.settle().await;
    let s = w.state();
    let project = s.project().unwrap();
    assert_eq!(project.name(), Some("Tasks"));
    assert_eq!(
        tasks(&s),
        before_tasks,
        "a request answered in a line leaves the task list unchanged"
    );
    assert_eq!(project.code_dir.as_deref(), Some(before.as_path()));
    assert!(before.join("index.html").exists());
    let dirs: Vec<_> = std::fs::read_dir(w.projects_root())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(
        dirs,
        vec!["todo-app"],
        "nothing new under the projects root"
    );
    assert!(
        w.log()
            .iter()
            .any(|e| matches!(&e.event, ProjectEvent::Renamed(i) if i.name == "Tasks"))
    );

    w.say("Where are the todos kept?").await;
    w.settle().await;
    let s = w.state();
    assert_eq!(
        tasks(&s),
        before_tasks,
        "a question answered in a line leaves the task list unchanged"
    );
    let replied = replies(&s);
    for answer in [
        "Done: it is called Tasks now.",
        "In the browser's storage, so a reload keeps them.",
    ] {
        assert!(replied.iter().any(|r| r == answer), "{replied:?}");
    }
    assert!(!nudged(&w), "a chief holding no task is not nudged");
    assert!(
        !w.log().iter().any(|e| matches!(
            &e.event,
            ProjectEvent::Agent {
                event: AgentEvent::Delivered {
                    what: InboxItem::Unanswered { .. },
                    ..
                },
                ..
            } | ProjectEvent::MessageSent(Message {
                route: Route::DaemonToBuilder,
                ..
            })
        )),
        "a message answered in a line brings no reminder and no notice"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_projects_given_the_same_name_get_different_directories() {
    let root = tempfile::tempdir().unwrap();
    let mut worlds = Vec::new();
    for _ in 0..2 {
        let mut setup = Setup::new(SCRIPT);
        setup.start = Start::New;
        setup.settings.projects_root = Some(root.path().to_owned());
        let w = World::new(setup).await;
        w.say(BRIEF).await;
        w.settle().await;
        worlds.push(w);
    }
    let dirs: Vec<_> = worlds.iter().map(World::project_dir).collect();
    assert_eq!(dirs[0], root.path().join("todo-app"));
    assert_eq!(dirs[1], root.path().join("todo-app-2"));
    for w in worlds {
        w.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_existing_folder_gives_the_ceo_a_worktree_there_at_once() {
    let w = world(Start::Existing).await;
    let existing = w.dir.path().join("existing");
    w.say("hi there").await;
    w.settle().await;

    let s = w.state();
    let ceo = s.project().unwrap().ceo;
    assert!(!s.project().unwrap().is_set_up());
    let worktree = existing.join(".x100/worktrees").join(ceo.to_string());
    assert!(
        worktree.join("README.md").exists(),
        "the CEO's worktree has the code to read"
    );
    assert!(!w.store.scratch().exists(), "no scratch directory");

    w.say(BRIEF).await;
    w.settle().await;
    let s = w.state();
    let project = s.project().unwrap();
    assert_eq!(project.name(), Some("Todo app"));
    assert_eq!(project.code_dir.as_deref(), Some(existing.as_path()));
    assert!(
        !w.projects_root().exists(),
        "an existing folder needs no new directory"
    );
    // The router may give the task a driver at a higher effort, but none is retired for moving.
    let moved = ceo_drivers(&s)
        .into_iter()
        .any(|d| d.state == DriverState::Ended(EndReason::Retired(RetireReason::ProjectSetUp)));
    assert!(!moved, "a driver in the worktree has nowhere to move");
    assert!(matches!(
        s.tasks().next().unwrap().state,
        TaskState::Done(..)
    ));
    assert!(Path::new(&existing.join("index.html")).exists());
    assert!(!nudged(&w));
    w.finish().await;
}

/// The upgrade gap (tsk_01M8JRAKEYP74HZM6WKJ7KB25K): a project an earlier build made before
/// `initialize_project` existed has a team and was never initialized, so no lead or worker could
/// join it, and nothing told the builder or woke the chief. When the daemon starts on it, the
/// chief is woken with a note to initialize it, and the builder's list of what needs them shows
/// it until the chief has. A start after that wakes nobody.
#[tokio::test(flavor = "multi_thread")]
async fn a_project_from_before_initialization_wakes_its_chief_to_initialize_it() {
    use x100_core::fold::{Stuck, WaitingKind};
    let script = r#"
[harness]
name = "fake-upgrade"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "never initialized" }
steps = [{ call = { initialize_project = {} } }]
"#;
    let mut setup = Setup::new(script);
    setup.start = Start::BeforeInitialization;
    let mut w = World::new(setup).await;
    let ceo = w.ceo;
    w.until("the chief has initialized the project", |s| {
        s.project().unwrap().is_initialized()
    })
    .await;
    w.settle().await;

    // Replayed up to the initialization, the project was listed for the builder, and the chief
    // had been given the note.
    let log = w.log();
    let at = log
        .iter()
        .position(|e| matches!(e.event, ProjectEvent::ProjectInitialized))
        .unwrap();
    let before = ProjectState::fold(&log[..at]).unwrap();
    assert!(
        before.waiting().iter().any(|i| matches!(
            &i.kind,
            WaitingKind::Stuck { agent, why: Stuck::NotInitialized } if *agent == ceo
        )),
        "the builder sees the project needs initializing: {:?}",
        before.waiting()
    );
    let told = |log: &[x100_core::event::Envelope<ProjectEvent>]| {
        log.iter()
            .filter(|e| {
                matches!(&e.event, ProjectEvent::Agent {
                    agent,
                    event: AgentEvent::Delivered { what: InboxItem::Job { note, .. }, .. },
                } if *agent == ceo && note.contains("initialize_project"))
            })
            .count()
    };
    assert_eq!(told(&log), 1, "the chief is woken once");
    let s = w.state();
    assert!(
        !s.waiting().iter().any(|i| matches!(
            i.kind,
            WaitingKind::Stuck {
                why: Stuck::NotInitialized,
                ..
            }
        )),
        "the item leaves once it is initialized"
    );

    w.restart().await;
    w.settle().await;
    assert_eq!(told(&w.log()), 1, "an initialized project wakes nobody");
    w.finish().await;
}
