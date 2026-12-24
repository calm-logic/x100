mod common;

use common::{DaemonProc, Env, create_project, review_every_part, until};
use x100_core::comment::{Said, Target};
use x100_core::evidence::{EvidenceDraft, EvidenceKind};
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, FileId, ProjectId};
use x100_core::message::Route;
use x100_core::task::TaskState;
use x100_core::thread::{InputKind, ItemBody as Item};
use x100_proto::{Bytes, PostComment, UploadFile};

const SCRIPT: &str = r##"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

# The project lead's copy of the builder's message, sent back to the builder whole.
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "A message from the builder." }
steps = [
  { call = { task = { raise = { title = "SHIP", ask = "Read the plan.", attachments = ["{{input:Attached}}"], specs = ["specs/request.md#request"] } } }, save = "requested" },
  { call = { delegate = { name = "Tech", task = { new = { title = "Read the plan", ask = "Read the plan attached.", attachments = ["{{input:Attached}}"] } }, effort = "low" } }, save = "it" },
  { text = "{{input}}" },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Tech reads it.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "A review of Read the plan" }
steps = [
  # The merge lands in the accept, so the report goes up in the same turn.
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Read.", coverage = [{ spec = "specs/request.md#request", requirement = "Read the plan", met = true, how = "Tech reported the attached plan as evidence." }] } } },
]

# The builder's comment on the finished task, sent back to the builder whole.
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "A comment from the builder" }
repeat = true
steps = [
  { text = "{{input}}" },
]

# Tech reads the file by the id its own task item gave it, reports what it read, and passes the
# id on as evidence.
[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Read the plan" }
steps = [
  { call = { read_file = { file = "{{input:Attached}}" } }, save = "read" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "{{read}}", evidence = [{ kind = { artifact = { media_type = "text/plain" } }, file = "{{input:Attached}}", summary = "The plan I read" }] } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

async fn upload(client: &x100_client::Client, project: ProjectId, name: &str) -> FileId {
    client
        .request(UploadFile {
            project,
            name: name.into(),
            media_type: "text/plain".into(),
            data: Bytes(format!("{name}'s bytes").into_bytes()),
        })
        .await
        .expect("the file is uploaded")
        .file
        .id
}

fn to_builder(p: &ProjectState, words: &str) -> Option<String> {
    p.messages()
        .filter(|m| m.message.route == Route::LeadToBuilder)
        .map(|m| m.message.body.clone())
        .find(|b| b.contains(words))
}

async fn start_packs(
    client: &x100_client::Client,
    project: ProjectId,
    agent: AgentId,
) -> Vec<String> {
    x100_client::thread_view::read_agent_items(client, project, agent)
        .await
        .expect("the threads are read")
        .into_iter()
        .filter_map(|e| match e.body {
            Item::Input {
                kind: InputKind::StartPack | InputKind::InitialContext,
                text,
                ..
            } => Some(text),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_builders_attachments_reach_agents_with_their_ids_and_are_passed_on() {
    let env = Env::new();
    std::fs::write(env.scripts.join("fake.toml"), SCRIPT).unwrap();
    let daemon = DaemonProc::spawn(env.daemon_args(std::path::Path::new(env!(
        "CARGO_BIN_EXE_x100d-fake-harness"
    ))));
    let client = env.client().await;
    let project = create_project(&client, &env, "plans").await;
    review_every_part(&client, project).await;
    let plan = upload(&client, project, "plan.txt").await;
    client
        .send_chat(project, "SHIP", vec![plan], None)
        .await
        .unwrap();

    let echoed = until(
        &client,
        project,
        "the project lead echoes the builder's message",
        |p| to_builder(p, "A message from the builder"),
    )
    .await;
    assert!(
        echoed.contains(&format!("Attached: {plan} (plan.txt)")),
        "the project lead's message item names the file by its id: {echoed}"
    );

    let p = until(&client, project, "Tech reports on the plan", |p| {
        let t = p.tasks().find(|t| t.task.title == "Read the plan")?;
        matches!(t.state, TaskState::InReview(..) | TaskState::Done(..)).then(|| p.clone())
    })
    .await;
    let read = p.tasks().find(|t| t.task.title == "Read the plan").unwrap();
    assert_eq!(
        read.task.attachments,
        vec![plan],
        "the project lead attached the id"
    );
    let tech = read.state.assignment().unwrap().assignee;
    let worker_packs = start_packs(&client, project, tech).await;
    assert!(
        worker_packs
            .iter()
            .any(|text| text.contains("CURRENT TASK:"))
    );
    assert!(
        worker_packs
            .iter()
            .all(|text| !text.contains(&plan.to_string())
                && !text.contains("Read the plan attached."))
    );
    let shown: Vec<FileId> = read
        .thread
        .iter()
        .filter_map(|e| match &e.said {
            Said::Comment(c) => Some(c.evidence.clone()),
            _ => None,
        })
        .flatten()
        .filter_map(|id| p.evidence(id).and_then(|e| e.item.file))
        .collect();
    assert_eq!(
        shown,
        vec![plan],
        "Tech gave the id it was given as evidence"
    );
    let reported: Vec<String> = read
        .thread
        .iter()
        .filter_map(|e| match &e.said {
            Said::Report { report, .. } => Some(report.summary.clone()),
            _ => None,
        })
        .collect();
    assert!(
        reported
            .iter()
            .any(|r| r.contains(&format!("plan.txt ({plan}), text/plain"))
                && r.contains("plan.txt's bytes")),
        "Tech read the file's bytes with `read_file`: {reported:?}"
    );

    let project_lead = p.project().unwrap().lead;
    let packs = start_packs(&client, project, project_lead).await;
    assert!(
        !packs.iter().take(2).any(|s| s.contains(&plan.to_string())),
        "the file belongs to the delivery only: {packs:#?}"
    );

    let brief = until(&client, project, "the builder's task is done", |p| {
        p.tasks()
            .find(|t| t.task.title == "SHIP" && matches!(t.state, TaskState::Done(..)))
            .map(|t| t.task.id)
    })
    .await;
    let shot = upload(&client, project, "shot.png").await;
    client
        .request(PostComment {
            project,
            on: Target::Task(brief),
            body: "This is how it looks.".into(),
            in_reply_to: None,
            at: None,
            evidence: vec![EvidenceDraft {
                captured_on: None,
                kind: EvidenceKind::Screenshot { of: "/".into() },
                file: Some(shot),
                summary: "The page".into(),
            }],
        })
        .await
        .expect("the comment is posted");
    let echoed = until(
        &client,
        project,
        "the project lead echoes the builder's comment",
        |p| to_builder(p, "A comment from the builder"),
    )
    .await;
    assert!(
        echoed.contains(&format!("[file: shot.png ({shot})]")),
        "the project lead's comment item names the screenshot by its id: {echoed}"
    );

    client
        .request(PostComment {
            project,
            on: Target::Task(brief),
            body: "And on a phone.".into(),
            in_reply_to: None,
            at: None,
            evidence: vec![],
        })
        .await
        .expect("the comment is posted");
    let echoed = until(
        &client,
        project,
        "the project lead echoes the second comment",
        |p| to_builder(p, "And on a phone."),
    )
    .await;
    let earlier = echoed
        .split_once("Earlier in its thread:")
        .map(|(_, e)| e)
        .unwrap_or_else(|| panic!("the second comment's item shows its thread: {echoed}"));
    assert!(
        earlier.contains("This is how it looks.")
            && earlier.contains(&format!("[file: shot.png ({shot})]")),
        "the thread in the item names the first comment's screenshot by its id: {earlier}"
    );

    let packs = start_packs(&client, project, project_lead).await;
    assert!(
        packs.iter().any(|s| s.contains(&format!(
            "- The builder: SHIP [attached: plan.txt ({plan})]"
        ))),
        "a start pack's chat names the file by its id: {packs:#?}"
    );

    assert!(
        packs.iter().any(|s| s.contains("CURRENT TASK:")
            && s.contains(&format!("Read the plan.\nAttached: {plan} (plan.txt)"))),
        "the builder's task in a start pack names the file by its id: {packs:#?}"
    );
    drop(daemon);
}
