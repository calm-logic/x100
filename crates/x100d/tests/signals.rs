//! R2 through the daemon as a child process, on the fake harness: a climb on a score that never
//! moves, where the Tech lead sends its worker's first report back, round 3's stall starts a
//! reflection by itself, and round 4 is reported failed. `scripts/save-stored-log.sh` keeps this
//! test's log as a fixture, so later builds replay a send-back, a failed report and a stall.

mod common;

use std::time::Duration;

use common::{Env, WAIT, create_project};
use x100_client::Client;
use x100_core::id::ProjectId;
use x100_core::money::Money;
use x100_core::objective::{Direction, Objective, RoundNo};
use x100_core::signal::{SignalKind, Trigger};

const SCRIPT: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

# Round 4's task comes with the stall's reflection: the chief reports both, the round failed.
[[turn]]
when = { input_contains = "A task for you: Round 4 of the objective" }
steps = [
  { call = { report = { task = "{{input:Reflection}}", outcome = "completed", summary = "The score is flat." } } },
  { call = { report = { task = "{{input:Current task}}", outcome = { failed = { reason = "The score does not move." } }, summary = "Stopping." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Reflection: " }
repeat = true
steps = [
  { call = { report = { task = "{{input:Reflection}}", outcome = "completed", summary = "Read the signals." } } },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Raise the score", ask = "Add a line.", attachments = [] } }, effort = "low" } }, save = "raise" },
  { call = { wait = { on = { report = "{{raise.task}}" }, task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "A task for you: Round 1 of the objective" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Raises the score.", effort = { min = "low", max = "high" }, budget = 20000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Raise the score", ask = "Add a line.", attachments = [] } }, effort = "low" } }, save = "raise" },
  { call = { wait = { on = { report = "{{raise.task}}" }, task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "A task for you: Round" }
repeat = true
steps = [
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Raise the score", ask = "Add a line.", attachments = [] } }, effort = "low" } }, save = "raise" },
  { call = { wait = { on = { report = "{{raise.task}}" }, task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Raise the score" }
repeat = true
steps = [
  { call = { delegate = { to = { new_worker = { role = "Writer", charter = "Adds a line." } }, task = { new = { title = "Add a line", ask = "Add a line to notes.txt.", attachments = [] } }, effort = "low" } }, save = "add" },
  { call = { wait = { on = { report = "{{add.task}}" }, task = "{{input:Current task}}", progress = { note = "With a worker.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Writer\n" }
repeat = true
steps = [
  { run = "echo line >> notes.txt" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Added a line." } } },
]

# The first report Tech sees goes back once; every later one is accepted.
[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Added a line." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = { send_back = { note = "Add it with a date." } } } } },
  { call = { wait = { on = { report = "{{input:Report on}}" }, task = "{{input:Current task}}", progress = { note = "Sent back once.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Added a line." }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Raised." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Raised." }
repeat = true
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Round done." } } },
]

# The builder's first message: the chief sets the project up and reports its first task.
[[turn]]
when = { input_contains = "A message from the builder." }
steps = [
  { call = { set_up_project = { name = "Climb", intent = "Raise a number.", brief = "Raise a number." } } },
  { call = { message = { to = "builder", body = "set up", attachments = [] } } },
]

[[turn]]
when = { input_contains = "A task for you: SETUP" }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Set up." } } },
]

[[turn]]
repeat = true
steps = [{ text = "nothing to do" }]
"#;

async fn set_up(client: &Client, env: &Env) -> ProjectId {
    let project = create_project(client, env, "climb").await;
    client
        .send_chat(project, "SETUP", vec![], None)
        .await
        .unwrap();
    client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            let reported = p
                .tasks()
                .all(|t| !matches!(t.state, x100_core::task::TaskState::InProgress(_)));
            (p.project()?.is_set_up() && reported && p.tasks().count() > 0).then_some(())
        })
        .await
        .expect("the chief sets the project up");
    project
}

fn dump(client: &Client, project: ProjectId) -> String {
    let p = client.project(project).unwrap();
    let failed: Vec<_> = p
        .actions()
        .map(|a| {
            let what = format!("{:?}", a.action.request);
            let what: String = what.chars().take(120).collect();
            (
                a.action.agent,
                what,
                format!("{:?}", a.state),
                a.error.clone(),
            )
        })
        .collect();
    let tasks: Vec<_> = p
        .tasks()
        .map(|t| (t.task.title.clone(), t.state.name()))
        .collect();
    let agents: Vec<_> = p
        .agents()
        .map(|a| (a.role.clone(), format!("{:?}", a.state)))
        .collect();
    let rounds: Vec<_> = p.rounds().map(|r| format!("{:?}", r.state)).collect();
    let drivers: Vec<_> = p
        .agents()
        .flat_map(|a| a.drivers.iter().filter_map(|d| p.driver(*d)))
        .map(|d| format!("{} {:?} {:?}", d.driver.agent, d.driver.why, d.state))
        .collect();
    format!("{failed:#?}\n{tasks:?}\n{agents:?}\n{rounds:?}\n{drivers:#?}")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_flat_climb_with_a_work_sent_back_reflects_on_its_stall_by_itself() {
    let env = Env::new();
    std::fs::write(env.scripts.join("fake.toml"), SCRIPT).unwrap();
    let _daemon = env.spawn();
    let client = env.client().await;
    let project = set_up(&client, &env).await;
    client
        .set_objective(
            project,
            Some(Objective {
                command: "echo 5".into(),
                dir: "".into(),
                direction: Direction::Higher,
                eval_limit: Duration::from_secs(60),
                round_budget: Money::from_dollars(5),
                round_time: None,
                network: false,
            }),
        )
        .await
        .unwrap();
    client
        .wait_for(Duration::from_secs(120), |s| {
            let p = s.projects.get(&project)?;
            let stopped = p.round(RoundNo(4)).is_some()
                && p.open_reflection().is_none()
                && p.tasks().any(|t| {
                    t.task.title.starts_with("Round 4")
                        && matches!(t.state, x100_core::task::TaskState::InReview(..))
                });
            stopped.then_some(())
        })
        .await
        .unwrap_or_else(|_| panic!("the climb stops at round 4: {}", dump(&client, project)));
    let p = client.project(project).unwrap();
    let kinds: Vec<SignalKind> = p.signals().iter().map(|g| g.kind).collect();
    for kind in [
        SignalKind::SentBack,
        SignalKind::ScoreStalled,
        SignalKind::Failed,
    ] {
        assert!(kinds.contains(&kind), "no {kind:?} in {kinds:?}");
    }
    let triggers: Vec<Trigger> = p
        .reflections()
        .iter()
        .map(|r| r.reflection.trigger)
        .collect();
    assert!(
        triggers.contains(&Trigger::Stalled { round: RoundNo(3) }),
        "{triggers:?}"
    );
}
