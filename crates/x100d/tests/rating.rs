//! R5 through the daemon as a child process, on two fake harnesses whose models have different
//! names and the fake clock, with the stand-in for the decision models' APIs on loopback.
//!
//! - Scripted ratings of easy, medium, hard and very hard give the chief its first driver on the
//!   tier and at the effort the table states, on either harness, through each provider. The
//!   rating, its charge to the project and the key's use are in the log, the project's spend
//!   counts the charge, and the Log has one line naming the rating, the model, the effort and why.
//!   After a restart the chief keeps its tier and effort, and nothing is asked again.
//! - No decision model, a failed call and a call slower than the daemon waits each give the mid
//!   tier at the chief's range, and the chief's first turn starts.
//! - A range the builder set before the first message stays; the rating's tier still holds.
//!
//! Where the rating meets R8's list, pause and stop:
//!
//! - A chief rated hard whose only top-tier harness is blocked waits for it, as for a cool-off,
//!   and does not drop to the mid tier the builder also allows. The harness is listed, the wait
//!   is the harness's, and the Log and the chat say why. Mended, the chief starts on the top tier.
//! - A rated effort no allowed model of the tier offers lists the chief as stuck until the
//!   builder widens its range.
//! - A first message written in a pause is rated only on the resume, once. A pause, a stop of
//!   the chief or Stop everything that lands while the rating is asked keeps the rating, asks it
//!   once, and holds the chief's turn until the resume or the start again; one just after it ends
//!   the chief's driver, and its next driver is on the rated tier and effort.

mod common;
mod standin;

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use common::{DaemonProc, Env, WAIT, ceo_driver, create_project, until};
use standin::{INPUT_TOKENS, Says, StandIn};
use x100_client::Client;
use x100_client::waiting::{Across, Item};
use x100_client::wording::{Names, line};
use x100_core::agent::{AgentEvent, AgentState, Waiting};
use x100_core::control::StopTarget;
use x100_core::decision::DecisionProvider;
use x100_core::driver::{DriverWait, Incompatible};
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::{ChatItem, Key, ProjectState, Stuck, WaitingKind};
use x100_core::harness::{HarnessKind, OneOffPurpose, Tier};
use x100_core::id::{AgentId, DriverId, HarnessId, ProjectId, TaskId};
use x100_core::ledger::{ChargeSource, Payer};
use x100_core::message::{ChatPick, Route};
use x100_core::money::Money;
use x100_core::project::SettingChange;
use x100_core::rating::{Difficulty, Rated, Rates};
use x100_core::signal::AutoTrigger;
use x100_core::task::TaskState;
use x100_proto::{
    LogId, LogPage, Page, PauseProject, ReadLog, ResumeProject, SetClock, StartWorkAgain,
    StopEverything, StopWork,
};

use Effort::*;

/// Invented for this test; it opens nothing anywhere.
const KEY: &str = "dm-test-key-5e2b8d1c7a4f9036b1e2";

/// A harness's three tiers under names of its own, every effort offered, and a chief that answers
/// the builder.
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
  {{ call = {{ message = {{ to = "builder", body = "heard", attachments = [], in_reply_to = "{{{{input:Message}}}}" }} }} }},
]

[[turn]]
repeat = true
steps = [{{ text = "noted" }}]
"#
    )
}

/// Each harness's models, small, mid and top.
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

/// A rig whose harnesses' scripts `script` writes, before the daemon reads their catalogues.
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

/// A daemon with the providers' hosts sent to the stand-in.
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

/// A new project that allows only `harness`.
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

/// Sends the builder's first message and waits for the chief's first driver.
async fn first_message(r: &Rig, id: ProjectId, body: &str) -> (String, Effort) {
    r.client.send_chat(id, body, vec![], None).await.unwrap();
    let d = r
        .client
        .wait_for(WAIT, move |s| {
            ceo_driver(s.projects.get(&id)?).map(|d| d.driver.clone())
        })
        .await
        .expect("the chief's first driver starts");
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

/// The Log's line for the chief's first driver, as the app and the terminal interface show it.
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
        .first_rated_driver()
        .expect("a driver after the rating");
    log(&r.client, id)
        .await
        .iter()
        .find(|e| matches!(&e.event, ProjectEvent::DriverStarted(d) if d.id == first))
        .map(|e| line(e, &names).text)
        .expect("the driver's start is in the log")
}

fn rated(state: &ProjectState) -> Rated {
    state.chief_rating().expect("rated").rated.clone()
}

fn chief_range(state: &ProjectState) -> EffortRange {
    let p = state.project().unwrap();
    p.team.effort(p.ceo).unwrap()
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
                chief_range(&state),
                EffortRange::new(effort, effort).unwrap()
            );

            // The call, its charge to the project, the key's use for the chief, and the spend.
            let events: Vec<ProjectEvent> = log(&r.client, id)
                .await
                .into_iter()
                .map(|e| e.event)
                .collect();
            let Rates::Message(message) = state.chief_rating().unwrap().of else {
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
            let ceo = state.project().unwrap().ceo;
            assert!(events.iter().any(|e| matches!(e,
                ProjectEvent::CredentialUsed(u) if u.agent == ceo && u.driver.is_none())));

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

    // The rating is in the log, so a restarted daemon keeps it and asks nothing again.
    let (id, model, effort) = last.unwrap();
    let asked = r.standin.received().len();
    let before: Vec<_> = r
        .client
        .project(id)
        .unwrap()
        .drivers()
        .map(|d| d.driver.id)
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
            ceo_driver(p)
                .filter(|d| !before.contains(&d.driver.id))
                .map(|d| d.driver.clone())
        })
        .await
        .unwrap_or_else(|e| {
            let p = r.client.project(id).unwrap();
            let ceo = p.project().unwrap().ceo;
            panic!(
                "the chief did not start again ({e:?}): {:?} {:?}",
                p.agent(ceo).map(|a| (&a.state, a.inbox.waiting().count())),
                p.drivers()
                    .map(|d| (&d.driver.model, &d.state))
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
async fn without_an_answer_the_chief_gets_the_mid_tier_at_its_range_and_starts() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let mut r = rig().await;
    let new_range = EffortRange::new(Medium, High).unwrap();

    // No decision model: nothing is asked.
    let id = project_on(&r, "unrated", ANTHROPIC.0).await;
    assert_eq!(
        first_message(&r, id, "Build me a thing").await,
        ("fake-sonnet".to_owned(), Medium)
    );
    let state = r.client.project(id).unwrap();
    assert_eq!(rated(&state), Rated::NotConnected);
    assert_eq!(chief_range(&state), new_range);
    assert!(r.standin.received().is_empty());
    let words = choice_line(&r, id).await;
    assert_eq!(
        words,
        "Chose the mid tier, as the first message was not rated: fake-anthropic \u{b7} \
         fake-sonnet at medium effort for Lead to wake it"
    );

    // A call that fails, and one slower than the daemon waits.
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
        assert_eq!(chief_range(&state), new_range, "{name}");
        // No input was counted, so nothing was charged.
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
    let ceo = r.client.project(id).unwrap().project().unwrap().ceo;
    let chosen = EffortRange::new(Low, High).unwrap();
    r.client.set_effort_range(id, ceo, chosen).await.unwrap();
    assert_eq!(
        first_message(&r, id, "Build an operating system").await,
        ("fake-opus".to_owned(), Low)
    );
    let state = r.client.project(id).unwrap();
    assert_eq!(chief_range(&state), chosen);
    assert_eq!(
        state.chief_rating().unwrap().difficulty(),
        Some(Difficulty::VeryHard)
    );
    r.daemon.terminate();
}

/// `script`'s models, with a chief that sets the project up on the first message, then opens each
/// later request as the builder's task, asks the builder one question in it, and reports once
/// answered.
fn takes_up_tasks(name: &str, small: &str, mid: &str, top: &str) -> String {
    let s = script(name, small, mid, top);
    let models = &s[..s.find("[[turn]]").unwrap()];
    let ask = |request: &str, title: &str, section: &str| {
        format!(
            r#"
[[turn]]
when = {{ input_contains = "{request}" }}
steps = [
  {{ call = {{ raise_task = {{ title = "{title}", ask = "{request}", attachments = [], serves = {{ spec = "brd", section = "{section}" }} }} }}, save = "work" }},
  {{ call = {{ start_task = {{ task = "{{{{work.task}}}}" }} }} }},
  {{ call = {{ message = {{ to = "builder", body = "{title}: where do I start?", attachments = [] }} }}, save = "question" }},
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
  {{ call = {{ write_spec = {{ spec = "brd", status = "draft", body = "Business requirements\n## Request\nFixes things." }} }} }},
  {{ call = {{ raise_task = {{ title = "TYPO: fix it", ask = "TYPO: fix it.", attachments = [], serves = {{ spec = "brd", section = "Request" }} }} }}, save = "requested" }},
  {{ call = {{ start_task = {{ task = "{{{{requested.task}}}}" }} }} }},
  {{ call = {{ write_spec = {{ spec = "brd", status = "draft", body = "# Typo\n## Kernel\nAn OS.\n## Compiler\nA compiler." }} }} }},
  {{ call = {{ report = {{ task = "{{{{requested.task}}}}", outcome = "completed", summary = "The typo is fixed.", coverage = [{{ requirement = "Fix the typo", spec = "BRD: Request", met = true, how = "Corrected the draft." }}] }} }} }},
]
{os}{compiler}
[[turn]]
when = {{ input_contains = "Start at the beginning." }}
repeat = true
steps = [
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "Done.", coverage = [{{ requirement = "The kernel", spec = "BRD: Kernel", met = true, how = "booted it" }}, {{ requirement = "The compiler", spec = "BRD: Compiler", met = true, how = "compiled a file" }}] }} }} }},
]
"##,
        os = ask("Build an operating system", "Operating system", "Kernel"),
        compiler = ask("Build a compiler", "Compiler", "Compiler"),
    )
}

/// The task titled `title`, once the chief holds it.
async fn held(r: &Rig, id: ProjectId, title: &'static str) -> TaskId {
    until(&r.client, id, "the chief takes up the task", move |s| {
        let ceo = s.project()?.ceo;
        s.tasks().find_map(|t| match &t.state {
            TaskState::InProgress(a) if a.assignee == ceo && t.task.title == title => {
                Some(t.task.id)
            }
            _ => None,
        })
    })
    .await
}

/// Answers the chief's question in `task`, and waits for the task to be done.
async fn answer_and_finish(r: &Rig, id: ProjectId, task: TaskId) {
    let question = until(&r.client, id, "the chief asks", |s| {
        s.chat().iter().rev().find_map(|c| match c.item {
            ChatItem::Message(m) => s
                .message(m)
                .filter(|m| m.message.route == Route::CeoToBuilder)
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

/// The owner's decision of 2026-11-28: each new task of the builder's is rated before the chief's
/// turn on it, not only the first message, and only while the chat's picker is on Automatic. The
/// first task, the first message's own request, is not rated again.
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
    // The script has no reflection's turns.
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

    // A new task, rated very hard: the chief's turn on it runs on the top tier at Max.
    r.standin.rate(Says::Rating {
        difficulty: "very_hard",
        confidence: 0.8,
    });
    r.client
        .send_chat(id, "Build an operating system", vec![], None)
        .await
        .unwrap();
    let os = held(&r, id, "Operating system").await;
    let before: Vec<DriverId> = chief_drivers(&r, id).iter().map(|d| d.0).collect();
    answer_and_finish(&r, id, os).await;
    assert_eq!(ratings_asked(&r), 2, "the new task was rated");
    assert_eq!(ratings_recorded(&r, id).await, 2);
    let state = r.client.project(id).unwrap();
    let rating = state.chief_rating().unwrap();
    assert_eq!(rating.of, Rates::Task(os));
    assert_eq!(rating.difficulty(), Some(Difficulty::VeryHard));
    assert_eq!(chief_range(&state), EffortRange::new(Max, Max).unwrap());
    let (_, model, effort) = next_chief_driver(&r, id, &before).await;
    assert_eq!((model.as_str(), effort), ("fake-opus", Max));
    assert!(
        choice_line(&r, id)
            .await
            .contains("for a new task rated very hard"),
        "the Log says why"
    );

    // With a pick in the chat, the pick decides and nothing is asked.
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

/// The ratings the stand-in has been asked, by any project.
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

/// The `ChiefRated` events in the project's log.
async fn ratings_recorded(r: &Rig, id: ProjectId) -> usize {
    log(&r.client, id)
        .await
        .iter()
        .filter(|e| matches!(e.event, ProjectEvent::ChiefRated(_)))
        .count()
}

fn chief_of(r: &Rig, id: ProjectId) -> AgentId {
    r.client.project(id).unwrap().project().unwrap().ceo
}

/// Every driver the chief has had, its model and effort.
fn chief_drivers(r: &Rig, id: ProjectId) -> Vec<(DriverId, String, Effort)> {
    let p = r.client.project(id).unwrap();
    let ceo = p.project().unwrap().ceo;
    p.drivers()
        .filter(|d| d.driver.agent == ceo)
        .map(|d| (d.driver.id, d.driver.model.0.clone(), d.driver.effort))
        .collect()
}

/// The chief's next driver after those in `before`, its model and effort.
async fn next_chief_driver(
    r: &Rig,
    id: ProjectId,
    before: &[DriverId],
) -> (DriverId, String, Effort) {
    let before = before.to_vec();
    r.client
        .wait_for(WAIT, move |s| {
            let p = s.projects.get(&id)?;
            let ceo = p.project()?.ceo;
            p.drivers()
                .find(|d| d.driver.agent == ceo && !before.contains(&d.driver.id))
                .map(|d| (d.driver.id, d.driver.model.0.clone(), d.driver.effort))
        })
        .await
        .expect("the chief starts a driver")
}

/// The rating is recorded, whatever the project's state.
async fn until_rated(r: &Rig, id: ProjectId) {
    r.client
        .wait_for(WAIT, move |s| {
            s.projects.get(&id)?.chief_rating().map(|_| ())
        })
        .await
        .expect("the rating is recorded");
}

/// `script` with every turn replaced by the provider refusing its key.
fn refusing(name: &str, small: &str, mid: &str, top: &str) -> String {
    let s = script(name, small, mid, top);
    let models = &s[..s.find("[[turn]]").unwrap()];
    format!("{models}[[turn]]\nrepeat = true\nsteps = [{{ fail = \"key_refused\" }}]\n")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chief_rated_hard_whose_only_top_tier_harness_is_blocked_waits_for_it_until_a_try_works()
{
    if common::available::skip_without_sandbox() {
        return;
    }
    // The top tier on one harness; the other offers nothing above the mid tier.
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
    let ceo = chief_of(&r, id);
    let blocked = harness_of(&r, anthropic);
    r.client
        .send_chat(id, "Build a compiler", vec![], None)
        .await
        .unwrap();

    // The top tier's harness refuses its key and is blocked. The chief waits for it, read from
    // the same state as the list.
    let (why, items) = r
        .client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&id)?;
            match &p.agent(ceo)?.state {
                AgentState::Waiting(Waiting::ForDriver(why))
                    if why.contains(&Incompatible::HarnessBlocked(blocked)) =>
                {
                    Some((why.clone(), list(s)))
                }
                _ => None,
            }
        })
        .await
        .expect("the chief waits on the blocked harness");
    assert_eq!(DriverWait::of(&why), DriverWait::Harness, "{why:?}");
    assert!(
        !items
            .iter()
            .any(|i| i.waiting.key() == Key::Harness(blocked)
                || i.waiting.key() == Key::NoDriver(ceo)),
        "a refused key needs no one while the daemon tries it: {items:#?}"
    );
    let tried: Vec<String> = chief_drivers(&r, id).into_iter().map(|d| d.1).collect();
    assert_eq!(tried, [a_top], "the top tier only, never the mid tier");

    // The Log says why the chief has no driver, and the chat names the harness.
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
            matches!(&e.event, ProjectEvent::Agent { agent, event: AgentEvent::NoDriver(_) }
                if *agent == ceo)
        })
        .map(|e| line(e, &names).text)
        .expect("the wait is in the Log");
    assert!(said.starts_with("No driver fits Lead: "), "{said}");
    assert!(
        said.contains(&format!("{anthropic} is blocked until a try of it works")),
        "{said}"
    );
    // The notice comes in the same append as the wait, after it, so the client's copy is waited on.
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
                            .starts_with("The project lead is waiting for a driver: ")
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

    // The key works again, and the daemon's first try finds it: the chief starts on the top tier
    // at the rated effort, and nothing is asked again.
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
    let before: Vec<DriverId> = chief_drivers(&r, id).into_iter().map(|d| d.0).collect();
    let (_, model, effort) = next_chief_driver(&r, id, &before).await;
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
async fn a_rated_effort_no_model_of_the_tier_offers_lists_the_chief_until_its_range_is_widened() {
    if common::available::skip_without_sandbox() {
        return;
    }
    // OpenAI's top model offers no Max.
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
    let ceo = chief_of(&r, id);
    r.client
        .send_chat(id, "Build an operating system", vec![], None)
        .await
        .unwrap();
    let item = r
        .client
        .wait_for(WAIT, |s| {
            list(s)
                .into_iter()
                .find(|i| i.waiting.key() == Key::NoDriver(ceo))
        })
        .await
        .expect("the chief is listed as stuck");
    let WaitingKind::Stuck {
        why: Stuck::NoDriver(why),
        ..
    } = item.waiting.kind
    else {
        panic!("{item:?}")
    };
    // OpenAI's top model offers no Max, and Anthropic's is not allowed.
    assert_eq!(
        why,
        [Incompatible::NoEffortInRange, Incompatible::NothingAllowed]
    );
    assert_eq!(DriverWait::of(&why), DriverWait::Setting);
    assert!(chief_drivers(&r, id).is_empty(), "no driver started");

    // The builder widens the chief's range: it starts on the top tier, and leaves the list.
    r.client
        .set_effort_range(id, ceo, EffortRange::new(High, Max).unwrap())
        .await
        .unwrap();
    let (_, model, effort) = next_chief_driver(&r, id, &[]).await;
    assert_eq!((model.as_str(), effort), (OPENAI.1[2], High));
    r.client
        .wait_for(WAIT, |s| {
            (!list(s)
                .iter()
                .any(|i| i.waiting.key() == Key::NoDriver(ceo)))
            .then_some(())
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

    // Written in a pause: nothing is asked until the resume, then the rating is asked once and
    // the chief starts on it.
    r.standin.rate(Says::Rating {
        difficulty: "hard",
        confidence: 0.9,
    });
    let id = project_on(&r, "paused-first", OPENAI.0).await;
    let ceo = chief_of(&r, id);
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
            let a = s.projects.get(&id)?.agent(ceo)?;
            a.inbox.waiting().next().map(|_| ())
        })
        .await
        .expect("the message reaches the chief");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(ratings_asked(&r), 0, "no rating in a pause");
    assert!(chief_drivers(&r, id).is_empty(), "no turn in a pause");
    r.client
        .request(ResumeProject { project: id })
        .await
        .unwrap();
    let (_, model, effort) = next_chief_driver(&r, id, &[]).await;
    assert_eq!((model.as_str(), effort), (top, High));
    assert_eq!(ratings_asked(&r), 1);
    assert_eq!(ratings_recorded(&r, id).await, 1);

    // A pause that lands while the rating is asked: the call in flight is kept and recorded, and
    // the chief's turn waits for the resume, on the rating, with nothing asked again.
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
    assert!(chief_drivers(&r, id).is_empty(), "no turn in a pause");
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
    let (_, model, effort) = next_chief_driver(&r, id, &[]).await;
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

    // Stopping the chief while its rating is asked: the rating is kept, no driver starts while
    // it is stopped, and started again it starts on the rating.
    r.standin.rate(slow());
    let id = project_on(&r, "stopped-in-wait", OPENAI.0).await;
    let ceo = chief_of(&r, id);
    r.client
        .send_chat(id, "Build a compiler", vec![], None)
        .await
        .unwrap();
    until_asked(&r, 1).await;
    let chief = StopTarget::Agent(ceo);
    r.client
        .request(StopWork {
            project: id,
            target: chief,
        })
        .await
        .unwrap();
    until_rated(&r, id).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(chief_drivers(&r, id).is_empty(), "no driver while stopped");
    r.client
        .request(StartWorkAgain {
            project: id,
            target: chief,
        })
        .await
        .unwrap();
    let (_, model, effort) = next_chief_driver(&r, id, &[]).await;
    assert_eq!((model.as_str(), effort), (top, High));

    // Stop everything while another project's rating is asked: the same, from the resume.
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
        chief_drivers(&r, other).is_empty(),
        "no driver while stopped"
    );
    r.client
        .request(ResumeProject { project: other })
        .await
        .unwrap();
    let (_, model, effort) = next_chief_driver(&r, other, &[]).await;
    assert_eq!((model.as_str(), effort), (top, High));

    // Just after the rating, with the chief's first driver started: stopping the chief or
    // stopping everything ends it, and the chief's next driver is on the rating again.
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
        let ceo = chief_of(&r, id);
        r.client
            .send_chat(id, "Build a compiler", vec![], None)
            .await
            .unwrap();
        let (first, model, effort) = next_chief_driver(&r, id, &[]).await;
        assert_eq!((model.as_str(), effort), (top, High), "{name}");
        let chief = StopTarget::Agent(ceo);
        if everything {
            r.client.request(StopEverything {}).await.unwrap();
        } else {
            r.client
                .request(StopWork {
                    project: id,
                    target: chief,
                })
                .await
                .unwrap();
        }
        r.client
            .wait_for(WAIT, move |s| {
                let d = s.projects.get(&id)?.driver(first)?;
                (!d.state.is_live()).then_some(())
            })
            .await
            .expect("the chief's driver ends");
        r.client
            .send_chat(id, "And another thing", vec![], None)
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(
            chief_drivers(&r, id).len(),
            1,
            "{name}: no driver while stopped"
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
                    target: chief,
                })
                .await
                .unwrap();
        }
        let (_, model, effort) = next_chief_driver(&r, id, &[first]).await;
        assert_eq!((model.as_str(), effort), (top, High), "{name}");
        assert_eq!(ratings_recorded(&r, id).await, 1, "{name}");
    }
    assert_eq!(ratings_asked(&r), 4, "asked once for each project");
    r.daemon.terminate();
}
