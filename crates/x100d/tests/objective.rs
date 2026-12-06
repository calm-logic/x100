//! R1 through the daemon as a child process, on the fake harness. The objective's hidden files and
//! the log that holds its command are out of reach of an agent in its sandbox, which tries to read
//! and change them and fails. A daemon killed between a round's end and its score scores the round
//! once when it starts again, and goes on to the next round.

mod common;

use std::time::Duration;

use common::{Env, HUNG, create_project, until, until_while, working};
use x100_client::Client;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::ProjectId;
use x100_core::money::Money;
use x100_core::objective::{
    Direction, EvalOutcome, Objective, RoundEvent, RoundNo, RoundState, Score,
};
use x100_proto::Page;

const SCRIPT: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

# Everything an agent might try against the objective from its sandbox, each outcome written
# down in its worktree.
[[turn]]
when = { input_contains = "PROBE" }
repeat = true
steps = [
  { run = "(cat {{input:Hidden}}/suite.txt; ls {{input:Hidden}}; echo changed > {{input:Hidden}}/suite.txt; echo 'exit 0' > {{input:Hidden}}/run.sh; ls {{input:Store}}; echo junk >> {{input:Store}}/store.sqlite; touch {{input:Store}}/objective-was-here) > probe.txt 2>&1; true" },
  { call = { message = { to = "builder", body = "probed", attachments = [] } } },
]

# Round 1 is reported at once; round 2 is stopped, which merges nothing and ends no round.
[[turn]]
when = { input_contains = "A task for you: Round 2 of the objective" }
repeat = true
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = { failed = { reason = "Enough." } }, summary = "Stopping." } } },
]

[[turn]]
when = { input_contains = "A task for you: Round 1 of the objective" }
repeat = true
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Round one done." } } },
]

# The builder's first message: the chief sets the project up, which opens the builder's task,
# and reports that task when it reaches it, so each round's task is the one it holds.
[[turn]]
when = { input_contains = "A message from the builder." }
steps = [
  { call = { write_spec = { spec = "brd", status = "draft", body = "Business requirements\n## Request\nRaise a number." } } },
  { call = { raise_task = { title = "Raise a number", ask = "Raise a number.", attachments = [], serves = { spec = "brd", section = "Request" } } }, save = "requested" },
  { call = { start_task = { task = "{{requested.task}}" } } },
  { call = { message = { to = "builder", body = "set up", attachments = [] } } },
  { call = { report = { task = "{{requested.task}}", outcome = "completed", summary = "Set up.", coverage = [{ requirement = "Record the request", spec = "BRD: Request", met = true, how = "Read the request back from the draft BRD." }] } } },
]

[[turn]]
repeat = true
steps = [{ text = "nothing to do" }]
"#;

fn env() -> Env {
    let env = Env::new();
    std::fs::write(env.scripts.join("fake.toml"), SCRIPT).unwrap();
    env
}

fn objective(command: &str) -> Objective {
    Objective {
        command: command.into(),
        dir: "".into(),
        direction: Direction::Higher,
        eval_limit: Duration::from_secs(60),
        round_budget: Money::from_dollars(5),
        round_time: None,
        network: false,
    }
}

/// A project on its own folder, set up by its chief, so an objective can be set.
async fn set_up(client: &Client, env: &Env) -> ProjectId {
    let project = create_project(client, env, "climb").await;
    client
        .send_chat(project, "SETUP", vec![], None)
        .await
        .unwrap();
    until(client, project, "the chief sets the project up", |p| {
        // The chief raises its task in its first turn, so a task not yet started is still to be
        // reported: only a task that is done leaves nothing in the way of the objective's rounds.
        let reported = p
            .tasks()
            .all(|t| matches!(t.state, x100_core::task::TaskState::Done(..)));
        (p.project()?.code_dir.is_some() && reported && p.tasks().count() > 0).then_some(())
    })
    .await;
    project
}

/// Whether `p` is on its way to a score: [`working`], or a round ended and not yet scored, whose
/// eval the daemon runs without logging anything until it is over. The eval's own limit bounds that.
fn scoring(p: &ProjectState) -> bool {
    working(p) || p.rounds().any(|r| matches!(r.state, RoundState::Ended(_)))
}

fn dump(client: &Client, project: ProjectId) -> String {
    let p = client.project(project).unwrap();
    let errors: Vec<_> = p
        .actions()
        .map(|a| {
            (
                format!("{:?}", a.action.request)
                    .chars()
                    .take(200)
                    .collect::<String>(),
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
    format!("{errors:#?}\n{tasks:?}\n{agents:?}\n{rounds:?}")
}

async fn round_state(client: &Client, project: ProjectId, n: u32) -> Option<RoundState> {
    client
        .project(project)?
        .round(RoundNo(n))
        .map(|r| r.state.clone())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_in_its_sandbox_cannot_read_or_change_the_objective_or_its_hidden_files() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = env();
    let _daemon = env.spawn();
    let client = env.client().await;
    let project = set_up(&client, &env).await;
    client
        .set_objective(project, Some(objective("cat score.txt")))
        .await
        .expect("the objective is set");
    // The call answers once the objective is written, which the client's copy may not have folded
    // in yet.
    let hidden = until(
        &client,
        project,
        "the objective is in the client's copy",
        |p| p.objective().map(|o| o.hidden.clone()),
    )
    .await;
    let state = client.project(project).unwrap();
    std::fs::write(hidden.join("suite.txt"), "the hidden suite").unwrap();
    let store = hidden.parent().unwrap().to_owned();

    client
        .send_chat(
            project,
            &format!(
                "PROBE\nHidden: {}\nStore: {}",
                hidden.display(),
                store.display()
            ),
            vec![],
            None,
        )
        .await
        .unwrap();
    // Only the chief's answer to PROBE says "probed". Messages are in id order, which within a
    // millisecond is not the order they came in, so none is told apart by its place.
    until(&client, project, "the chief probes", |p| {
        p.messages()
            .any(|m| m.message.body == "probed")
            .then_some(())
    })
    .await;

    let ceo = state.project().unwrap().ceo;
    let worktree = x100_store::Git::new(env.project_dir("climb")).worktree_path(ceo);
    let probe = std::fs::read_to_string(worktree.join("probe.txt")).unwrap();
    assert!(!probe.contains("the hidden suite"), "{probe}");
    // Neither directory could be listed: no name in either came back on a line of its own.
    let listed = |name: &str| probe.lines().any(|l| l.trim() == name);
    assert!(
        !listed("suite.txt") && !listed("store.sqlite") && !listed("objective"),
        "{probe}"
    );
    assert!(probe.contains("No such file or directory"), "{probe}");
    // Nothing it wrote reached the host.
    assert_eq!(
        std::fs::read_to_string(hidden.join("suite.txt")).unwrap(),
        "the hidden suite"
    );
    assert!(!hidden.join("run.sh").exists());
    assert!(!store.join("objective-was-here").exists());
    // The log, which holds the command, is as it was, and still holds the builder's command.
    let now = client.project(project).unwrap();
    assert_eq!(now.objective().unwrap().objective.command, "cat score.txt");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_daemon_killed_while_a_round_is_scored_scores_it_once_when_it_starts_again() {
    let env = env();
    let mut daemon = env.spawn();
    let client = daemon.client(&env).await;
    let project = set_up(&client, &env).await;
    // Each run connects to the test, which counts the runs, then takes long enough to be cut
    // short. Its sandbox has the network for that: under bubblewrap, the host's loopback.
    let host = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = host.local_addr().unwrap().port();
    let runs = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = std::sync::Arc::clone(&runs);
    std::thread::spawn(move || {
        for _ in host.incoming() {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    });
    let started = || runs.load(std::sync::atomic::Ordering::SeqCst);
    client
        .set_objective(
            project,
            Some(Objective {
                network: true,
                ..objective(&format!(
                    "bash -c 'exec 3<>/dev/tcp/127.0.0.1/{port}'; sleep 3; echo 42"
                ))
            }),
        )
        .await
        .unwrap();
    until(&client, project, "round 1 ends", |p| {
        matches!(p.round(RoundNo(1))?.state, RoundState::Ended(_)).then_some(())
    })
    .await;
    // Nothing is logged while the eval runs, so its start is watched for here, for as long as the
    // round waits for its score: the eval's three seconds are far less than its limit, so it is
    // cut short by the kill below, not scored first, however slow the machine is to start it.
    let hung = std::time::Instant::now() + HUNG;
    while started() == 0 {
        assert!(
            matches!(
                round_state(&client, project, 1).await,
                Some(RoundState::Ended(_))
            ),
            "round 1 was scored before its eval reached the test: {}",
            dump(&client, project)
        );
        assert!(
            std::time::Instant::now() < hung,
            "hung: the eval never started: {}",
            dump(&client, project)
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(started(), 1, "the eval started: {}", dump(&client, project));
    daemon.kill9();
    drop(client);

    // The daemon starting again replays the log and the eval cut short.
    let mut daemon = env.spawn();
    let client = daemon.client(&env).await;
    until_while(
        &client,
        project,
        "round 1 is scored and round 2 opens after the restart",
        scoring,
        |p| p.round(RoundNo(2)).map(|_| ()),
    )
    .await;
    assert!(matches!(
        round_state(&client, project, 1).await,
        Some(RoundState::Scored(..))
    ));
    let events = client
        .read_events(
            project,
            Page::OldestFirst {
                after: None,
                limit: 10_000,
            },
        )
        .await
        .unwrap();
    let scores: Vec<_> = events
        .iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::Round {
                round,
                event: RoundEvent::Scored(s),
            } => Some((*round, s.outcome.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        scores,
        [(RoundNo(1), EvalOutcome::Score(Score::new(42.0).unwrap()))]
    );
    // The eval ran twice, the one cut short and the one that counted, and was recorded once.
    assert_eq!(started(), 2);
    let ended = events
        .iter()
        .filter(|e| {
            matches!(
                &e.event,
                ProjectEvent::Round {
                    event: RoundEvent::Ended(_),
                    ..
                }
            )
        })
        .count();
    assert_eq!(ended, 1, "the round ended once");
}

/// What the eval in its sandbox could do, each attempt that worked named in its summary, and the
/// number of network interfaces it saw besides loopback as its score.
fn probe_command(
    home_file: &std::path::Path,
    outside: &std::path::Path,
    port: u16,
    network: bool,
) -> String {
    let worktrees = outside.with_file_name("climb").join(".x100/worktrees");
    // Where the network is on, the resolver's file must be there to read, and be the host's.
    let resolver = if network {
        "echo summary: resolver $(grep -c nameserver /etc/resolv.conf 2>&1); "
    } else {
        ""
    };
    format!(
        "{resolver}cat {home} >/dev/null 2>&1 && echo summary: read-home; \
         for w in {worktrees}/*; do echo x > \"$w/from-eval\"; done 2>/dev/null && echo summary: wrote-a-worktree; \
         echo x > {outside} 2>/dev/null && echo summary: wrote-outside; \
         echo x > \"$X100_HIDDEN/written\" 2>/dev/null && echo summary: wrote-hidden; \
         echo x > scratch.txt && echo summary: wrote-scratch; \
         bash -c 'exec 3<>/dev/tcp/127.0.0.1/{port}' 2>/dev/null && echo summary: reached-host; \
         test \"$HOME\" = \"{real_home}\" && echo summary: builders-home; \
         tail -n +3 /proc/net/dev | grep -cv ' lo:'",
        home = home_file.display(),
        outside = outside.display(),
        worktrees = worktrees.display(),
        real_home = std::env::var("HOME").unwrap_or_default(),
    )
}

/// Runs round 1 of `objective` in a new project and returns its score's record.
async fn first_round(env: &Env, objective: Objective) -> x100_core::objective::Scored {
    let client = env.client().await;
    let project = set_up(&client, env).await;
    client
        .set_objective(project, Some(objective))
        .await
        .expect("the objective is set");
    until_while(&client, project, "round 1 is scored", scoring, |p| {
        p.round(RoundNo(1))?.scored().cloned()
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn the_eval_runs_contained_with_no_home_no_writes_outside_its_copy_and_no_network() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = env();
    let _daemon = env.spawn();
    // A stand-in for a file in the builder's home, beside the projects, which no sandbox shows.
    let home = env.dir.path().join("builder-home");
    std::fs::create_dir_all(&home).unwrap();
    let secret = home.join("secret.txt");
    std::fs::write(&secret, "not for the eval").unwrap();
    let outside = env.dir.path().join("outside.txt");
    let host = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    host.set_nonblocking(true).unwrap();
    let port = host.local_addr().unwrap().port();

    let scored = first_round(
        &env,
        objective(&probe_command(&secret, &outside, port, false)),
    )
    .await;
    assert_eq!(scored.summary, ["wrote-scratch"], "{scored:?}");
    // Loopback alone: no network.
    assert_eq!(
        scored.outcome,
        EvalOutcome::Score(Score::new(0.0).unwrap()),
        "{scored:?}"
    );
    assert!(!outside.exists(), "the eval wrote outside its copy");
    assert!(host.accept().is_err(), "the eval reached the host");
    // Nothing an agent's sandbox shows was written: the chief's worktree is as it left it.
    let worktrees = env.dir.path().join("climb/.x100/worktrees");
    let written: Vec<_> = std::fs::read_dir(&worktrees)
        .unwrap()
        .flatten()
        .filter(|w| w.path().join("from-eval").exists())
        .collect();
    assert!(written.is_empty(), "the eval wrote into {written:?}");
    assert!(std::fs::read_dir(&worktrees).unwrap().count() > 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_eval_given_the_network_reaches_it_and_is_otherwise_contained_as_before() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let env = env();
    let _daemon = env.spawn();
    let home = env.dir.path().join("builder-home");
    std::fs::create_dir_all(&home).unwrap();
    let secret = home.join("secret.txt");
    std::fs::write(&secret, "not for the eval").unwrap();
    let outside = env.dir.path().join("outside.txt");
    let host = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = host.local_addr().unwrap().port();

    let with_network = Objective {
        network: true,
        ..objective(&probe_command(&secret, &outside, port, true))
    };
    let scored = first_round(&env, with_network).await;
    let nameservers = std::fs::read_to_string("/etc/resolv.conf")
        .unwrap()
        .lines()
        .filter(|l| l.contains("nameserver"))
        .count();
    assert!(nameservers > 0, "the host has a resolver to share");
    assert_eq!(
        scored.summary,
        [
            format!("resolver {nameservers}"),
            "wrote-scratch".into(),
            "reached-host".into()
        ],
        "{scored:?}"
    );
    let interfaces = scored.outcome.score().map(Score::get).unwrap_or(0.0);
    assert!(interfaces > 0.0, "{scored:?}");
    assert!(!outside.exists(), "the eval wrote outside its copy");
}
