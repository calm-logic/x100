use std::time::Duration;

use x100_client::Client;
use x100_core::after_merge::AfterMerge;
use x100_core::fold::{Act, Stuck, Waiting, WaitingKind};
use x100_core::id::ProjectId;
use x100_core::project::SettingChange;
use x100_core::review::CheckCommand;
use x100_proto::{CreateProject, ProjectSource, RunAfterMerge};

pub const SCRIPT: &str = r#"
[harness]
name = "fake-cards"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", input_contains = "Part H is in." }
steps = [{ call = { cannot_see = { task = "{{input:Report on}}", what = "The page at / answers 502: no dev server runs in my checkout." } } }]

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", input_contains = "asks you to look again" }
repeat = true
steps = [{ call = { review = { task = "{{input:Task}}", verdict = "accept" } } }]

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", input_contains = "Report on: " }
repeat = true
steps = [{ call = { review = { task = "{{input:Report on}}", verdict = "accept" } } }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "\nBegin the work." }
steps = [
  { call = { task = { raise = { title = "The builder's work", ask = "Do the work.", attachments = [], specs = ["specs/request.md#request"] } } }, save = "requested" },
  { text = "On it." },
  { call = { wait = { task = "{{requested.task}}", progress = { note = "Ready.", done = 5 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "\nHide the part." }
steps = [
  { call = { delegate = { name = "Coder", task = { new = { title = "Hidden part", ask = "Build H.", attachments = [] } }, effort = "low" } } },
  { text = "On it." },
  { call = { wait = { task = "{{input:Task for the builder}}", progress = { note = "With Coder.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "\nCheck the part." }
steps = [
  { call = { delegate = { name = "Coder", task = { new = { title = "Checked part", ask = "Build C.", attachments = [] } }, effort = "low" } } },
  { text = "On it." },
  { call = { wait = { task = "{{input:Task for the builder}}", progress = { note = "With Coder.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "\nGive up." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = { failed = { reason = "It cannot be done here." } }, summary = "No way to do it." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "\nAnswer me." }
repeat = true
steps = [{ text = "Here is my answer." }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Current task: " }
repeat = true
steps = [{ call = { wait = { task = "{{input:Current task}}", progress = { note = "With the team.", done = 50 } } } }]

[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Hidden part" }
steps = [
  { write = "h.txt", content = "H\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Part H is in.", no_evidence = "The fake harness has no browser." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Checked part" }
steps = [
  { write = "c.txt", content = "C\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Part C is in.", no_evidence = "The fake harness has no browser." } } },
]

[[turn]]
repeat = true
steps = [{ thinking = "Thinking it over." }, { call = { task = { search = { status = ["open"] } } } }]
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Check,
    CannotSee,
    GaveUp,
    AfterMerge,
    Unanswered,
}

pub struct Case {
    pub label: &'static str,
    pub acts: &'static [Act],
    pub keys: &'static [&'static str],
    pub press: Option<(Act, char)>,
    pub settled: &'static str,
}

impl Kind {
    pub fn case(self) -> Case {
        match self {
            Kind::Check => Case {
                label: "Check could not run",
                acts: &[Act::Review, Act::CheckAgain, Act::SendBack],
                keys: &["[Enter] Review", "[Alt+g] Check again", "[Alt+b] Send back"],
                press: Some((Act::CheckAgain, 'g')),
                settled: "Checked again by x100 · ",
            },
            Kind::CannotSee => Case {
                label: "Stuck",
                acts: &[Act::LookAgain, Act::Approve, Act::Cancel, Act::LookAtAgent],
                keys: &[
                    "[Alt+l] Look again",
                    "[Alt+a] Approve",
                    "[Alt+x] Cancel",
                    "[Enter] Look at the agent",
                ],
                press: Some((Act::LookAgain, 'l')),
                settled: "Looked at again by you · ",
            },
            Kind::GaveUp => Case {
                label: "Stuck",
                acts: &[Act::Approve, Act::Cancel, Act::LookAtAgent],
                keys: &[
                    "[Alt+a] Approve",
                    "[Alt+x] Cancel",
                    "[Enter] Look at the agent",
                ],
                press: Some((Act::Approve, 'a')),
                settled: "Approved by you · ",
            },
            Kind::AfterMerge => Case {
                label: "After-merge command",
                acts: &[Act::RunAfterMerge],
                keys: &["[Alt+m] Run it again"],
                press: Some((Act::RunAfterMerge, 'm')),
                settled: "Run again by x100 · ",
            },
            Kind::Unanswered => Case {
                label: "Stuck",
                acts: &[Act::Answer, Act::LookAtAgent],
                keys: &["[Enter] Answer"],
                press: None,
                settled: "Cleared by you · ",
            },
        }
    }

    pub fn is(self, w: &Waiting) -> bool {
        match (self, &w.kind) {
            (Kind::Check, WaitingKind::Check { .. }) => true,
            (Kind::AfterMerge, WaitingKind::AfterMerge { .. }) => true,
            (Kind::CannotSee, WaitingKind::Stuck { why, .. }) => {
                matches!(why, Stuck::CannotSee { .. })
            }
            (Kind::GaveUp, WaitingKind::Stuck { why, .. }) => matches!(why, Stuck::GaveUp { .. }),
            (Kind::Unanswered, WaitingKind::Stuck { why, .. }) => {
                matches!(why, Stuck::Unanswered { .. })
            }
            _ => false,
        }
    }
}

async fn project(client: &Client) -> ProjectId {
    let project = client
        .request(CreateProject {
            source: ProjectSource::New {
                name: "Project".into(),
            },
            settings: None,
        })
        .await
        .expect("the project is created")
        .project;
    client
        .wait_for(super::WAIT, |s| {
            s.projects.get(&project)?.project().map(|_| ())
        })
        .await
        .expect("the client holds it");
    project
}

async fn say(client: &Client, project: ProjectId, body: &str) {
    client
        .send_chat(project, body, vec![], None)
        .await
        .expect("the message is sent");
}

async fn begin(client: &Client, project: ProjectId) {
    super::seed_request(client, project).await;
    say(client, project, "Begin the work.").await;
    client
        .wait_for(super::WAIT, |s| {
            let p = s.projects.get(&project)?;
            let lead = p.agent(p.project()?.lead)?;
            (!lead.waits.is_empty()).then_some(())
        })
        .await
        .expect("the project lead raises the builder's task and waits on it");
}

async fn begun(client: &Client, project: ProjectId, next: &str) {
    begin(client, project).await;
    say(client, project, next).await;
}

fn on_host(command: &str) -> AfterMerge {
    AfterMerge {
        on_host: true,
        ..AfterMerge::new(command.to_owned())
    }
}

pub async fn failing_after_merge(client: &Client, project: ProjectId) {
    client
        .change_setting(
            project,
            SettingChange::AfterMerge(Some(on_host("echo broken; exit 3"))),
        )
        .await
        .expect("the builder sets the command");
    client
        .request(RunAfterMerge { project })
        .await
        .expect("it runs");
}

pub async fn open(client: &Client, kind: Kind) -> ProjectId {
    let project = project(client).await;
    match kind {
        Kind::Check => {
            client
                .change_setting(project, SettingChange::MergeReview(Some(false)))
                .await
                .unwrap();
            let check = CheckCommand {
                command: "no-such-program-x100 --all".into(),
                dir: "".into(),
                limit: Duration::from_secs(60),
                network: false,
            };
            client
                .change_setting(project, SettingChange::Check(Some(check)))
                .await
                .unwrap();
            begun(client, project, "Check the part.").await;
        }
        Kind::CannotSee => {
            super::review_every_part(client, project).await;
            begun(client, project, "Hide the part.").await;
        }
        Kind::GaveUp => begun(client, project, "Give up.").await,
        Kind::AfterMerge => {
            begin(client, project).await;
            failing_after_merge(client, project).await;
        }
        Kind::Unanswered => say(client, project, "Add a search box, please.").await,
    }
    client
        .wait_for(super::WAIT * 4, |s| {
            let p = s.projects.get(&project)?;
            x100_client::waiting::open(p, &s.daemon)
                .iter()
                .any(|w| kind.is(w))
                .then_some(())
        })
        .await
        .unwrap_or_else(|_| panic!("no open {kind:?} need\n{}", super::dump(client, project)));
    project
}

pub async fn before_press(client: &Client, project: ProjectId, kind: Kind) {
    if kind == Kind::AfterMerge {
        client
            .change_setting(project, SettingChange::AfterMerge(Some(on_host("true"))))
            .await
            .expect("a command that passes");
    }
}

pub async fn settle_by_message(client: &Client, project: ProjectId) {
    say(client, project, "Answer me.").await;
}
