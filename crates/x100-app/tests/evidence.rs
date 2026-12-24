mod common;

use common::*;
use gpui::Entity;
use x100_app::tabs::{MainPanel, Open};
use x100_app::thread::ThreadView;
use x100_core::evidence::Shown;
use x100_core::task::TaskState;
use x100_proto::CreateProject;

const SCRIPT: &str = r##"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "A message from the builder." }
steps = [
  { call = { task = { raise = { title = "Make a todo page", ask = "Build the todo page.", attachments = [], specs = ["specs/request.md#request"] } } }, save = "requested" },
  { call = { delegate = { name = "Tech", task = { new = { title = "The todo feature", ask = "One page to add todos.", attachments = [] } }, effort = "low" } }, save = "job" },
  { text = "On it." },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you" }
steps = [
  { call = { delegate = { name = "Page", task = { new = { title = "Build the todo page", ask = "One page to add todos.", attachments = [] } }, effort = "low" } }, save = "job" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Delegated.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A review of Build the todo page: accepted." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The todo feature is built." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Page\n", input_contains = "Build the todo page" }
steps = [
  { write = "index.html", content = "<!doctype html><title>Todo</title><form id=add onsubmit=\"event.preventDefault(); const li = document.createElement('li'); li.textContent = text.value; list.appendChild(li); text.value = ''\"><input id=text><button>Add</button></form><ul id=list></ul>\n" },
  { call = { record_evidence = { task = "{{input:Task}}", target = { page = "index.html" }, steps = [{ type = { into = "#text", text = "Buy milk" } }, { click = "#add button" }] } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The todo page is built." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "A review of The todo feature: accepted." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The todo page is built.", coverage = [{ requirement = "Fulfil the request", spec = "specs/request.md#request", met = true, how = "The recording shows a todo added to the list." }] } } },
]

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", initial_context_contains = "(Build the todo page), which", input_contains = "Evidence: build-the-todo-page.gif" }
steps = [
  { call = { comment = { on = "{{input:Report on}}", text = "Reviewed with the page's recording." } } },
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
]

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", initial_context_contains = "(The todo feature), which", input_contains = "Evidence: build-the-todo-page.gif" }
steps = [
  { call = { comment = { on = "{{input:Report on}}", text = "Reviewed with the feature's recording." } } },
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

#[test]
fn a_recorded_page_shows_in_files_as_evidence_of_its_task() {
    if let Err(why) = x100_recorder::Chromium::default().find() {
        common::available::missing(
            "browser",
            &format!("no Chrome or Chromium on this machine: {why}"),
        );
        return;
    }
    let mut run = Run::scripted(SCRIPT);
    let client = run.client();
    let dir = run.daemon.dir.path().join("todo");
    std::fs::create_dir_all(&dir).expect("the project's folder");
    let project = run.rt.block_on(async {
        let project = client
            .request(CreateProject {
                source: x100_proto::ProjectSource::Local {
                    path: dir.to_string_lossy().into_owned(),
                    name: None,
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
            .send_chat(project, "Make a todo page.", vec![], None)
            .await
            .expect("the first message is sent");
        project
    });
    let brief = run
        .rt
        .block_on(until(&client, project, "the builder's task is done", |p| {
            p.tasks()
                .find(|t| {
                    t.task.parent.is_none()
                        && t.task.title == "Make a todo page"
                        && matches!(t.state, TaskState::Done(..))
                })
                .map(|t| t.task.id)
        }));

    let state = client.project(project).unwrap();
    let task = state
        .tasks()
        .find(|t| t.task.title == "Build the todo page")
        .expect("the worker's task")
        .task
        .id;
    let file = state
        .files()
        .find(|f| f.file.evidence.is_some())
        .expect("the recording is a file");
    assert_eq!(file.file.evidence.as_ref().unwrap().task, task);
    let feature = state
        .tasks()
        .find(|t| t.task.title == "The todo feature")
        .expect("Tech's task")
        .task
        .id;
    for (reviewed, marker) in [
        (task, "Reviewed with the page's recording."),
        (feature, "Reviewed with the feature's recording."),
    ] {
        let posted = state
            .task(reviewed)
            .unwrap()
            .thread
            .iter()
            .filter_map(|e| e.comment())
            .any(|c| c.body == marker);
        assert!(
            posted,
            "the Review run that saw the evidence line posted {marker:?}"
        );
    }
    for reported in [task, feature, brief] {
        match &state.task(reported).unwrap().state {
            TaskState::Done(_, r) => assert_eq!(r.shown, Shown::Recorded(vec![file.file.id])),
            other => panic!("{other:?}"),
        }
    }
    let (_, bytes) = run
        .rt
        .block_on(client.read_file(project, file.file.id))
        .expect("the recording's bytes");
    assert!(bytes.starts_with(b"GIF89a"), "a GIF");

    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Tasks").is_some()
    });
    assert!(
        bounds(&mut vcx, "tab-Files").is_none(),
        "Files tab is removed; evidence lives in task threads"
    );
    click(&mut vcx, "tab-Tasks");
    let main: Entity<MainPanel> = vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .project(project)
            .unwrap()
            .main
            .clone()
    });
    vcx.update(|_, cx| main.update(cx, |m, cx| m.follow(Open::Task(task), cx)));
    let name = file.file.name.clone();
    pump_until(
        &mut vcx,
        "the recording is shown inline in the task thread",
        |vcx| {
            let thread = vcx.read(|cx| main.read(cx).shown_view::<ThreadView>());
            thread.is_some_and(|th| {
                vcx.read(|cx| {
                    th.read(cx).shown().is_some_and(|t| {
                        t.entries.iter().any(|e| {
                            matches!(
                                &e.what,
                                x100_client::roadmap::What::Recording { name: n, how, .. }
                                    if n == &name
                                        && how
                                            == "Opened index.html, then type \"Buy milk\" into #text, click #add button"
                            )
                        })
                    })
                })
            })
        },
    );
    let rec_sel: &'static str = Box::leak(format!("recording-{}", file.file.id).into_boxed_str());
    pump_until(&mut vcx, "the recording frame renders inline", |vcx| {
        bounds(vcx, rec_sel).is_some()
    });
    let list = bounds(&mut vcx, "thread-list-task").expect("the task thread's list");
    let shot = bounds(&mut vcx, rec_sel).unwrap();
    assert!(
        list.contains(&shot.center()) && bounds(&mut vcx, "thread-message").is_some(),
        "{list:?} {shot:?}"
    );
    let session = vcx.read(|cx| window.read(cx).unwrap().session().clone());
    click(&mut vcx, rec_sel);
    assert!(
        vcx.read(|cx| session.read(cx).lightbox()).is_some(),
        "clicking an inline recording opens the fullscreen lightbox"
    );
    assert!(bounds(&mut vcx, "lightbox").is_some());
    click(&mut vcx, "lightbox-close");
    assert!(vcx.read(|cx| session.read(cx).lightbox()).is_none());
}
