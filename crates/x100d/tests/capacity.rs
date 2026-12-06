//! Capacity through a real daemon: a login's usage window nearly spent queues new workers with
//! the reason and the time they are expected to start, lets work in flight and the agents that
//! coordinate go on, and at the window's reset starts the queue in order. The daemon is a child
//! process on the fake clock, so turns run one at a time and the order is the same every run.

mod common;

use std::collections::HashMap;
use std::time::Duration;

use common::*;
use x100_client::Client;
use x100_client::wording::{Names, line};
use x100_core::action::AskMeAbout;
use x100_core::agent::{AgentEvent, AgentState, Waiting};
use x100_core::capacity::Account;
use x100_core::driver::{DriverWait, Incompatible};
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::ProjectState;
use x100_core::harness::HarnessKind;
use x100_core::id::{HarnessId, ProjectId};
use x100_core::money::{Money, Percent};
use x100_core::project::Settings;
use x100_core::settings::DaemonSetting;
use x100_core::task::{TaskEvent, TaskState};
use x100_core::time::Timestamp;
use x100_proto::{
    CreateProject, LogId, LogPage, Page, ReadLog, SendChat, SetClock, SetDaemonSetting,
};

const START: Timestamp = Timestamp::from_millis(1_794_387_600_000);
const HOUR: Duration = Duration::from_secs(3600);
/// How long a step may take before the test gives up: a guard against a hang. With other builds
/// running on the machine a step took more than the 30 seconds this was.
const RUN: Duration = Duration::from_secs(90);

/// The chief forms a lead, Dev, which hands four tasks to new workers. The first worker reports
/// the login's five-hour window at 96 percent and notes its progress, so it is in flight. The
/// other three are new work, marked later, urgent and normal.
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
            ask_me_about: AskMeAbout::HighRiskOnly,
            budget: Money::from_dollars(50),

            review: Default::default(),
            sandbox: Default::default(),

            remote_repo: false,
            after_merge: None,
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

    /// Until no agent is working and no driver is in a turn.
    async fn settle(&self) {
        let project = self.project;
        self.client
            .wait_for(RUN, move |s| {
                let p = s.projects.get(&project)?;
                let busy = p.agents().any(|a| a.state == AgentState::Working)
                    || p.live_drivers()
                        .any(|d| !matches!(d.state, x100_core::driver::DriverState::Warm));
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

    /// The Log tab's lines, oldest first.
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

#[tokio::test(flavor = "multi_thread")]
async fn a_nearly_spent_window_queues_new_workers_until_its_reset_then_starts_them_in_order() {
    let run = Run::start(SCRIPT).await;
    run.client
        .request(SendChat {
            project: run.project,
            body: "Start: go".into(),
            attachments: vec![],
            in_reply_to: None,
            pick: None,
        })
        .await
        .unwrap();
    run.until("the worker in flight is done and reviewed", |s| {
        done(s, "long-one") && done(s, "plan")
    })
    .await;
    run.settle().await;

    // The window as the daemon recorded it, and its reset as a job.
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

    // The three new workers are queued with the reason and the time they are expected to start.
    let s = run.state();
    for title in ["w-later", "w-urgent", "w-normal"] {
        let agent = s.agent(assignee(&s, title)).unwrap();
        let AgentState::Waiting(Waiting::ForDriver(why)) = &agent.state else {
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
            DriverWait::of(why),
            DriverWait::Queued {
                expected: Some(resets)
            }
        );
        assert!(agent.drivers.is_empty(), "{title} started no driver");
        assert!(!done(&s, title));
    }
    // Work in flight finished on its own driver, and the lead and the chief, inside their
    // reserve, went on: Dev accepted the worker's report and the chief accepted Dev's.
    let long = s.agent(assignee(&s, "long-one")).unwrap();
    assert_eq!(long.drivers.len(), 1);
    assert_eq!(s.driver(long.drivers[0]).unwrap().turns, 2);
    // Nobody was woken to hear that the workers are queued.
    let dev = s.agents().find(|a| a.role == "Dev").unwrap().id;
    assert!(
        !run.log().await.iter().any(|e| matches!(
            &e.event,
            ProjectEvent::Agent { agent, event: AgentEvent::Delivered { what: x100_core::inbox::InboxItem::NoDriver { .. }, .. } } if *agent == dev
        )),
        "Dev is not told of a queue it can do nothing about"
    );

    // The Budget tab's view of it: the window holding new work back, and the queue in the order
    // it will start.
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
    assert_eq!(order, ["Urgent", "Normal", "Later"]);
    assert_eq!(view.queue[0].expected(), "expected 11 Nov 10:00:00");

    // At the reset the queue drains: urgent, then normal, then later.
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
        let started = s.driver(agent.drivers[0]).unwrap().started;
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
    assert_eq!(queued.len(), 3, "{lines:#?}");
    assert!(
        queued[0].contains("has used 96% of its 5-hour window")
            && queued[0].contains("starts only below 90%"),
        "{}",
        queued[0]
    );
    eprintln!("The Log, oldest first:\n{}", lines.join("\n"));
}

/// Twenty agents: the chief, a lead and eighteen workers, each of which writes two megabytes of
/// build output into its worktree, works a moment and reports. Warm drivers retire after a
/// second, so the machine's cap of six is what paces the workers.
fn twenty() -> String {
    let mut lead = String::new();
    for n in 1..=18 {
        lead.push_str(&format!(
            "  {{ call = {{ delegate = {{ to = {{ new_worker = {{ role = \"W{n}\", charter = \"Builds.\" }} }}, task = {{ new = {{ title = \"part-{n}\", ask = \"Build part {n}.\", attachments = [] }} }}, effort = \"low\" }} }} }},\n"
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
when = {{ start_pack_contains = "ROLE: Chief\n", input_contains = "A message from the builder." }}
steps = [{{ call = {{ write_spec = {{ spec = "brd", status = "draft", body = "Business requirements\n## Request\nTwenty agents at once." }} }} }},
  {{ call = {{ raise_task = {{ title = "Start: build it all", ask = "Start: build it all.", attachments = [], serves = {{ spec = "brd", section = "Request" }} }} }}, save = "requested" }},
  {{ call = {{ start_task = {{ task = "{{{{requested.task}}}}" }} }} }},
  {{ call = {{ form_team = {{ leads = [{{ role = "Dev", charter = "Does the work.", effort = {{ min = "low", max = "high" }}, budget = 20000000 }}] }} }}, save = "team" }},
  {{ call = {{ delegate = {{ to = {{ child = "{{{{team.Dev}}}}" }}, task = {{ new = {{ title = "plan", ask = "Hand out the work.", attachments = [] }} }}, effort = "low" }} }} }},
  {{ call = {{ report = {{ task = "{{{{requested.task}}}}", outcome = "completed", summary = "Handed to Dev.", coverage = [{{ requirement = "Hand the work out", spec = "BRD: Request", met = true, how = "Delegated the work to Dev." }}] }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Chief\n", input_contains = "Report on: " }}
repeat = true
steps = [{{ call = {{ review = {{ task = "{{{{input:Report on}}}}", verdict = "accept" }} }} }}]

[[turn]]
when = {{ start_pack_contains = "ROLE: Chief\n" }}
repeat = true
steps = [{{ text = "Noted." }}]

[[turn]]
when = {{ start_pack_contains = "ROLE: Dev\n", input_contains = "Hand out the work." }}
steps = [
{lead}  {{ call = {{ report = {{ task = "{{{{input:Task}}}}", outcome = "completed", summary = "Handed out." }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Dev\n", input_contains = "Report on: " }}
repeat = true
steps = [{{ call = {{ review = {{ task = "{{{{input:Report on}}}}", verdict = "accept" }} }} }}]

[[turn]]
when = {{ start_pack_contains = "ROLE: Dev\n" }}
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

/// Every process below `root`, by walking the parents in `/proc`.
fn descendants(root: u32) -> Vec<u32> {
    let mut parent: Vec<(u32, u32)> = Vec::new();
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        // The command is in brackets and may hold spaces; the parent is the second field after it.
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

/// A field of `/proc/<pid>/status` in kilobytes.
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

#[tokio::test(flavor = "multi_thread")]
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
        ask_me_about: AskMeAbout::HighRiskOnly,
        budget: Money::from_dollars(50),

        review: Default::default(),
        sandbox: Default::default(),

        remote_repo: false,
        after_merge: None,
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
    client
        .request(SendChat {
            project,
            body: "Start: go".into(),
            attachments: vec![],
            in_reply_to: None,
            pick: None,
        })
        .await
        .unwrap();

    // Sample the live drivers and the memory of everything the daemon runs until the end.
    let finished = |s: &ProjectState| {
        let parts: Vec<_> = s
            .tasks()
            .filter(|t| t.task.title.starts_with("part-"))
            .collect();
        parts.len() == 18
            && parts
                .iter()
                .all(|t| !matches!(t.state, TaskState::InProgress(_)))
            && s.live_drivers()
                .all(|d| matches!(d.state, x100_core::driver::DriverState::Warm))
    };
    let pid = daemon.pid();
    let (mut most_live, mut most_room_kb, mut most_children) = (0usize, 0u64, 0usize);
    // The window runs from after the brief's send returned until the run is finished. The daemon's
    // CPU is the change in its own time over it. The children's CPU is the change in cutime and
    // cstime, which the kernel credits when the daemon waits for a child: so it can include CPU a
    // child used before the window, and it leaves out a child still alive at the end, such as a
    // warm driver.
    let (cpu_daemon0, cpu_children0) = cpu_ticks(pid);
    let load0 = load_average();
    let started = std::time::Instant::now();
    loop {
        let (live, done) = client.with_state(|s| {
            s.projects
                .get(&project)
                .map_or((0, false), |p| (p.live_drivers().count(), finished(p)))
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
    // VmHWM is the daemon's peak over its whole life, so it can include the time before the run.
    let daemon_peak_kb = status_kb(pid, "VmHWM:");
    let s = client
        .with_state(|s| s.projects.get(&project).cloned())
        .unwrap();
    assert_eq!(
        s.agents().count(),
        20,
        "the chief, a lead and eighteen workers"
    );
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
    // Every state the log passes through, event by event, as a client folds it: the sample above
    // sees only some of them. A count over the cap here names the events that made it; one over
    // the cap only in the sample would be a client that folded something the log does not hold.
    let (replayed, over) = most_live_in(&log);
    assert!(
        replayed <= CAP as usize,
        "{replayed} drivers were live at once in the log, over the cap of {CAP}:\n{}",
        over.join("\n")
    );
    assert!(
        most_live <= CAP as usize,
        "{most_live} drivers were live at once as the client sampled it, over the cap of {CAP}, \
         though never more than {replayed} in the log"
    );
    assert!(replayed >= 2, "drivers ran side by side");
    let held_by_cap = log
        .iter()
        .filter(|e| {
            matches!(&e.event, ProjectEvent::Agent { event: AgentEvent::NoDriver(why), .. }
                if why.iter().any(|w| matches!(w, Incompatible::MachineFull { .. })))
        })
        .count();
    assert!(held_by_cap > 0, "the cap held some workers back");
    let drivers = s.drivers().count();
    let data = bytes_under(&env.data);
    let code = bytes_under(&env.projects_root());
    eprintln!(
        "TWENTY: {} agents, {drivers} drivers, cap {CAP}, most live at once {most_live}, \
         {held_by_cap} refusals for the cap, {took:?}; daemon peak RSS {} MB; everything it ran at \
         once, at most {} processes, peak RSS {} MB; data directory {} MB; code directories {} MB",
        s.agents().count(),
        daemon_peak_kb / 1024,
        most_children,
        most_room_kb / 1024,
        data >> 20,
        code >> 20
    );
    // Ticks are at USER_HZ, 100 a second on every Linux target this runs on.
    let daemon_cpu = cpu_daemon1.saturating_sub(cpu_daemon0) as f64 / 100.0;
    let agents_cpu = cpu_children1.saturating_sub(cpu_children0) as f64 / 100.0;
    eprintln!(
        "TWENTY CPU: daemon {daemon_cpu:.2} s, reaped agent-process CPU {agents_cpu:.2} s over \
         {took:?} on {} cores; load average {load0} at the start, {load1} at the end",
        std::thread::available_parallelism().map_or(0, |n| n.get())
    );
}

/// The daemon's own CPU time and that of the children it has reaped, in clock ticks, from
/// `/proc/<pid>/stat`: `utime + stime` and `cutime + cstime`.
fn cpu_ticks(pid: u32) -> (u64, u64) {
    let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return (0, 0);
    };
    // The command name is in parentheses and may hold spaces, so the fields count from the last `)`.
    let Some((_, rest)) = stat.rsplit_once(')') else {
        return (0, 0);
    };
    // The fields after the name start at field 3, the state: utime is field 14, stime 15, cutime 16
    // and cstime 17, which are indices 11 to 14 here.
    let field = |i: usize| {
        rest.split_whitespace()
            .nth(i)
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0)
    };
    (field(11) + field(12), field(13) + field(14))
}

/// The one, five and fifteen minute load averages, as the kernel reports them at this moment.
fn load_average() -> String {
    std::fs::read_to_string("/proc/loadavg")
        .map(|s| s.split_whitespace().take(3).collect::<Vec<_>>().join(" "))
        .unwrap_or_else(|_| "unknown".into())
}

/// The chief forms Dev and hands it the work, and Dev's turn stops on the login's limit in the
/// words that stopped three builders on one login at once on 2026-11-17.
const LIMITED: &str = r#"
[harness]
name = "fake-subscription"

[[model]]
model = "fake-sub"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "A message from the builder." }
steps = [{ call = { write_spec = { spec = "brd", status = "draft", body = "Business requirements\n## Request\nOne login, used up." } } },
  { call = { raise_task = { title = "Start: build it", ask = "Start: build it.", attachments = [], serves = { spec = "brd", section = "Request" } } }, save = "requested" },
  { call = { start_task = { task = "{{requested.task}}" } } },
  { call = { form_team = { leads = [{ role = "Dev", charter = "Does the work.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Dev}}" }, task = { new = { title = "build", ask = "Build it.", attachments = [] } }, effort = "low" } } },
  { call = { report = { task = "{{requested.task}}", outcome = "completed", summary = "Handed to Dev.", coverage = [{ requirement = "Hand out the work", spec = "BRD: Request", met = true, how = "Delegated the build to Dev." }] } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n" }
repeat = true
steps = [{ text = "Noted." }]

[[turn]]
when = { start_pack_contains = "ROLE: Dev\n" }
repeat = true
steps = [{ text = "Building." }, { fail = "usage_limit", detail = "You've hit your 5-hour limit · resets 1:20pm (America/Chicago)" }]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_limit_through_the_daemon_spends_the_login_until_the_time_in_the_zone_it_names() {
    const SAID: &str = "You've hit your 5-hour limit \u{b7} resets 1:20pm (America/Chicago)";
    let run = Run::start(LIMITED).await;
    run.client
        .request(SendChat {
            project: run.project,
            body: "Start: go".into(),
            attachments: vec![],
            in_reply_to: None,
            pick: None,
        })
        .await
        .unwrap();
    run.until("Dev is queued for the reset", |s| {
        s.agents().any(|a| {
            a.role == "Dev" && matches!(a.state, AgentState::Waiting(Waiting::ForDriver(_)))
        })
    })
    .await;
    run.settle().await;
    let until = x100_drivers::limits::read_limit(SAID, START)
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
    let dev = s.agents().find(|a| a.role == "Dev").unwrap();
    assert_eq!(dev.drivers.len(), 1, "no retry before the reset");
    let lines = run.lines().await;
    let queued = lines
        .iter()
        .find(|l| l.contains("Queued Dev"))
        .expect("the Log says Dev is queued");
    assert!(queued.contains("has used up its 5-hour window"), "{queued}");
    eprintln!("{queued}");
}

/// The daemon is stopped while workers are queued for a window, and started again on the real
/// clock after its reset time has passed: the overdue reset job fires as the daemon starts, the
/// reset is recorded, and the queue drains.
#[tokio::test(flavor = "multi_thread")]
async fn a_reset_that_fell_due_while_the_daemon_was_stopped_fires_when_it_starts_and_the_queue_drains()
 {
    // The window resets this long after the first worker reports it, on the real clock, and all
    // four workers must have queued by then, as `sent.elapsed()` checks. Twenty seconds was not
    // enough with other builds running beside the test.
    const AHEAD: u64 = 45;
    let env = Env::new();
    let scripts = env.dir.path().join("restart-scripts");
    std::fs::create_dir_all(&scripts).unwrap();
    // Turns run side by side on the real clock, so Dev reports the window before it hands out the
    // work, and all four workers queue.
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
        ask_me_about: AskMeAbout::HighRiskOnly,
        budget: Money::from_dollars(50),

        review: Default::default(),
        sandbox: Default::default(),

        remote_repo: false,
        after_merge: None,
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
    let sent = std::time::Instant::now();
    client
        .request(SendChat {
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
            .filter(|a| matches!(a.state, AgentState::Waiting(Waiting::ForDriver(_))))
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

    // Stopped through the reset.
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
    // The queue can drain from the window's own state before the job that records the reset has
    // appended it, so the log is read until the event is in it, not once.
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

/// The most drivers live at once in any state `log` passes through, folded an event at a time, and
/// the events around the first state with the most, for a count over the cap to name its cause.
fn most_live_in(log: &[Envelope<ProjectEvent>]) -> (usize, Vec<String>) {
    let mut state = ProjectState::default();
    let (mut most, mut at) = (0, 0);
    for (i, envelope) in log.iter().enumerate() {
        state.apply(envelope).expect("the log folds");
        let live = state.live_drivers().count();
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
