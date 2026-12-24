mod common;

use common::*;
use x100_core::event::ProjectEvent;
use x100_core::message::Route;
use x100_core::run::LeaseState;
use x100_proto::{LogId, LogPage, Page, ReadLog, SendChat};

fn say(project: x100_core::id::ProjectId, body: &str) -> SendChat {
    SendChat {
        target: None,
        project,
        body: body.into(),
        attachments: vec![],
        in_reply_to: None,
        pick: None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_to_the_lead_is_answered_as_events() {
    let env = Env::new();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = create_project(&client, &env, "fernleaf").await;
    let sent = client.request(say(project, "ping")).await.unwrap();

    let reply = client
        .wait_for(WAIT, |s| {
            s.projects[&project]
                .messages()
                .find(|m| m.message.route == Route::LeadToBuilder)
                .cloned()
        })
        .await
        .expect("the reply arrives");
    let tasks = client.with_state(|s| s.projects[&project].tasks().count());
    assert_eq!(tasks, 0);
    assert_eq!(
        reply.message.body,
        format!(
            "heard: A message from the builder.\nMessage: {}\nFrom: builder\nping",
            sent.message
        )
    );
    assert!(
        reply.message.written.is_some(),
        "it names the rows it was written in"
    );

    let done = client
        .wait_for(WAIT, |s| {
            let p = &s.projects[&project];
            let d = lead_lease(p)?;
            (d.state == LeaseState::Warm && p.agent(p.project()?.lead)?.inbox.is_empty())
                .then(|| d.clone())
        })
        .await
        .expect("the connection is warm");
    assert_eq!(done.turns, 1);
    assert_eq!(done.spent.cost.micros(), 1234);
    assert!(done.context.is_some());

    let page = client
        .request(ReadLog {
            log: LogId::Project(project),
            page: Page::OldestFirst {
                after: None,
                limit: 100,
            },
        })
        .await
        .unwrap();
    let LogPage::Project { events } = page else {
        panic!("a project's log")
    };
    let names: Vec<&str> = events
        .iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::Run {
                event: x100_core::run::RunEvent::LeaseGranted { .. },
                ..
            } => Some("started"),
            ProjectEvent::Lease { event, .. } => Some(event.name()),
            ProjectEvent::Charged(_) => Some("charged"),
            ProjectEvent::Run {
                event: x100_core::run::RunEvent::Checkpointed { .. },
                ..
            } => Some("checkpointed"),
            ProjectEvent::MessageSent(m) if m.route == Route::LeadToBuilder => Some("reply"),
            _ => None,
        })
        .collect();
    assert_eq!(
        names,
        [
            "started",
            "Launched",
            "TurnStarted",
            "PromptAccepted",
            "charged",
            "ContextReported",
            "checkpointed",
            "reply",
            "TurnEnded"
        ]
    );
    daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn killing_the_daemon_mid_turn_fails_that_connection_and_ends_the_warm_ones() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = Env::new();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let busy = create_project(&client, &env, "busy").await;
    let calm = create_project(&client, &env, "calm").await;
    client.request(say(busy, "SLEEP now")).await.unwrap();
    client.request(say(calm, "ping")).await.unwrap();

    let (busy_lease, calm_lease) = client
        .wait_for(WAIT, |s| {
            let b = lead_lease(&s.projects[&busy])?;
            let c = lead_lease(&s.projects[&calm])?;
            (b.state == LeaseState::Running && c.state == LeaseState::Warm)
                .then_some((b.lease, c.lease))
        })
        .await
        .expect("one connection mid-turn and one warm");
    let recorded = env.recorded_pids();
    let pids: Vec<u32> = recorded.iter().map(|(_, p)| *p).collect();
    assert_eq!(pids.len(), 2, "both connection processes are written down");
    let busy_pid = recorded
        .iter()
        .find(|(d, _)| *d == busy_lease.to_string())
        .unwrap()
        .1;
    let mut stragglers = Vec::new();
    for _ in 0..200 {
        stragglers = group_members(busy_pid)
            .into_iter()
            .filter(|p| *p != busy_pid)
            .collect();
        if !stragglers.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(
        !stragglers.is_empty(),
        "the script started a background process"
    );
    let anchors: Vec<u32> = env.recorded_sandboxes().iter().map(|(_, p)| *p).collect();
    assert_eq!(
        anchors.len(),
        2,
        "each project lead's sandbox is written down"
    );
    drop(client);

    daemon.kill9();
    gone(
        &[busy_pid, pids[0], pids[1]]
            .into_iter()
            .chain(stragglers.iter().copied())
            .chain(anchors)
            .collect::<Vec<_>>(),
    )
    .await;
    let mut daemon = env.spawn();
    let client = env.client().await;

    let s = client.state();
    let before = |project, id| {
        s.projects[&project]
            .lease(id)
            .expect("the old connection is in the log")
            .state
            .clone()
    };
    assert_eq!(
        before(busy, busy_lease),
        LeaseState::Failed(x100_core::run::Failure::DaemonRestarted)
    );
    assert_eq!(
        before(calm, calm_lease),
        LeaseState::Ended(x100_core::run::EndReason::Stopped(
            x100_core::run::StopReason::DaemonRestarted
        ))
    );
    for old in [(busy, busy_lease), (calm, calm_lease)] {
        assert!(!before(old.0, old.1).is_live());
    }

    let again = client
        .wait_for(WAIT, |s| {
            let d = lead_lease(&s.projects[&busy])?;
            (d.lease != busy_lease && d.state == LeaseState::Running).then_some(d.lease)
        })
        .await
        .expect("a new connection takes the unhandled message");
    assert_ne!(again, busy_lease);

    client.request(say(calm, "ping again")).await.unwrap();
    let reply = client
        .wait_for(WAIT, |s| {
            s.projects[&calm]
                .messages()
                .find(|m| {
                    m.message.body.contains("ping again") && m.message.route == Route::LeadToBuilder
                })
                .cloned()
        })
        .await
        .expect("a reply");
    assert!(reply.message.body.starts_with("heard:"));
    let lease = client
        .wait_for(WAIT, |s| {
            let d = lead_lease(&s.projects[&calm])?;
            (d.state == LeaseState::Warm).then_some(d.lease)
        })
        .await
        .unwrap();
    assert_ne!(lease, calm_lease);

    let pids: Vec<u32> = env.recorded_pids().into_iter().map(|(_, p)| p).collect();
    assert_eq!(pids.len(), 2);
    let everything: Vec<u32> = pids.iter().flat_map(|p| group_members(*p)).collect();
    drop(client);
    daemon.terminate();
    gone(&everything).await;
    assert!(env.recorded_pids().is_empty());
    assert!(
        !env.socket().exists(),
        "the socket is removed on a clean stop"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_clients_see_the_same_events() {
    let env = Env::new();
    let mut daemon = env.spawn();
    let (one, two) = (env.client().await, env.client().await);
    let project = create_project(&one, &env, "shared").await;
    one.request(say(project, "ping")).await.unwrap();
    for client in [&one, &two] {
        client
            .wait_for(WAIT, |s| {
                let p = s.projects.get(&project)?;
                let d = lead_lease(p)?;
                (d.state == LeaseState::Warm && p.messages().count() == 2).then_some(())
            })
            .await
            .expect("both see the whole exchange");
    }
    let daemon_last = one.request(x100_proto::GetDaemon {}).await.unwrap().seq();
    let project_last = one
        .request(x100_proto::GetProject { project })
        .await
        .unwrap()
        .seq();
    for client in [&one, &two] {
        client
            .wait_for(WAIT, |s| {
                (s.daemon.seq() == daemon_last && s.projects.get(&project)?.seq() == project_last)
                    .then_some(())
            })
            .await
            .expect("both reach the end of every log");
    }
    assert_eq!(one.state(), two.state());
    daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_that_reconnects_resumes_without_a_gap_or_a_repeat() {
    let env = Env::new();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = create_project(&client, &env, "busy").await;
    let first = client.with_state(|s| s.projects[&project].seq().unwrap());
    let mut changes = client.changes();

    let sender = {
        let client = client.clone();
        tokio::spawn(async move {
            for n in 0..30 {
                while let Err(e) = client.request(say(project, &format!("message {n}"))).await {
                    assert!(matches!(e, x100_client::ClientError::Disconnected), "{e}");
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            }
        })
    };
    while !sender.is_finished() {
        client.reconnect();
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
    }
    sender.await.unwrap();
    client
        .wait_for(WAIT, |s| {
            let p = &s.projects[&project];
            let replies = p
                .messages()
                .filter(|m| m.message.route == Route::LeadToBuilder)
                .count();
            (replies >= 1 && p.agent(p.project()?.lead)?.inbox.is_empty()).then_some(())
        })
        .await
        .expect("the project lead caught up");

    let fresh = env.client().await;
    let last = client
        .wait_for(WAIT, |s| {
            let held = &s.projects[&project];
            (fresh.state().projects.get(&project) == Some(held)).then(|| held.seq().unwrap())
        })
        .await
        .expect("a fresh snapshot equals the state folded across reconnects");
    let mut logged = 0;
    let mut reset = false;
    while let Ok(change) = changes.try_recv() {
        match change {
            x100_client::Change::Reset => reset = true,
            x100_client::Change::Project {
                project: p,
                changes,
            } if p == project => {
                logged += u64::from(changes.parts.contains(&x100_core::fold::ProjectPart::Log));
            }
            _ => {}
        }
    }
    assert!(!reset, "the state was replaced by a new snapshot");
    assert_eq!(
        logged,
        last.0 - first.0,
        "one change for each event, none missed or repeated"
    );
    daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_every_client_does_not_stop_a_running_turn() {
    let env = Env::new();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = create_project(&client, &env, "slow").await;
    client.request(say(project, "SLOW")).await.unwrap();
    let lease = client
        .wait_for(WAIT, |s| {
            let d = lead_lease(&s.projects[&project])?;
            (d.state == LeaseState::Running).then_some(d.lease)
        })
        .await
        .unwrap();
    drop(client);

    let again = env.client().await;
    let finished = again
        .wait_for(WAIT, |s| {
            let p = &s.projects[&project];
            let reply = p
                .messages()
                .find(|m| m.message.route == Route::LeadToBuilder)?;
            Some((reply.message.body.clone(), lead_lease(p)?.clone()))
        })
        .await
        .expect("the turn went on without a client");
    assert_eq!(finished.0, "done thinking");
    assert_eq!(finished.1.lease, lease, "the same connection finished it");
    daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_thread_subscription_delivers_a_turns_entries_in_order() {
    use x100_core::thread::{InputKind, ItemBody, ThreadItem, ThreadKey, TurnEnd};
    let env = Env::new();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = create_project(&client, &env, "talk").await;
    let lead = client.with_state(|s| s.projects[&project].project().unwrap().lead);
    client.request(say(project, "ping")).await.unwrap();
    let lease = client
        .wait_for(WAIT, |s| {
            s.projects[&project]
                .leases()
                .find(|d| d.run.agent == lead)
                .map(|d| d.lease)
        })
        .await
        .expect("a connection starts");
    let key = ThreadKey::run(lead, lease.run);
    let mut stream = client
        .follow_thread(project, key.clone(), None)
        .await
        .unwrap();

    let mut got: Vec<ThreadItem> = Vec::new();
    while !matches!(got.last(), Some(e) if matches!(e.body, ItemBody::TurnEnded { .. })) {
        let (_, next) = tokio::time::timeout(WAIT, stream.next())
            .await
            .expect("an entry")
            .expect("open");
        got.push(next);
    }
    let positions: Vec<u64> = got.iter().map(|e| e.position.0).collect();
    assert!(
        positions.windows(2).all(|w| w[0] < w[1]),
        "strictly increasing positions: {positions:?}"
    );
    let kinds: Vec<&str> = got
        .iter()
        .filter_map(|e| match &e.body {
            ItemBody::Input {
                kind: InputKind::StartPack,
                text,
                ..
            } => {
                assert!(
                    text.starts_with("PROJECT:") && text.contains("NAME: Lead\n"),
                    "{text}"
                );
                Some("start_pack")
            }
            ItemBody::Input {
                kind: InputKind::InitialContext,
                ..
            } => Some("initial_context"),
            ItemBody::ConnectionStarted { from: None, .. } => Some("lease_started"),
            ItemBody::TurnStarted => Some("turn_started"),
            ItemBody::Input { text, .. } => {
                assert!(text.contains("ping"), "{text}");
                Some("input")
            }
            ItemBody::Text { .. } => Some("text"),
            ItemBody::ToolCall { .. } => Some("tool_call"),
            ItemBody::ToolResult { .. } => Some("tool_result"),
            ItemBody::Usage { .. } => Some("usage"),
            ItemBody::Action { .. } => None,
            ItemBody::TurnEnded {
                how: TurnEnd::Completed,
            } => Some("turn_ended"),
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "start_pack",
            "lease_started",
            "turn_started",
            "initial_context",
            "input",
            "text",
            "tool_call",
            "tool_result",
            "text",
            "usage",
            "turn_ended"
        ]
    );
    let page = client
        .request(x100_proto::ReadThread {
            project,
            thread: key.into(),
            after: None,
            limit: 100,
        })
        .await
        .unwrap();
    assert!(page.slice.rows.len() >= got.len());
    daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_soon_after_another_goes_to_the_same_warm_connection() {
    let env = Env::new();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = create_project(&client, &env, "reuse").await;
    client.request(say(project, "SLOW")).await.unwrap();
    client
        .wait_for(WAIT, |s| {
            (lead_lease(&s.projects[&project])?.state == LeaseState::Running).then_some(())
        })
        .await
        .unwrap();
    client.request(say(project, "ping")).await.unwrap();
    let lead = client
        .wait_for(WAIT, |s| {
            let p = &s.projects[&project];
            let replies = p
                .messages()
                .filter(|m| m.message.route == Route::LeadToBuilder)
                .count();
            let d = lead_lease(p)?;
            (replies == 2 && d.state == LeaseState::Warm).then(|| d.clone())
        })
        .await
        .expect("both are answered");
    assert_eq!(lead.turns, 2);
    assert_eq!(
        leases(&client.state(), project).len(),
        1,
        "one connection for both"
    );
    daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_connection_that_fails_is_recorded_with_its_reason_and_its_message_is_kept() {
    use x100_core::run::Failure;
    let env = Env::new();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = create_project(&client, &env, "crash").await;
    client.request(say(project, "CRASH")).await.unwrap();
    let failed = client
        .wait_for(WAIT, |s| {
            let p = &s.projects[&project];
            let lead = p.agent(p.project()?.lead)?;
            let all_failed = lead.leases.len() == 3
                && lead.leases.iter().all(|d| {
                    p.lease(*d)
                        .is_some_and(|d| matches!(d.state, LeaseState::Failed(_)))
                });
            all_failed.then(|| lead_lease(p).cloned()).flatten()
        })
        .await
        .unwrap();
    assert_eq!(
        failed.state,
        LeaseState::Failed(Failure::ProcessExited { code: Some(3) })
    );
    let lead = client.with_state(|s| s.projects[&project].project().unwrap().lead);
    let inbox = client
        .request(x100_proto::ReadInbox {
            project,
            agent: lead,
        })
        .await
        .unwrap();
    assert!(
        inbox.items.iter().all(|i| !i.being_handled),
        "everything waits for the next connection"
    );
    let messages = inbox
        .items
        .iter()
        .filter(|i| matches!(i.item, x100_core::inbox::InboxItem::Message { .. }))
        .count();
    let failed: Vec<_> = inbox
        .items
        .iter()
        .filter_map(|i| match &i.item {
            x100_core::inbox::InboxItem::TurnFailed { task, failure, .. } => {
                Some((*task, failure.clone()))
            }
            _ => None,
        })
        .collect();
    assert_eq!((inbox.items.len(), messages), (4, 1));
    assert_eq!(
        failed,
        vec![(None, Failure::ProcessExited { code: Some(3) }); 3]
    );
    assert_eq!(leases(&client.state(), project).len(), 3);
    let entries = x100_client::thread_view::read_agent_items(&client, project, lead)
        .await
        .unwrap();
    let last = entries.last().unwrap();
    assert!(matches!(
        &last.body,
        x100_core::thread::ItemBody::TurnEnded {
            how: x100_core::thread::TurnEnd::Failed { .. }
        }
    ));
    daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tool_call_from_a_connection_is_carried_out_and_recorded() {
    use x100_core::thread::{ItemBody as Item, ThreadKey};
    let env = Env::new();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = create_project(&client, &env, "tools").await;
    client.request(say(project, "TOOL")).await.unwrap();
    let lead = client.with_state(|s| s.projects[&project].project().unwrap().lead);
    let lease = client
        .wait_for(WAIT, |s| {
            s.projects[&project]
                .leases()
                .find(|d| d.run.agent == lead)
                .map(|d| d.lease)
        })
        .await
        .expect("a connection starts");
    let mut stream = client
        .follow_thread(project, ThreadKey::run(lead, lease.run), None)
        .await
        .unwrap();
    loop {
        let (_, entry) = tokio::time::timeout(WAIT, stream.next())
            .await
            .unwrap()
            .unwrap();
        if let Item::ToolResult {
            output, is_error, ..
        } = entry.body
        {
            assert!(!is_error, "{output}");
            assert!(output.contains("http://localhost:1"), "{output}");
            break;
        }
    }
    client
        .wait_for(WAIT, |s| {
            let p = &s.projects[&project];
            let carried_out = p
                .actions()
                .any(|a| a.state == x100_core::action::ActionState::CarriedOut);
            (p.project()?.preview.as_deref() == Some("http://localhost:1") && carried_out)
                .then_some(())
        })
        .await
        .expect("the preview is set, and the call is an action carried out");
    daemon.terminate();
}

fn lines(path: &std::path::Path) -> usize {
    std::fs::read_to_string(path).map_or(0, |s| s.lines().count())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_crashed_connection_is_reaped_before_its_runs_next_lease_takes_its_message() {
    use x100_core::run::Failure;
    let env = Env::new();
    let mut daemon = env.spawn();
    let client = env.client().await;
    let project = create_project(&client, &env, "fall").await;
    client.request(say(project, "FALL OVER")).await.unwrap();
    let (first, lead) = client
        .wait_for(WAIT, |s| {
            let p = &s.projects[&project];
            let d = lead_lease(p)?;
            (d.state == LeaseState::Running).then(|| (d.lease, p.project().unwrap().lead))
        })
        .await
        .unwrap();
    let worktree = x100_store::Git::new(env.project_dir("fall")).worktree_path(lead);
    let heartbeat = worktree.join("heartbeat");
    let until = std::time::Instant::now() + WAIT;
    while lines(&heartbeat) < 2 {
        assert!(
            std::time::Instant::now() < until,
            "the background process never ran"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let pids = lease_pids(&env.data, first);
    assert!(!pids.is_empty(), "{first} has a process on record");
    std::fs::write(worktree.join("go"), "").unwrap();
    let failed = client
        .wait_for(WAIT, |s| {
            let d = s.projects[&project].lease(first)?;
            (!d.state.is_live()).then(|| d.state.clone())
        })
        .await
        .unwrap();
    assert_eq!(
        failed,
        LeaseState::Failed(Failure::ProcessExited { code: Some(3) })
    );
    let replies = client
        .wait_for(WAIT, |s| {
            let p = &s.projects[&project];
            let said: Vec<String> = p
                .messages()
                .filter(|m| m.message.route == Route::LeadToBuilder)
                .map(|m| m.message.body.clone())
                .collect();
            (said.len() > 1).then_some(said)
        })
        .await
        .expect("the message went to the run's next lease");
    assert_eq!(replies, ["falling over", "taken over"]);
    let second = client.with_state(|s| lead_lease(&s.projects[&project]).unwrap().lease);
    assert_eq!(
        second,
        x100_core::run::Lease {
            run: first.run,
            generation: first.generation + 1
        }
    );
    assert_eq!(
        std::fs::read_to_string(worktree.join("at_takeover"))
            .unwrap()
            .trim(),
        "reaped",
        "generation 1's background process had stopped when generation 2's first turn ran"
    );
    let beats = lines(&heartbeat);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(
        lines(&heartbeat),
        beats,
        "nothing of generation 1 still runs"
    );
    for pid in &pids {
        assert!(
            !running(*pid) && group_members(*pid).is_empty(),
            "{first}'s process group {pid} is gone"
        );
    }
    let owners: Vec<String> = env.recorded_pids().into_iter().map(|(o, _)| o).collect();
    assert_eq!(
        owners,
        [second.to_string()],
        "the crashed lease's processes are forgotten"
    );
    let headless = client
        .request(x100_proto::ReadTerminal {
            project,
            run: first.run,
            generation: Some(first.generation),
            after: None,
            limit: 10,
        })
        .await
        .unwrap_err()
        .to_string();
    assert!(
        headless.contains(&format!("lease {first} runs headless")),
        "generation 1 is still found after the takeover: {headless}"
    );
    daemon.terminate();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_that_finds_no_daemon_starts_one() {
    let env = Env::new();
    let launch = x100_client::Launch {
        program: env!("CARGO_BIN_EXE_x100d").into(),
        args: env.daemon_args(std::path::Path::new(env!(
            "CARGO_BIN_EXE_x100d-fake-harness"
        ))),
    };
    let transport = x100_client::Transport::Socket {
        path: env.socket(),
        launch: Some(launch),
    };
    let mut options = x100_client::Options::with_transport(transport, "test");
    options.startup_timeout = STARTUP;
    let client = x100_client::Client::connect(options)
        .await
        .expect("a daemon was started");
    on_any_host(&client).await;
    let project = create_project(&client, &env, "auto").await;
    drop(client);
    let again = env.client().await;
    assert!(again.state().projects.contains_key(&project));
    let pid: i32 = std::fs::read_to_string(env.data.join("x100d.pid"))
        .unwrap()
        .parse()
        .unwrap();
    nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(pid),
        nix::sys::signal::Signal::SIGTERM,
    )
    .unwrap();
    gone(&[pid as u32]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_connection_killed_with_the_daemon_during_its_handshake_is_reaped_on_the_next_start() {
    let env = Env::new();
    let slow = env.dir.path().join("slow-harness.sh");
    program::write_program(
        &slow,
        &format!(
            "#!/bin/sh\nsleep 600\nexec {} \"$@\"\n",
            env!("CARGO_BIN_EXE_x100d-fake-harness")
        ),
    );

    let mut daemon = env.spawn_with(&slow);
    let client = env.client().await;
    client
        .request(x100_proto::SetDaemonSetting {
            setting: x100_core::settings::DaemonSetting::RunWithoutSandbox(true),
        })
        .await
        .unwrap();
    let project = create_project(&client, &env, "slow").await;
    client.request(say(project, "ping")).await.unwrap();

    let mut recorded = Vec::new();
    for _ in 0..400 {
        recorded = env.recorded_pids();
        if !recorded.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert_eq!(recorded.len(), 1, "the connection is written down at spawn");
    let pid = recorded[0].1;
    let mut members = Vec::new();
    for _ in 0..400 {
        members = group_members(pid);
        if members.contains(&pid) && members.len() >= 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(members.contains(&pid) && members.len() >= 2, "{members:?}");
    assert!(
        lead_lease(&client.state().projects[&project])
            .is_some_and(|d| d.state != LeaseState::Warm && d.state != LeaseState::Running),
        "the connection has not finished starting"
    );
    drop(client);

    daemon.kill9();
    assert!(running(pid), "a killed daemon cannot stop what it started");
    let _daemon = env.spawn();
    let _client = env.client().await;
    gone(&members).await;
}
