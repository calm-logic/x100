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

mod common;
mod standin;

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use common::{DaemonProc, Env, WAIT, ceo_driver, create_project};
use standin::{INPUT_TOKENS, Says, StandIn};
use x100_client::Client;
use x100_client::wording::{Names, line};
use x100_core::decision::DecisionProvider;
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::ProjectState;
use x100_core::harness::{HarnessKind, HarnessModel, OneOffPurpose, Tier};
use x100_core::id::{HarnessId, ProjectId};
use x100_core::ledger::{ChargeSource, Payer};
use x100_core::money::Money;
use x100_core::project::SettingChange;
use x100_core::rating::{Difficulty, Rated};
use x100_proto::{LogId, LogPage, Page, ReadLog};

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
    let env = Env::new();
    std::fs::remove_file(env.scripts.join("fake.toml")).unwrap();
    for (name, [small, mid, top]) in [ANTHROPIC, OPENAI] {
        let file = env.scripts.join(format!("{name}.toml"));
        std::fs::write(file, script(name, small, mid, top)).unwrap();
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
            let m = s.daemon.settings().decision_model?;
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

/// A new project that allows only `harness`'s models.
async fn project_on(r: &Rig, name: &str, harness: &str) -> ProjectId {
    let id = create_project(&r.client, &r.env, name).await;
    let keep = harness_of(r, harness);
    let others: Vec<HarnessModel> = r
        .client
        .project(id)
        .unwrap()
        .project()
        .unwrap()
        .settings
        .allowed
        .iter()
        .filter(|m| m.harness != keep)
        .cloned()
        .collect();
    for what in others {
        r.client
            .change_setting(
                id,
                SettingChange::Allow {
                    what,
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
            let message = state.chief_rating().unwrap().message;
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
                 at {} effort for Chief to wake it",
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
    let new_range = EffortRange::new(Low, Medium).unwrap();

    // No decision model: nothing is asked.
    let id = project_on(&r, "unrated", ANTHROPIC.0).await;
    assert_eq!(
        first_message(&r, id, "Build me a thing").await,
        ("fake-sonnet".to_owned(), Low)
    );
    let state = r.client.project(id).unwrap();
    assert_eq!(rated(&state), Rated::NotConnected);
    assert_eq!(chief_range(&state), new_range);
    assert!(r.standin.received().is_empty());
    let words = choice_line(&r, id).await;
    assert_eq!(
        words,
        "Chose the mid tier, as the first message was not rated: fake-anthropic \u{b7} \
         fake-sonnet at low effort for Chief to wake it"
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
            ("fake-sol".to_owned(), Low),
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
    let chosen = EffortRange::new(Medium, High).unwrap();
    r.client.set_effort_range(id, ceo, chosen).await.unwrap();
    assert_eq!(
        first_message(&r, id, "Build an operating system").await,
        ("fake-opus".to_owned(), Medium)
    );
    let state = r.client.project(id).unwrap();
    assert_eq!(chief_range(&state), chosen);
    assert_eq!(
        state.chief_rating().unwrap().difficulty(),
        Some(Difficulty::VeryHard)
    );
    r.daemon.terminate();
}
