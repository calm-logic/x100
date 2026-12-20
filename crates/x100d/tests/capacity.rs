mod common;

use std::collections::HashMap;
use std::time::Duration;

use common::*;
use x100_client::Client;
use x100_client::wording::{Names, line};
use x100_core::action::AskMeAbout;
use x100_core::agent::{AgentEvent, AgentState, Waiting};
use x100_core::capacity::Account;
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::ProjectState;
use x100_core::harness::HarnessKind;
use x100_core::id::{HarnessId, ProjectId};
use x100_core::money::{Money, Percent};
use x100_core::project::Settings;
use x100_core::run::{Incompatible, RoomWait};
use x100_core::settings::DaemonSetting;
use x100_core::task::{TaskEvent, TaskState};
use x100_core::time::Timestamp;
use x100_proto::{
    CreateProject, LogId, LogPage, Page, ReadLog, SendChat, SetClock, SetDaemonSetting,
};

const START: Timestamp = Timestamp::from_millis(1_794_387_600_000);
const HOUR: Duration = Duration::from_secs(3600);
const RUN: Duration = Duration::from_secs(90);

const SCRIPT: &str = include_str!("scripts/capacity.toml");

struct Run {
    _env: Env,
    _daemon: DaemonProc,
    client: Client,
    project: ProjectId,
    harness: HarnessId,
}

impl Run {
    async fn start(script: &str) -> Run {
        let env = Env::new();
        let scripts = env.dir.path().join("capacity-scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        std::fs::write(scripts.join("subscription.toml"), script).unwrap();
        let daemon = DaemonProc::spawn(vec![
            "--data-dir".into(),
            env.data.clone().into(),
            "--projects-root".into(),
            env.projects_root().into(),
            "--scripts-dir".into(),
            scripts.into(),
            "--fake-harness".into(),
            env!("CARGO_BIN_EXE_x100d-fake-harness").into(),
            "--fake-clock".into(),
            START.as_millis().to_string().into(),
        ]);
        let client = env.client().await;
        client
            .request(SetDaemonSetting {
                setting: DaemonSetting::DefaultWaitDeadline(7 * 24 * HOUR),
            })
            .await
            .unwrap();
        let harness = client.with_state(|s| {
            s.daemon
                .harnesses()
                .find(|h| {
                    h.kind
                        == HarnessKind::Custom {
                            name: "fake-subscription".into(),
                        }
                })
                .map(|h| h.id)
                .expect("the script's harness")
        });
        let settings = Settings {
            effort: x100_core::effort::EffortRange::FULL,
            ask_me_about: AskMeAbout::HighRiskOnly,
            budget: Money::from_dollars(50),

            review: Default::default(),
            sandbox: Default::default(),

            remote_repo: false,
            specs: true,
            spec_dir: "specs".into(),
            max_delegation_depth: x100_core::project::MAX_DELEGATION_DEPTH,
            max_open_children: x100_core::project::MAX_OPEN_CHILDREN,
            code_mode: false,
            after_merge: None,
            pipeline: Vec::new(),
            reflection: Default::default(),
            allowed: [harness].into(),
        };
        let project = client
            .request(CreateProject {
                source: x100_proto::ProjectSource::New {
                    name: "Project".into(),
                },
                settings: Some(settings),
            })
            .await
            .unwrap()
            .project;
        seed_request(&client, project).await;
        let run = Run {
            _env: env,
            _daemon: daemon,
            client,
            project,
            harness,
        };
        run.settle().await;
        run
    }

    fn state(&self) -> ProjectState {
        self.client
            .with_state(|s| s.projects.get(&self.project).cloned())
            .expect("the project")
    }

    async fn settle(&self) {
        let project = self.project;
        self.client
            .wait_for(RUN, move |s| {
                let p = s.projects.get(&project)?;
                let busy = p.agents().any(|a| a.state == AgentState::Working)
                    || p.live_leases()
                        .any(|d| !matches!(d.state, x100_core::run::LeaseState::Warm));
                (!busy).then_some(())
            })
            .await
            .expect("the project settles");
    }

    async fn until(&self, what: &str, done: impl Fn(&ProjectState) -> bool + Send + 'static) {
        let project = self.project;
        let reached = self
            .client
            .wait_for(RUN, move |s| {
                s.projects.get(&project).filter(|p| done(p)).map(|_| ())
            })
            .await;
        if reached.is_err() {
            panic!(
                "timed out waiting until {what}; the Log:\n{}",
                self.lines().await.join("\n")
            );
        }
    }

    async fn log(&self) -> Vec<Envelope<ProjectEvent>> {
        let page = self
            .client
            .request(ReadLog {
                log: LogId::Project(self.project),
                page: Page::OldestFirst {
                    after: None,
                    limit: 10_000,
                },
            })
            .await
            .unwrap();
        match page {
            LogPage::Project { events } => events,
            LogPage::Daemon { .. } => panic!("the project's log"),
        }
    }

    async fn lines(&self) -> Vec<String> {
        let log = self.log().await;
        let (project, daemon) = self
            .client
            .with_state(|s| (s.projects.get(&self.project).cloned(), s.daemon.clone()));
        let project = project.unwrap();
        let files = HashMap::new();
        let names = Names {
            project: &project,
            daemon: &daemon,
            files: &files,
        };
        log.iter()
            .map(|e| {
                let l = line(e, &names);
                format!("{} | {}", l.who, l.text)
            })
            .collect()
    }
}

fn done(s: &ProjectState, title: &str) -> bool {
    s.tasks()
        .any(|t| t.task.title == title && matches!(t.state, TaskState::Done(..)))
}

fn assignee(s: &ProjectState, title: &str) -> x100_core::id::AgentId {
    let t = s.tasks().find(|t| t.task.title == title).unwrap();
    t.state.assignment().unwrap().assignee
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_nearly_spent_window_queues_new_agents_until_its_reset_then_starts_them_in_order() {
    let run = Run::start(SCRIPT).await;
    run.client
        .request(SendChat {
            target: None,
            project: run.project,
            body: "Start: go".into(),
            attachments: vec![],
            in_reply_to: None,
            pick: None,
        })
        .await
        .unwrap();
    run.until(
        "the worker in flight is done and the plan's Review run, in flight too, accepted it",
        |s| done(s, "long-one") && done(s, "plan"),
    )
    .await;
    run.settle().await;

    let account = Account::Harness(run.harness);
    let resets = START + HOUR;
    let five = run.client.with_state(|s| {
        s.daemon
            .windows(&account)
            .iter()
            .find(|w| w.window.name == "5-hour")
            .cloned()
    });
    let five = five.expect("the 5-hour window is recorded");
    assert_eq!(five.window.used.value(), 96);
    assert_eq!(five.window.resets_at, Some(resets));

    let s = run.state();
    for title in ["w-later", "w-urgent", "w-normal"] {
        let agent = s.agent(assignee(&s, title)).unwrap();
        let AgentState::Waiting(Waiting::ForRoom(why)) = &agent.state else {
            panic!("{title} is not queued: {:?}", agent.state);
        };
        assert!(
            why.contains(&Incompatible::Allowance {
                account: account.clone(),
                window: "5-hour".into(),
                used: Percent::new(96).unwrap(),
                stops_at: Percent::new(90).unwrap(),
                resets_at: Some(resets),
            }),
            "{title}: {why:?}"
        );
        assert_eq!(
            RoomWait::of(why),
            RoomWait::Queued {
                expected: Some(resets)
            }
        );
        assert!(agent.leases.is_empty(), "{title} started no connection");
        assert!(!done(&s, title));
    }
    let long = s.agent(assignee(&s, "long-one")).unwrap();
    assert_eq!(long.leases.len(), 1);
    assert_eq!(s.lease(long.leases[0]).unwrap().turns, 2);
    let dev = s.agents().find(|a| a.name == "Dev").unwrap().id;
    assert!(
        !run.log().await.iter().any(|e| matches!(
            &e.event,
            ProjectEvent::Agent { agent, event: AgentEvent::Delivered { what: x100_core::inbox::InboxItem::NoRoom { .. }, .. } } if *agent == dev
        )),
        "Dev is not told of a queue it can do nothing about"
    );

    let view = run.client.with_state(|st| {
        x100_client::capacity::CapacityView::read(
            st.projects.get(&run.project).unwrap(),
            &st.daemon,
            None,
        )
    });
    let windows = &view.allowances[0].windows;
    assert_eq!(windows[0].summary(), "96% used, resets 11 Nov 10:00:00");
    assert!(windows[0].holding && !windows[1].holding);
    let order: Vec<_> = view.queue.iter().map(|q| q.agent.as_str()).collect();
    assert_eq!(
        order,
        ["Urgent", "Normal", "Dev", "Later"],
        "the plan's Review run ran in flight; Dev's turn to hear the verdict on its work is new work"
    );
    assert_eq!(view.queue[0].expected(), "expected 11 Nov 10:00:00");

    run.client.request(SetClock { at: resets }).await.unwrap();
    run.until("every queued task is reported", |s| {
        ["w-later", "w-urgent", "w-normal"].iter().all(|title| {
            s.tasks().any(|t| {
                t.task.title == *title
                    && matches!(t.state, TaskState::InReview(..) | TaskState::Done(..))
            })
        })
    })
    .await;
    run.settle().await;
    let log = run.log().await;
    let s = run.state();
    let reported: Vec<&str> = log
        .iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::Task {
                task,
                event: TaskEvent::Reported(_),
            } => s.task(*task).map(|t| t.task.title.as_str()),
            _ => None,
        })
        .filter(|t| t.starts_with("w-"))
        .collect();
    assert_eq!(reported, ["w-urgent", "w-normal", "w-later"]);
    for title in ["w-later", "w-urgent", "w-normal"] {
        let agent = s.agent(assignee(&s, title)).unwrap();
        let started = s.lease(agent.leases[0]).unwrap().started;
        assert!(started >= resets, "{title} started only after the reset");
    }
    let five = run.client.with_state(|s| {
        s.daemon
            .windows(&account)
            .iter()
            .find(|w| w.window.name == "5-hour")
            .map(|w| w.window.used.value())
    });
    assert_eq!(five, Some(0), "the reset is recorded");

    let lines = run.lines().await;
    let queued: Vec<&String> = lines.iter().filter(|l| l.contains("Queued")).collect();
    assert_eq!(queued.len(), 4, "{lines:#?}");
    assert!(
        queued[0].contains("has used 96% of its 5-hour window")
            && queued[0].contains("starts only below 90%"),
        "{}",
        queued[0]
    );
    eprintln!("The Log, oldest first:\n{}", lines.join("\n"));
}

fn twenty() -> String {
    let mut lead = String::new();
    for n in 1..=18 {
        lead.push_str(&format!(
            "  {{ call = {{ delegate = {{ name = \"W{n}\", task = {{ new = {{ title = \"part-{n}\", ask = \"Build part {n}.\", attachments = [] }} }}, effort = \"low\" }} }} }},\n"
        ));
    }
    format!(
        r#"
[harness]
name = "fake-twenty"

[[model]]
model = "fake-twenty"
context_window = 200000
cache_lifetime_secs = 1
efforts = ["low", "medium", "high"]
price = {{ input = 1.0, output = 5.0 }}

[[turn]]
when = {{ start_pack_contains = "NAME: Lead\n", input_contains = "A message from the builder." }}
steps = [{{ call = {{ task = {{ raise = {{ title = "Start: build it all", ask = "Start: build it all.", attachments = [], specs = ["specs/request.md#request"] }} }} }}, save = "requested" }},
  {{ call = {{ delegate = {{ name = "Dev", task = {{ new = {{ title = "plan", ask = "Hand out the work.", attachments = [] }} }}, effort = "low" }} }} }},
  {{ call = {{ report = {{ task = "{{{{requested.task}}}}", outcome = "completed", summary = "Handed to Dev.", coverage = [{{ requirement = "Hand the work out", spec = "specs/request.md#request", met = true, how = "Delegated the work to Dev." }}] }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "NAME: Lead\n", input_contains = "Reviewed: " }}
repeat = true
steps = [{{ text = "noted" }}]

[[turn]]
when = {{ start_pack_contains = "NAME: Lead\n" }}
repeat = true
steps = [{{ text = "Noted." }}]

[[turn]]
when = {{ start_pack_contains = "NAME: Dev\n", input_contains = "Hand out the work." }}
steps = [
{lead}  {{ call = {{ report = {{ task = "{{{{input:Task}}}}", outcome = "completed", summary = "Handed out." }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "NAME: Dev\n", input_contains = "Reviewed: " }}
repeat = true
steps = [{{ text = "noted" }}]

[[turn]]
when = {{ start_pack_contains = "NAME: Dev\n" }}
repeat = true
steps = [{{ text = "Noted." }}]

[[turn]]
when = {{ input_contains = "part-" }}
repeat = true
steps = [
  {{ run = "mkdir -p target && head -c 2097152 /dev/zero > target/build.bin" }},
  {{ sleep_ms = 400 }},
  {{ usage = {{ input = 2000, output = 400 }} }},
  {{ call = {{ report = {{ task = "{{{{input:Task}}}}", outcome = "completed", summary = "Built." }} }} }},
]
"#
    )
}

fn descendants(root: u32) -> Vec<u32> {
    let mut parent: Vec<(u32, u32)> = Vec::new();
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let after = stat.rsplit_once(')').map_or("", |(_, rest)| rest);
        if let Some(ppid) = after.split_whitespace().nth(1).and_then(|p| p.parse().ok()) {
            parent.push((pid, ppid));
        }
    }
    let mut out = vec![root];
    let mut i = 0;
    while i < out.len() {
        let at = out[i];
        out.extend(parent.iter().filter(|(_, pp)| *pp == at).map(|(p, _)| *p));
        i += 1;
    }
    out.remove(0);
    out
}

fn status_kb(pid: u32, field: &str) -> u64 {
    std::fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with(field))
                .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
        })
        .unwrap_or(0)
}

fn bytes_under(dir: &std::path::Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => bytes_under(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map_or(0, |m| m.len()),
            _ => 0,
        })
        .sum()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn twenty_agents_run_a_scripted_project_to_the_end_within_the_caps() {
    const CAP: u32 = 6;
    let env = Env::new();
    let scripts = env.dir.path().join("twenty-scripts");
    std::fs::create_dir_all(&scripts).unwrap();
    std::fs::write(scripts.join("twenty.toml"), twenty()).unwrap();
    let daemon = DaemonProc::spawn(vec![
        "--data-dir".into(),
        env.data.clone().into(),
        "--projects-root".into(),
        env.projects_root().into(),
        "--scripts-dir".into(),
        scripts.into(),
        "--fake-harness".into(),
        env!("CARGO_BIN_EXE_x100d-fake-harness").into(),
    ]);
    let client = env.client().await;
    uncontained_if_no_sandbox(&client).await;
    let (machine, harness) = client.with_state(|s| {
        (
            s.daemon.machines().next().map(|m| m.id).unwrap(),
            s.daemon.harnesses().next().map(|h| h.id).unwrap(),
        )
    });
    client
        .request(x100_proto::SetMachineCap { machine, cap: CAP })
        .await
        .unwrap();
    let settings = Settings {
        effort: x100_core::effort::EffortRange::FULL,
        ask_me_about: AskMeAbout::HighRiskOnly,
        budget: Money::from_dollars(50),

        review: Default::default(),
        sandbox: Default::default(),

        remote_repo: false,
        specs: true,
        spec_dir: "specs".into(),
        max_delegation_depth: x100_core::project::MAX_DELEGATION_DEPTH,
        max_open_children: 18,
        code_mode: false,
        after_merge: None,
        pipeline: Vec::new(),
        reflection: Default::default(),
        allowed: [harness].into(),
    };
    let project = client
        .request(CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Project".into(),
            },
            settings: Some(settings),
        })
        .await
        .unwrap()
        .project;
    seed_request(&client, project).await;
    client
        .request(SendChat {
            target: None,
            project,
            body: "Start: go".into(),
            attachments: vec![],
            in_reply_to: None,
            pick: None,
        })
        .await
        .unwrap();

    let finished = |s: &ProjectState| {
        let parts: Vec<_> = s
            .tasks()
            .filter(|t| t.task.title.starts_with("part-"))
            .collect();
        parts.len() == 18
            && parts
                .iter()
                .all(|t| !matches!(t.state, TaskState::InProgress(_)))
            && s.live_leases()
                .all(|d| matches!(d.state, x100_core::run::LeaseState::Warm))
    };
    let pid = daemon.pid();
    let (mut most_live, mut most_room_kb, mut most_children) = (0usize, 0u64, 0usize);
    let (cpu_daemon0, cpu_children0) = cpu_ticks(pid);
    let load0 = load_average();
    let started = std::time::Instant::now();
    loop {
        let (live, done) = client.with_state(|s| {
            s.projects
                .get(&project)
                .map_or((0, false), |p| (p.live_leases().count(), finished(p)))
        });
        most_live = most_live.max(live);
        let children = descendants(pid);
        most_children = most_children.max(children.len());
        let kb: u64 = children.iter().map(|c| status_kb(*c, "VmRSS:")).sum();
        most_room_kb = most_room_kb.max(kb);
        if done {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(240),
            "the project did not finish"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let took = started.elapsed();
    let (cpu_daemon1, cpu_children1) = cpu_ticks(pid);
    let load1 = load_average();
    let daemon_peak_kb = status_kb(pid, "VmHWM:");
    let s = client
        .with_state(|s| s.projects.get(&project).cloned())
        .unwrap();
    let (reviewers, staff): (Vec<_>, Vec<_>) =
        s.agents().partition(|a| a.name.starts_with("Review of "));
    assert_eq!(
        staff.len(),
        20,
        "the project lead, a lead and eighteen workers"
    );
    for part in s
        .tasks()
        .filter(|t| t.task.title.starts_with("part-"))
        .filter(|t| matches!(t.state, TaskState::InReview(..) | TaskState::Done(..)))
    {
        let reviews: Vec<_> = s
            .runs()
            .filter(|r| r.run.purpose == x100_core::run::RunPurpose::Review)
            .filter(|r| r.run.task == Some(part.task.id))
            .collect();
        assert_eq!(reviews.len(), 1, "{} has one Review run", part.task.title);
        assert!(reviewers.iter().any(|a| a.id == reviews[0].run.agent));
    }
    let log = {
        let page = client
            .request(ReadLog {
                log: LogId::Project(project),
                page: Page::OldestFirst {
                    after: None,
                    limit: 100_000,
                },
            })
            .await
            .unwrap();
        match page {
            LogPage::Project { events } => events,
            LogPage::Daemon { .. } => unreachable!(),
        }
    };
    let (replayed, over) = most_live_in(&log);
    assert!(
        replayed <= CAP as usize,
        "{replayed} connections were live at once in the log, over the cap of {CAP}:\n{}",
        over.join("\n")
    );
    assert!(
        most_live <= CAP as usize,
        "{most_live} connections were live at once as the client sampled it, over the cap of {CAP}, \
         though never more than {replayed} in the log"
    );
    assert!(replayed >= 2, "connections ran side by side");
    let held_by_cap = log
        .iter()
        .filter(|e| {
            matches!(&e.event, ProjectEvent::Agent { event: AgentEvent::NoRoom(why), .. }
                if why.iter().any(|w| matches!(w, Incompatible::MachineFull { .. })))
        })
        .count();
    assert!(held_by_cap > 0, "the cap held some workers back");
    let leases = s.leases().count();
    let data = bytes_under(&env.data);
    let code = bytes_under(&env.projects_root());
    eprintln!(
        "TWENTY: {} agents, {leases} connections, cap {CAP}, most live at once {most_live}, \
         {held_by_cap} refusals for the cap, {took:?}; daemon peak RSS {} MB; everything it ran at \
         once, at most {} processes, peak RSS {} MB; data directory {} MB; code directories {} MB",
        s.agents().count(),
        daemon_peak_kb / 1024,
        most_children,
        most_room_kb / 1024,
        data >> 20,
        code >> 20
    );
    let daemon_cpu = cpu_daemon1.saturating_sub(cpu_daemon0) as f64 / 100.0;
    let agents_cpu = cpu_children1.saturating_sub(cpu_children0) as f64 / 100.0;
    eprintln!(
        "TWENTY CPU: daemon {daemon_cpu:.2} s, reaped agent-process CPU {agents_cpu:.2} s over \
         {took:?} on {} cores; load average {load0} at the start, {load1} at the end",
        std::thread::available_parallelism().map_or(0, |n| n.get())
    );
}

fn cpu_ticks(pid: u32) -> (u64, u64) {
    let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return (0, 0);
    };
    let Some((_, rest)) = stat.rsplit_once(')') else {
        return (0, 0);
    };
    let field = |i: usize| {
        rest.split_whitespace()
            .nth(i)
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0)
    };
    (field(11) + field(12), field(13) + field(14))
}

fn load_average() -> String {
    std::fs::read_to_string("/proc/loadavg")
        .map(|s| s.split_whitespace().take(3).collect::<Vec<_>>().join(" "))
        .unwrap_or_else(|_| "unknown".into())
}

const LIMITED: &str = r#"
[harness]
name = "fake-subscription"

[[model]]
model = "fake-sub"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "A message from the builder." }
steps = [{ call = { task = { raise = { title = "Start: build it", ask = "Start: build it.", attachments = [], specs = ["specs/request.md#request"] } } }, save = "requested" },
  { call = { delegate = { name = "Dev", task = { new = { title = "build", ask = "Build it.", attachments = [] } }, effort = "low" } } },
  { call = { report = { task = "{{requested.task}}", outcome = "completed", summary = "Handed to Dev.", coverage = [{ requirement = "Hand out the work", spec = "specs/request.md#request", met = true, how = "Delegated the build to Dev." }] } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n" }
repeat = true
steps = [{ text = "Noted." }]

[[turn]]
when = { start_pack_contains = "NAME: Dev\n" }
repeat = true
steps = [{ text = "Building." }, { fail = "usage_limit", detail = "You've hit your 5-hour limit · resets 1:20pm (America/Chicago)" }]
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_limit_through_the_daemon_spends_the_login_until_the_time_in_the_zone_it_names() {
    const SAID: &str = "You've hit your 5-hour limit \u{b7} resets 1:20pm (America/Chicago)";
    let run = Run::start(LIMITED).await;
    run.client
        .request(SendChat {
            target: None,
            project: run.project,
            body: "Start: go".into(),
            attachments: vec![],
            in_reply_to: None,
            pick: None,
        })
        .await
        .unwrap();
    run.until("Dev is queued for the reset", |s| {
        s.agents()
            .any(|a| a.name == "Dev" && matches!(a.state, AgentState::Waiting(Waiting::ForRoom(_))))
    })
    .await;
    run.settle().await;
    let until = x100_harness::limits::read_limit(SAID, START)
        .resets_at
        .expect("the words name a time");
    let account = Account::Harness(run.harness);
    let window = run
        .client
        .with_state(|s| s.daemon.windows(&account).first().cloned())
        .expect("the window is recorded");
    assert_eq!(window.window.name, "5-hour");
    assert_eq!(window.window.used.value(), 100);
    assert_eq!(window.window.resets_at, Some(until));
    assert_eq!(window.limit.as_deref(), Some(SAID));
    assert!(run.client.with_state(|s| s.daemon.cool_offs().is_empty()));
    let s = run.state();
    let dev = s.agents().find(|a| a.name == "Dev").unwrap();
    assert_eq!(dev.leases.len(), 1, "no retry before the reset");
    let lines = run.lines().await;
    let queued = lines
        .iter()
        .find(|l| l.contains("Queued Dev"))
        .expect("the Log says Dev is queued");
    assert!(queued.contains("has used up its 5-hour window"), "{queued}");
    eprintln!("{queued}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reset_that_fell_due_while_the_daemon_was_stopped_fires_when_it_starts_and_the_queue_drains()
 {
    const AHEAD: u64 = 45;
    let env = Env::new();
    let scripts = env.dir.path().join("restart-scripts");
    std::fs::create_dir_all(&scripts).unwrap();
    let script = SCRIPT
        .replace(
            "resets_in_secs = 3600",
            &format!("resets_in_secs = {AHEAD}"),
        )
        .replace(
            "input_contains = \"Hand out the work.\" }\nsteps = [\n",
            &format!(
                "input_contains = \"Hand out the work.\" }}\nsteps = [\n  {{ windows = [{{ name = \"5-hour\", used = 96, resets_in_secs = {AHEAD} }}] }},\n"
            ),
        );
    assert!(script.contains(&format!(
        "used = 96, resets_in_secs = {AHEAD} }}] }},\n  {{ call = {{ delegate"
    )));
    std::fs::write(scripts.join("subscription.toml"), script).unwrap();
    let args = vec![
        "--data-dir".into(),
        env.data.clone().into(),
        "--projects-root".into(),
        env.projects_root().into(),
        "--scripts-dir".into(),
        scripts.into(),
        "--fake-harness".into(),
        env!("CARGO_BIN_EXE_x100d-fake-harness").into(),
    ];
    let mut daemon = DaemonProc::spawn(args.clone());
    let client = env.client().await;
    uncontained_if_no_sandbox(&client).await;
    let harness = client.with_state(|s| s.daemon.harnesses().next().map(|h| h.id).unwrap());
    let settings = Settings {
        effort: x100_core::effort::EffortRange::FULL,
        ask_me_about: AskMeAbout::HighRiskOnly,
        budget: Money::from_dollars(50),

        review: Default::default(),
        sandbox: Default::default(),

        remote_repo: false,
        specs: true,
        spec_dir: "specs".into(),
        max_delegation_depth: x100_core::project::MAX_DELEGATION_DEPTH,
        max_open_children: x100_core::project::MAX_OPEN_CHILDREN,
        code_mode: false,
        after_merge: None,
        pipeline: Vec::new(),
        reflection: Default::default(),
        allowed: [harness].into(),
    };
    let project = client
        .request(CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Project".into(),
            },
            settings: Some(settings),
        })
        .await
        .unwrap()
        .project;
    seed_request(&client, project).await;
    let sent = std::time::Instant::now();
    client
        .request(SendChat {
            target: None,
            project,
            body: "Start: go".into(),
            attachments: vec![],
            in_reply_to: None,
            pick: None,
        })
        .await
        .unwrap();
    let queued = |s: &ProjectState| {
        s.agents()
            .filter(|a| matches!(a.state, AgentState::Waiting(Waiting::ForRoom(_))))
            .count()
    };
    client
        .wait_for(RUN, move |s| {
            s.projects
                .get(&project)
                .filter(|p| queued(p) == 4)
                .map(|_| ())
        })
        .await
        .expect("all four workers are queued");
    assert!(
        sent.elapsed() < Duration::from_secs(AHEAD),
        "the queue formed before the reset"
    );
    let account = Account::Harness(harness);
    let resets = client
        .with_state(|s| s.daemon.windows(&account).first()?.window.resets_at)
        .expect("the window's reset");
    drop(client);
    daemon.terminate();

    tokio::time::sleep(Duration::from_secs(AHEAD) + Duration::from_secs(2)).await;
    let _daemon = DaemonProc::spawn(args);
    let client = env.client().await;
    client
        .wait_for(RUN, move |s| {
            let p = s.projects.get(&project)?;
            let reported = p
                .tasks()
                .filter(|t| t.task.title.starts_with("w-") || t.task.title == "long-one")
                .all(|t| !matches!(t.state, TaskState::InProgress(_)));
            reported.then_some(())
        })
        .await
        .expect("the queue drains after the restart");
    let until = std::time::Instant::now() + RUN;
    let reset = loop {
        let log = match client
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
        };
        if let Some(found) = log
            .into_iter()
            .find(|e| matches!(&e.event, x100_core::event::DaemonEvent::WindowReset { .. }))
        {
            break found;
        }
        assert!(
            std::time::Instant::now() < until,
            "the overdue reset job fired and recorded the reset"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert!(reset.at >= resets);
}

fn most_live_in(log: &[Envelope<ProjectEvent>]) -> (usize, Vec<String>) {
    let mut state = ProjectState::default();
    let (mut most, mut at) = (0, 0);
    for (i, envelope) in log.iter().enumerate() {
        state.apply(envelope).expect("the log folds");
        let live = state.live_leases().count();
        if live > most {
            (most, at) = (live, i);
        }
    }
    let around = log[at.saturating_sub(10)..(at + 3).min(log.len())]
        .iter()
        .map(|e| format!("#{} {:?} {:?}", e.seq.0, e.by, e.event))
        .collect();
    (most, around)
}
