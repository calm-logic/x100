mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use common::{Env, WAIT, create_project};
use x100_client::Client;
use x100_core::action::{ActionState, Decision};
use x100_core::agent::Position;
use x100_core::event::ProjectEvent;
use x100_core::fold::{ChangedBy, ProjectState};
use x100_core::id::ProjectId;
use x100_core::money::Money;
use x100_core::objective::{Direction, Objective, RoundNo};
use x100_core::project::SettingChange;
use x100_core::run::LeaseState;
use x100_core::signal::{SignalKind, Trigger};
use x100_core::task::TaskState;
use x100_core::tool::{Proposal, ToolCall};

const ON: &str = include_str!("scripts/reshape.toml");

const ROUND_FOUR_OFF: &str = r#"
[[turn]]
when = { input_contains = "A task for you: Round 4 of the objective" }
steps = [
  { call = { propose_change = { team = { changes = [{ add_team_lead = { role = "Research", charter = "Finds out why the score is flat.", effort = { min = "low", max = "high" }, budget = 5000000 } }], telemetry = "The best score has been 5 for three rounds.", team_toml = "", signals = ["{{input:Stall signal}}"] } } }, save = "proposed" },
  { call = { report = { task = "{{input:Reflection}}", outcome = "completed", summary = "Asked for a Research lead." } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting for the builder.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "Team lead Research: ", input_contains = "Approved by the builder" }
steps = [
  { call = { delegate = { to = { child = "{{pack:Team lead Research}}" }, task = { new = { title = "Find out why", ask = "Add a line.", attachments = [] } }, effort = "low" } }, save = "find" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Research.", done = 10 } } } },
]
"#;

fn off() -> String {
    let (head, rest) = ON
        .split_once("# Round 4, with the stall's reflection.\n")
        .unwrap();
    let (_, others) = rest.split_once("# Every other turn.\n").unwrap();
    format!("{head}{ROUND_FOUR_OFF}{others}")
}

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

fn team_leads(p: &ProjectState) -> BTreeSet<String> {
    let team = &p.project().unwrap().team;
    p.agents()
        .filter(|a| !team.is_retired(a.id))
        .filter_map(|a| match team.position(a.id)? {
            Position::TeamLead { effort, budget } => Some(format!(
                "{} | {} | {effort:?} | {}",
                a.role,
                a.charter,
                budget.micros()
            )),
            _ => None,
        })
        .collect()
}

fn whole_team(p: &ProjectState) -> BTreeMap<String, usize> {
    let team = &p.project().unwrap().team;
    let role = |a| p.agent(a).map_or("?".to_owned(), |r| r.role.clone());
    let mut out = BTreeMap::new();
    for a in p.agents().filter(|a| !team.is_retired(a.id)) {
        let place = match team.position(a.id).unwrap() {
            Position::Lead { effort } => format!("project lead {effort:?}"),
            Position::TeamLead { effort, budget } => format!("lead {effort:?} {}", budget.micros()),
            Position::Worker { effort, .. } => format!("worker {effort:?}"),
        };
        let under = team.parent(a.id).map_or("-".to_owned(), role);
        *out.entry(format!("{under} > {} | {} | {place}", a.role, a.charter))
            .or_default() += 1;
    }
    out
}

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

fn expected_team() -> BTreeMap<String, usize> {
    [
        (
            "- > Lead | Own this project, from what the builder asks for to a result the \
             builder accepts. | project lead EffortRange { min: Medium, max: High }",
            1,
        ),
        ("Lead > Research | Finds out why the score is flat. | lead EffortRange { min: Low, max: High } 5000000", 1),
        ("Lead > Tech | Raises the score. | lead EffortRange { min: Low, max: High } 20000000", 1),
        ("Research > Writer | Adds a line. | worker Some(EffortRange { min: Low, max: High })", 1),
        ("Tech > Writer | Adds a line. | worker Some(EffortRange { min: Low, max: High })", 3),
    ]
    .map(|(line, n)| (line.to_owned(), n))
    .into()
}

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
async fn with_the_setting_on_the_stalls_reflection_adds_a_team_lead_that_round_four_works_with() {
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
        "the change the project lead applied needs nothing of the builder: {:?}",
        p.waiting()
    );
    let change = p.team_history().last().unwrap().clone();
    assert_eq!(change.by, ChangedBy::Lead);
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

    let _daemon = restart(&env, &mut daemon, client).await;
    let client = env.client().await;
    let p = client.project(project).unwrap();
    let changes = p
        .team_history()
        .iter()
        .filter(|c| c.by == ChangedBy::Lead)
        .count();
    assert_eq!(changes, 1);
    assert_eq!(team_when_found(&client, project).await, expected_team());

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
    assert_eq!(team_leads(&p), tech, "only Tech is left");
    let first = p.team_change(seq).unwrap().reverted_by.unwrap();
    let again = client.revert_team_change(project, seq).await.unwrap_err();
    assert!(
        again
            .to_string()
            .contains(&format!("reverted already, at event {}, which is", first.0)),
        "{again}"
    );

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
    assert_eq!(team_leads(&p), tech, "the chain leaves Research gone again");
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
    let held = client
        .wait_for(Duration::from_secs(180), |s| {
            let p = s.projects.get(&project)?;
            let lead = p.project()?.lead;
            let lease = p.lease(p.acting_lease(lead)?)?;
            if lease.state != LeaseState::Warm {
                return None;
            }
            if p.agent(lead)?.waits.is_empty() {
                return None;
            }
            p.held_actions()
                .find(|h| h.action.agent == lead)
                .map(|h| h.action.id)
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

const CITES: &str = r#"
[[turn]]
when = { input_contains = "A task for you: Round 4 of the objective" }
steps = [
  { call = { schedule = { when = { once = { at = 4102444800000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Reflection}}", progress = { note = "Reading the signals.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "Cite these." }
steps = [
  { call = { propose_change = { team = { changes = [{ add_team_lead = { role = "Research", charter = "Finds out why the score is flat.", effort = { min = "low", max = "high" }, budget = 5000000 } }], telemetry = "The best score has been 5 for three rounds.", team_toml = "", signals = ["{{input:Given}}", "{{input:Old}}"] } } } },
  { call = { post = { to = "lead", text = "Proposed.", attachments = [] } } },
]

[[turn]]
when = { input_contains = "Cite the given." }
steps = [
  { call = { propose_change = { team = { changes = [{ add_team_lead = { role = "Research", charter = "Finds out why the score is flat.", effort = { min = "low", max = "high" }, budget = 5000000 } }], telemetry = "The best score has been 5 for three rounds.", team_toml = "", signals = ["{{input:Given}}"] } } } },
  { call = { post = { to = "lead", text = "Proposed.", attachments = [] } } },
]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_cited_event_its_reflection_was_not_given_holds_the_leads_change() {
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
            let lead = p.project()?.lead;
            let waiting = !p.agent(lead)?.waits.is_empty();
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
                .any(|c| c.by == ChangedBy::Lead)
                .then(|| p.clone())
        })
        .await
        .unwrap_or_else(|_| panic!("applied: {}", dump(&client.project(project).unwrap())));
    let change = p.team_history().last().unwrap();
    assert_eq!(change.change.signals, [given]);
    assert!(p.agents().any(|a| a.role == "Research"));
}

fn played_again(after: &str) -> String {
    let (head, rest) = ON
        .split_once("# Round 4, with the stall's reflection.\n")
        .unwrap();
    let (_, others) = rest.split_once("# Every other turn.\n").unwrap();
    let propose = r#"{ call = { propose_change = { team = { changes = [{ add_team_lead = { role = "Research", charter = "Finds out why the score is flat.", effort = { min = "low", max = "high" }, budget = 5000000 } }], telemetry = "The best score has been 5 for three rounds.", team_toml = "", signals = ["{{input:Stall signal}}"] } } }, save = "proposed" }"#;
    format!(
        r#"{head}
[[turn]]
when = {{ start_pack_contains = "previous connection", input_contains = "A task for you: Round 4 of the objective" }}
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

#[tokio::test(flavor = "multi_thread")]
async fn a_change_held_twice_by_a_restart_adds_its_team_lead_once_when_both_are_approved() {
    let env = Env::new();
    let wait = r#"{ call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting for the builder.", done = 10 } } } }"#;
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
        why.contains("the team has a team lead Research already"),
        "{why}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn with_the_setting_on_a_change_played_again_after_a_restart_is_applied_once() {
    let env = Env::new();
    let park = r#"{ call = { schedule = { when = { once = { at = 4102444800000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Later.", done = 10 } } } }"#;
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
    let by_lead = p
        .team_history()
        .iter()
        .filter(|c| c.by == ChangedBy::Lead)
        .count();
    assert_eq!(by_lead, 1);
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
        second.contains("the team has a team lead Research already"),
        "{second}"
    );
}

const IN_THE_TURN: &str = r#"
[[turn]]
when = { input_contains = "A task for you: Round 4 of the objective" }
steps = [
  { run = "echo started > started.txt; while [ ! -e go.txt ]; do sleep 0.1; done" },
  { call = { propose_change = { team = { changes = [{ add_team_lead = { role = "Research", charter = "Finds out why the score is flat.", effort = { min = "low", max = "high" }, budget = 5000000 } }], telemetry = "The best score has been 5 for three rounds.", team_toml = "", signals = ["{{input:Stall signal}}"] } } }, save = "proposed" },
  { call = { report = { task = "{{input:Reflection}}", outcome = "completed", summary = "Asked for a Research lead." } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting for the builder.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "by the builder" }
repeat = true
steps = [{ text = "Noted." }]
"#;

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
    let lead = client.project(project).unwrap().project().unwrap().lead;
    let worktree = x100_store::Git::new(env.project_dir("climb")).worktree_path(lead);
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
