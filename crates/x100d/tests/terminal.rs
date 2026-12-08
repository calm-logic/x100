mod common;

use common::real::{PATIENCE, Program, Real, Watch, read_all, read_latest};
use common::{crash, gone, group_members, lease_pids, running};
use serde_json::json;
use x100_core::agent::AgentState;
use x100_core::effort::Effort;
use x100_core::event::ProjectEvent;
use x100_core::harness::HarnessKind;
use x100_core::id::{AgentId, ProjectId, TaskId};
use x100_core::message::Route;
use x100_core::run::{Lease, LeaseEvent, LeaseState, RunEvent, View};
use x100_core::spec::SpecKind;
use x100_core::task::{Outcome, TaskState};
use x100_core::terminal::{Chunk, ChunkKind, TermPos};
use x100_harness::terminal::{Emulator, Size};
use x100_harness::testing::Reply;
use x100_proto::ErrorCode;

const BRD: &str = "# A todo app\n\nAdd, tick off and remove todos in the browser.\n";

struct Ran {
    project: ProjectId,
    lead: AgentId,
    lease: Lease,
}

const NAME: (&str, &str) = ("Todo app", "todo-app");
fn tool_reply(program: Program, name: &str, input: serde_json::Value) -> Reply {
    match program {
        Program::Claude => Reply::Tool {
            name: format!("mcp__x100__{name}"),
            input,
        },
        Program::Codex => exec(format!("text(await tools.mcp__x100__{name}({input}));")),
    }
}

const HELLO: &str = "Hello! What would you like to build?";

async fn run_brief(
    r: &Real,
    greet: Vec<Reply>,
    program: Program,
    replies: impl FnOnce(TaskId) -> Vec<Reply>,
) -> Ran {
    let project = r.project().await;
    for reply in greet {
        r.provider.reply(reply);
    }
    r.allow(project).await;
    r.say(project, "hi").await;
    let lead = r.lead(project);
    r.until("the project lead says hello and goes idle", |p| {
        let replied = p
            .messages()
            .any(|m| m.message.route == Route::LeadToBuilder && m.message.body == HELLO);
        (replied && p.agent(lead)?.state == AgentState::Idle).then_some(())
    })
    .await;
    let s = r.client.project(project).unwrap();
    let said: Vec<_> = s
        .messages()
        .filter(|m| m.message.route == Route::LeadToBuilder)
        .map(|m| m.message.body.clone())
        .collect();
    assert_eq!(said, [HELLO], "only the message reached the builder");
    let s = r.client.project(project).unwrap();
    assert_eq!(s.tasks().count(), 0, "a greeting opens no task");
    assert_eq!(s.project().unwrap().name(), NAME.0);
    let first_lease = *s.agent(lead).unwrap().leases.first().unwrap();
    r.provider.reply(tool_reply(program, "write_spec", json!({"spec":"brd","status":"draft","body":"# BRD\n## Todo app\nManage tasks in the browser."})));
    r.provider.reply(tool_reply(program, "raise_task", json!({"title":"Todo app","ask":"Write the BRD for a todo app, then report.","attachments":[],"serves":{"spec":"brd","section":"Todo app"}})));
    r.provider.reply(Reply::Text("Ready to start.".into()));
    r.say(project, "Plan the todo app.").await;
    let task = r
        .until("the task is planned", |p| {
            (p.agent(lead)?.state == AgentState::Idle)
                .then(|| p.tasks().next().map(|t| t.task.id))
                .flatten()
        })
        .await;
    let first_pids = crash(&r.data, first_lease);
    r.until("the first lease fails", |p| {
        matches!(p.lease(first_lease)?.state, LeaseState::Failed(_)).then_some(())
    })
    .await;
    r.provider
        .reply(tool_reply(program, "start_task", json!({"task":task})));
    for reply in replies(task) {
        r.provider.reply(reply);
    }
    r.provider.reply(Reply::Text("Nothing else.".into()));
    r.say(project, "Start the planned task.").await;
    let (scratch, lease) = r
        .until(
            "the project lead's connection in the worktree starts",
            |p| match p.agent(lead)?.leases.as_slice() {
                [scratch, lease] => Some((*scratch, *lease)),
                _ => None,
            },
        )
        .await;
    let first = Watch::new(
        r.client
            .follow_terminal(project, lease, None)
            .await
            .unwrap(),
    );
    let s = r.client.project(project).unwrap();
    let project_state = s.project().unwrap();
    assert_eq!(project_state.name(), NAME.0);
    let code = r.projects_root().join(NAME.1);
    assert_eq!(project_state.code_dir.as_deref(), Some(code.as_path()));
    assert_eq!(scratch, first_lease);
    fenced_takeover(r, project, scratch, lease, &first_pids).await;
    r.until("the brief's task is done", |p| {
        matches!(p.task(task)?.state, TaskState::Done(..)).then_some(())
    })
    .await;
    one_thread_across(r, project, lead, scratch, lease).await;
    let warm_after = |turns: u32| {
        move |p: &x100_core::fold::ProjectState| {
            let d = p.lease(lease)?;
            (d.state == LeaseState::Warm && d.turns == turns).then_some(())
        }
    };
    r.until("the first turn ends", warm_after(1)).await;
    let s = r.client.project(project).unwrap();
    let record = &s.lease(lease).unwrap().grant;
    assert_eq!(record.view, View::Terminal);
    assert_eq!(record.harness, r.harness());
    assert_eq!(
        s.spec(SpecKind::Brd).expect("the BRD is written").spec.body,
        BRD
    );
    let Some(TaskState::Done(_, report)) = s.task(task).map(|t| &t.state) else {
        unreachable!()
    };
    assert_eq!(report.outcome, Outcome::Completed);
    assert_eq!(report.summary, "The BRD is written.");

    let backlog = read_all(&r.client, project, lease).await.len();
    let late_client = r.another_client().await;
    let mut late = Watch::new(
        late_client
            .follow_terminal(project, lease, None)
            .await
            .unwrap(),
    );
    late.until(backlog).await;
    r.say(project, "Anything else?").await;
    r.until("the second turn ends", warm_after(2)).await;
    assert_eq!(
        r.client
            .project(project)
            .unwrap()
            .agent(lead)
            .unwrap()
            .leases,
        vec![scratch, lease],
        "one connection in the worktree did all the work"
    );

    late.until(backlog + 1).await;
    let read = read_all(&r.client, project, lease).await;
    assert!(matches!(read[0].1.what, ChunkKind::Resize { .. }));
    let mut first = first;
    first.until(read.len()).await;
    late.until(read.len()).await;
    for (who, w) in [("the first client", &first), ("the late client", &late)] {
        let seen = w.seen();
        let positions: Vec<u64> = seen.iter().map(|(p, _, _)| p.0).collect();
        let expected: Vec<u64> = (1..=positions.len() as u64).collect();
        assert_eq!(positions, expected, "{who} got every chunk once, in order");
        let got: Vec<_> = seen
            .iter()
            .take(read.len())
            .map(|(p, c, _)| (*p, c.clone()))
            .collect();
        assert_eq!(got, read, "{who} got what the daemon recorded");
    }
    let replayed = Emulator::replay(late.seen().iter().take(read.len()).map(|(_, c, _)| c))
        .unwrap()
        .text();
    let recorded = Emulator::replay(read.iter().map(|(_, c)| c))
        .unwrap()
        .text();
    assert_eq!(
        replayed, recorded,
        "the followed screen is the recorded one"
    );
    assert!(!recorded.trim().is_empty(), "the screen shows something");

    let log = r
        .client
        .read_events_after(project, None, 10_000)
        .await
        .unwrap();
    let at = |wanted: fn(&LeaseEvent) -> bool| -> Vec<_> {
        log.iter()
            .filter(|e| matches!(&e.event, ProjectEvent::Lease { lease: d, event } if *d == lease && wanted(event)))
            .map(|e| e.at)
            .collect()
    };
    let started = at(|e| matches!(e, LeaseEvent::TurnStarted { .. }));
    let ended = at(|e| matches!(e, LeaseEvent::TurnEnded));
    let turns: Vec<_> = started.into_iter().zip(ended).collect();
    assert_eq!(turns.len(), 2);
    let during = |w: &Watch| {
        w.seen()
            .iter()
            .any(|(p, _, got)| p.0 > 1 && turns.iter().any(|(from, to)| got >= from && got < to))
    };
    assert!(during(&first), "no chunk arrived during a turn");

    resize_from_a_viewer(r, project, lease).await;
    Ran {
        project,
        lead,
        lease,
    }
}

async fn fenced_takeover(
    r: &Real,
    project: ProjectId,
    first: Lease,
    second: Lease,
    first_pids: &[u32],
) {
    assert_eq!(
        second,
        Lease {
            run: first.run,
            generation: first.generation + 1
        },
        "the takeover is the run's next lease generation"
    );
    for pid in first_pids {
        assert!(
            !running(*pid) && group_members(*pid).is_empty(),
            "generation {} is reaped before generation {} starts",
            first.generation,
            second.generation
        );
    }
    assert!(
        lease_pids(&r.data, first).is_empty(),
        "the reaped lease is forgotten"
    );
    let log = r
        .client
        .read_events_after(project, None, 10_000)
        .await
        .unwrap();
    let failed = log.iter().position(|e| {
        matches!(&e.event, ProjectEvent::Lease { lease, event: LeaseEvent::Failed(_) } if *lease == first)
    });
    let granted = log.iter().position(|e| {
        matches!(&e.event, ProjectEvent::Run { run, event: RunEvent::LeaseGranted { generation, .. } } if *run == second.run && *generation == second.generation)
    });
    assert!(
        failed.is_some() && failed < granted,
        "{failed:?} before {granted:?}"
    );
    let old = read_all(&r.client, project, first).await;
    assert!(!old.is_empty(), "generation 1's terminal is still readable");
    let latest = read_latest(&r.client, project, second.run).await;
    let new = read_all(&r.client, project, second).await;
    assert_eq!(
        latest, new,
        "a read that names no generation reads the live one"
    );
    assert_ne!(old, new, "each generation keeps its own terminal");
}

async fn one_thread_across(
    r: &Real,
    project: ProjectId,
    lead: AgentId,
    first: Lease,
    second: Lease,
) {
    let items = x100_client::thread_view::read_agent_items(&r.client, project, lead)
        .await
        .unwrap();
    let threads: std::collections::BTreeSet<_> = items
        .iter()
        .filter(|i| i.lease == Some(first) || i.lease == Some(second))
        .map(|i| (i.thread.clone(), i.lease))
        .collect();
    let keys: std::collections::BTreeSet<_> = threads.iter().map(|(t, _)| t.clone()).collect();
    let leases: std::collections::BTreeSet<_> = threads.iter().map(|(_, l)| *l).collect();
    assert_eq!(
        keys.len(),
        1,
        "one thread across both generations: {threads:?}"
    );
    assert_eq!(leases.len(), 2, "both generations wrote to it: {threads:?}");
}

async fn resize_from_a_viewer(r: &Real, project: ProjectId, lease: Lease) {
    let resizes = |chunks: &[(TermPos, Chunk)]| -> Vec<(u16, u16)> {
        chunks
            .iter()
            .filter_map(|(_, c)| match c.what {
                ChunkKind::Resize { cols, rows } => Some((cols, rows)),
                ChunkKind::Output { .. } => None,
            })
            .collect()
    };
    let before = read_all(&r.client, project, lease).await;
    assert_eq!(
        resizes(&before),
        [(100, 40)],
        "it started at the default size"
    );
    r.client
        .resize_terminal(project, lease.run, 90, 30)
        .await
        .expect("a live connection takes a viewer's size");
    let until = std::time::Instant::now() + PATIENCE;
    let after = loop {
        let chunks = read_all(&r.client, project, lease).await;
        let at = chunks
            .iter()
            .position(|(_, c)| c.what == ChunkKind::Resize { cols: 90, rows: 30 });
        let redrawn = at.is_some_and(|at| {
            chunks[at + 1..]
                .iter()
                .any(|(_, c)| matches!(c.what, ChunkKind::Output { .. }))
        });
        if redrawn {
            break chunks;
        }
        assert!(
            std::time::Instant::now() < until,
            "the program did not redraw after the resize: {:?}",
            resizes(&chunks)
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    };
    assert_eq!(resizes(&after), [(100, 40), (90, 30)]);
    let screen = Emulator::replay(after.iter().map(|(_, c)| c)).unwrap();
    assert_eq!(screen.size(), Size { cols: 90, rows: 30 });
    assert!(
        !screen.text().trim().is_empty(),
        "it redrew at the new size"
    );
    for line in screen.text().lines() {
        assert!(line.chars().count() <= 90, "{line:?}");
    }

    r.client
        .resize_terminal(project, lease.run, 90, 30)
        .await
        .expect("the same size again is taken");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let again = read_all(&r.client, project, lease).await;
    assert_eq!(
        resizes(&again),
        [(100, 40), (90, 30)],
        "and records nothing"
    );

    let refused = |e: x100_client::ClientError| match e {
        x100_client::ClientError::Rpc(e) => e.code,
        other => panic!("{other}"),
    };
    let tiny = r.client.resize_terminal(project, lease.run, 4, 2).await;
    assert_eq!(tiny.map_err(refused), Err(ErrorCode::Rejected));
    let gone = r
        .client
        .resize_terminal(project, x100_core::id::RunId::from_u128(404), 90, 30)
        .await;
    assert_eq!(gone.map_err(refused), Err(ErrorCode::NotFound));
}

async fn stop_and_check_nothing_is_left(mut r: Real, project: ProjectId, pids: &[u32]) {
    r.daemon.terminate();
    gone(pids).await;
    for pid in pids {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !group_members(*pid).is_empty() {
            assert!(
                std::time::Instant::now() < until,
                "process group {pid}: {:?}",
                group_members(*pid)
            );
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }
    r.assert_nothing_else_left_the_machine(project);
    assert_eq!(r.provider.unused(), 0, "every scripted reply was asked for");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_brief_runs_on_claude_codes_terminal_and_is_followed_live() {
    let Some(r) = Real::start(Program::Claude).await else {
        return;
    };
    let outside = r.dir.path().join("outside.txt");
    let ran = {
        let outside = outside.clone();
        let greet = vec![
            Reply::Tool {
                name: "mcp__x100__post".into(),
                input: json!({ "to": "lead", "text": HELLO, "attachments": [] }),
            },
            Reply::Text("Said hello.".into()),
        ];
        run_brief(&r, greet, Program::Claude, move |task| {
            vec![
                Reply::Tool {
                    name: "Bash".into(),
                    input: json!({
                        "command": format!(
                            "echo escaped > {} || true; echo \"inside $(hostname)\"",
                            outside.display()
                        ),
                        "description": "Write outside the worktree",
                    }),
                },
                Reply::Tool {
                    name: "mcp__x100__write_spec".into(),
                    input: json!({ "spec": "brd", "status": "draft", "body": BRD }),
                },
                Reply::Tool {
                    name: "mcp__x100__report".into(),
                    input: json!({
                        "task": task,
                        "outcome": "completed",
                        "coverage": [{"requirement":"Write the BRD","spec":"BRD: Todo app","met":true,"how":"Read the saved BRD."}], "summary": "The BRD is written.",
                    }),
                },
                Reply::Text("Done: the BRD is written and the task reported.".into()),
            ]
        })
        .await
    };
    assert!(!outside.exists(), "a command wrote outside its sandbox");
    let told = r
        .provider
        .requests()
        .iter()
        .any(|q| q.body["messages"].to_string().contains("inside x100"));
    assert!(told, "the command ran in the sandbox and the model saw it");
    let transcript = x100_client::thread_view::read_agent_items(&r.client, ran.project, ran.lead)
        .await
        .unwrap();
    let printed = transcript.iter().any(|e| {
        matches!(&e.body, x100_core::thread::ItemBody::ToolResult { output, .. }
            if output.contains("inside x100"))
    });
    assert!(printed, "the command's output is in the transcript");

    let pids = lease_pids(&r.data, ran.lease);
    assert_eq!(pids.len(), 1, "{pids:?}");
    assert!(running(pids[0]), "the warm connection is live");
    stop_and_check_nothing_is_left(r, ran.project, &pids).await;
}

fn patch(name: &str) -> Reply {
    Reply::Freeform {
        name: "apply_patch".into(),
        input: format!("*** Begin Patch\n*** Add File: {name}\n+- buy milk\n*** End Patch\n"),
    }
}

fn delete(name: &str) -> Reply {
    Reply::Freeform {
        name: "apply_patch".into(),
        input: format!("*** Begin Patch\n*** Delete File: {name}\n*** End Patch\n"),
    }
}

fn exec(code: String) -> Reply {
    Reply::Freeform {
        name: "exec".into(),
        input: code,
    }
}

fn codex_greet() -> Vec<Reply> {
    let message = json!({ "to": "lead", "text": HELLO, "attachments": [] });
    vec![
        exec(format!(
            "const r = await tools.mcp__x100__post({message}); text(JSON.stringify(r));"
        )),
        Reply::Text("Said hello.".into()),
    ]
}

fn codex_replies(task: TaskId) -> Vec<Reply> {
    let spec = json!({ "spec": "brd", "status": "draft", "body": BRD });
    let report = json!({ "task": task, "outcome": "completed", "coverage": [{"requirement":"Write the BRD","spec":"BRD: Todo app","met":true,"how":"Read the saved BRD."}], "summary": "The BRD is written." });
    let report = exec(format!(
        "const r = await tools.mcp__x100__report({report}); text(JSON.stringify(r));"
    ));
    vec![
        patch("../escaped.md"),
        patch("todo.md"),
        exec(format!(
            "const r = await tools.mcp__x100__write_spec({spec}); text(JSON.stringify(r));"
        )),
        report.clone(),
        delete("todo.md"),
        report,
        Reply::Text("Done: the BRD is written and the task reported.".into()),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn a_brief_runs_on_codexs_terminal_and_is_followed_live() {
    let Some(r) = Real::start(Program::Codex).await else {
        return;
    };
    let ran = run_brief(&r, codex_greet(), Program::Codex, codex_replies).await;
    let worktree = x100_store::Git::new(r.projects_root().join(NAME.1)).worktree_path(ran.lead);
    assert!(
        !worktree.join("../escaped.md").exists(),
        "a write left the worktree"
    );
    assert!(
        !worktree.join("todo.md").exists(),
        "the project lead deleted it"
    );
    assert!(
        !r.projects_root().join(NAME.1).join("todo.md").exists(),
        "the project lead's own file is on main"
    );
    let told = r
        .provider
        .requests()
        .iter()
        .any(|q| q.body["input"].to_string().contains("Failed to write file"));
    assert!(told, "the patch outside the worktree failed in the sandbox");
    let pids = lease_pids(&r.data, ran.lease);
    assert_eq!(
        pids.len(),
        2,
        "the app-server and the terminal attached to it: {pids:?}"
    );
    stop_and_check_nothing_is_left(r, ran.project, &pids).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_codex_terminal_connection_left_by_a_killed_daemon_is_gone_after_a_restart() {
    let Some(mut r) = Real::start(Program::Codex).await else {
        return;
    };
    let ran = run_brief(&r, codex_greet(), Program::Codex, codex_replies).await;
    let pids = lease_pids(&r.data, ran.lease);
    assert_eq!(pids.len(), 2, "{pids:?}");
    r.daemon.kill9();
    let outlived: Vec<u32> = pids.iter().copied().filter(|p| running(*p)).collect();
    eprintln!("left running by the killed daemon: {outlived:?} of {pids:?}");
    r.restart().await;
    gone(&pids).await;
    for pid in &pids {
        assert_eq!(
            group_members(*pid),
            Vec::<u32>::new(),
            "process group {pid}"
        );
    }
    let (project, lease) = (ran.project, ran.lease);
    r.client
        .wait_for(PATIENCE, |s| {
            let live = s.projects.get(&project)?.lease(lease)?.state.is_live();
            (!live).then_some(())
        })
        .await
        .expect("the log shows the connection ended");
    stop_and_check_nothing_is_left(r, ran.project, &pids).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_harness_whose_login_is_missing_is_passed_over_and_a_new_project_runs_on_logins()
{
    let Some(mut r) = Real::start(Program::Claude).await else {
        return;
    };
    let missing = r.dir.path().join("no-login-here");
    r.restart_with("X100_CODEX_LOGIN", missing.display().to_string())
        .await;
    let daemon = r
        .client
        .wait_for(PATIENCE, |s| {
            let m = s.daemon.machines().next()?;
            (!m.passed_over.is_empty()).then(|| s.daemon.clone())
        })
        .await
        .expect("the scan says what it passed over");
    let machine = daemon.machines().next().unwrap();
    let kind_of = |id: &x100_core::id::HarnessId| daemon.harness(*id).unwrap().kind.clone();
    let mut on_machine: Vec<HarnessKind> = machine.harnesses.iter().map(kind_of).collect();
    on_machine.sort_by_key(|k| format!("{k:?}"));
    let mut expected = vec![HarnessKind::ClaudeCode, HarnessKind::ClaudeCodeTerminal];
    if installed_codex() {
        expected.push(HarnessKind::Codex);
    }
    if installed_agy() {
        expected.push(HarnessKind::Antigravity);
        expected.push(HarnessKind::AntigravityLogin);
    }
    expected.sort_by_key(|k| format!("{k:?}"));
    assert_eq!(on_machine, expected);
    assert_eq!(machine.passed_over.len(), 1);
    assert_eq!(machine.passed_over[0].kind, HarnessKind::CodexTerminal);
    assert!(
        machine.passed_over[0]
            .why
            .contains(&missing.display().to_string()),
        "{:?}",
        machine.passed_over[0]
    );
    let claude = machine
        .harnesses
        .iter()
        .find(|h| kind_of(h) == HarnessKind::ClaudeCodeTerminal)
        .unwrap();
    let login = daemon.harness(*claude).unwrap().login.clone().unwrap();
    assert!(login.0.ends_with("claude-login"), "{login:?}");

    let project = r
        .client
        .create_project(x100_proto::ProjectSource::New {
            name: "Project".into(),
        })
        .await
        .unwrap();
    let state = r
        .client
        .wait_for(PATIENCE, |s| s.projects.get(&project)?.project().cloned())
        .await
        .unwrap();
    let allowed: Vec<_> = state.settings.allowed.iter().copied().collect();
    let mut expected_allowed = vec![*claude];
    if let Some(agy) = machine
        .harnesses
        .iter()
        .find(|h| kind_of(h) == HarnessKind::AntigravityLogin)
    {
        expected_allowed.push(*agy);
    }
    expected_allowed.sort();
    assert_eq!(allowed, expected_allowed);
    let offered = daemon.harness(*claude).unwrap().models.len();
    assert!(
        offered > 1,
        "Claude Code offers more than one model: {offered}"
    );
    let lead_range = state.team.effort(state.lead).unwrap();
    assert_eq!(
        (lead_range.min(), lead_range.max()),
        (Effort::Medium, Effort::High)
    );
    r.daemon.terminate();
}

fn installed_codex() -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("codex").is_file()))
}

fn installed_agy() -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("agy").is_file()))
}
