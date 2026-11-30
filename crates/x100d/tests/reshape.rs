//! R3 through the daemon as a child process, on the fake harness: a climb on a score that never
//! moves stalls at round 3, and the stall's reflection proposes a Research lead. With the
//! project's setting on, the chief's change is applied at once and round 4's work goes to the new
//! lead; with it off, the same change waits for Approve, after which round 4's work goes to it
//! too, and the whole team, workers included, is the same. Each is killed and restarted after the
//! change, which is then in the log once.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use common::{Env, WAIT, create_project};
use x100_client::Client;
use x100_core::action::{ActionState, Decision};
use x100_core::agent::Position;
use x100_core::driver::DriverState;
use x100_core::event::ProjectEvent;
use x100_core::fold::{ChangedBy, ProjectState};
use x100_core::id::ProjectId;
use x100_core::money::Money;
use x100_core::objective::{Direction, Objective, RoundNo};
use x100_core::project::SettingChange;
use x100_core::signal::{SignalKind, Trigger};
use x100_core::task::TaskState;
use x100_core::tool::{Proposal, ToolCall};
use x100_core::wait::WaitOn;

/// The climb with the setting on; the round 4 turn is the one that differs with it off.
const ON: &str = include_str!("scripts/reshape.toml");

const ROUND_FOUR_OFF: &str = r#"
[[turn]]
when = { input_contains = "A task for you: Round 4 of the objective" }
steps = [
  { call = { propose_change = { team = { changes = [{ add_lead = { role = "Research", charter = "Finds out why the score is flat.", effort = { min = "low", max = "high" }, budget = 5000000 } }], telemetry = "The best score has been 5 for three rounds.", team_toml = "", signals = ["{{input:Stall signal}}"] } } }, save = "proposed" },
  { call = { report = { task = "{{input:Reflection}}", outcome = "completed", summary = "Asked for a Research lead." } } },
  { call = { wait = { on = { decision = "{{proposed.held}}" }, task = "{{input:Current task}}", progress = { note = "Waiting for the builder.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "Lead Research: ", input_contains = "Approved by the builder" }
steps = [
  { call = { delegate = { to = { child = "{{pack:Lead Research}}" }, task = { new = { title = "Find out why", ask = "Add a line.", attachments = [] } }, effort = "low" } }, save = "find" },
  { call = { wait = { on = { report = "{{find.task}}" }, task = "{{input:Current task}}", progress = { note = "With Research.", done = 10 } } } },
]
"#;

/// The climb with its round 4 turn swapped for one that proposes the lead and waits for the
/// builder, and a turn that gives the approved lead the same work.
fn off() -> String {
    let (head, rest) = ON
        .split_once("# Round 4, with the stall's reflection.\n")
        .unwrap();
    let (_, others) = rest.split_once("# Every other turn.\n").unwrap();
    format!("{head}{ROUND_FOUR_OFF}{others}")
}

/// Kills the daemon, waits until the drivers and sandboxes it started are gone, since one still
/// holding the data directory keeps a new daemon from starting, and starts it again.
async fn restart(env: &Env, daemon: &mut common::DaemonProc, client: Client) -> common::DaemonProc {
    let pids: Vec<u32> = env
        .recorded_pids()
        .into_iter()
        .chain(env.recorded_sandboxes())
        .map(|(_, p)| p)
        .collect();
    daemon.kill9();
    drop(client);
    common::gone(&pids).await;
    env.spawn()
}

async fn climb(client: &Client, env: &Env, reshape: bool) -> ProjectId {
    let project = create_project(client, env, "climb").await;
    if reshape {
        client
            .change_setting(project, SettingChange::ReshapeTeam(true))
            .await
            .unwrap();
    }
    client
        .send_chat(project, "SETUP", vec![], None)
        .await
        .unwrap();
    client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            let reported = p
                .tasks()
                .all(|t| !matches!(t.state, TaskState::InProgress(_)));
            (p.project()?.is_set_up() && reported && p.tasks().count() > 0).then_some(())
        })
        .await
        .expect("the chief sets the project up");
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
    project
}

fn dump(p: &ProjectState) -> String {
    let actions: Vec<_> = p
        .actions()
        .map(|a| {
            let what: String = format!("{:?}", a.action.request)
                .chars()
                .take(160)
                .collect();
            (what, format!("{:?}", a.state), a.error.clone())
        })
        .collect();
    let tasks: Vec<_> = p
        .tasks()
        .map(|t| (t.task.title.clone(), t.state.name()))
        .collect();
    let rounds: Vec<_> = p.rounds().map(|r| format!("{:?}", r.state)).collect();
    format!(
        "{actions:#?}\n{tasks:?}\n{rounds:?}\n{:#?}",
        p.team_history()
    )
}

/// The leads as the builder sees them: role, charter, range and budget, ids aside.
fn leads(p: &ProjectState) -> BTreeSet<String> {
    let team = &p.project().unwrap().team;
    p.agents()
        .filter(|a| !team.is_retired(a.id))
        .filter_map(|a| match team.position(a.id)? {
            Position::Lead { effort, budget } => Some(format!(
                "{} | {} | {effort:?} | {}",
                a.role,
                a.charter,
                budget.micros()
            )),
            _ => None,
        })
        .collect()
}

/// The whole live team as the builder sees it: every agent not retired, under its parent, with
/// its role, charter, effort range and budget, ids aside. Agents alike are counted.
fn whole_team(p: &ProjectState) -> BTreeMap<String, usize> {
    let team = &p.project().unwrap().team;
    let role = |a| p.agent(a).map_or("?".to_owned(), |r| r.role.clone());
    let mut out = BTreeMap::new();
    for a in p.agents().filter(|a| !team.is_retired(a.id)) {
        let place = match team.position(a.id).unwrap() {
            Position::Ceo { effort } => format!("chief {effort:?}"),
            Position::Lead { effort, budget } => format!("lead {effort:?} {}", budget.micros()),
            Position::Worker { effort, .. } => format!("worker {effort:?}"),
        };
        let under = team.parent(a.id).map_or("-".to_owned(), role);
        *out.entry(format!("{under} > {} | {} | {place}", a.role, a.charter))
            .or_default() += 1;
    }
    out
}

/// The whole team when Research has done round 4's work, read from the log: the same moment with
/// the setting on and off, before round 5 hands out any more.
async fn team_when_found(client: &Client, project: ProjectId) -> BTreeMap<String, usize> {
    let page = x100_proto::Page::OldestFirst {
        after: None,
        limit: 100_000,
    };
    let mut s = ProjectState::default();
    for e in client.read_events(project, page).await.unwrap() {
        s.apply(&e).unwrap();
        let found = s
            .tasks()
            .any(|t| t.task.title == "Find out why" && matches!(t.state, TaskState::Done(..)));
        if found {
            return whole_team(&s);
        }
    }
    panic!("Research never did round 4's work")
}

/// The team both settings give once Research has done round 4's work: the chief, Tech with a
/// Writer for each of rounds 1 to 3, and Research with the Writer it started for round 4.
fn expected_team() -> BTreeMap<String, usize> {
    [
        (
            "- > Chief | Own this project, from what the builder asks for to a result the \
             builder accepts. | chief EffortRange { min: Medium, max: High }",
            1,
        ),
        ("Chief > Research | Finds out why the score is flat. | lead EffortRange { min: Low, max: High } 5000000", 1),
        ("Chief > Tech | Raises the score. | lead EffortRange { min: Low, max: High } 20000000", 1),
        ("Research > Writer | Adds a line. | worker Some(EffortRange { min: Low, max: High })", 1),
        ("Tech > Writer | Adds a line. | worker Some(EffortRange { min: Low, max: High })", 3),
    ]
    .map(|(line, n)| (line.to_owned(), n))
    .into()
}

/// The proposals of a team change, and how each stands.
fn team_proposals(p: &ProjectState) -> Vec<ActionState> {
    p.actions()
        .filter(|a| {
            matches!(
                &a.action.request,
                x100_core::action::Request::Tool {
                    call: ToolCall::ProposeChange(Proposal::Team { .. }),
                    ..
                }
            )
        })
        .map(|a| a.state)
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn with_the_setting_on_the_stalls_reflection_adds_a_lead_that_round_four_works_with() {
    let env = Env::new();
    std::fs::write(env.scripts.join("fake.toml"), ON).unwrap();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = climb(&client, &env, true).await;
    client
        .wait_for(Duration::from_secs(180), |s| {
            let p = s.projects.get(&project)?;
            let research = p.agents().find(|a| a.role == "Research")?.id;
            let worked = p.tasks().any(|t| {
                t.task.title == "Find out why"
                    && matches!(&t.state, TaskState::Done(..))
                    && t.state.assignment().is_some_and(|a| a.assignee == research)
            });
            worked.then_some(())
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "round 4 works with the new lead: {}",
                dump(&client.project(project).unwrap())
            )
        });
    let p = client.project(project).unwrap();
    assert_eq!(
        team_proposals(&p),
        [ActionState::CarriedOut],
        "nothing held"
    );
    assert_eq!(p.held_actions().count(), 0);
    assert!(
        p.waiting().is_empty(),
        "the change the chief applied needs nothing of the builder: {:?}",
        p.waiting()
    );
    let change = p.team_history().last().unwrap().clone();
    assert_eq!(change.by, ChangedBy::Chief);
    assert_eq!(
        change.round,
        Some(RoundNo(4)),
        "made in the round after the stall"
    );
    let stall = p
        .signals()
        .iter()
        .find(|g| g.kind == SignalKind::ScoreStalled && g.round == Some(RoundNo(3)))
        .expect("round 3 stalled");
    assert_eq!(change.change.signals, [stall.seq], "it cites the stall");
    let reflection = p
        .reflections()
        .iter()
        .find(|r| r.reflection.trigger == Trigger::Stalled { round: RoundNo(3) })
        .expect("the stall's reflection");
    assert!(reflection.proposals.len() == 1);
    // Round 4's work went to the new lead, under round 4's task.
    let round_four = p
        .tasks()
        .find(|t| t.task.title.starts_with("Round 4"))
        .unwrap()
        .task
        .id;
    let find = p.tasks().find(|t| t.task.title == "Find out why").unwrap();
    assert_eq!(find.task.parent, Some(round_four));
    assert_eq!(
        team_when_found(&client, project).await,
        expected_team(),
        "the whole team"
    );
    let formed = p
        .team_history()
        .iter()
        .find(|c| c.by == ChangedBy::Formed)
        .unwrap()
        .seq;
    let refused = client
        .revert_team_change(project, formed)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("the first team is not reverted"),
        "{refused}"
    );

    // Killed and started again, the change is in the log once.
    let _daemon = restart(&env, &mut daemon, client).await;
    let client = env.client().await;
    let p = client.project(project).unwrap();
    let changes = p
        .team_history()
        .iter()
        .filter(|c| c.by == ChangedBy::Chief)
        .count();
    assert_eq!(changes, 1);
    assert_eq!(team_when_found(&client, project).await, expected_team());

    // Once Research is idle, the builder reverts the change and the team is as it was.
    let seq = change.seq;
    client
        .wait_for(WAIT, |s| {
            s.projects.get(&project)?.revert(seq).ok().map(drop)
        })
        .await
        .expect("the change can be reverted once Research is idle");
    client.revert_team_change(project, seq).await.unwrap();
    let p = client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            p.team_change(seq)?.reverted_by.map(|_| p.clone())
        })
        .await
        .expect("the revert is in the log");
    let tech = BTreeSet::from([
        "Tech | Raises the score. | EffortRange { min: Low, max: High } | 20000000".to_owned(),
    ]);
    assert_eq!(leads(&p), tech, "only Tech is left");
    let first = p.team_change(seq).unwrap().reverted_by.unwrap();
    let again = client.revert_team_change(project, seq).await.unwrap_err();
    assert!(
        again
            .to_string()
            .contains(&format!("reverted already, at event {}, which is", first.0)),
        "{again}"
    );

    // The revert reverted, and that reverted too: the first revert is undone, so the refusal and
    // the history name the last of the chain as the one to revert.
    let mut last = first;
    for _ in 0..2 {
        let target = last;
        client
            .wait_for(WAIT, |s| {
                s.projects.get(&project)?.revert(target).ok().map(drop)
            })
            .await
            .expect("the revert can be reverted");
        client.revert_team_change(project, target).await.unwrap();
        let p = client
            .wait_for(WAIT, |s| {
                let p = s.projects.get(&project)?;
                p.team_change(target)?.reverted_by.map(|_| p.clone())
            })
            .await
            .expect("its revert is in the log");
        last = p.team_change(target).unwrap().reverted_by.unwrap();
    }
    let p = client.project(project).unwrap();
    assert_eq!(leads(&p), tech, "the chain leaves Research gone again");
    let refused = client
        .revert_team_change(project, seq)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains(&format!("at event {}", first.0))
            && refused.contains(&format!("event {} is the last of the chain", last.0)),
        "{refused}"
    );
    let line = x100_client::history::lines(&p)
        .into_iter()
        .find(|l| l.seq == seq)
        .unwrap();
    let said = line.revert.unwrap_err();
    assert!(
        said.contains(&format!("Revert #{}, the last", last.0)),
        "{said}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn with_the_setting_off_the_same_change_waits_for_approve_and_gives_the_same_team() {
    let env = Env::new();
    std::fs::write(env.scripts.join("fake.toml"), off()).unwrap();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = climb(&client, &env, false).await;
    // The kill lands once the chief's turn has ended, on its wait for the decision: killed in the
    // turn, a new driver would play the turn again and propose a second time.
    let held = client
        .wait_for(Duration::from_secs(180), |s| {
            let p = s.projects.get(&project)?;
            let ceo = p.project()?.ceo;
            let driver = p.driver(p.acting_driver(ceo)?)?;
            if driver.state != DriverState::Warm {
                return None;
            }
            p.agent(ceo)?.waits.values().find_map(|w| match w.on {
                WaitOn::Decision(a) if p.held_actions().any(|h| h.action.id == a) => Some(a),
                _ => None,
            })
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "the change is held: {}",
                dump(&client.project(project).unwrap())
            )
        });
    let p = client.project(project).unwrap();
    assert_eq!(team_proposals(&p), [ActionState::Held], "proposed once");
    assert!(p.agents().all(|a| a.role != "Research"), "not yet");
    assert!(
        p.team_history().iter().all(|c| c.by == ChangedBy::Formed),
        "{:?}",
        p.team_history()
    );

    // Killed while it is held, the daemon starts again with it still held, and Approve applies
    // it once.
    let _daemon = restart(&env, &mut daemon, client).await;
    let client = env.client().await;
    let p = client.project(project).unwrap();
    assert_eq!(team_proposals(&p), [ActionState::Held], "still held, once");
    client
        .decide_action(project, held, Decision::Approved)
        .await
        .unwrap();
    let p = client
        .wait_for(Duration::from_secs(120), |s| {
            let p = s.projects.get(&project)?;
            let found = p
                .tasks()
                .any(|t| t.task.title == "Find out why" && matches!(t.state, TaskState::Done(..)));
            found.then(|| p.clone())
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "Approve adds the lead, which does round 4's work: {}",
                dump(&client.project(project).unwrap())
            )
        });
    assert_eq!(
        team_when_found(&client, project).await,
        expected_team(),
        "the team the setting gives"
    );
    let approved: Vec<_> = p
        .team_history()
        .iter()
        .filter(|c| c.by == ChangedBy::Approved)
        .collect();
    assert_eq!(approved.len(), 1);
    assert_eq!(approved[0].change.action, Some(held));
    let page = x100_proto::Page::OldestFirst {
        after: None,
        limit: 10_000,
    };
    let logged = client.read_events(project, page).await.unwrap();
    let applied = logged
        .iter()
        .filter(|e| matches!(&e.event, ProjectEvent::TeamChanged(c) if c.action == Some(held)))
        .count();
    assert_eq!(applied, 1);
}

/// The stall's reflection held open, and the chief citing the events the builder names.
const CITES: &str = r#"
[[turn]]
when = { input_contains = "A task for you: Round 4 of the objective" }
steps = [
  { call = { schedule = { when = { once = { at = 4102444800000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Reflection}}", progress = { note = "Reading the signals.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "Cite these." }
steps = [
  { call = { propose_change = { team = { changes = [{ add_lead = { role = "Research", charter = "Finds out why the score is flat.", effort = { min = "low", max = "high" }, budget = 5000000 } }], telemetry = "The best score has been 5 for three rounds.", team_toml = "", signals = ["{{input:Given}}", "{{input:Old}}"] } } } },
  { call = { message = { to = "builder", body = "Proposed.", attachments = [] } } },
]

[[turn]]
when = { input_contains = "Cite the given." }
steps = [
  { call = { propose_change = { team = { changes = [{ add_lead = { role = "Research", charter = "Finds out why the score is flat.", effort = { min = "low", max = "high" }, budget = 5000000 } }], telemetry = "The best score has been 5 for three rounds.", team_toml = "", signals = ["{{input:Given}}"] } } } },
  { call = { message = { to = "builder", body = "Proposed.", attachments = [] } } },
]
"#;

/// Through the daemon: with the setting on and the stall's reflection open, a proposal that cites
/// the stall and a signal an earlier reflection was given is held for the builder, naming that
/// event, and the team is unchanged; the same proposal citing the stall alone is applied. An
/// event that made no signal at all is refused before the gate, by the tool itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_cited_event_its_reflection_was_not_given_holds_the_chiefs_change() {
    let (head, rest) = ON
        .split_once("# Round 4, with the stall's reflection.\n")
        .unwrap();
    let (_, others) = rest.split_once("# Every other turn.\n").unwrap();
    let env = Env::new();
    std::fs::write(
        env.scripts.join("fake.toml"),
        format!("{head}{CITES}{others}"),
    )
    .unwrap();
    let _daemon = env.spawn();
    let client = env.client().await;
    let project = climb(&client, &env, true).await;
    let p = client
        .wait_for(Duration::from_secs(120), |s| {
            let p = s.projects.get(&project)?;
            let open = p.open_reflection()?;
            let ceo = p.project()?.ceo;
            let waiting = !p.agent(ceo)?.waits.is_empty();
            (open.reflection.trigger == Trigger::Stalled { round: RoundNo(3) } && waiting)
                .then(|| p.clone())
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "the stall's reflection is open: {}",
                dump(&client.project(project).unwrap())
            )
        });
    let signal = |kind: SignalKind, round: u32| {
        p.signals()
            .iter()
            .find(|g| g.kind == kind && g.round == Some(RoundNo(round)))
            .unwrap()
            .seq
    };
    let (given, old) = (
        signal(SignalKind::ScoreStalled, 3),
        signal(SignalKind::ScoreRose, 1),
    );
    let open = p.open_reflection().unwrap();
    assert!(
        Some(old) <= open.after,
        "an earlier reflection was given it"
    );

    client
        .send_chat(
            project,
            &format!("Cite these.\nGiven: #{}\nOld: #{}", given.0, old.0),
            vec![],
            None,
        )
        .await
        .unwrap();
    let p = client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            (team_proposals(p) == [ActionState::Held]).then(|| p.clone())
        })
        .await
        .unwrap_or_else(|_| panic!("held: {}", dump(&client.project(project).unwrap())));
    let held = p.held_actions().next().unwrap();
    let why = &held.classification.as_ref().unwrap().why;
    assert!(
        why.contains(&format!(
            "event {} is not one of the signals its reflection was given",
            old.0
        )),
        "{why}"
    );
    assert!(p.agents().all(|a| a.role != "Research"));
    assert!(p.team_history().iter().all(|c| c.by == ChangedBy::Formed));

    client
        .send_chat(
            project,
            &format!("Cite the given.\nGiven: #{}", given.0),
            vec![],
            None,
        )
        .await
        .unwrap();
    let p = client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            p.team_history()
                .iter()
                .any(|c| c.by == ChangedBy::Chief)
                .then(|| p.clone())
        })
        .await
        .unwrap_or_else(|_| panic!("applied: {}", dump(&client.project(project).unwrap())));
    let change = p.team_history().last().unwrap();
    assert_eq!(change.change.signals, [given]);
    assert!(p.agents().any(|a| a.role == "Research"));
}

/// Round 4's turn cut off by a restart just after its proposal, then played again in full by the
/// chief's next driver, whose start pack names the driver before it. `{after}` is what the second
/// playing does once it has proposed.
fn played_again(after: &str) -> String {
    let (head, rest) = ON
        .split_once("# Round 4, with the stall's reflection.\n")
        .unwrap();
    let (_, others) = rest.split_once("# Every other turn.\n").unwrap();
    let propose = r#"{ call = { propose_change = { team = { changes = [{ add_lead = { role = "Research", charter = "Finds out why the score is flat.", effort = { min = "low", max = "high" }, budget = 5000000 } }], telemetry = "The best score has been 5 for three rounds.", team_toml = "", signals = ["{{input:Stall signal}}"] } } }, save = "proposed" }"#;
    format!(
        r#"{head}
[[turn]]
when = {{ start_pack_contains = "previous driver", input_contains = "A task for you: Round 4 of the objective" }}
steps = [
  {propose},
  {{ call = {{ report = {{ task = "{{{{input:Reflection}}}}", outcome = "completed", summary = "Asked for a Research lead." }} }} }},
  {after},
]

[[turn]]
when = {{ input_contains = "A task for you: Round 4 of the objective" }}
steps = [{propose}, {{ stall = true }}]

[[turn]]
when = {{ input_contains = "by the builder" }}
repeat = true
steps = [{{ text = "Noted." }}]

{others}"#
    )
}

/// Climbs to round 4, kills the daemon once the first proposal is in the log, and starts it
/// again, so the chief's next driver plays the turn again.
async fn proposed_twice(env: &Env, reshape: bool) -> (common::DaemonProc, Client, ProjectId) {
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = climb(&client, env, reshape).await;
    client
        .wait_for(Duration::from_secs(180), |s| {
            (!team_proposals(s.projects.get(&project)?).is_empty()).then_some(())
        })
        .await
        .unwrap_or_else(|_| panic!("proposed: {}", dump(&client.project(project).unwrap())));
    let daemon = restart(env, &mut daemon, client).await;
    (daemon, env.client().await, project)
}

/// A restart in the middle of the chief's turn plays the turn again, and with the setting off
/// the same change is held twice. The builder approves both: the first adds Research, and the
/// second, planned again on approval, is refused with why, so the team has one Research lead and
/// the change is applied once.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_held_twice_by_a_restart_adds_its_lead_once_when_both_are_approved() {
    let env = Env::new();
    let wait = r#"{ call = { wait = { on = { decision = "{{proposed.held}}" }, task = "{{input:Current task}}", progress = { note = "Waiting for the builder.", done = 10 } } } }"#;
    std::fs::write(env.scripts.join("fake.toml"), played_again(wait)).unwrap();
    let (_daemon, client, project) = proposed_twice(&env, false).await;
    let p = client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            (team_proposals(p) == [ActionState::Held, ActionState::Held]).then(|| p.clone())
        })
        .await
        .unwrap_or_else(|_| panic!("held twice: {}", dump(&client.project(project).unwrap())));
    let held: Vec<_> = p.held_actions().map(|a| a.action.id).collect();
    assert_eq!(held.len(), 2);
    for id in &held {
        client
            .decide_action(project, *id, Decision::Approved)
            .await
            .unwrap();
    }
    let p = client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            let decided = team_proposals(p)
                .iter()
                .all(|a| matches!(a, ActionState::CarriedOut | ActionState::Failed));
            decided.then(|| p.clone())
        })
        .await
        .unwrap_or_else(|_| panic!("decided: {}", dump(&client.project(project).unwrap())));
    let research = p
        .agents()
        .filter(|a| a.role == "Research" && !p.project().unwrap().team.is_retired(a.id))
        .count();
    assert_eq!(research, 1, "one Research lead");
    let approved: Vec<_> = p
        .team_history()
        .iter()
        .filter(|c| c.by == ChangedBy::Approved)
        .collect();
    assert_eq!(approved.len(), 1);
    assert_eq!(approved[0].change.action, Some(held[0]));
    let second = p.action(held[1]).unwrap();
    assert_eq!(second.state, ActionState::Failed);
    let why = second.error.as_deref().unwrap_or_default();
    assert!(
        why.contains("the team has a lead Research already"),
        "{why}"
    );
}

/// With the setting on, the first playing's change is applied at once; the second playing's is
/// refused by the plan before the gate is asked, so nothing is held and the change is applied once.
#[tokio::test(flavor = "multi_thread")]
async fn with_the_setting_on_a_change_played_again_after_a_restart_is_applied_once() {
    let env = Env::new();
    let park = r#"{ call = { schedule = { when = { once = { at = 4102444800000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Current task}}", progress = { note = "Later.", done = 10 } } } }"#;
    std::fs::write(env.scripts.join("fake.toml"), played_again(park)).unwrap();
    let (_daemon, client, project) = proposed_twice(&env, true).await;
    let p = client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            let ended = |a: &ActionState| {
                matches!(
                    a,
                    ActionState::Held | ActionState::CarriedOut | ActionState::Failed
                )
            };
            let proposals = team_proposals(p);
            (proposals.len() == 2 && proposals.iter().all(ended)).then(|| p.clone())
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "proposed twice: {}",
                dump(&client.project(project).unwrap())
            )
        });
    assert_eq!(
        team_proposals(&p),
        [ActionState::CarriedOut, ActionState::Failed]
    );
    assert_eq!(p.held_actions().count(), 0, "nothing waits for the builder");
    let by_chief = p
        .team_history()
        .iter()
        .filter(|c| c.by == ChangedBy::Chief)
        .count();
    assert_eq!(by_chief, 1);
    assert_eq!(
        p.agents().filter(|a| a.role == "Research").count(),
        1,
        "one Research lead"
    );
    let second = p
        .actions()
        .filter(|a| a.state == ActionState::Failed)
        .find_map(|a| a.error.clone())
        .unwrap();
    assert!(
        second.contains("the team has a lead Research already"),
        "{second}"
    );
}

/// Round 4's turn, with the stall's reflection, waits inside the turn for the test's word
/// (`go.txt` in its worktree) before it proposes, so the pause can land while the turn runs.
const IN_THE_TURN: &str = r#"
[[turn]]
when = { input_contains = "A task for you: Round 4 of the objective" }
steps = [
  { run = "echo started > started.txt; while [ ! -e go.txt ]; do sleep 0.1; done" },
  { call = { propose_change = { team = { changes = [{ add_lead = { role = "Research", charter = "Finds out why the score is flat.", effort = { min = "low", max = "high" }, budget = 5000000 } }], telemetry = "The best score has been 5 for three rounds.", team_toml = "", signals = ["{{input:Stall signal}}"] } } }, save = "proposed" },
  { call = { report = { task = "{{input:Reflection}}", outcome = "completed", summary = "Asked for a Research lead." } } },
  { call = { wait = { on = { decision = "{{proposed.held}}" }, task = "{{input:Current task}}", progress = { note = "Waiting for the builder.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "by the builder" }
repeat = true
steps = [{ text = "Noted." }]
"#;

/// With R8's pause. A reflection does not start in a pause (`x100-orch/tests/reflection.rs`), so
/// the chief's change reaches a paused project only from a turn already running when the pause
/// landed, which R8 lets end. With the setting on, that change is held for the builder, saying the
/// project is paused, and is in the list of what needs the builder as a team change with why it
/// waits. Resumed, it stays held, as any held action does, until the builder decides it; approved,
/// it is applied as the builder's and leaves the list. The chief's own change applied at once is
/// in no list (the setting-on test of the Check).
#[tokio::test(flavor = "multi_thread")]
async fn a_change_proposed_in_a_turn_running_when_the_pause_lands_is_held_until_the_builder_decides()
 {
    let (head, rest) = ON
        .split_once("# Round 4, with the stall's reflection.\n")
        .unwrap();
    let (_, others) = rest.split_once("# Every other turn.\n").unwrap();
    let env = Env::new();
    std::fs::write(
        env.scripts.join("fake.toml"),
        format!("{head}{IN_THE_TURN}{others}"),
    )
    .unwrap();
    let _daemon = env.spawn();
    let client = env.client().await;
    let project = climb(&client, &env, true).await;
    let ceo = client.project(project).unwrap().project().unwrap().ceo;
    let worktree = std::path::Path::new(&env.project_dir("climb"))
        .join(".x100/worktrees")
        .join(ceo.to_string());
    let until = std::time::Instant::now() + Duration::from_secs(180);
    while !worktree.join("started.txt").exists() {
        assert!(
            std::time::Instant::now() < until,
            "round 4's turn never started: {}",
            dump(&client.project(project).unwrap())
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    client
        .request(x100_proto::PauseProject { project })
        .await
        .unwrap();
    assert!(client.project(project).unwrap().is_paused());
    std::fs::write(worktree.join("go.txt"), "go").unwrap();
    let p = client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            (team_proposals(p) == [ActionState::Held]).then(|| p.clone())
        })
        .await
        .unwrap_or_else(|_| panic!("held: {}", dump(&client.project(project).unwrap())));
    let held = p.held_actions().next().unwrap().action.id;
    let why = &p.action(held).unwrap().classification.as_ref().unwrap().why;
    assert!(why.contains("the project is paused"), "{why}");
    assert!(p.agents().all(|a| a.role != "Research"));
    assert!(p.team_history().iter().all(|c| c.by == ChangedBy::Formed));

    // In the list, as a team change and why it waits, in the words the app, the terminal
    // interface, `x100 waiting` and the notification share.
    let listed = |p: &x100_core::fold::ProjectState| {
        p.waiting()
            .into_iter()
            .find(|w| w.key() == x100_core::fold::Key::Action(held))
    };
    let item = listed(&p).expect("listed");
    let title = client.with_state(|s| x100_client::waiting::title(Some(&p), &s.daemon, &item));
    assert!(
        title.contains("wants to propose a change to the team")
            && title.contains("the project is paused"),
        "{title}"
    );
    assert_eq!(x100_client::waiting::label(&item), "Held action");

    // Resumed, it stays held for the builder.
    client
        .request(x100_proto::ResumeProject { project })
        .await
        .unwrap();
    client
        .wait_for(WAIT, |s| {
            (!s.projects.get(&project)?.is_paused()).then_some(())
        })
        .await
        .unwrap();
    let p = client.project(project).unwrap();
    assert_eq!(team_proposals(&p), [ActionState::Held], "still held");
    assert!(listed(&p).is_some(), "still listed");
    client
        .decide_action(project, held, Decision::Approved)
        .await
        .unwrap();
    let p = client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            (team_proposals(p) == [ActionState::CarriedOut]).then(|| p.clone())
        })
        .await
        .unwrap_or_else(|_| panic!("approved: {}", dump(&client.project(project).unwrap())));
    let change = p.team_history().last().unwrap();
    assert_eq!(change.by, ChangedBy::Approved);
    assert_eq!(change.change.action, Some(held));
    assert!(listed(&p).is_none(), "it leaves the list");
}
