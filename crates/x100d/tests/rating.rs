mod common;
mod standin;

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use common::{DaemonProc, Env, WAIT, create_project, lead_lease, until};
use standin::{INPUT_TOKENS, Says, StandIn};
use x100_client::Client;
use x100_client::waiting::{Across, Item};
use x100_client::wording::{Names, line};
use x100_core::agent::{AgentEvent, AgentState, Waiting};
use x100_core::control::StopTarget;
use x100_core::decision::DecisionProvider;
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::{ChatItem, Key, ProjectState, Stuck, WaitingKind};
use x100_core::harness::{HarnessKind, OneOffPurpose, Tier};
use x100_core::id::{AgentId, HarnessId, ProjectId, TaskId};
use x100_core::ledger::{ChargeSource, Payer};
use x100_core::message::{ChatPick, Route};
use x100_core::money::Money;
use x100_core::project::SettingChange;
use x100_core::rating::{Difficulty, Rated, Rates};
use x100_core::run::{Incompatible, Lease, RoomWait};
use x100_core::signal::AutoTrigger;
use x100_core::task::TaskState;
use x100_proto::{
    LogId, LogPage, Page, PauseProject, ReadLog, ResumeProject, SetClock, StartWorkAgain,
    StopEverything, StopWork,
};

use Effort::*;

const KEY: &str = "dm-test-key-5e2b8d1c7a4f9036b1e2";

fn script(name: &str, small: &str, mid: &str, top: &str) -> String {
    format!(
        r#"
[harness]
name = "{name}"

[[model]]
model = "{small}"
tier = "small"
context_window = 200000
efforts = ["low", "medium", "high", "max"]
price = {{ input = 0.1, output = 0.5 }}

[[model]]
model = "{mid}"
tier = "mid"
context_window = 200000
efforts = ["low", "medium", "high", "max"]
price = {{ input = 2.0, output = 10.0 }}

[[model]]
model = "{top}"
tier = "top"
context_window = 200000
efforts = ["low", "medium", "high", "max"]
price = {{ input = 5.0, output = 25.0 }}

[[turn]]
when = {{ input_contains = "A message from the builder." }}
repeat = true
steps = [
  {{ call = {{ post = {{ to = "lead", text = "heard", attachments = [], in_reply_to = "{{{{input:Message}}}}" }} }} }},
]

[[turn]]
repeat = true
steps = [{{ text = "noted" }}]
"#
    )
}

const ANTHROPIC: (&str, [&str; 3]) = ("fake-anthropic", ["fake-haiku", "fake-sonnet", "fake-opus"]);
const OPENAI: (&str, [&str; 3]) = ("fake-openai", ["fake-luna", "fake-sol", "fake-astra"]);

struct Rig {
    env: Env,
    standin: StandIn,
    daemon: DaemonProc,
    client: Client,
}

async fn rig() -> Rig {
    rig_on(|(name, [small, mid, top])| script(name, small, mid, top)).await
}

async fn rig_on(script: impl Fn((&str, [&str; 3])) -> String) -> Rig {
    let env = Env::new();
    std::fs::remove_file(env.scripts.join("fake.toml")).unwrap();
    for harness in [ANTHROPIC, OPENAI] {
        let file = env.scripts.join(format!("{}.toml", harness.0));
        std::fs::write(file, script(harness)).unwrap();
    }
    let standin = StandIn::start(env.dir.path()).await;
    let daemon = spawn_daemon(&env, &standin);
    let client = env.client().await;
    Rig {
        env,
        standin,
        daemon,
        client,
    }
}

fn spawn_daemon(env: &Env, standin: &StandIn) -> DaemonProc {
    let mut args = env.daemon_args(Path::new(env!("CARGO_BIN_EXE_x100d-fake-harness")));
    args.extend(["--fake-clock".into(), "1794000000000".into()]);
    let resolve: Vec<String> = DecisionProvider::ALL
        .iter()
        .map(|p| format!("{}=127.0.0.1:{}", p.host(), standin.port))
        .collect();
    DaemonProc::spawn_adding(
        args,
        &[
            (x100d::PROXY_RESOLVE_ENV, resolve.join(",")),
            (
                x100d::PROXY_UPSTREAM_CA_ENV,
                standin.ca.display().to_string(),
            ),
        ],
    )
}

async fn connect(r: &Rig, provider: DecisionProvider) {
    let credential = r
        .client
        .connect_decision_model(provider, KEY)
        .await
        .expect("connected");
    r.client
        .wait_for(WAIT, |s| {
            let m = s.daemon.settings().active_decision_model()?;
            (m.provider == provider && m.credential == credential).then_some(())
        })
        .await
        .unwrap();
}

fn harness_of(r: &Rig, name: &str) -> HarnessId {
    r.client.with_state(|s| {
        s.daemon
            .harnesses()
            .find(|h| h.kind == HarnessKind::Custom { name: name.into() })
            .map(|h| h.id)
            .expect("the harness is registered")
    })
}

async fn project_on(r: &Rig, name: &str, harness: &str) -> ProjectId {
    let id = create_project(&r.client, &r.env, name).await;
    let keep = harness_of(r, harness);
    let others: Vec<HarnessId> = r
        .client
        .project(id)
        .unwrap()
        .project()
        .unwrap()
        .settings
        .allowed
        .iter()
        .copied()
        .filter(|h| *h != keep)
        .collect();
    for harness in others {
        r.client
            .change_setting(
                id,
                SettingChange::Allow {
                    harness,
                    allowed: false,
                },
            )
            .await
            .unwrap();
    }
    id
}

async fn first_message(r: &Rig, id: ProjectId, body: &str) -> (String, Effort) {
    r.client.send_chat(id, body, vec![], None).await.unwrap();
    let d = r
        .client
        .wait_for(WAIT, move |s| {
            lead_lease(s.projects.get(&id)?).map(|d| d.grant.clone())
        })
        .await
        .expect("the project lead's first connection starts");
    (d.model.0, d.effort)
}

async fn log(client: &Client, id: ProjectId) -> Vec<Envelope<ProjectEvent>> {
    let page = client
        .request(ReadLog {
            log: LogId::Project(id),
            page: Page::OldestFirst {
                after: None,
                limit: 10_000,
            },
        })
        .await
        .unwrap();
    match page {
        LogPage::Project { events } => events,
        LogPage::Daemon { .. } => panic!("a project's log"),
    }
}

async fn choice_line(r: &Rig, id: ProjectId) -> String {
    let state = r.client.project(id).unwrap();
    let daemon = r.client.with_state(|s| s.daemon.clone());
    let files = HashMap::new();
    let names = Names {
        project: &state,
        daemon: &daemon,
        files: &files,
    };
    let first = state
        .first_rated_lease()
        .expect("a connection after the rating");
    log(&r.client, id)
        .await
        .iter()
        .find(|e| matches!(&e.event, ProjectEvent::Run { run, event: x100_core::run::RunEvent::LeaseGranted { generation, .. } } if x100_core::run::Lease { run: *run, generation: *generation } == first))
        .map(|e| line(e, &names).text)
        .expect("the connection's start is in the log")
}

fn rated(state: &ProjectState) -> Rated {
    state.lead_rating().expect("rated").rated.clone()
}

fn lead_range(state: &ProjectState) -> EffortRange {
    let p = state.project().unwrap();
    p.team.effort(p.lead).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn scripted_ratings_give_the_stated_model_and_effort_on_either_harness() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let mut r = rig().await;
    connect(&r, DecisionProvider::Gemini).await;
    let table = [
        ("easy", Difficulty::Easy, Tier::Mid, Low),
        ("medium", Difficulty::Medium, Tier::Mid, Medium),
        ("hard", Difficulty::Hard, Tier::Top, High),
        ("very_hard", Difficulty::VeryHard, Tier::Top, Max),
    ];
    let mut last = None;
    for (option, difficulty, tier, effort) in table {
        for (harness, models) in [ANTHROPIC, OPENAI] {
            let model = models[tier as usize];
            r.standin.rate(Says::Rating {
                difficulty: option,
                confidence: 0.86,
            });
            let id = project_on(&r, &format!("{option}-{harness}"), harness).await;
            let asked = r.standin.received().len();
            assert_eq!(
                first_message(&r, id, "Build me a thing").await,
                (model.to_owned(), effort),
                "{option} on {harness}"
            );
            let sent = &r.standin.received()[asked..];
            assert_eq!(sent.len(), 1, "one rating, asked once");
            assert!(sent[0].is_rating());
            assert!(sent[0].body.to_string().contains("Build me a thing"));
            assert!(!sent[0].body.to_string().contains(KEY));

            let state = r.client.project(id).unwrap();
            let Rated::Answered {
                call,
                difficulty: got,
                confidence,
            } = rated(&state)
            else {
                panic!("not answered: {:?}", rated(&state))
            };
            assert_eq!((got, confidence.value()), (difficulty, 86));
            assert_eq!(
                lead_range(&state),
                EffortRange::new(effort, effort).unwrap()
            );

            let events: Vec<ProjectEvent> = log(&r.client, id)
                .await
                .into_iter()
                .map(|e| e.event)
                .collect();
            let Rates::Message(message) = state.lead_rating().unwrap().of else {
                panic!("the first message's rating")
            };
            assert!(events.iter().any(|e| matches!(e,
                ProjectEvent::OneOffCalled(c)
                    if c.id == call && c.purpose == OneOffPurpose::Rate { message })));
            let charge = events
                .iter()
                .find_map(|e| match e {
                    ProjectEvent::Charged(c) if c.source == ChargeSource::OneOff { call } => {
                        Some(c.clone())
                    }
                    _ => None,
                })
                .expect("the rating is charged");
            assert_eq!(
                (charge.payer, charge.usage.input, charge.cost),
                (Payer::Project, INPUT_TOKENS, Money::from_micros(200))
            );
            assert_eq!(state.budget().unwrap().project.spent, charge.cost);
            let lead = state.project().unwrap().lead;
            assert!(events.iter().any(|e| matches!(e,
                ProjectEvent::CredentialUsed(u) if u.agent == lead && u.lease.is_none())));

            let words = choice_line(&r, id).await;
            let rated_as = option.replace('_', " ");
            let want = format!(
                "Chose the {} tier for a first message rated {rated_as}: {harness} \u{b7} {model} \
                 at {} effort for Lead to wake it",
                format!("{tier:?}").to_lowercase(),
                format!("{effort:?}").to_lowercase(),
            );
            assert_eq!(words, want);
            last = Some((id, model, effort));
        }
    }

    let (id, model, effort) = last.unwrap();
    let asked = r.standin.received().len();
    let before: Vec<_> = r
        .client
        .project(id)
        .unwrap()
        .leases()
        .map(|d| d.lease)
        .collect();
    r.daemon.terminate();
    r.daemon = spawn_daemon(&r.env, &r.standin);
    r.client = r.env.client().await;
    r.client
        .send_chat(id, "And another thing", vec![], None)
        .await
        .unwrap();
    let d = r
        .client
        .wait_for(WAIT, move |s| {
            let p = s.projects.get(&id)?;
            lead_lease(p)
                .filter(|d| !before.contains(&d.lease))
                .map(|d| d.grant.clone())
        })
        .await
        .unwrap_or_else(|e| {
            let p = r.client.project(id).unwrap();
            let lead = p.project().unwrap().lead;
            panic!(
                "the project lead did not start again ({e:?}): {:?} {:?}",
                p.agent(lead).map(|a| (&a.state, a.inbox.waiting().count())),
                p.leases()
                    .map(|d| (&d.grant.model, &d.state))
                    .collect::<Vec<_>>()
            )
        });
    assert_eq!((d.model.0.as_str(), d.effort), (model, effort));
    assert_eq!(r.standin.received().len(), asked, "nothing asked again");
    r.daemon.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn each_provider_rates_the_first_message() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let mut r = rig().await;
    for provider in DecisionProvider::ALL {
        connect(&r, provider).await;
        r.standin.rate(Says::Rating {
            difficulty: "hard",
            confidence: 0.7,
        });
        let name = format!("{provider:?}").to_lowercase();
        let id = project_on(&r, &name, OPENAI.0).await;
        assert_eq!(
            first_message(&r, id, "Build a search engine").await,
            ("fake-astra".to_owned(), High),
            "{provider:?}"
        );
        let state = r.client.project(id).unwrap();
        assert!(
            matches!(
                rated(&state),
                Rated::Answered {
                    difficulty: Difficulty::Hard,
                    ..
                }
            ),
            "{provider:?}"
        );
    }
    r.daemon.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn without_an_answer_the_lead_gets_the_mid_tier_at_its_range_and_starts() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let mut r = rig().await;
    let new_range = EffortRange::new(Medium, High).unwrap();

    let id = project_on(&r, "unrated", ANTHROPIC.0).await;
    assert_eq!(
        first_message(&r, id, "Build me a thing").await,
        ("fake-sonnet".to_owned(), Medium)
    );
    let state = r.client.project(id).unwrap();
    assert_eq!(rated(&state), Rated::NotConnected);
    assert_eq!(lead_range(&state), new_range);
    assert!(r.standin.received().is_empty());
    let words = choice_line(&r, id).await;
    assert_eq!(
        words,
        "Chose the mid tier, as the first message was not rated: fake-anthropic \u{b7} \
         fake-sonnet at medium effort for Lead to wake it"
    );

    connect(&r, DecisionProvider::Gemini).await;
    for (name, says, why) in [
        ("failed", Says::Fail(500), "answered 500"),
        (
            "slow",
            Says::Slow(Duration::from_secs(8)),
            "did not answer within 5 seconds",
        ),
    ] {
        r.standin.rate(says);
        let id = project_on(&r, name, OPENAI.0).await;
        let sent = Instant::now();
        assert_eq!(
            first_message(&r, id, "Build me a thing").await,
            ("fake-sol".to_owned(), Medium),
            "{name}"
        );
        assert!(
            sent.elapsed() < Duration::from_secs(8),
            "{name}: {:?}",
            sent.elapsed()
        );
        let state = r.client.project(id).unwrap();
        match rated(&state) {
            Rated::NoAnswer {
                call: Some(_),
                why: said,
            } => {
                assert!(said.contains(why), "{name}: {said}");
                assert!(!said.contains(KEY), "{name}: {said}");
            }
            other => panic!("{name}: {other:?}"),
        }
        assert_eq!(lead_range(&state), new_range, "{name}");
        assert_eq!(state.budget().unwrap().project.spent, Money::ZERO, "{name}");
    }
    r.daemon.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_range_the_builder_set_before_the_first_message_stays() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let mut r = rig().await;
    connect(&r, DecisionProvider::Gemini).await;
    r.standin.rate(Says::Rating {
        difficulty: "very_hard",
        confidence: 0.9,
    });
    let id = project_on(&r, "chosen", ANTHROPIC.0).await;
    let lead = r.client.project(id).unwrap().project().unwrap().lead;
    let chosen = EffortRange::new(Low, High).unwrap();
    r.client.set_effort_range(id, lead, chosen).await.unwrap();
    assert_eq!(
        first_message(&r, id, "Build an operating system").await,
        ("fake-opus".to_owned(), Low)
    );
    let state = r.client.project(id).unwrap();
    assert_eq!(lead_range(&state), chosen);
    assert_eq!(
        state.lead_rating().unwrap().difficulty(),
        Some(Difficulty::VeryHard)
    );
    r.daemon.terminate();
}

fn takes_up_tasks(name: &str, small: &str, mid: &str, top: &str) -> String {
    let s = script(name, small, mid, top);
    let models = &s[..s.find("[[turn]]").unwrap()];
    let ask = |request: &str, title: &str, section: &str| {
        let file = section.to_lowercase();
        format!(
            r#"
[[turn]]
when = {{ input_contains = "{request}" }}
steps = [
  {{ write = "specs/{file}.md", content = "{title}\n\n## {section}\n{request}.\n" }},
  {{ run = "git add specs && (git diff --cached --quiet || git -c user.name=Lead -c user.email=lead@example.invalid commit -qm '{section}')" }},
  {{ call = {{ raise_task = {{ title = "{title}", ask = "{request}", attachments = [], specs = ["specs/{file}.md#{file}"] }} }}, save = "work" }},
  {{ call = {{ start_task = {{ task = "{{{{work.task}}}}" }} }} }},
  {{ call = {{ post = {{ to = "lead", text = "{title}: where do I start?", attachments = [] }} }}, save = "question" }},
  {{ call = {{ wait = {{ task = "{{{{work.task}}}}", progress = {{ note = "Asked where to start.", done = 10 }} }} }} }},
]
"#
        )
    };
    format!(
        r##"{models}
[[turn]]
when = {{ input_contains = "Fix the typo" }}
steps = [
  {{ call = {{ raise_task = {{ title = "TYPO: fix it", ask = "TYPO: fix it.", attachments = [], specs = ["specs/request.md#request"] }} }}, save = "requested" }},
  {{ call = {{ start_task = {{ task = "{{{{requested.task}}}}" }} }} }},
  {{ call = {{ report = {{ task = "{{{{requested.task}}}}", outcome = "completed", summary = "The typo is fixed.", coverage = [{{ requirement = "Fix the typo", spec = "specs/request.md#request", met = true, how = "Corrected the draft." }}] }} }} }},
]
{os}{compiler}
[[turn]]
when = {{ input_contains = "Start at the beginning." }}
repeat = true
steps = [
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "Done.", coverage = [{{ requirement = "The kernel", spec = "specs/kernel.md#kernel", met = true, how = "booted it" }}, {{ requirement = "The compiler", spec = "specs/compiler.md#compiler", met = true, how = "compiled a file" }}] }} }} }},
]
"##,
        os = ask("Build an operating system", "Operating system", "Kernel"),
        compiler = ask("Build a compiler", "Compiler", "Compiler"),
    )
}

async fn held(r: &Rig, id: ProjectId, title: &'static str) -> TaskId {
    until(
        &r.client,
        id,
        "the project lead takes up the task",
        move |s| {
            let lead = s.project()?.lead;
            s.tasks().find_map(|t| match &t.state {
                TaskState::InProgress(a) if a.assignee == lead && t.task.title == title => {
                    Some(t.task.id)
                }
                _ => None,
            })
        },
    )
    .await
}

async fn answer_and_finish(r: &Rig, id: ProjectId, task: TaskId) {
    let question = until(&r.client, id, "the project lead asks", |s| {
        s.chat().iter().rev().find_map(|c| match c.item {
            ChatItem::Message(m) => s
                .message(m)
                .filter(|m| m.message.route == Route::LeadToBuilder)
                .filter(|m| m.message.body.ends_with("where do I start?"))
                .filter(|m| m.reply.is_none())
                .map(|m| m.message.id),
            _ => None,
        })
    })
    .await;
    r.client
        .send_chat(id, "Start at the beginning.", vec![], Some(question))
        .await
        .unwrap();
    until(&r.client, id, "the task is done", move |s| {
        matches!(s.task(task)?.state, TaskState::Done(..)).then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_new_builder_task_is_rated_while_the_picker_is_on_automatic() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let mut r = rig_on(|(name, [small, mid, top])| takes_up_tasks(name, small, mid, top)).await;
    connect(&r, DecisionProvider::Gemini).await;
    r.standin.rate(Says::Rating {
        difficulty: "easy",
        confidence: 0.9,
    });
    let id = project_on(&r, "tasks", ANTHROPIC.0).await;
    r.client
        .change_setting(
            id,
            SettingChange::Reflect {
                when: AutoTrigger::Accepted,
                on: false,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        first_message(&r, id, "Fix the typo").await,
        ("fake-sonnet".to_owned(), Low)
    );
    until(&r.client, id, "the first task is done", |s| {
        s.tasks()
            .find(|t| t.task.ask == "TYPO: fix it.")
            .filter(|t| matches!(t.state, TaskState::Done(..)))
            .map(|_| ())
    })
    .await;
    assert_eq!(
        ratings_asked(&r),
        1,
        "the first task is the first message's"
    );

    r.standin.rate(Says::Rating {
        difficulty: "very_hard",
        confidence: 0.8,
    });
    r.client
        .send_chat(id, "Build an operating system", vec![], None)
        .await
        .unwrap();
    let os = held(&r, id, "Operating system").await;
    let before: Vec<Lease> = lead_leases(&r, id).iter().map(|d| d.0).collect();
    answer_and_finish(&r, id, os).await;
    assert_eq!(ratings_asked(&r), 2, "the new task was rated");
    assert_eq!(ratings_recorded(&r, id).await, 2);
    let state = r.client.project(id).unwrap();
    let rating = state.lead_rating().unwrap();
    assert_eq!(rating.of, Rates::Task(os));
    assert_eq!(rating.difficulty(), Some(Difficulty::VeryHard));
    assert_eq!(lead_range(&state), EffortRange::new(Max, Max).unwrap());
    let (_, model, effort) = next_lead_lease(&r, id, &before).await;
    assert_eq!((model.as_str(), effort), ("fake-opus", Max));
    assert!(
        choice_line(&r, id)
            .await
            .contains("for a new task rated very hard"),
        "the Log says why"
    );

    let pick = ChatPick {
        model: None,
        effort: Some(Max),
        fix_subagents: false,
    };
    r.client
        .send_chat_with(id, "Build a compiler", vec![], None, Some(pick))
        .await
        .unwrap();
    let compiler = held(&r, id, "Compiler").await;
    answer_and_finish(&r, id, compiler).await;
    assert_eq!(
        ratings_asked(&r),
        2,
        "no rating while the picker holds a pick"
    );
    assert_eq!(ratings_recorded(&r, id).await, 2);
    r.daemon.terminate();
}

fn list(s: &x100_proto::Snapshot) -> Vec<Item> {
    Across::default().update(&s.projects, &s.daemon)
}

fn ratings_asked(r: &Rig) -> usize {
    r.standin
        .received()
        .iter()
        .filter(|q| q.is_rating())
        .count()
}

async fn until_asked(r: &Rig, n: usize) {
    let deadline = Instant::now() + WAIT;
    while ratings_asked(r) < n {
        assert!(Instant::now() < deadline, "the rating was never asked");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn ratings_recorded(r: &Rig, id: ProjectId) -> usize {
    log(&r.client, id)
        .await
        .iter()
        .filter(|e| matches!(e.event, ProjectEvent::LeadRated(_)))
        .count()
}

fn lead_of(r: &Rig, id: ProjectId) -> AgentId {
    r.client.project(id).unwrap().project().unwrap().lead
}

fn lead_leases(r: &Rig, id: ProjectId) -> Vec<(Lease, String, Effort)> {
    let p = r.client.project(id).unwrap();
    let lead = p.project().unwrap().lead;
    p.leases()
        .filter(|d| d.run.agent == lead)
        .map(|d| (d.lease, d.grant.model.0.clone(), d.grant.effort))
        .collect()
}

async fn next_lead_lease(r: &Rig, id: ProjectId, before: &[Lease]) -> (Lease, String, Effort) {
    let before = before.to_vec();
    r.client
        .wait_for(WAIT, move |s| {
            let p = s.projects.get(&id)?;
            let lead = p.project()?.lead;
            p.leases()
                .find(|d| d.run.agent == lead && !before.contains(&d.lease))
                .map(|d| (d.lease, d.grant.model.0.clone(), d.grant.effort))
        })
        .await
        .expect("the project lead starts a connection")
}

async fn until_rated(r: &Rig, id: ProjectId) {
    r.client
        .wait_for(WAIT, move |s| {
            s.projects.get(&id)?.lead_rating().map(|_| ())
        })
        .await
        .expect("the rating is recorded");
}

fn refusing(name: &str, small: &str, mid: &str, top: &str) -> String {
    let s = script(name, small, mid, top);
    let models = &s[..s.find("[[turn]]").unwrap()];
    format!("{models}[[turn]]\nrepeat = true\nsteps = [{{ fail = \"key_refused\" }}]\n")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lead_rated_hard_whose_only_top_tier_harness_is_blocked_waits_for_it_until_a_try_works() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let mut r = rig_on(|(name, [small, mid, top])| {
        let s = script(name, small, mid, top);
        if name != OPENAI.0 {
            return s;
        }
        let at = s.find(&format!("[[model]]\nmodel = \"{top}\"")).unwrap();
        let end = s.find("[[turn]]").unwrap();
        format!("{}{}", &s[..at], &s[end..])
    })
    .await;
    connect(&r, DecisionProvider::Gemini).await;
    r.standin.rate(Says::Rating {
        difficulty: "hard",
        confidence: 0.9,
    });
    let (anthropic, [a_small, a_mid, a_top]) = ANTHROPIC;
    let file = r.env.scripts.join(format!("{anthropic}.toml"));
    std::fs::write(&file, refusing(anthropic, a_small, a_mid, a_top)).unwrap();
    let id = create_project(&r.client, &r.env, "blocked-top").await;
    let lead = lead_of(&r, id);
    let blocked = harness_of(&r, anthropic);
    r.client
        .send_chat(id, "Build a compiler", vec![], None)
        .await
        .unwrap();

    let (why, items) = r
        .client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&id)?;
            match &p.agent(lead)?.state {
                AgentState::Waiting(Waiting::ForRoom(why))
                    if why.contains(&Incompatible::HarnessBlocked(blocked)) =>
                {
                    Some((why.clone(), list(s)))
                }
                _ => None,
            }
        })
        .await
        .expect("the project lead waits on the blocked harness");
    assert_eq!(RoomWait::of(&why), RoomWait::Harness, "{why:?}");
    assert!(
        !items
            .iter()
            .any(|i| i.waiting.key() == Key::Harness(blocked)
                || i.waiting.key() == Key::NoRoom(lead)),
        "a refused key needs no one while the daemon tries it: {items:#?}"
    );
    let tried: Vec<String> = lead_leases(&r, id).into_iter().map(|d| d.1).collect();
    assert_eq!(tried, [a_top], "the top tier only, never the mid tier");

    let state = r.client.project(id).unwrap();
    let daemon = r.client.with_state(|s| s.daemon.clone());
    let files = HashMap::new();
    let names = Names {
        project: &state,
        daemon: &daemon,
        files: &files,
    };
    let said = log(&r.client, id)
        .await
        .iter()
        .rev()
        .find(|e| {
            matches!(&e.event, ProjectEvent::Agent { agent, event: AgentEvent::NoRoom(_) }
                if *agent == lead)
        })
        .map(|e| line(e, &names).text)
        .expect("the wait is in the Log");
    assert!(said.starts_with("No connection fits Lead: "), "{said}");
    assert!(
        said.contains(&format!("{anthropic} is blocked until a try of it works")),
        "{said}"
    );
    let notice = format!(
        "{anthropic} is blocked, and the daemon tries it again by itself until a try works"
    );
    r.client
        .wait_for(WAIT, |s| {
            s.projects
                .get(&id)?
                .messages()
                .any(|m| {
                    m.message.route == Route::DaemonToBuilder
                        && m.message
                            .body
                            .starts_with("The project lead is waiting for a connection: ")
                        && m.message.body.contains(&notice)
                })
                .then_some(())
        })
        .await
        .unwrap_or_else(|_| {
            let chat: Vec<String> = r
                .client
                .project(id)
                .unwrap()
                .messages()
                .map(|m| m.message.body.clone())
                .collect();
            panic!("the chat names the harness: {chat:?}")
        });

    std::fs::write(&file, script(anthropic, a_small, a_mid, a_top)).unwrap();
    let since = r
        .client
        .with_state(|s| s.daemon.is_blocked(blocked).map(|b| b.since))
        .expect("still blocked");
    r.client
        .request(SetClock {
            at: since + Duration::from_secs(10),
        })
        .await
        .unwrap();
    let before: Vec<Lease> = lead_leases(&r, id).into_iter().map(|d| d.0).collect();
    let (_, model, effort) = next_lead_lease(&r, id, &before).await;
    assert_eq!((model.as_str(), effort), (a_top, Effort::High));
    r.client
        .wait_for(WAIT, |s| {
            (!list(s)
                .iter()
                .any(|i| i.waiting.key() == Key::Harness(blocked)))
            .then_some(())
        })
        .await
        .expect("the harness leaves the list");
    assert_eq!(ratings_asked(&r), 1);
    assert_eq!(ratings_recorded(&r, id).await, 1);
    r.daemon.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rated_effort_no_model_of_the_tier_offers_lists_the_lead_until_its_range_is_widened() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let mut r = rig_on(|(name, [small, mid, top])| {
        let s = script(name, small, mid, top);
        if name != OPENAI.0 {
            return s;
        }
        let at = s.find(&format!("model = \"{top}\"")).unwrap();
        let (head, tail) = s.split_at(at);
        let tail = tail.replacen(
            r#"efforts = ["low", "medium", "high", "max"]"#,
            r#"efforts = ["low", "medium", "high"]"#,
            1,
        );
        format!("{head}{tail}")
    })
    .await;
    connect(&r, DecisionProvider::Gemini).await;
    r.standin.rate(Says::Rating {
        difficulty: "very_hard",
        confidence: 0.9,
    });
    let id = project_on(&r, "no-max", OPENAI.0).await;
    let lead = lead_of(&r, id);
    r.client
        .send_chat(id, "Build an operating system", vec![], None)
        .await
        .unwrap();
    let item = r
        .client
        .wait_for(WAIT, |s| {
            list(s)
                .into_iter()
                .find(|i| i.waiting.key() == Key::NoRoom(lead))
        })
        .await
        .expect("the project lead is listed as stuck");
    let WaitingKind::Stuck {
        why: Stuck::NoRoom(why),
        ..
    } = item.waiting.kind
    else {
        panic!("{item:?}")
    };
    assert_eq!(
        why,
        [Incompatible::NoEffortInRange, Incompatible::NothingAllowed]
    );
    assert_eq!(RoomWait::of(&why), RoomWait::Setting);
    assert!(lead_leases(&r, id).is_empty(), "no connection started");

    r.client
        .set_effort_range(id, lead, EffortRange::new(High, Max).unwrap())
        .await
        .unwrap();
    let (_, model, effort) = next_lead_lease(&r, id, &[]).await;
    assert_eq!((model.as_str(), effort), (OPENAI.1[2], High));
    r.client
        .wait_for(WAIT, |s| {
            (!list(s).iter().any(|i| i.waiting.key() == Key::NoRoom(lead))).then_some(())
        })
        .await
        .expect("the item leaves");
    assert_eq!(ratings_asked(&r), 1);
    r.daemon.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_first_message_in_a_pause_is_rated_on_the_resume_and_a_pause_in_the_wait_holds_the_turn()
{
    if common::available::skip_without_sandbox() {
        return;
    }
    let mut r = rig().await;
    connect(&r, DecisionProvider::Gemini).await;
    let top = OPENAI.1[2];

    r.standin.rate(Says::Rating {
        difficulty: "hard",
        confidence: 0.9,
    });
    let id = project_on(&r, "paused-first", OPENAI.0).await;
    let lead = lead_of(&r, id);
    r.client
        .request(PauseProject { project: id })
        .await
        .unwrap();
    r.client
        .send_chat(id, "Build a compiler", vec![], None)
        .await
        .unwrap();
    r.client
        .wait_for(WAIT, move |s| {
            let a = s.projects.get(&id)?.agent(lead)?;
            a.inbox.waiting().next().map(|_| ())
        })
        .await
        .expect("the message reaches the project lead");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(ratings_asked(&r), 0, "no rating in a pause");
    assert!(lead_leases(&r, id).is_empty(), "no turn in a pause");
    r.client
        .request(ResumeProject { project: id })
        .await
        .unwrap();
    let (_, model, effort) = next_lead_lease(&r, id, &[]).await;
    assert_eq!((model.as_str(), effort), (top, High));
    assert_eq!(ratings_asked(&r), 1);
    assert_eq!(ratings_recorded(&r, id).await, 1);

    r.standin.rate(Says::RatingAfter {
        wait: Duration::from_secs(3),
        difficulty: "very_hard",
        confidence: 0.9,
    });
    let id = project_on(&r, "paused-in-wait", OPENAI.0).await;
    r.client
        .send_chat(id, "Build an operating system", vec![], None)
        .await
        .unwrap();
    until_asked(&r, 2).await;
    r.client
        .request(PauseProject { project: id })
        .await
        .unwrap();
    until_rated(&r, id).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(r.client.project(id).unwrap().is_paused());
    assert!(lead_leases(&r, id).is_empty(), "no turn in a pause");
    assert!(matches!(
        rated(&r.client.project(id).unwrap()),
        Rated::Answered {
            difficulty: Difficulty::VeryHard,
            ..
        }
    ));
    r.client
        .request(ResumeProject { project: id })
        .await
        .unwrap();
    let (_, model, effort) = next_lead_lease(&r, id, &[]).await;
    assert_eq!((model.as_str(), effort), (top, Max));
    assert_eq!(ratings_asked(&r), 2, "asked once for each project");
    assert_eq!(ratings_recorded(&r, id).await, 1);
    r.daemon.terminate();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_in_the_ratings_wait_or_just_after_it_loses_nothing_and_asks_once() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let mut r = rig().await;
    connect(&r, DecisionProvider::Gemini).await;
    let top = OPENAI.1[2];
    let slow = || Says::RatingAfter {
        wait: Duration::from_secs(3),
        difficulty: "hard",
        confidence: 0.9,
    };

    r.standin.rate(slow());
    let id = project_on(&r, "stopped-in-wait", OPENAI.0).await;
    let lead = lead_of(&r, id);
    r.client
        .send_chat(id, "Build a compiler", vec![], None)
        .await
        .unwrap();
    until_asked(&r, 1).await;
    let project_lead = StopTarget::Agent(lead);
    r.client
        .request(StopWork {
            project: id,
            target: project_lead,
        })
        .await
        .unwrap();
    until_rated(&r, id).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(
        lead_leases(&r, id).is_empty(),
        "no connection while stopped"
    );
    r.client
        .request(StartWorkAgain {
            project: id,
            target: project_lead,
        })
        .await
        .unwrap();
    let (_, model, effort) = next_lead_lease(&r, id, &[]).await;
    assert_eq!((model.as_str(), effort), (top, High));

    r.standin.rate(slow());
    let other = project_on(&r, "everything-in-wait", OPENAI.0).await;
    r.client
        .send_chat(other, "Build a compiler", vec![], None)
        .await
        .unwrap();
    until_asked(&r, 2).await;
    r.client.request(StopEverything {}).await.unwrap();
    until_rated(&r, other).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(r.client.project(other).unwrap().is_paused());
    assert!(
        lead_leases(&r, other).is_empty(),
        "no connection while stopped"
    );
    r.client
        .request(ResumeProject { project: other })
        .await
        .unwrap();
    let (_, model, effort) = next_lead_lease(&r, other, &[]).await;
    assert_eq!((model.as_str(), effort), (top, High));

    r.standin.rate(Says::Rating {
        difficulty: "hard",
        confidence: 0.9,
    });
    for everything in [false, true] {
        let name = if everything {
            "everything-after"
        } else {
            "stopped-after"
        };
        let id = project_on(&r, name, OPENAI.0).await;
        let lead = lead_of(&r, id);
        r.client
            .send_chat(id, "Build a compiler", vec![], None)
            .await
            .unwrap();
        let (first, model, effort) = next_lead_lease(&r, id, &[]).await;
        assert_eq!((model.as_str(), effort), (top, High), "{name}");
        let project_lead = StopTarget::Agent(lead);
        if everything {
            r.client.request(StopEverything {}).await.unwrap();
        } else {
            r.client
                .request(StopWork {
                    project: id,
                    target: project_lead,
                })
                .await
                .unwrap();
        }
        r.client
            .wait_for(WAIT, move |s| {
                let d = s.projects.get(&id)?.lease(first)?;
                (!d.state.is_live()).then_some(())
            })
            .await
            .expect("the project lead's connection ends");
        r.client
            .send_chat(id, "And another thing", vec![], None)
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(
            lead_leases(&r, id).len(),
            1,
            "{name}: no connection while stopped"
        );
        if everything {
            r.client
                .request(ResumeProject { project: id })
                .await
                .unwrap();
        } else {
            r.client
                .request(StartWorkAgain {
                    project: id,
                    target: project_lead,
                })
                .await
                .unwrap();
        }
        let (_, model, effort) = next_lead_lease(&r, id, &[first]).await;
        assert_eq!((model.as_str(), effort), (top, High), "{name}");
        assert_eq!(ratings_recorded(&r, id).await, 1, "{name}");
    }
    assert_eq!(ratings_asked(&r), 4, "asked once for each project");
    r.daemon.terminate();
}
