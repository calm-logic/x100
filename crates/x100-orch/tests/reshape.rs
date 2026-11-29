//! R3 in-process, on the fake harness and the fake clock, with a real store and real git.
//!
//! Ten rounds of a score that never moves, with the chief allowed to reshape its team and adding a
//! lead at every stall's reflection: the bounds stop it at six leads, and the team at each
//! round's opening, read from the log as R4's runner will read it, grows one lead every second
//! round until then.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::*;
use x100_core::action::ActionState;
use x100_core::agent::Position;
use x100_core::event::ProjectEvent;
use x100_core::fold::{ChangedBy, ProjectState};
use x100_core::money::Money;
use x100_core::objective::{Direction, Objective, RoundNo};
use x100_core::signal::{ReflectEvery, ReflectionSettings, Trigger};
use x100_core::tool::{Proposal, ToolCall};
use x100_gate::CHIEF_LEADS;

const CLIMB: &str = r#"
[harness]
name = "fake-reshaping"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "Stall signal: #" }
repeat = true
steps = [
  { usage = { input = 100000, output = 10000 } },
  { call = { propose_change = { team = { changes = [{ add_lead = { role = "Research {{input:Stall signal}}", charter = "Finds out why the score is flat.", effort = { min = "low", max = "high" }, budget = 2000000 } }], telemetry = "The best score has not moved.", team_toml = "", signals = ["{{input:Stall signal}}"] } } } },
  { call = { report = { task = "{{input:Reflection}}", outcome = "completed", summary = "Asked for a lead." } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Done." } } },
]

[[turn]]
when = { input_contains = "Reflection: " }
repeat = true
steps = [
  { usage = { input = 100000, output = 10000 } },
  { call = { report = { task = "{{input:Reflection}}", outcome = "completed", summary = "Read the signals." } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Done." } } },
]

[[turn]]
when = { input_contains = "A task for you: Round 1 of" }
steps = [
  { usage = { input = 100000, output = 10000 } },
  { call = { form_team = { leads = [
    { role = "Tech", charter = "Raises the score.", effort = { min = "low", max = "high" }, budget = 5000000 },
    { role = "Data", charter = "Measures it.", effort = { min = "low", max = "high" }, budget = 5000000 },
    { role = "Ops", charter = "Runs it.", effort = { min = "low", max = "high" }, budget = 5000000 },
  ] } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Done." } } },
]

[[turn]]
when = { input_contains = "A task for you: Round" }
repeat = true
steps = [
  { usage = { input = 100000, output = 10000 } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Done." } } },
]
"#;

const RESHAPING: ReflectionSettings = ReflectionSettings {
    at_round_end: true,
    when_stalled: true,
    after_accepted: true,
    every: ReflectEvery::Off,
    reshape_team: true,
};

fn live_leads(s: &ProjectState) -> Vec<(String, Money)> {
    let team = &s.project().unwrap().team;
    team.lead_budgets()
        .map(|(a, budget)| (s.agent(a).unwrap().role.clone(), budget))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn ten_stalled_rounds_grow_the_team_only_as_far_as_the_bounds() {
    let mut setup = Setup::new(CLIMB);
    setup.reflection = RESHAPING;
    let w = World::new(setup).await;
    let objective = Objective {
        command: "echo 5".into(),
        dir: PathBuf::new(),
        direction: Direction::Higher,
        eval_limit: Duration::from_secs(30),
        round_budget: Money::from_dollars(5),
        round_time: None,
        network: false,
    };
    w.orch
        .set_objective(w.project, Some(objective))
        .await
        .expect("the objective is set");
    w.until("round 10 is scored and its reflection is over", |s| {
        s.round(RoundNo(10)).is_some_and(|r| r.scored().is_some()) && s.open_reflection().is_none()
    })
    .await;
    let s = w.state();
    let stalls: Vec<u32> = s
        .reflections()
        .iter()
        .filter_map(|r| match r.reflection.trigger {
            Trigger::Stalled { round } if round.0 <= 10 => Some(round.0),
            _ => None,
        })
        .collect();
    assert_eq!(
        stalls,
        [3, 5, 7, 9],
        "a flat score is reflected on every second round"
    );

    // Each stall's reflection proposed a lead; three were applied and the fourth, past the bound
    // on leads, waits for the builder.
    let ids: Vec<x100_core::id::ActionId> = w
        .log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::ActionProposed(a)
                if matches!(
                    &a.request,
                    x100_core::action::Request::Tool {
                        call: ToolCall::ProposeChange(Proposal::Team { .. }),
                        ..
                    }
                ) =>
            {
                Some(a.id)
            }
            _ => None,
        })
        .collect();
    let proposals: Vec<(ActionState, String)> = ids
        .iter()
        .map(|&id| {
            let a = s.action(id).unwrap();
            let why = a
                .classification
                .as_ref()
                .map_or(String::new(), |c| c.why.clone());
            (a.state, why)
        })
        .collect();
    let states: Vec<ActionState> = proposals.iter().map(|(st, _)| *st).collect();
    assert_eq!(
        states,
        [
            ActionState::CarriedOut,
            ActionState::CarriedOut,
            ActionState::CarriedOut,
            ActionState::Held
        ],
        "{proposals:#?}"
    );
    let held = &proposals[3].1;
    assert!(
        held.contains(&format!(
            "it would leave {} leads, and the chief takes the team past {CHIEF_LEADS}",
            CHIEF_LEADS + 1
        )),
        "{held}"
    );
    let by_chief: Vec<Option<RoundNo>> = s
        .team_history()
        .iter()
        .filter(|c| c.by == ChangedBy::Chief)
        .map(|c| c.round)
        .collect();
    assert_eq!(
        by_chief,
        [Some(RoundNo(4)), Some(RoundNo(6)), Some(RoundNo(8))],
        "each made in the round after its stall"
    );

    // At the end: six leads, and the money they hold.
    let leads = live_leads(&s);
    assert_eq!(leads.len(), CHIEF_LEADS);
    let committed = leads.iter().fold(Money::ZERO, |sum, (_, b)| sum + *b);
    assert_eq!(committed, Money::from_dollars(3 * 5 + 3 * 2));
    let research = leads
        .iter()
        .filter(|(role, _)| role.starts_with("Research #"))
        .count();
    assert_eq!(research, 3);

    // The team at each round's opening, folded from the log up to that round's opening.
    let mut at_opening = Vec::new();
    let mut folded = ProjectState::default();
    for e in w.log() {
        folded.apply(&e).expect("the log folds");
        if let ProjectEvent::RoundOpened(r) = &e.event
            && r.number.0 <= 10
        {
            let team = &folded.project().unwrap().team;
            let leads = team
                .members()
                .filter(|(a, p)| matches!(p, Position::Lead { .. }) && !team.is_retired(*a))
                .count();
            at_opening.push((r.number.0, leads));
        }
    }
    assert_eq!(
        at_opening,
        [
            (1, 0),
            (2, 3),
            (3, 3),
            (4, 3),
            (5, 4),
            (6, 4),
            (7, 5),
            (8, 5),
            (9, 6),
            (10, 6)
        ],
        "a change made in round n is in the team that opens round n + 1"
    );

    // Past the bound it waits for the builder, who may still approve it: it is applied then, and
    // recorded as approved, not as the chief's.
    let fourth = ids[3];
    w.orch
        .decide(w.project, fourth, x100_core::action::Decision::Approved)
        .await
        .expect("approved");
    w.until("the fourth change is applied", |s| {
        s.team_history()
            .iter()
            .any(|c| c.change.action == Some(fourth))
    })
    .await;
    let s = w.state();
    let applied = s
        .team_history()
        .iter()
        .find(|c| c.change.action == Some(fourth))
        .unwrap();
    assert_eq!(applied.by, ChangedBy::Approved);
    assert_eq!(live_leads(&s).len(), CHIEF_LEADS + 1);
    w.finish().await;
}

/// A chief that proposes what the builder asks, each change held and approved, so the test can
/// shape the team; and the agents that do the work it hands out.
const SHAPED: &str = r#"
[harness]
name = "fake-shaping"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "Build the shop." }
steps = [
  { call = { form_team = { leads = [
    { role = "Tech", charter = "Tech for the shop.", effort = { min = "low", max = "high" }, budget = 5000000 },
    { role = "Ops", charter = "Ops for the shop.", effort = { min = "low", max = "high" }, budget = 5000000 },
    { role = "Docs", charter = "Docs for the shop.", effort = { min = "low", max = "high" }, budget = 5000000 },
    { role = "Ads", charter = "Ads for the shop.", effort = { min = "low", max = "high" }, budget = 5000000 },
  ] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { level = "task", produces = ["code"], title = "Code it", ask = "Code it.", attachments = [] } }, effort = "low" } }, save = "build" },
  { call = { wait = { on = { report = "{{build.task}}" }, task = "{{input:Task for the builder}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Code it" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Coder", charter = "Writes the code." } }, task = { new = { level = "task", produces = ["code"], title = "Write it", ask = "Write it.", attachments = [] } }, effort = "low" } }, save = "write" },
  { call = { wait = { on = { report = "{{write.task}}" }, task = "{{input:Current task}}", progress = { note = "With Coder.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Coder\n" }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Written." } } },
]

[[turn]]
when = { input_contains = "Written." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Coded." } } },
]

[[turn]]
when = { input_contains = "Coded." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The shop is built." } } },
]

[[turn]]
when = { input_contains = "Propose a fold." }
repeat = true
steps = [
  { call = { propose_change = { team = { changes = [{ fold = { lead = "{{input:Lead}}", into = "{{input:Into}}" } }], telemetry = "Asked.", team_toml = "" } } } },
  { call = { message = { to = "builder", body = "Proposed.", attachments = [] } } },
]

[[turn]]
when = { input_contains = "Propose a charter." }
repeat = true
steps = [
  { call = { propose_change = { team = { changes = [{ charter = { agent = "{{input:Agent}}", charter = "{{input:Charter}}" } }], telemetry = "Asked.", team_toml = "" } } } },
  { call = { message = { to = "builder", body = "Proposed.", attachments = [] } } },
]

[[turn]]
when = { input_contains = "Propose a retirement." }
repeat = true
steps = [
  { call = { propose_change = { team = { changes = [{ retire = { agent = "{{input:Agent}}" } }], telemetry = "Asked.", team_toml = "" } } } },
  { call = { message = { to = "builder", body = "Proposed.", attachments = [] } } },
]

[[turn]]
when = { input_contains = "Propose Big." }
steps = [
  { call = { propose_change = { team = { changes = [{ add_lead = { role = "Big", charter = "Takes what is left.", effort = { min = "low", max = "high" }, budget = 45000000 } }], telemetry = "Asked.", team_toml = "" } } } },
  { call = { message = { to = "builder", body = "Proposed.", attachments = [] } } },
]

[[turn]]
when = { input_contains = "Propose a lead." }
repeat = true
steps = [
  { call = { propose_change = { team = { changes = [{ add_lead = { role = "{{input:Role}}", charter = "Asked for.", effort = { min = "low", max = "high" }, budget = 5000000 } }], telemetry = "Asked.", team_toml = "" } } } },
  { call = { message = { to = "builder", body = "Proposed.", attachments = [] } } },
]

[[turn]]
when = { input_contains = "Hand it out." }
repeat = true
steps = [
  { call = { delegate = { to = { child = "{{input:Agent}}" }, parent = "{{input:Task for the builder}}", task = { new = { level = "task", produces = ["code"], title = "{{input:Title}}", ask = "Do it.", attachments = [] } }, effort = "low" } }, save = "out" },
  { call = { wait = { on = { report = "{{out.task}}" }, task = "{{input:Task for the builder}}", progress = { note = "Handed out.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "CHARTER:\nv2\n", input_contains = "A task for you: Read" }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Read charter two." } } },
]

[[turn]]
when = { input_contains = "A task for you: Read" }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Read another charter." } } },
]

[[turn]]
when = { input_contains = "A task for you: Hold" }
steps = [
  { call = { schedule = { when = { once = { at = 4102444800000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Task}}", progress = { note = "Holding.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "A task for you: Scout" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Scribe", charter = "Writes it down." } }, task = { new = { level = "task", produces = ["code"], title = "Write it down", ask = "Write it down.", attachments = [] } }, effort = "low" } }, save = "down" },
  { call = { wait = { on = { report = "{{down.task}}" }, task = "{{input:Current task}}", progress = { note = "With Scribe.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Scribe\n" }
steps = [
  { write = "scouted.md", content = "Found it." },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Written down." } } },
]

[[turn]]
when = { input_contains = "Written down." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Scouted." } } },
]

[[turn]]
when = { input_contains = "Read charter two." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Read." } } },
]

[[turn]]
when = { input_contains = "Scouted." }
steps = [
  { call = { schedule = { when = { once = { at = 4102444800000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Current task}}", progress = { note = "Reviewing later.", done = 50 } } } },
]

[[turn]]
when = { input_contains = "Accept it." }
steps = [
  { call = { review = { task = "{{input:Task}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Task for the builder}}", outcome = "completed", summary = "Accepted." } } },
]

[[turn]]
repeat = true
steps = [{ text = "Noted." }]
"#;

fn held_team_change(s: &ProjectState) -> Option<x100_core::id::ActionId> {
    s.held_actions()
        .find(|a| {
            matches!(
                &a.action.request,
                x100_core::action::Request::Tool {
                    call: ToolCall::ProposeChange(Proposal::Team { .. }),
                    ..
                }
            )
        })
        .map(|a| a.action.id)
}

/// The builder asks for a change, the chief proposes it, the builder approves it: its event.
async fn approved(w: &World, ask: &str) -> x100_core::event::Seq {
    let before = w.state().team_history().len();
    w.say(ask).await;
    w.until(&format!("the chief proposes {ask:?}"), |s| {
        held_team_change(s).is_some()
    })
    .await;
    let held = held_team_change(&w.state()).unwrap();
    w.orch
        .decide(w.project, held, x100_core::action::Decision::Approved)
        .await
        .expect("approved");
    w.until("the change is applied", |s| s.team_history().len() > before)
        .await;
    w.state().team_history().last().unwrap().seq
}

async fn refused(w: &World, change: x100_core::event::Seq) -> String {
    w.orch
        .revert_team_change(w.project, change)
        .await
        .expect_err("refused")
        .to_string()
}

async fn reverted(w: &World, change: x100_core::event::Seq) -> x100_core::event::Seq {
    w.orch
        .revert_team_change(w.project, change)
        .await
        .expect("reverted");
    w.state().team_change(change).unwrap().reverted_by.unwrap()
}

fn task_titled(s: &ProjectState, title: &str) -> Option<x100_core::id::TaskId> {
    s.tasks().find(|t| t.task.title == title).map(|t| t.task.id)
}

/// Every refusal of a revert, through the orchestrator's `revert_team_change`, which the daemon's
/// `team.revert` calls, with its reason read back. A rewritten charter is what the lead reads
/// when it is next woken. A lead whose report waits for review can be reverted, and the report
/// and the work on its branch are kept for the review that follows.
#[tokio::test(flavor = "multi_thread")]
async fn a_revert_the_team_has_moved_on_from_is_refused_with_why() {
    use x100_core::task::TaskState;
    let w = World::new(Setup::new(SHAPED)).await;
    let built = w.send("Build the shop.").await;
    w.until("the shop is built", |s| {
        matches!(s.task(built).map(|t| &t.state), Some(TaskState::Done(..))) && quiet(s)
    })
    .await;
    let s = w.state();
    let (tech, ops, docs, ads) = (
        agent(&s, "Tech"),
        agent(&s, "Ops"),
        agent(&s, "Docs"),
        agent(&s, "Ads"),
    );
    let coder = agent(&s, "Coder");
    let formed = s.team_history()[0].seq;
    let why = refused(&w, formed).await;
    assert!(why.contains("the first team is not reverted"), "{why}");

    // Coder moves from Tech to Ops, then from Ops to Docs: the first fold cannot be undone.
    let first = approved(&w, &format!("Propose a fold.\nLead: {tech}\nInto: {ops}")).await;
    approved(&w, &format!("Propose a fold.\nLead: {ops}\nInto: {docs}")).await;
    assert_eq!(w.state().project().unwrap().team.parent(coder), Some(docs));
    let why = refused(&w, first).await;
    assert!(why.contains("Coder has moved since"), "{why}");

    // Docs's charter rewritten twice: the first cannot be undone while the second stands.
    let one = approved(
        &w,
        &format!("Propose a charter.\nAgent: {docs}\nCharter: v1"),
    )
    .await;
    let two = approved(
        &w,
        &format!("Propose a charter.\nAgent: {docs}\nCharter: v2"),
    )
    .await;
    // Docs, idle since it joined, is woken with work, and its start pack gives the new charter.
    let read = w
        .send(&format!("Hand it out.\nAgent: {docs}\nTitle: Read"))
        .await;
    w.until("Docs has read its charter", |s| {
        matches!(s.task(read).map(|t| &t.state), Some(TaskState::Done(..))) && quiet(s)
    })
    .await;
    let s = w.state();
    let summary = s
        .tasks()
        .find(|t| t.task.title == "Read")
        .and_then(|t| match &t.state {
            TaskState::Done(_, r) => Some(r.summary.clone()),
            _ => None,
        });
    assert_eq!(summary.as_deref(), Some("Read charter two."));
    let packs: Vec<String> = w
        .store
        .transcripts
        .read(docs, None, 10_000)
        .unwrap()
        .into_iter()
        .filter_map(|e| match e.1.item {
            x100_core::transcript::Item::StartPack { text } => Some(text),
            _ => None,
        })
        .collect();
    let pack = packs.last().expect("Docs was started");
    assert!(pack.contains("CHARTER:\nv2\n"), "{pack}");
    assert!(
        !pack.contains("Docs for the shop.") && !pack.contains("CHARTER:\nv1"),
        "{pack}"
    );
    let why = refused(&w, one).await;
    assert!(why.contains("Docs's charter was rewritten since"), "{why}");
    let undone = reverted(&w, two).await;
    let why = refused(&w, two).await;
    assert!(
        why.contains(&format!(
            "reverted already, at event {}, which is the one to revert now",
            undone.0
        )),
        "{why}"
    );

    // Ads retired and its money given to a new lead: bringing Ads back would pass the total.
    let retired = approved(&w, &format!("Propose a retirement.\nAgent: {ads}")).await;
    approved(&w, "Propose Big.").await;
    let why = refused(&w, retired).await;
    assert!(why.contains("more than the project's total"), "{why}");
    let big = agent(&w.state(), "Big");
    approved(&w, &format!("Propose a retirement.\nAgent: {big}")).await;

    // A lead that reported work its delegator has not reviewed is not at work: the revert retires
    // it, and the report and the work on its branch wait for the review, which merges them.
    let scout_added = approved(&w, "Propose a lead.\nRole: Scout").await;
    let scout = agent(&w.state(), "Scout");
    let asked = w
        .send(&format!("Hand it out.\nAgent: {scout}\nTitle: Scout"))
        .await;
    w.until("Scout has reported", |s| {
        task_titled(s, "Scout")
            .is_some_and(|t| matches!(s.task(t).map(|t| &t.state), Some(TaskState::InReview(..))))
            && quiet(s)
    })
    .await;
    let scouted = task_titled(&w.state(), "Scout").unwrap();
    assert!(
        !w.state().holds_work(scout),
        "a lead whose report waits is idle"
    );
    reverted(&w, scout_added).await;
    let s = w.state();
    let scribe = agent(&s, "Scribe");
    assert!(s.project().unwrap().team.is_retired(scout));
    assert!(
        s.project().unwrap().team.is_retired(scribe),
        "with the worker it took on"
    );
    assert!(matches!(
        s.task(scouted).map(|t| &t.state),
        Some(TaskState::InReview(..))
    ));
    w.say(&format!("Accept it.\nTask: {scouted}")).await;
    w.until("the chief accepts Scout's report", |s| {
        matches!(s.task(asked).map(|t| &t.state), Some(TaskState::Done(..))) && quiet(s)
    })
    .await;
    let s = w.state();
    let t = s.task(scouted).unwrap();
    assert!(matches!(t.state, TaskState::Done(..)), "{:?}", t.state);
    assert!(t.merged.is_some(), "Scout's work is merged");
    let main = std::fs::read_to_string(w.project_dir().join("scouted.md"));
    assert_eq!(main.ok().as_deref(), Some("Found it."), "and reaches main");

    // A lead at work is not retired by a revert.
    let research_added = approved(&w, "Propose a lead.\nRole: Research").await;
    let research = agent(&w.state(), "Research");
    w.send(&format!("Hand it out.\nAgent: {research}\nTitle: Hold"))
        .await;
    w.until("Research holds its task", |s| {
        task_titled(s, "Hold")
            .is_some_and(|t| matches!(s.task(t).map(|t| &t.state), Some(TaskState::InProgress(..))))
            && quiet(s)
    })
    .await;
    let why = refused(&w, research_added).await;
    assert!(why.contains("Research is at work"), "{why}");
    w.assert_log_folds();
    w.finish().await;
}

/// The team proposals in the order the log has them, each with how it stands and its error.
fn proposals(w: &World) -> Vec<(ActionState, String)> {
    let s = w.state();
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::ActionProposed(a)
                if matches!(
                    &a.request,
                    x100_core::action::Request::Tool {
                        call: ToolCall::ProposeChange(Proposal::Team { .. }),
                        ..
                    }
                ) =>
            {
                let r = s.action(a.id)?;
                Some((r.state, r.error.clone().unwrap_or_default()))
            }
            _ => None,
        })
        .collect()
}

/// With R8's stop and pause. A stop keeps its agent's work for the builder's start again, so a
/// team change treats an agent a stop holds as at work: the chief's proposal to retire or fold a
/// stopped lead is refused by its plan, a change the builder approves after the stop is refused
/// on approval, and a revert that would retire a stopped lead is refused, each naming the stop.
/// Started again, the revert goes through and no stop is left naming a retired agent. In a pause
/// the builder's revert goes through, no turn starts, and the chief is given word of it when the
/// project resumes.
#[tokio::test(flavor = "multi_thread")]
async fn a_team_change_waits_for_what_a_stop_holds_and_a_revert_in_a_pause_reaches_the_chief() {
    use x100_core::control::StopTarget;
    use x100_core::task::TaskState;
    let w = World::new(Setup::new(SHAPED)).await;
    let built = w.send("Build the shop.").await;
    w.until("the shop is built", |s| {
        matches!(s.task(built).map(|t| &t.state), Some(TaskState::Done(..))) && quiet(s)
    })
    .await;
    let tech = agent(&w.state(), "Tech");

    // Scout, idle, stopped by name after its retirement was proposed: the approval is refused.
    let scout_added = approved(&w, "Propose a lead.\nRole: Scout").await;
    let scout = agent(&w.state(), "Scout");
    w.say(&format!("Propose a retirement.\nAgent: {scout}"))
        .await;
    w.until("the retirement is held", |s| held_team_change(s).is_some())
        .await;
    let held = held_team_change(&w.state()).unwrap();
    w.orch
        .stop(w.project, StopTarget::Agent(scout))
        .await
        .expect("Scout is stopped");
    w.orch
        .decide(w.project, held, x100_core::action::Decision::Approved)
        .await
        .expect("decided");
    let s = w.state();
    let a = s.action(held).unwrap();
    assert_eq!(a.state, ActionState::Failed);
    let error = a.error.clone().unwrap_or_default();
    assert!(
        error.contains(&format!("Scout ({scout}) is stopped by the builder")),
        "{error}"
    );
    assert!(!s.project().unwrap().team.is_retired(scout));

    // The revert that would retire Scout is refused while the stop holds it.
    let why = refused(&w, scout_added).await;
    assert!(why.contains("Scout is stopped by the builder"), "{why}");
    w.orch
        .start_again(w.project, StopTarget::Agent(scout))
        .await
        .expect("Scout is started again");
    w.settle().await;
    reverted(&w, scout_added).await;
    let s = w.state();
    assert!(s.project().unwrap().team.is_retired(scout));
    assert!(s.stops().is_empty(), "no stop names a retired agent");

    // Research holds its task, which the builder stops: the chief's proposals to retire it or
    // fold it into Tech are refused by their plan, before anything is held.
    approved(&w, "Propose a lead.\nRole: Research").await;
    let research = agent(&w.state(), "Research");
    w.send(&format!("Hand it out.\nAgent: {research}\nTitle: Hold"))
        .await;
    w.until("Research holds its task", |s| {
        task_titled(s, "Hold")
            .is_some_and(|t| matches!(s.task(t).map(|t| &t.state), Some(TaskState::InProgress(..))))
            && quiet(s)
    })
    .await;
    let hold = task_titled(&w.state(), "Hold").unwrap();
    w.orch
        .stop(w.project, StopTarget::Task(hold))
        .await
        .expect("Hold is stopped");
    assert!(w.state().stop_holding(research).is_some());
    for ask in [
        format!("Propose a retirement.\nAgent: {research}"),
        format!("Propose a fold.\nLead: {research}\nInto: {tech}"),
    ] {
        let before = proposals(&w).len();
        w.say(&ask).await;
        w.until("the proposal ends", |s| {
            s.actions()
                .filter(|a| a.state == ActionState::Failed)
                .count()
                > 0
                && quiet(s)
        })
        .await;
        let all = proposals(&w);
        assert_eq!(all.len(), before + 1, "{ask}");
        let (state, error) = all.last().unwrap().clone();
        assert_eq!(state, ActionState::Failed, "{ask}");
        assert!(
            error.contains(&format!("Research ({research}) is stopped by the builder")),
            "{error}"
        );
    }
    let s = w.state();
    assert!(!s.project().unwrap().team.is_retired(research));
    assert!(matches!(
        s.task(hold).map(|t| &t.state),
        Some(TaskState::InProgress(..))
    ));

    // In a pause the builder reverts a change; nothing starts a turn, and the chief is given
    // word of it on resume.
    let writer_added = approved(&w, "Propose a lead.\nRole: Writer").await;
    w.settle().await;
    w.orch.pause(w.project).await.expect("paused");
    let paused = w.state().seq().unwrap();
    reverted(&w, writer_added).await;
    let ceo = w.ceo;
    let told = w
        .log()
        .into_iter()
        .filter(|e| e.seq > paused)
        .find_map(|e| match e.event {
            ProjectEvent::Agent {
                agent,
                event:
                    x100_core::agent::AgentEvent::Delivered {
                        item,
                        what: x100_core::inbox::InboxItem::TeamReverted { change },
                    },
            } if agent == ceo && change == writer_added => Some(item),
            _ => None,
        })
        .expect("the chief is told");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let turns = |after: x100_core::event::Seq| {
        w.log()
            .into_iter()
            .filter(|e| e.seq > after)
            .filter(|e| {
                matches!(
                    e.event,
                    ProjectEvent::DriverStarted(_)
                        | ProjectEvent::Driver {
                            event: x100_core::driver::DriverEvent::TurnStarted { .. },
                            ..
                        }
                )
            })
            .count()
    };
    assert_eq!(turns(paused), 0, "no turn starts in the pause");
    w.orch.resume(w.project).await.expect("resumed");
    w.until("the chief is given word of the revert", |s| {
        s.agent(ceo)
            .is_some_and(|a| a.inbox.unhandled().all(|i| i != told))
    })
    .await;
    let given = w.log().into_iter().any(|e| {
        matches!(
            e.event,
            ProjectEvent::Driver {
                event: x100_core::driver::DriverEvent::TurnStarted { ref given },
                ..
            } if given.contains(&told)
        )
    });
    assert!(given, "a turn of the chief's is given the revert");
    w.assert_log_folds();
    w.finish().await;
}
