mod common;

use common::mcp::{Answer, Client, PROTOCOL};
use common::*;
use serde_json::{Value, json};
use x100_core::action::{AskMeAbout, Request};
use x100_core::environment::{Environment, EnvironmentKind, EnvironmentPurpose, EnvironmentStatus};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, EnvironmentId, MachineId, RunId, TaskId};
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::run::Lease;
use x100_core::skill::{SkillName, SkillScope};
use x100_core::tool::ToolCall;
use x100_harness::ToolEndpoint;
use x100_harness::fake::DaemonTools;

const SCRIPT: &str = r#"
[harness]
name = "fake-mcp"

[[model]]
model = "fake-long"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

# The project lead forms a team of one lead, gives it a task and waits on the report.
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Two at once" }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "Build it", ask = "Build it.", attachments = [] } }, effort = "low" } }, save = "job" },
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting on Tech.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "CRASH", start_pack_contains = "which failed" }
steps = [
  { text = "Taking over." },
  { call = { schedule = { when = { once = { at = 1794423600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Taken over.", done = 0 } } } },
]

[[turn]]
when = { input_contains = "CRASH" }
steps = [{ crash = 3 }]

# Anyone else waits on a job of its own, far off, so its connection stays warm.
[[turn]]
repeat = true
steps = [
  { call = { schedule = { when = { once = { at = 1794423600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting.", done = 0 } } } },
]
"#;

async fn world(brief: &str) -> (World, TaskId) {
    let mut setup = Setup::new(SCRIPT);
    setup.serve = true;
    let w = World::new(setup).await;
    let task = w.send(brief).await;
    w.settle().await;
    (w, task)
}

fn acting(s: &ProjectState, agent: AgentId) -> Lease {
    s.acting_lease(agent).expect("the agent has a connection")
}

fn endpoint(w: &World, lease: Lease) -> ToolEndpoint {
    w.endpoints.lock().unwrap()[&lease].clone()
}

const LEAD_ONLY: [&str; 11] = [
    "ask",
    "land",
    "read_log",
    "propose_change",
    "list_integrations",
    "link_project",
    "upsert_homebox",
    "deploy",
    "update_project_settings",
    "add_codebase",
    "upsert_environment",
];

fn palette(text: &str) -> Value {
    json!({ "text": text, "header": "Palette", "options": [
        { "label": "Forest", "description": "Greens.", "recommended": true },
        { "label": "Ocean", "description": "Blues." },
    ] })
}

fn parsed(answer: &Answer) -> Value {
    assert!(!answer.is_error, "{answer:?}");
    serde_json::from_str(&answer.text).expect("the reply is JSON")
}

fn calls_by(s: &ProjectState, agent: AgentId) -> Vec<(Lease, String)> {
    s.actions()
        .filter(|a| a.action.agent == agent)
        .filter_map(|a| match &a.action.request {
            Request::Tool { lease, call } => Some((*lease, kind_of(call))),
            _ => None,
        })
        .collect()
}

fn kind_of(call: &ToolCall) -> String {
    match serde_json::to_value(call).unwrap() {
        Value::Object(m) => m.keys().next().unwrap().clone(),
        other => panic!("{other}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_connections_reach_their_own_tools_over_http_at_once() {
    let (w, _) = world("Two at once").await;
    let s = w.state();
    let tech = agent(&s, "Tech");
    let tech_task = s
        .tasks()
        .find(|t| t.state.assignment().is_some_and(|a| a.assignee == tech))
        .expect("Tech's task")
        .task
        .id;
    let (lead_lease, tech_lease) = (acting(&s, w.lead), acting(&s, tech));
    let lead = Client::new(&endpoint(&w, lead_lease));
    let delegator = Client::new(&endpoint(&w, tech_lease));
    let base = w.tools.as_ref().unwrap().url();
    assert!(base.starts_with("http://127.0.0.1:"), "{base}");
    assert_eq!(
        endpoint(&w, lead_lease).url,
        format!(
            "{base}/runs/{}/{}/mcp",
            lead_lease.run, lead_lease.generation
        )
    );
    assert_ne!(endpoint(&w, lead_lease), endpoint(&w, tech_lease));

    let lead_side = async {
        let info = lead.initialize().await;
        let tools = lead.tools().await.expect("the project lead's tools");
        let asked = lead.call("ask", palette("From the project lead.")).await;
        let wait = lead
            .call(
                "wait",
                json!({
                    "task": s.current_task(w.lead).unwrap().task.id,
                    "progress": { "note": "Still waiting on Tech.", "done": 20 },
                }),
            )
            .await;
        (info, tools, asked, wait)
    };
    let delegator_side = async {
        let info = delegator.initialize().await;
        let names = delegator.names().await;
        let update = delegator
            .call(
                "task",
                json!({ "update": { "task": tech_task, "progress": { "note": "Half built.", "done": 50 } } }),
            )
            .await;
        let form = delegator
            .call("update_project_settings", json!({ "name": "Renamed" }))
            .await;
        (info, names, update, form)
    };
    let ((info, tools, asked, wait), (delegator_info, delegator_names, update, form)) =
        tokio::join!(lead_side, delegator_side);

    for i in [&info, &delegator_info] {
        assert_eq!(i["protocolVersion"], PROTOCOL);
        assert_eq!(i["serverInfo"]["name"], "x100");
        assert!(i["capabilities"]["tools"].is_object(), "{i}");
    }
    let lead_names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    for t in &tools {
        assert!(
            t["description"].as_str().is_some_and(|d| d.len() > 40),
            "{t}"
        );
        assert_eq!(t["inputSchema"]["type"], "object", "{t}");
    }
    for name in LEAD_ONLY {
        assert!(
            lead_names.contains(&name),
            "the project lead is offered {name}"
        );
        assert!(
            !delegator_names.iter().any(|n| n == name),
            "a Work run is not offered {name}"
        );
    }
    let mut expected: Vec<&str> = lead_names
        .iter()
        .copied()
        .filter(|n| !LEAD_ONLY.contains(n))
        .collect();
    let mut got: Vec<&str> = delegator_names.iter().map(String::as_str).collect();
    expected.sort();
    got.sort();
    assert_eq!(
        got, expected,
        "a Work run gets every other tool the project lead gets"
    );
    assert!(lead_names.contains(&"start_thread"));
    assert_eq!(
        lead_names.len(),
        39,
        "every tool but a Review run's `review` is offered to the project lead"
    );
    assert!(
        !lead_names.contains(&"review"),
        "the project lead reviews nothing"
    );
    for name in ["thread", "load_skill", "search_log"] {
        assert!(
            lead_names.contains(&name),
            "the project lead is offered {name}"
        );
        assert!(
            delegator_names.iter().any(|n| n == name),
            "a Work run is offered {name}"
        );
    }
    for removed in [
        "remember",
        "read_note",
        "search_notes",
        "scratch_write",
        "scratch_update",
        "scratch_prune",
        "promote",
        "read_memories",
    ] {
        assert!(!lead_names.contains(&removed), "removed tool {removed}");
        assert!(
            !delegator_names.iter().any(|n| n == removed),
            "removed tool {removed}"
        );
    }
    assert!(
        lead_names.contains(&"task"),
        "the project lead is offered task"
    );
    assert_eq!(
        lead_names
            .iter()
            .filter(|n| n.contains("task"))
            .collect::<Vec<_>>(),
        [&"task"],
        "one task tool"
    );

    assert!(parsed(&asked)["message"].is_string(), "{asked:?}");
    assert_eq!(parsed(&update)["task"], json!(tech_task));
    let waited = parsed(&wait);
    assert!(waited["wait"].is_string(), "{waited}");
    assert!(
        waited["next"].as_str().unwrap().contains("Stop here"),
        "a wait tells the model to stop: {waited}"
    );
    assert!(form.is_error);
    assert!(form.text.contains("only the project lead"), "{form:?}");

    let s = w.state();
    assert!(
        s.messages()
            .any(|m| m.message.body == "From the project lead."),
        "the project lead's question is in the chat"
    );
    assert_eq!(
        s.task(tech_task).unwrap().progress.as_ref().unwrap().note,
        "Half built."
    );
    let lead_calls = calls_by(&s, w.lead);
    assert!(lead_calls.contains(&(lead_lease, "ask".into())));
    assert!(calls_by(&s, tech).contains(&(tech_lease, "task".into())));

    let seq = s.seq();
    let unknown = lead.call("launch", json!({})).await;
    assert!(unknown.is_error && unknown.text.contains("no tool `launch`"));
    for client in [&lead, &delegator] {
        let post = client
            .call("post", json!({ "to": "lead", "text": "Hello." }))
            .await;
        assert!(
            post.is_error && post.text.contains("no tool `post`"),
            "{post:?}"
        );
    }
    let wrong = lead.call("delegate", json!({ "effort": "novel" })).await;
    assert!(
        wrong.is_error && wrong.text.contains("do not fit `delegate`"),
        "{wrong:?}"
    );
    assert_eq!(w.state().seq(), seq);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_crashed_lease_is_fenced_off_and_its_runs_next_generation_acts() {
    let (w, _) = world("Get started.").await;
    let first = acting(&w.state(), w.lead);
    let old = endpoint(&w, first);
    w.orch
        .send_chat(w.project, "CRASH".into(), vec![], None)
        .await
        .expect("sent");
    w.settle().await;
    let second = acting(&w.state(), w.lead);
    assert_eq!(
        second,
        Lease {
            run: first.run,
            generation: first.generation + 1
        },
        "the takeover is the same run's next lease generation"
    );
    let new = endpoint(&w, second);
    let stale_why = format!("the run's live lease is generation {}", second.generation);

    let brd = palette("From the next generation.");
    let seq = w.state().seq();
    let stale = Client::new(&old);
    let refused = stale.call("ask", brd.clone()).await;
    assert!(refused.is_error, "{refused:?}");
    assert!(refused.text.contains(&stale_why), "{refused:?}");
    assert!(
        stale.tools().await.is_err(),
        "a fenced connection is offered nothing"
    );
    let call: ToolCall = serde_json::from_value(json!({ "ask": brd })).unwrap();
    let in_process = DaemonTools::call(
        std::sync::Arc::clone(&w.desk),
        first,
        Some(old.clone()),
        call,
    )
    .await;
    assert!(in_process.is_err_and(|e| e.contains(&stale_why)));

    let made_up = Client::at(&new.url, "not-a-token");
    let forged = made_up.call("ask", brd.clone()).await;
    assert!(
        forged.is_error && forged.text.contains("not given to"),
        "{forged:?}"
    );
    let nobody = Client::at(
        &new.url.replace(
            &second.to_string(),
            &Lease::first(RunId::from_u128(99)).to_string(),
        ),
        &new.token,
    );
    assert!(nobody.call("ask", brd.clone()).await.is_error);

    assert_eq!(w.state().seq(), seq, "refused calls change nothing");
    let asked = |s: &ProjectState| {
        s.messages()
            .any(|m| m.message.body == "From the next generation.")
    };
    assert!(!asked(&w.state()));
    let refusals = w.desk.refusals();
    for (lease, why) in [
        (first, stale_why.as_str()),
        (second, "not given to"),
        (Lease::first(RunId::from_u128(99)), "not given to"),
    ] {
        assert!(
            refusals.iter().any(|r| r.lease == lease
                && r.tool.as_deref() == Some("ask")
                && r.why.contains(why)),
            "{lease} refused for {why:?}: {refusals:#?}"
        );
    }

    let accepted = Client::new(&new).call("ask", brd).await;
    assert!(parsed(&accepted)["message"].is_string(), "{accepted:?}");
    let s = w.state();
    assert!(asked(&s));
    assert!(calls_by(&s, w.lead).contains(&(second, "ask".into())));
    assert!(
        !calls_by(&s, w.lead)
            .iter()
            .any(|(d, t)| *d == first && t == "ask")
    );
    let written: std::collections::BTreeSet<_> = w
        .store
        .threads
        .read_agent(w.lead, None, 10_000)
        .unwrap()
        .into_iter()
        .filter(|(_, i)| i.lease == Some(first) || i.lease == Some(second))
        .map(|(_, i)| (i.thread, i.lease))
        .collect();
    let threads: std::collections::BTreeSet<_> = written.iter().map(|(t, _)| t).collect();
    assert_eq!(
        threads.len(),
        1,
        "one thread across both generations: {written:?}"
    );
    assert_eq!(
        written.len(),
        2,
        "both generations wrote to it: {written:?}"
    );
    w.finish().await;
}

fn stored(
    w: &World,
    id: u128,
    name: &str,
    media_type: &str,
    bytes: &[u8],
) -> x100_core::id::FileId {
    use x100_core::event::ProjectEvent;
    use x100_core::file::FileRef;
    use x100_core::party::{Actor, Party};
    let hash = w.store.files.put(bytes).unwrap();
    let file = x100_core::id::FileId::from_u128(id);
    let added = ProjectEvent::FileAdded(FileRef {
        id: file,
        name: name.into(),
        media_type: media_type.into(),
        size: bytes.len() as u64,
        hash,
        added_by: Party::Builder,
        attached_to: None,
        evidence: None,
    });
    w.store.log.append(Actor::Builder, added).unwrap();
    file
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn read_file_gives_a_text_file_as_text_and_an_image_as_an_image() {
    let (w, _) = world("Get started.").await;
    let notes = stored(
        &w,
        901,
        "notes.md",
        "text/markdown",
        b"# Notes\nThe plan.\n",
    );
    let png: &[u8] = b"\x89PNG\r\n\x1a\nnot really a png";
    let shot = stored(&w, 902, "shot.png", "image/png", png);
    let tool = Client::new(&endpoint(&w, acting(&w.state(), w.lead)));
    tool.initialize().await;

    let text = tool.call("read_file", json!({ "file": notes })).await;
    assert!(!text.is_error, "{text:?}");
    assert_eq!(
        text.text,
        format!("notes.md ({notes}), text/markdown, 18 bytes:\n# Notes\nThe plan.\n")
    );

    let (status, answer) = tool
        .request(
            "tools/call",
            json!({ "name": "read_file", "arguments": { "file": shot } }),
        )
        .await;
    assert_eq!(status, http::StatusCode::OK, "{answer}");
    let content = answer["result"]["content"].as_array().expect("content");
    assert_eq!(content.len(), 2, "{answer}");
    assert_eq!(content[0]["type"], "text");
    assert_eq!(
        content[0]["text"],
        format!(
            "shot.png ({shot}), image/png, {} bytes. The image follows.",
            png.len()
        )
    );
    assert_eq!(content[1]["type"], "image");
    assert_eq!(content[1]["mimeType"], "image/png");
    use base64::Engine as _;
    assert_eq!(
        base64::engine::general_purpose::STANDARD
            .decode(content[1]["data"].as_str().unwrap())
            .unwrap(),
        png,
        "the image block holds the file's bytes"
    );

    let missing = x100_core::id::FileId::from_u128(903);
    let refused = tool.call("read_file", json!({ "file": missing })).await;
    assert!(refused.is_error, "{refused:?}");
    assert_eq!(
        refused.text,
        format!("there is no file {missing} in this project")
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_project_with_a_machine_environment_lists_the_remote_tools() {
    let (w, _) = world("Two at once").await;
    let lead = Client::new(&endpoint(&w, acting(&w.state(), w.lead)));
    lead.initialize().await;
    let remote = async || -> Vec<String> {
        let mut names = lead.names().await;
        names.retain(|n| n.starts_with("remote_"));
        names
    };
    assert_eq!(remote().await, Vec::<String>::new());
    let granted = ProjectEvent::EnvironmentAdded(Environment {
        id: EnvironmentId::from_u128(77),
        name: "mac".into(),
        kind: EnvironmentKind::Machine {
            machine: MachineId::from_u128(78),
            workdir: "work".into(),
        },
        purpose: EnvironmentPurpose::Development,
        url: None,
        status: EnvironmentStatus::Active,
        http: None,
    });
    w.store.log.append(Actor::Builder, granted).unwrap();
    assert_eq!(
        remote().await,
        ["remote_run", "remote_status", "remote_stop"]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_project_setting_changes_only_between_two_steps_of_its_writer() {
    let (w, _) = world("Two at once").await;
    let level = || w.state().project().unwrap().settings.ask_me_about;
    let before = level();
    assert_ne!(before, AskMeAbout::EveryDecision);
    let release = w.orch.hold_writer(w.project).await;
    let change = SettingChange::AskMeAbout(AskMeAbout::EveryDecision);
    let mut changing = std::pin::pin!(w.orch.change_setting(w.project, w.store.clone(), change));
    let early = tokio::time::timeout(std::time::Duration::from_millis(300), &mut changing).await;
    assert!(early.is_err(), "the setting changed during a step");
    assert_eq!(level(), before);
    drop(release);
    changing.await.unwrap();
    assert_eq!(level(), AskMeAbout::EveryDecision);
}

fn skills_loaded(w: &World) -> Vec<(AgentId, String)> {
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::SkillLoaded { agent, skill, .. } => Some((agent, skill.0)),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_skill_is_loaded_with_or_without_the_x100_prefix_and_a_refusal_names_what_there_is() {
    let (w, _) = world("Two at once").await;
    let s = w.state();
    let tech = agent(&s, "Tech");
    let lead = Client::new(&endpoint(&w, acting(&s, w.lead)));
    let worker = Client::new(&endpoint(&w, acting(&s, tech)));
    let load = |name: &str| json!({ "name": name });

    let plain = worker.call("load_skill", load("build-and-verify")).await;
    let prefixed = worker
        .call("load_skill", load("x100:build-and-verify"))
        .await;
    assert!(!plain.is_error, "{plain:?}");
    assert_eq!(prefixed, plain);
    let own_name = (tech, "build-and-verify".to_owned());
    assert_eq!(skills_loaded(&w), vec![own_name.clone(), own_name]);

    x100_skills::Skills::library(&w.dir.path().join("data"))
        .write(
            SkillScope::Library,
            &SkillName("workflow".into()),
            "---\nname: workflow\ndescription: Another workflow.\n---\n\nNot the reference.\n",
            None,
            "A skill named like a reference",
        )
        .unwrap();
    let skill = worker.call("load_skill", load("workflow")).await;
    assert!(skill.text.contains("Not the reference."), "{skill:?}");
    let reference = worker.call("load_skill", load("x100:workflow")).await;
    assert!(!reference.is_error, "{reference:?}");
    assert!(
        !reference.text.contains("Not the reference."),
        "{reference:?}"
    );

    for missing in ["x100:nothing", "nothing", "Not A Name", "../design"] {
        let refused = worker.call("load_skill", load(missing)).await;
        assert!(refused.is_error, "{refused:?}");
        for there_is in ["build-and-verify", "workflow", "x100:models"] {
            assert!(refused.text.contains(there_is), "{refused:?}");
        }
        assert!(!refused.text.contains("executive-summary"), "{refused:?}");
    }
    for name in ["executive-summary", "x100:executive-summary"] {
        let given = lead.call("load_skill", load(name)).await;
        assert!(!given.is_error, "{given:?}");
        let refused = worker.call("load_skill", load(name)).await;
        assert!(refused.is_error, "{refused:?}");
    }
    w.finish().await;
}
