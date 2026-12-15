mod common;
#[path = "handoff/rig.rs"]
mod rig;

use std::time::Duration;

use common::WAIT;
use common::cards::{cards, need, until_card, until_settled};
use rig::*;
use x100_client::waiting::{self, Open};
use x100_core::agent::{AgentState, Waiting};
use x100_core::event::{DaemonEvent, Envelope};
use x100_core::fold::{Key, ProjectState, Stuck, WaitingKind};
use x100_core::harness::KEY_REFUSED_LIMIT;
use x100_core::harness::{Blocked, HarnessKind};
use x100_core::id::HarnessId;
use x100_core::job::{JobState, ProjectJob, ProjectRoutine};
use x100_core::need::How;
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::run::{Failure, Incompatible};
use x100_core::time::Timestamp;
use x100_proto::{ChangeProjectSetting, LogId, LogPage, Page, ReadLog};

const ANSWER: &str = r#"
[[turn]]
when = { input_contains = "A message from the builder." }
repeat = true
steps = [
  { call = { post = { to = "lead", text = "Heard.", attachments = [] } } },
]
"#;

fn fail(how: &str) -> String {
    format!(
        r#"
[[turn]]
when = {{ input_contains = "A message from the builder." }}
repeat = true
steps = [{{ fail = "{how}" }}]
"#
    )
}

fn harness_of(rig: &Rig, provider: &str) -> HarnessId {
    rig.client.with_state(|s| {
        s.daemon
            .harnesses()
            .find(|h| {
                h.kind
                    == HarnessKind::Custom {
                        name: provider.into(),
                    }
            })
            .map(|h| h.id)
            .expect("the provider's harness is registered")
    })
}

async fn disallow(rig: &Rig, provider: &str) {
    let harness = harness_of(rig, provider);
    assert!(
        rig.state()
            .project()
            .unwrap()
            .settings
            .allowed
            .contains(&harness)
    );
    rig.client
        .request(ChangeProjectSetting {
            project: rig.project,
            change: SettingChange::Allow {
                harness,
                allowed: false,
            },
        })
        .await
        .unwrap();
}

type Item = (x100_core::id::ProjectId, x100_core::fold::Waiting);

fn list(s: &x100_proto::Snapshot) -> Vec<Item> {
    s.projects
        .iter()
        .flat_map(|(id, p)| waiting::open(p, &s.daemon).into_iter().map(|w| (*id, w)))
        .collect()
}

fn added(rig: &Rig, watch: &mut Open) -> Vec<Item> {
    rig.client
        .with_state(|s| watch.update(&s.projects, &s.daemon))
}

async fn listed_while(
    rig: &Rig,
    what: &str,
    f: impl Fn(&[Incompatible]) -> bool,
) -> (Vec<Incompatible>, Vec<Item>) {
    let (project, lead) = (rig.project, rig.lead);
    rig.client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&project)?;
            match &p.agent(lead)?.state {
                AgentState::Waiting(Waiting::ForRoom(why)) if f(why) => {
                    Some((why.clone(), list(s)))
                }
                _ => None,
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out until {what}: {:?}", rig.state().agent(lead)))
}

async fn until_listed<T>(rig: &Rig, what: &str, f: impl Fn(&[Item]) -> Option<T>) -> T {
    rig.client
        .wait_for(WAIT, |s| f(&list(s)))
        .await
        .unwrap_or_else(|_| panic!("timed out until {what}: {:#?}", rig.client.with_state(list)))
}

async fn gone(rig: &Rig, what: &str, key: Key) {
    until_listed(rig, what, |items| {
        (!items.iter().any(|i| i.1.key() == key)).then_some(())
    })
    .await
}

fn has(why: &[Incompatible], f: impl Fn(&Incompatible) -> bool) -> bool {
    why.iter().any(f)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn work_that_clears_by_itself_is_not_listed_though_a_harness_is_disallowed() {
    let rig = Rig::start_on("queued", &fail("rate_limited"), ANSWER, args).await;
    disallow(&rig, DEAR).await;
    let mut watch = Open::default();
    added(&rig, &mut watch);

    rig.client
        .send_chat(rig.project, "Hello.", vec![], None)
        .await
        .unwrap();
    let (why, items) = listed_while(&rig, "the project lead waits on a cool-off", |why| {
        has(why, |w| matches!(w, Incompatible::CoolingOff(_)))
    })
    .await;
    assert!(has(&why, |w| *w == Incompatible::NothingAllowed), "{why:?}");
    assert!(items.is_empty(), "a cool-off clears by itself: {items:#?}");
    assert!(added(&rig, &mut watch).is_empty(), "nothing to notify");

    write_turns(
        &rig.env,
        CHEAP,
        r#"
[[turn]]
when = { input_contains = "A message from the builder." }
repeat = true
steps = [
  { windows = [{ name = "5-hour", used = 98, resets_in_secs = 3600 }] },
  { call = { post = { to = "lead", text = "Heard.", attachments = [] } } },
]
"#,
    );
    rig.clock_to(START + Duration::from_secs(11 * 60)).await;
    rig.until("the project lead's turn ends", |p| {
        (p.agent(rig.lead)?.state == AgentState::Idle && chat_says_any(p, "Heard.")).then_some(())
    })
    .await;
    rig.client
        .send_chat(rig.project, "Again.", vec![], None)
        .await
        .unwrap();
    let (why, items) = listed_while(&rig, "the project lead waits on the window", |why| {
        has(why, |w| matches!(w, Incompatible::Allowance { .. }))
    })
    .await;
    assert!(has(&why, |w| *w == Incompatible::NothingAllowed), "{why:?}");
    assert!(items.is_empty(), "a window resets by itself: {items:#?}");
    assert!(added(&rig, &mut watch).is_empty(), "nothing to notify");
    rig.finish().await;
}

fn chat_says_any(p: &ProjectState, words: &str) -> bool {
    p.messages().any(|m| m.message.body.contains(words))
}

async fn daemon_log(rig: &Rig) -> Vec<Envelope<DaemonEvent>> {
    match rig
        .client
        .request(ReadLog {
            log: LogId::Daemon,
            page: Page::OldestFirst {
                after: None,
                limit: 10_000,
            },
        })
        .await
        .unwrap()
    {
        LogPage::Daemon { events } => events,
        LogPage::Project { .. } => unreachable!(),
    }
}

async fn told(rig: &Rig, harness: HarnessId) -> (usize, usize, Vec<Actor>) {
    let log = daemon_log(rig).await;
    let blocked = log
        .iter()
        .filter(
            |e| matches!(e.event, DaemonEvent::HarnessBlocked { harness: h, .. } if h == harness),
        )
        .count();
    let still = log
        .iter()
        .filter(
            |e| matches!(e.event, DaemonEvent::HarnessStillBlocked { harness: h } if h == harness),
        )
        .count();
    let unblocked = log
        .iter()
        .filter(|e| matches!(e.event, DaemonEvent::HarnessUnblocked { harness: h } if h == harness))
        .map(|e| e.by)
        .collect();
    (blocked, still, unblocked)
}

fn blocked_since(rig: &Rig, harness: HarnessId) -> Timestamp {
    rig.client
        .with_state(|s| s.daemon.is_blocked(harness).map(|b| b.since))
        .expect("blocked")
}

async fn tried(rig: &Rig, n: usize) {
    rig.until(&format!("the project lead had {n} connections"), |p| {
        let leases: Vec<_> = p.leases().filter(|d| d.run.agent == rig.lead).collect();
        (leases.len() == n && leases.iter().all(|d| !d.state.is_live())).then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_refused_once_is_tried_again_and_cleared_with_no_one_and_the_lead_starts() {
    let refused = fail("key_refused");
    let rig = Rig::start_on("refused-once", &refused, &refused, args).await;
    let (cheap, dear) = (harness_of(&rig, CHEAP), harness_of(&rig, DEAR));
    let mut watch = Open::default();
    added(&rig, &mut watch);
    rig.client
        .send_chat(rig.project, "Hello.", vec![], None)
        .await
        .unwrap();
    let (why, items) = listed_while(&rig, "the project lead waits on both harnesses", |why| {
        why.len() == 2
            && why
                .iter()
                .all(|w| matches!(w, Incompatible::HarnessBlocked(_)))
    })
    .await;
    assert_eq!(why.len(), 2, "{why:?}");
    assert!(
        items.is_empty(),
        "a refused key needs no one yet: {items:#?}"
    );
    assert!(added(&rig, &mut watch).is_empty(), "nothing to notify");
    assert_eq!(rig.leases_of(rig.lead).len(), 2, "each refused once");

    write_turns(&rig.env, CHEAP, ANSWER);
    let since = blocked_since(&rig, cheap);
    rig.clock_to(since + Duration::from_secs(9)).await;
    assert_eq!(rig.leases_of(rig.lead).len(), 2, "no try before it is due");
    rig.clock_to(since + Duration::from_secs(10)).await;
    rig.until("the project lead reads the message and answers", |p| {
        chat_says_any(p, "Heard.").then_some(())
    })
    .await;
    rig.client
        .wait_for(WAIT, |s| s.daemon.is_blocked(cheap).is_none().then_some(()))
        .await
        .expect("the daemon clears the block");
    assert_eq!(told(&rig, cheap).await, (1, 0, vec![Actor::Daemon]));
    let items = rig.client.with_state(list);
    assert!(items.is_empty(), "{items:#?}");
    assert!(
        added(&rig, &mut watch).is_empty(),
        "nothing was ever notified"
    );
    assert!(
        rig.client
            .with_state(|s| s.daemon.is_blocked(dear).is_some())
    );
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refusal_that_persists_reaches_the_builder_after_the_limit_and_clears_by_itself() {
    const AFTER_THE_FOURTH_FAILED_TRY: Duration = Duration::from_secs(160);
    let refused = fail("key_refused");
    let rig = Rig::start_on("refused", &refused, &refused, args).await;
    let (cheap, dear) = (harness_of(&rig, CHEAP), harness_of(&rig, DEAR));
    let mut watch = Open::default();
    added(&rig, &mut watch);
    rig.client
        .send_chat(rig.project, "Hello.", vec![], None)
        .await
        .unwrap();
    tried(&rig, 2).await;
    let since = blocked_since(&rig, cheap);
    assert_eq!(blocked_since(&rig, dear), since);

    let mut n = 2;
    for at in [10, 30, 70] {
        rig.clock_to(since + Duration::from_secs(at)).await;
        n += 2;
        tried(&rig, n).await;
    }
    let items = rig.client.with_state(list);
    assert!(
        items.is_empty(),
        "within the limit no one is needed: {items:#?}"
    );
    assert_eq!(told(&rig, cheap).await, (1, 0, vec![]), "no line per try");

    rig.clock_to(since + KEY_REFUSED_LIMIT).await;
    n += 2;
    tried(&rig, n).await;
    let items = until_listed(&rig, "both harnesses are listed", |items| {
        (items.len() == 2).then(|| items.to_vec())
    })
    .await;
    let added = added(&rig, &mut watch);
    assert_eq!(added.len(), 2, "each is notified: {added:#?}");
    for harness in [cheap, dear] {
        let item = items
            .iter()
            .find(|i| i.1.key() == Key::Harness(harness))
            .expect("listed");
        assert!(matches!(
            item.1.kind,
            WaitingKind::Harness {
                harness: h,
                why: Blocked::KeyRefused,
                ..
            } if h == harness
        ));
        assert!(item.1.acts().is_empty(), "nothing to press");
    }
    let said = rig
        .client
        .with_state(|s| waiting::notification(&s.projects[&items[0].0], &s.daemon, &items[0].1));
    assert!(said.1.contains("still refuses its key"), "{said:?}");
    assert!(said.1.contains("The daemon keeps trying it"), "{said:?}");
    assert_eq!(told(&rig, cheap).await, (1, 1, vec![]));

    let other = common::create_project(&rig.client, &rig.env, "refused-too").await;
    let mut opened = Vec::new();
    for project in [rig.project, other] {
        for harness in [cheap, dear] {
            let card = until_card(&rig.client, project, "the harness's card", |n| {
                n.is_open() && n.key() == Key::Harness(harness)
            })
            .await;
            assert_eq!(card.at, since, "it shows since when the harness is blocked");
            opened.push((project, harness, card));
        }
        assert_eq!(
            cards(&rig.client, project).await.len(),
            2,
            "one card a harness in each project that allows it"
        );
    }

    write_turns(&rig.env, CHEAP, ANSWER);
    rig.clock_to(since + KEY_REFUSED_LIMIT + AFTER_THE_FOURTH_FAILED_TRY)
        .await;
    rig.until("the project lead reads the message and answers", |p| {
        chat_says_any(p, "Heard.").then_some(())
    })
    .await;
    gone(&rig, "the mended harness leaves", Key::Harness(cheap)).await;
    assert_eq!(told(&rig, cheap).await, (1, 1, vec![Actor::Daemon]));
    for (project, harness, card) in &opened {
        if *harness != cheap {
            continue;
        }
        let row = until_settled(&rig.client, *project, card).await;
        let settled = need(&row).and_then(|n| n.settled).expect("settled");
        assert_eq!((settled.by, settled.how), (Actor::Daemon, How::Cleared));
    }
    for project in [rig.project, other] {
        let open: Vec<_> = cards(&rig.client, project)
            .await
            .iter()
            .filter_map(need)
            .filter(|n| n.is_open())
            .map(|n| n.key())
            .collect();
        assert_eq!(
            open,
            [Key::Harness(dear)],
            "the other stays open in {project}"
        );
    }
    assert!(
        rig.client
            .with_state(list)
            .iter()
            .any(|i| i.1.key() == Key::Harness(dear)),
        "the other is still refused, and still listed"
    );
    rig.finish().await;
}

fn of_key(rows: &[x100_core::thread::ThreadItem], key: Key) -> Vec<x100_core::thread::ThreadItem> {
    rows.iter()
        .filter(|r| need(r).is_some_and(|n| n.key() == key))
        .cloned()
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_card_stays_open_across_a_restart_and_settles_once() {
    let refused = fail("key_refused");
    let mut rig = Rig::start_on("refused-restart", &refused, &refused, args).await;
    let cheap = harness_of(&rig, CHEAP);
    rig.client
        .send_chat(rig.project, "Hello.", vec![], None)
        .await
        .unwrap();
    tried(&rig, 2).await;
    let since = blocked_since(&rig, cheap);
    rig.clock_to(since + KEY_REFUSED_LIMIT).await;
    let card = until_card(&rig.client, rig.project, "the harness's card", |n| {
        n.is_open() && n.key() == Key::Harness(cheap)
    })
    .await;

    rig.kill_and_restart_daemon().await;
    rig.client
        .send_chat(rig.project, "Still there?", vec![], None)
        .await
        .unwrap();
    rig.until("the message is in after the restart", |p| {
        chat_says_any(p, "Still there?").then_some(())
    })
    .await;
    let after = until_card(
        &rig.client,
        rig.project,
        "the card after the restart",
        |n| n.is_open() && n.key() == Key::Harness(cheap),
    )
    .await;
    assert_eq!(after.item_id, card.item_id, "the same card");
    assert_eq!(after.position, card.position, "in the same place");
    assert_eq!(
        of_key(&cards(&rig.client, rig.project).await, Key::Harness(cheap)).len(),
        1,
        "the restart neither settles it nor writes a second"
    );

    write_turns(&rig.env, CHEAP, ANSWER);
    rig.clock_to(since + KEY_REFUSED_LIMIT + Duration::from_secs(5 * 60))
        .await;
    let row = until_settled(&rig.client, rig.project, &card).await;
    let settled = need(&row).and_then(|n| n.settled).expect("settled");
    assert_eq!((settled.by, settled.how), (Actor::Daemon, How::Cleared));
    assert_eq!(
        of_key(&cards(&rig.client, rig.project).await, Key::Harness(cheap)).len(),
        1,
        "settled once, and no card after it"
    );
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_login_refused_for_payment_is_passed_over_by_the_next_agent_and_told_to_the_builder_once()
{
    let rig = Rig::start_on("unpaid", &fail("payment_refused"), ANSWER, args).await;
    let (cheap, dear) = (harness_of(&rig, CHEAP), harness_of(&rig, DEAR));
    let mut watch = Open::default();
    added(&rig, &mut watch);
    rig.client
        .send_chat(rig.project, "Hello.", vec![], None)
        .await
        .unwrap();
    rig.until("the project lead answers on the other harness", |p| {
        chat_says_any(p, "Heard.").then_some(())
    })
    .await;
    let on = |leases: Vec<x100_core::fold::LeaseRecord>| -> Vec<HarnessId> {
        leases.iter().map(|l| l.grant.harness).collect()
    };
    assert_eq!(
        on(rig.leases_of(rig.lead)),
        [cheap, dear],
        "one refused launch"
    );
    let items = until_listed(&rig, "the refused login is listed", |items| {
        (!items.is_empty()).then(|| items.to_vec())
    })
    .await;
    assert_eq!(items.len(), 1, "{items:#?}");
    assert!(matches!(
        items[0].1.kind,
        WaitingKind::Harness {
            harness,
            why: Blocked::PaymentRefused,
            ..
        } if harness == cheap
    ));
    assert_eq!(added(&rig, &mut watch).len(), 1, "notified at once");
    let said = rig
        .client
        .with_state(|s| waiting::notification(&s.projects[&items[0].0], &s.daemon, &items[0].1));
    assert!(said.1.contains("was refused for payment"), "{said:?}");
    assert!(said.1.contains("tries it again every 1h"), "{said:?}");

    let (second, lead) = second_lead(&rig, "unpaid-too").await;
    let leases = rig
        .client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&second)?;
            p.messages()
                .any(|m| m.message.body.contains("Heard."))
                .then_some(())?;
            Some(
                p.agent(lead)?
                    .leases
                    .iter()
                    .filter_map(|l| p.lease(*l).cloned())
                    .collect::<Vec<_>>(),
            )
        })
        .await
        .expect("the second project's lead answers");
    assert_eq!(on(leases), [dear], "no second refused launch");
    assert_eq!(told(&rig, cheap).await, (1, 0, vec![]));
    let items = rig.client.with_state(list);
    assert_eq!(
        items
            .iter()
            .map(|(p, _)| *p)
            .collect::<std::collections::BTreeSet<_>>(),
        [rig.project, second].into(),
        "one item in each project: {items:#?}"
    );
    for project in [rig.project, second] {
        let card = until_card(&rig.client, project, "the refused login's card", |n| {
            n.key() == Key::Harness(cheap)
        })
        .await;
        assert!(need(&card).unwrap().is_open());
        assert_eq!(cards(&rig.client, project).await.len(), 1, "no duplicate");
    }
    rig.finish().await;
}

async fn second_lead(rig: &Rig, name: &str) -> (x100_core::id::ProjectId, x100_core::id::AgentId) {
    let dir = rig.env.project_dir(name);
    std::fs::create_dir_all(&dir).unwrap();
    let project = rig
        .client
        .request(x100_proto::CreateProject {
            source: x100_proto::ProjectSource::Local { path: dir },
            settings: None,
        })
        .await
        .unwrap()
        .project;
    let lead = rig
        .client
        .wait_for(WAIT, |s| Some(s.projects.get(&project)?.project()?.lead))
        .await
        .unwrap();
    rig.client
        .send_chat(project, "Hello.", vec![], None)
        .await
        .unwrap();
    (project, lead)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stalled_connection_fails_over_for_its_agent_only_and_the_next_agent_tries_it() {
    let stall = r#"
[[turn]]
when = { input_contains = "A message from the builder." }
repeat = true
steps = [{ text = "going quiet" }, { stall = true }]
"#;
    let rig = Rig::start_on("stalled", stall, ANSWER, args).await;
    let (cheap, dear) = (harness_of(&rig, CHEAP), harness_of(&rig, DEAR));
    rig.client
        .send_chat(rig.project, "Hello.", vec![], None)
        .await
        .unwrap();
    let quiet = x100_core::thread::ItemBody::Text {
        text: "going quiet".into(),
    };
    let first = rig.wrote(rig.lead, &quiet).await;
    let timeout = rig.client.with_state(|s| s.daemon.settings().stall_timeout);
    rig.clock_to(START + timeout + Duration::from_secs(1)).await;
    rig.until("the project lead answers on the other harness", |p| {
        chat_says_any(p, "Heard.").then_some(())
    })
    .await;
    let leases = rig.leases_since(rig.lead, first);
    assert!(
        matches!(
            leases[0].state,
            x100_core::run::LeaseState::Failed(Failure::Stalled { .. })
        ),
        "{:?}",
        leases[0].state
    );
    let on: Vec<HarnessId> = leases.iter().map(|l| l.grant.harness).collect();
    assert_eq!(on, [cheap, dear]);
    assert_eq!(told(&rig, cheap).await, (0, 0, vec![]), "nothing blocked");
    assert!(
        rig.client.with_state(list).is_empty(),
        "nothing for the builder"
    );

    let (second, lead) = second_lead(&rig, "stalled-too").await;
    let harness = rig
        .client
        .wait_for(WAIT, |s| {
            let p = s.projects.get(&second)?;
            let first = p.agent(lead)?.leases.first()?;
            Some(p.lease(*first)?.grant.harness)
        })
        .await
        .expect("the second project's lead has a connection");
    assert_eq!(harness, cheap, "the next agent tries it");
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lead_whose_connections_failed_three_times_is_listed_until_a_turn_of_its_ends() {
    let crash = r#"
[[turn]]
when = { input_contains = "A message from the builder." }
repeat = true
steps = [{ crash = 3 }]
"#;
    let rig = Rig::start_on("crashes", crash, crash, args).await;
    disallow(&rig, DEAR).await;
    rig.client
        .send_chat(rig.project, "Hello.", vec![], None)
        .await
        .unwrap();
    let item = until_listed(
        &rig,
        "the project lead's connections failed three times",
        |items| {
            items
                .iter()
                .find(|i| {
                    matches!(&i.1.kind, WaitingKind::Stuck {
                    agent,
                    why: Stuck::ConnectionsFailed { retry_at: Some(_), .. },
                } if *agent == rig.lead)
                })
                .cloned()
        },
    )
    .await;
    let (task, retry_at) = rig
        .until("the project lead's retry is scheduled", |p| {
            let due = p.jobs().find_map(|j| match (&j.job.does, j.state) {
                (
                    ProjectJob::Routine(ProjectRoutine::RetryHeld { agent }),
                    JobState::Scheduled { due, .. },
                ) if *agent == rig.lead => Some(due),
                _ => None,
            })?;
            Some((p.current_task(rig.lead).map(|t| t.task.id), due))
        })
        .await;
    assert_eq!(
        item.1.kind,
        WaitingKind::Stuck {
            agent: rig.lead,
            why: Stuck::ConnectionsFailed {
                failures: 3,
                task,
                last: Failure::ProcessExited { code: Some(3) },
                retry_at: Some(retry_at),
            }
        }
    );
    assert_eq!(rig.leases_of(rig.lead).len(), 3, "the daemon holds it");

    write_turns(&rig.env, CHEAP, ANSWER);
    rig.client
        .send_chat(rig.project, "Try again.", vec![], None)
        .await
        .unwrap();
    gone(
        &rig,
        "a turn of the project lead's ended",
        Key::ConnectionsFailed(rig.lead),
    )
    .await;
    rig.until("the project lead answers", |p| {
        chat_says_any(p, "Heard.").then_some(())
    })
    .await;
    rig.finish().await;
}
