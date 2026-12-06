//! The builder's attachments reach agents with their file ids, so an agent can pass a file on
//! (tsk_01M8JSPG12S5G1Y1P6Z1SRF5FP). Before, the chief read "Attached: hover-row.patch" and had no
//! id to give `delegate`.
//!
//! The builder sends a brief with `plan.txt` attached. The chief's message item and its start
//! pack's chat name the file's id; the builder's task in its next start pack does too. The chief
//! delegates with that id as an attachment, and Tech, reading the id from its own task item,
//! reads the file's bytes with `read_file` and reports them, with the file as evidence. Last, the builder comments on the finished task with a
//! screenshot, and the chief, alerted, reads the screenshot's id in its item, and again in the
//! thread a second comment's item shows.
//!
//! Each model echoes what it was given (`{{input}}`) where the test reads it, so what is checked is
//! what the agent was given, not the test's own wording of it.

mod common;

use common::{DaemonProc, Env, create_project, until};
use x100_core::comment::{Said, Target};
use x100_core::evidence::{EvidenceDraft, EvidenceKind};
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, FileId, ProjectId};
use x100_core::message::Route;
use x100_core::task::TaskState;
use x100_core::transcript::Item;
use x100_proto::{Bytes, PostComment, ReadTranscript, UploadFile};

const SCRIPT: &str = r##"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

# The chief's copy of the builder's message, sent back to the builder whole.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "A message from the builder." }
steps = [
  { call = { write_spec = { spec = "brd", status = "draft", body = "Business requirements\n## Request\nPlans." } } },
  { call = { raise_task = { title = "SHIP", ask = "Read the plan.", attachments = ["{{input:Attached}}"], serves = { spec = "brd", section = "Request" } } }, save = "requested" },
  { call = { start_task = { task = "{{requested.task}}" } } },
  { call = { message = { to = "builder", body = "{{input}}", attachments = [] } } },
  { call = { form_team = { leads = [{ role = "Tech", charter = "Reads plans.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Read the plan", ask = "Read the plan attached.", attachments = ["{{input:Attached}}"] } }, effort = "low" } }, save = "it" },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Tech reads it.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "A report on Read the plan" }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  # The merge lands in the accept, so the report goes up in the same turn.
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Read.", coverage = [{ spec = "BRD: Request", requirement = "Read the plan", met = true, how = "Tech reported the attached plan as evidence." }] } } },
]

# The builder's comment on the finished task, sent back to the builder whole.
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "A comment from the builder" }
repeat = true
steps = [
  { call = { message = { to = "builder", body = "{{input}}", attachments = [] } } },
]

# Tech reads the file by the id its own task item gave it, reports what it read, and passes the
# id on as evidence.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Read the plan" }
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

/// The chief's messages to the builder that hold `words`.
fn to_builder(p: &ProjectState, words: &str) -> Option<String> {
    p.messages()
        .filter(|m| m.message.route == Route::CeoToBuilder)
        .map(|m| m.message.body.clone())
        .find(|b| b.contains(words))
}

async fn start_packs(
    client: &x100_client::Client,
    project: ProjectId,
    agent: AgentId,
) -> Vec<String> {
    client
        .request(ReadTranscript {
            project,
            agent,
            after: None,
            limit: 10_000,
        })
        .await
        .expect("the transcript is read")
        .entries
        .into_iter()
        .filter_map(|e| match e.entry.item {
            Item::StartPack { text } => Some(text),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_builders_attachments_reach_agents_with_their_ids_and_are_passed_on() {
    let env = Env::new();
    std::fs::write(env.scripts.join("fake.toml"), SCRIPT).unwrap();
    let daemon = DaemonProc::spawn(env.daemon_args(std::path::Path::new(env!(
        "CARGO_BIN_EXE_x100d-fake-harness"
    ))));
    let client = env.client().await;
    let project = create_project(&client, &env, "plans").await;
    let plan = upload(&client, project, "plan.txt").await;
    client
        .send_chat(project, "SHIP", vec![plan], None)
        .await
        .unwrap();

    // The chief's message item.
    let echoed = until(
        &client,
        project,
        "the chief echoes the builder's message",
        |p| to_builder(p, "A message from the builder"),
    )
    .await;
    assert!(
        echoed.contains(&format!("Attached: {plan} (plan.txt)")),
        "the chief's message item names the file by its id: {echoed}"
    );

    // The chief delegates with that id, and Tech, given it in its item, reports with the file.
    let p = until(&client, project, "Tech reports on the plan", |p| {
        let t = p.tasks().find(|t| t.task.title == "Read the plan")?;
        matches!(t.state, TaskState::InReview(..) | TaskState::Done(..)).then(|| p.clone())
    })
    .await;
    let read = p.tasks().find(|t| t.task.title == "Read the plan").unwrap();
    assert_eq!(
        read.task.attachments,
        vec![plan],
        "the chief attached the id"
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

    // The chief's start packs: the chat with the builder, and its current task.
    let chief = p.project().unwrap().ceo;
    let packs = start_packs(&client, project, chief).await;
    assert!(
        packs.iter().any(|s| s.contains(&format!(
            "- The builder: SHIP [attached: plan.txt ({plan})]"
        ))),
        "a start pack's chat names the file by its id: {packs:#?}"
    );

    // The builder's comment with a screenshot on the finished task alerts the chief.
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
        "the chief echoes the builder's comment",
        |p| to_builder(p, "A comment from the builder"),
    )
    .await;
    assert!(
        echoed.contains(&format!("[file: shot.png ({shot})]")),
        "the chief's comment item names the screenshot by its id: {echoed}"
    );

    // A second comment's item shows the first in its thread, with the screenshot's id too.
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
        "the chief echoes the second comment",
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

    // The chief raised the builder's task itself, with the file, so no start pack held it while it
    // worked. The driver the builder's comment starts is about that task.
    let packs = start_packs(&client, project, chief).await;
    assert!(
        packs.iter().any(|s| s.contains("CURRENT TASK:")
            && s.contains(&format!("Read the plan.\nAttached: {plan} (plan.txt)"))),
        "the builder's task in a start pack names the file by its id: {packs:#?}"
    );
    drop(daemon);
}
