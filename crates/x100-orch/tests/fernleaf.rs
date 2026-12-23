mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use common::*;
use x100_core::agent::AgentEvent;
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, InboxItemId, JobId, TaskId, WaitId};
use x100_core::inbox::InboxItem;
use x100_core::job::{JobState, ProjectJob, ProjectRoutine};
use x100_core::message::Route;
use x100_core::party::Party;
use x100_core::run::{EndReason, LeaseEvent, LeaseState, RetireReason};
use x100_core::spec::SpecLink;
use x100_core::task::{Opening, Outcome, Phase, TaskState};
use x100_core::time::Timestamp;
use x100_core::wait::WaitEnd;

const SCRIPT: &str = include_str!("scripts/fernleaf.toml");
const DAY: Duration = Duration::from_secs(24 * 3600);
const BRIEF: &str = "# Brief\n\n## Launch\nA waitlist page for Fernleaf, a plant shop.\n";

async fn run() -> World {
    let w = World::new(Setup {
        files: &[("specs/brief.md", BRIEF)],
        ..Setup::new(SCRIPT)
    })
    .await;
    w.say("Launch Fernleaf\nA landing page for Fernleaf, a plant shop, with a waitlist.")
        .await;
    w.settle().await;

    let s = w.state();
    assert!(
        s.agents().all(|a| a.name != "Marketing"),
        "Marketing is minted only when the builder answers"
    );

    let question = s
        .open_questions()
        .next()
        .expect("the project lead asked the builder")
        .message
        .id;
    let site = task(&s, "Build the site");
    assert!(matches!(s.task(site).unwrap().state, TaskState::Done(..)));
    w.orch
        .send_chat(w.project, "Forest greens.".into(), vec![], Some(question))
        .await
        .expect("the answer is sent");
    w.settle().await;

    advance_clock(&w, START + HOUR).await;
    advance_clock(&w, START + 2 * HOUR).await;
    advance_clock(&w, START + 2 * HOUR + DAY).await;
    let smoke = w
        .state()
        .jobs()
        .find(|j| matches!(j.job.does, ProjectJob::Delegate { .. }))
        .map(|j| j.job.id)
        .expect("the daily job");
    w.orch
        .cancel_job(w.project, smoke)
        .await
        .expect("the builder cancels it");
    w.settle().await;
    w
}

async fn advance_clock(w: &World, at: Timestamp) {
    tokio::time::timeout(WAIT, async {
        while w.orch.turns_in_flight().await != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the project loop applies the turn-end notices before the clock advances");
    w.clock_to(at).await;
    w.settle().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fernleaf_runs_as_an_organisation() {
    let w = run().await;
    let s = w.state();
    let log = w.log();
    print_summary(&s, &log);

    let lead = s.project().unwrap().lead;
    let role = |r: &str| agent(&s, r);
    let holder = |title: &str| {
        s.task(task(&s, title))
            .and_then(|t| t.state.assignment())
            .map(|a| a.assignee)
            .expect(title)
    };
    let (tech, product, marketing) = (holder("Build the site"), role("Product"), role("Marketing"));

    assert_eq!(
        std::fs::read_to_string(w.project_dir().join("specs/brief.md")).unwrap(),
        BRIEF,
        "the spec file is the builder's, as it was"
    );

    let under = |a: AgentId| -> BTreeSet<String> {
        s.agents()
            .filter(|c| s.parent_of(c.id) == Some(a) && !c.name.starts_with("Review of "))
            .map(|c| c.name.clone())
            .collect()
    };
    let reviews: Vec<_> = s
        .runs()
        .filter(|r| r.run.purpose == x100_core::run::RunPurpose::Review)
        .collect();
    assert!(
        !reviews.is_empty(),
        "each report to an agent has its Review run"
    );
    for review in reviews {
        let task = s.task(review.run.task.expect("bound")).unwrap();
        let a = task.state.assignment().expect("assigned");
        let over = match a.delegator {
            Party::Builder => Party::Agent(a.assignee),
            by => by,
        };
        assert_eq!(
            s.parent_of(review.run.agent).map(Party::Agent),
            Some(over),
            "a Review run sits under its task's delegator, and the whole's under the lead"
        );
        assert_ne!(review.run.agent, a.assignee);
        assert!(!review.is_open(), "every review gave its verdict");
    }
    assert_eq!(
        under(lead),
        ["Tech", "Product", "Marketing"].map(String::from).into()
    );
    for a in [tech, product, marketing] {
        assert_eq!(s.parent_of(a), Some(lead));
    }
    assert_eq!(
        under(tech),
        ["Backend", "Frontend"].map(String::from).into()
    );
    assert_eq!(under(product), ["Research"].map(String::from).into());
    assert_eq!(
        under(role("Backend")),
        ["Migrations"].map(String::from).into()
    );
    assert_eq!(under(marketing), ["Copywriter"].map(String::from).into());

    for delegatee in [tech, product, marketing] {
        let first_item = first_seq(
            &log,
            |e| matches!(e, ProjectEvent::Agent { agent, event: AgentEvent::Delivered { .. } } if *agent == delegatee),
        );
        let first_lease = first_seq(&log, |e| {
            matches!(e, ProjectEvent::Run { run, event: x100_core::run::RunEvent::LeaseGranted { .. } }
                if s.run(*run).is_some_and(|r| r.run.agent == delegatee))
        });
        assert!(
            first_item < first_lease,
            "an agent started before it had work"
        );
    }
    let answered = first_seq(
        &log,
        |e| matches!(e, ProjectEvent::MessageSent(m) if m.route == Route::BuilderToLead && m.in_reply_to.is_some()),
    );
    assert!(
        first_seq(
            &log,
            |e| matches!(e, ProjectEvent::AgentAdded(a) if a.id == marketing)
        ) > answered,
        "Marketing's first work came with the builder's answer"
    );

    let prd_task = task(&s, "Write the PRD");
    let thread = s
        .thread(x100_core::comment::Target::Task(prd_task))
        .expect("PRD task thread");
    let asked = thread
        .iter()
        .filter_map(|e| e.comment())
        .find(|c| c.by == Party::Agent(product) && c.body.contains("Which framework"))
        .expect("Product asks Tech in the task thread");
    let told = thread
        .iter()
        .filter_map(|e| e.comment())
        .find(|c| c.by == Party::Agent(lead) && c.body.contains("Astro with Tailwind"))
        .expect("the project lead, Product's delegator, answers in the task thread");
    assert_eq!(told.in_reply_to, Some(asked.id));
    assert!(s.actions().any(|a| {
        a.action.agent == product
            && a.error.as_deref().is_some_and(|e| {
                e.contains("only the project lead calls `update_project_settings`")
            })
    }));

    let question = s
        .messages()
        .find(|m| m.message.route == Route::LeadToBuilder && m.message.is_builder_question())
        .expect("a question to the builder");
    let answer = s.message(question.reply.expect("answered")).unwrap();
    assert_eq!(answer.message.route, Route::BuilderToLead);

    let first_pack = |a: AgentId| {
        let lease = s.agent(a).unwrap().leases[0];
        w.system_prompt(lease).expect("the system prompt")
    };
    let lead_pack = first_pack(lead);
    assert!(lead_pack.contains("executive-summary"), "{lead_pack}");
    assert!(!lead_pack.contains("It does not apply to your own work"));
    let tech_pack = first_pack(tech);
    assert!(
        tech_pack.contains("SKILLS YOU CAN LOAD (`load_skill`, by name):\n"),
        "{tech_pack}"
    );
    for name in ["build-and-verify", "design", "brand-kit", "brand-voice"] {
        assert!(
            tech_pack.contains(&format!("\n- {name} (version ")),
            "{tech_pack}"
        );
    }
    assert!(!tech_pack.contains("\nSKILL "), "{tech_pack}");
    assert!(!tech_pack.contains("executive-summary"), "{tech_pack}");

    let statuses: Vec<_> = log
        .iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::TaskOpened {
                opening: Opening::Raised,
                ..
            } => Some("NewIdea"),
            ProjectEvent::Task { event, .. } => Some(event.name()),
            _ => None,
        })
        .collect();
    for status in [
        "NewIdea",
        "Delegated",
        "Reported",
        "Reviewed(Accept)",
        "Merged",
    ] {
        assert!(statuses.contains(&status), "no task went {status}");
    }
    for t in s.tasks() {
        assert!(
            matches!(t.state, TaskState::Done(..)),
            "{} is {}",
            t.task.title,
            t.state.name()
        );
    }
    let brief = task(&s, "Launch Fernleaf");
    let TaskState::Done(asg, report) = &s.task(brief).unwrap().state else {
        unreachable!()
    };
    assert_eq!(
        (asg.delegator, &report.outcome),
        (Party::Builder, &Outcome::Completed)
    );
    assert_eq!(
        s.runs()
            .filter(|r| r.run.purpose == x100_core::run::RunPurpose::Review
                && r.run.task == Some(brief))
            .count(),
        1,
        "the whole had one final review"
    );
    assert!(s.chat().iter().any(|c| !s.is_held_back(c)
        && matches!(
            &c.item,
            x100_core::fold::ChatItem::Report { task, .. } if *task == brief
        )));

    for file in [
        "site/index.html",
        "site/mobile.css",
        "api/waitlist.ts",
        "migrations/0001.sql",
        "copy/launch.md",
    ] {
        assert!(w.project_dir().join(file).exists(), "{file} is not on main");
    }
    for a in [lead, tech, product, marketing] {
        assert!(!under(a).is_empty(), "{a} started nobody");
        assert_eq!(
            written_by_itself(&w.project_dir(), &s, a),
            Vec::<String>::new(),
            "{} wrote into the project itself",
            s.agent(a).unwrap().name
        );
    }

    let research = role("Research");
    let recheck = s
        .jobs()
        .find(|j| {
            matches!(&j.job.does, ProjectJob::Wake { scheduled_by, agent, .. }
            if *scheduled_by == research && *agent == research)
        })
        .expect("Research's own job");
    assert_eq!((recheck.state, recheck.fired), (JobState::Done, 1));
    let woken = woken_by(
        &log,
        research,
        |i| matches!(i, InboxItem::Job { job, .. } if *job == recheck.job.id),
    );
    assert_eq!(woken, Some(WaitEnd::Arrived));
    let leases = &s.agent(research).unwrap().leases;
    assert!(leases.len() >= 2);
    let first = s.lease(leases[0]).unwrap();
    assert_eq!(
        first.state,
        LeaseState::Ended(EndReason::Retired(RetireReason::WarmTooLong))
    );
    let pack = w.initial_context(leases[1]).expect("a start pack");
    assert!(pack.contains("Three found; pricing to recheck."), "{pack}");
    assert!(pack.contains("retired (WarmTooLong)"), "{pack}");
    let woken = given_in(&log, leases[1]);
    assert!(
        woken.iter().any(
            |i| matches!(item_of(&log, *i), InboxItem::Job { job, .. } if job == recheck.job.id)
        )
    );

    let landing = task(&s, "Build the landing page");
    let woken = woken_by(
        &log,
        tech,
        |i| matches!(i, InboxItem::Reviewed { task, .. } if *task == landing),
    );
    assert_eq!(woken, Some(WaitEnd::Arrived));
    let report_item = log
        .iter()
        .find_map(|e| match &e.event {
            ProjectEvent::Agent {
                agent,
                event:
                    AgentEvent::Delivered {
                        item,
                        what: InboxItem::Reviewed { task, .. },
                    },
            } if *agent == tech && *task == landing => Some(*item),
            _ => None,
        })
        .expect("the verdict on the landing page reached Tech");
    assert!(
        handled(&log, report_item),
        "Tech took the verdict up in a turn that completed"
    );

    let smoke = s
        .jobs()
        .find(|j| matches!(j.job.does, ProjectJob::Delegate { .. }))
        .unwrap();
    assert_eq!((smoke.fired, smoke.state), (2, JobState::Cancelled));
    let smoke_tasks: Vec<_> = s
        .tasks()
        .filter(|t| t.task.title == "Run the smoke tests")
        .collect();
    assert_eq!(smoke_tasks.len(), 2);
    let smokers: BTreeSet<AgentId> = smoke_tasks
        .iter()
        .map(|t| t.state.assignment().unwrap().assignee)
        .collect();
    assert_eq!(smokers.len(), 2, "each firing mints its own agent");
    for t in smoke_tasks {
        let asg = t.state.assignment().unwrap();
        assert_eq!(asg.delegator, Party::Agent(lead));
        assert_ne!(asg.assignee, tech);
        assert_eq!(s.agent(asg.assignee).unwrap().name, "Tech");
        assert_eq!(s.parent_of(asg.assignee), Some(lead));
    }

    let roots = s.roots();
    assert_eq!(roots.len(), 1, "one epic");
    let epic = roots[0].task.id;
    assert_eq!(
        roots[0].task.specs,
        [SpecLink::parse("specs/brief.md#launch").unwrap()]
    );
    for t in s.tasks() {
        assert_eq!(
            s.ancestry(t.task.id).last(),
            Some(&epic),
            "{} is not under the epic",
            t.task.title
        );
    }
    assert_eq!(s.tasks().count(), 12, "the same work as before, no more");
    let (site, mobile) = (
        task(&s, "Build the site"),
        task(&s, "Check the mobile layout"),
    );
    assert_eq!(s.task(mobile).unwrap().task.parent, Some(site));
    assert_eq!(s.task(mobile).unwrap().task.raised_by, Party::Agent(tech));
    assert_eq!(s.task(site).unwrap().task.parent, Some(epic));
    assert_eq!(s.rollup(epic).unwrap().phase, Phase::Done);

    assert_invariants(&s, &log);
    w.finish().await;
}

fn assert_invariants(s: &ProjectState, log: &[Envelope<ProjectEvent>]) {
    assert!(
        s.agents().all(|a| a.waits.is_empty()),
        "a wait was left open"
    );
    let opened: BTreeMap<WaitId, JobId> = log
        .iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::Agent {
                event: AgentEvent::WaitOpened(w),
                ..
            } => Some((w.id, w.deadline_job)),
            _ => None,
        })
        .collect();
    assert!(!opened.is_empty());
    for (wait, deadline) in &opened {
        let end = log
            .iter()
            .find_map(|e| match &e.event {
                ProjectEvent::Agent {
                    event: AgentEvent::WaitEnded { wait: w, end },
                    ..
                } if w == wait => Some(*end),
                _ => None,
            })
            .expect("every wait ended");
        let job = s.job(*deadline).unwrap();
        let expected = if end == WaitEnd::Expired {
            JobState::Done
        } else {
            JobState::Cancelled
        };
        assert_eq!(
            job.state, expected,
            "the deadline of a wait that ended {end:?}"
        );
    }
    for j in s.jobs() {
        if let ProjectJob::Routine(ProjectRoutine::WaitDeadline { .. }) = j.job.does {
            assert!(
                !matches!(j.state, JobState::Scheduled { .. }),
                "a deadline outlived its wait"
            );
        }
    }

    assert!(
        s.agents().all(|a| a.inbox.is_empty()),
        "an item was left unhandled"
    );
    for e in log {
        if let ProjectEvent::Agent {
            event: AgentEvent::Delivered { item, .. },
            ..
        } = &e.event
        {
            assert!(
                handled(log, *item),
                "{item} was never handled by a completed turn"
            );
        }
    }

    for t in s.tasks() {
        let Some(asg) = t.state.assignment() else {
            continue;
        };
        assert!(
            !matches!(t.state, TaskState::InProgress(_)),
            "{} never reported",
            t.task.title
        );
        if let Party::Agent(d) = asg.delegator {
            let reached = log.iter().any(|e| matches!(&e.event,
                ProjectEvent::Agent { agent, event: AgentEvent::Delivered { what: InboxItem::Reviewed { task, .. }, .. } }
                    if *agent == d && *task == t.task.id));
            assert!(
                reached,
                "the verdict on {} did not reach its delegator",
                t.task.title
            );
            let reported_to_delegator = log.iter().any(|e| matches!(&e.event,
                ProjectEvent::Agent { agent, event: AgentEvent::Delivered { what: InboxItem::Report { task }, .. } }
                    if *agent == d && *task == t.task.id));
            assert!(
                !reported_to_delegator,
                "the report on {} went to its Review run, not its delegator",
                t.task.title
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_run_is_the_same_every_time() {
    type Run = (Vec<String>, Vec<String>);
    let mut first: Option<Run> = None;
    for run_no in 0..2 {
        let w = run().await;
        let state = ProjectState::fold(&w.log()).unwrap();
        let mut names: Vec<_> = state.agents().map(|a| a.name.clone()).collect();
        names.sort();
        let kinds = (kinds(&w.log()), names);
        w.finish().await;
        match &first {
            None => first = Some(kinds),
            Some(f) => assert_eq!(f, &kinds, "run {run_no} differs from the first"),
        }
    }
}

fn task(s: &ProjectState, title: &str) -> TaskId {
    s.tasks()
        .find(|t| t.task.title == title)
        .map(|t| t.task.id)
        .unwrap_or_else(|| panic!("no task {title}"))
}

fn first_seq(log: &[Envelope<ProjectEvent>], f: impl Fn(&ProjectEvent) -> bool) -> u64 {
    log.iter()
        .find(|e| f(&e.event))
        .map(|e| e.seq.0)
        .unwrap_or(u64::MAX)
}

fn woken_by(
    log: &[Envelope<ProjectEvent>],
    agent: AgentId,
    is: impl Fn(&InboxItem) -> bool,
) -> Option<WaitEnd> {
    let at = log.iter().position(|e| {
        matches!(&e.event, ProjectEvent::Agent { agent: a, event: AgentEvent::Delivered { what, .. } }
            if *a == agent && is(what))
    })?;
    log[at + 1..].iter().find_map(|e| match &e.event {
        ProjectEvent::Agent {
            agent: a,
            event: AgentEvent::WaitEnded { end, .. },
        } if *a == agent => Some(*end),
        _ => None,
    })
}

fn given_in(log: &[Envelope<ProjectEvent>], lease: x100_core::run::Lease) -> Vec<InboxItemId> {
    log.iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::Lease {
                lease: d,
                event: LeaseEvent::TurnStarted { given },
            } if *d == lease => Some(given.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

fn item_of(log: &[Envelope<ProjectEvent>], item: InboxItemId) -> InboxItem {
    log.iter()
        .find_map(|e| match &e.event {
            ProjectEvent::Agent {
                event: AgentEvent::Delivered { item: i, what },
                ..
            } if *i == item => Some(what.clone()),
            _ => None,
        })
        .expect("a delivered item")
}

fn handled(log: &[Envelope<ProjectEvent>], item: InboxItemId) -> bool {
    let mut holder = None;
    for e in log {
        match &e.event {
            ProjectEvent::Lease {
                lease,
                event: LeaseEvent::TurnStarted { given },
            } if given.contains(&item) => {
                holder = Some(*lease);
            }
            ProjectEvent::Lease {
                lease,
                event: LeaseEvent::TurnEnded,
            } if holder == Some(*lease) => return true,
            ProjectEvent::Lease {
                lease,
                event: LeaseEvent::Failed(_) | LeaseEvent::Stopped(_),
            } if holder == Some(*lease) => {
                holder = None;
            }
            _ => {}
        }
    }
    false
}

fn print_summary(s: &ProjectState, log: &[Envelope<ProjectEvent>]) {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for k in kinds(log) {
        *counts.entry(k).or_default() += 1;
    }
    eprintln!("Fernleaf: {} events", log.len());
    fn tasks(s: &ProjectState, t: &x100_core::fold::TaskRecord, depth: usize) {
        eprintln!(
            "{}{} ({}){}",
            "  ".repeat(depth + 1),
            t.task.title,
            t.state.name(),
            t.task
                .specs
                .iter()
                .map(|l| format!(", links {l}"))
                .collect::<String>()
        );
        for c in s.subtasks(t.task.id) {
            tasks(s, c, depth + 1);
        }
    }
    eprintln!("Task tree:");
    for r in s.roots() {
        tasks(s, r, 0);
    }
    for (k, n) in &counts {
        eprintln!("  {n:4} {k}");
    }
    fn tree(s: &ProjectState, a: AgentId, depth: usize) {
        let r = s.agent(a).unwrap();
        eprintln!(
            "{}{} ({}, {} connection(s), {})",
            "  ".repeat(depth + 1),
            r.name,
            r.state.name(),
            r.leases.len(),
            if r.leases.is_empty() {
                "never started".into()
            } else {
                format!(
                    "{} turn(s)",
                    r.leases
                        .iter()
                        .filter_map(|d| s.lease(*d))
                        .map(|d| d.turns)
                        .sum::<u32>()
                )
            }
        );
        for c in s.children(a) {
            tree(s, c, depth + 1);
        }
    }
    eprintln!("Team:");
    tree(s, s.project().unwrap().lead, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_x100_call_is_in_its_thread_before_the_gates_record_of_it() {
    use x100_core::thread::{ItemBody, ThreadKey};
    for _ in 0..3 {
        let w = World::new(Setup {
            files: &[("specs/brief.md", BRIEF)],
            ..Setup::new(SCRIPT)
        })
        .await;
        w.say("Launch Fernleaf\nA landing page for Fernleaf, a plant shop, with a waitlist.")
            .await;
        w.settle().await;
        let mut recorded = 0;
        for r in w.state().run_rows() {
            let key = ThreadKey::run(r.run.agent, r.run.id);
            let rows = w
                .store
                .threads
                .read_thread(&key.to_string(), None, 10_000)
                .expect("the run's thread");
            let kinds: Vec<&str> = rows.iter().map(|row| row.body.kind_name()).collect();
            for (i, row) in rows.iter().enumerate() {
                let ItemBody::Action { brief, .. } = &row.body else {
                    continue;
                };
                if brief.kind != "tool" {
                    continue;
                }
                let before = i.checked_sub(1).map(|b| &rows[b].body);
                assert!(
                    matches!(
                        before,
                        Some(ItemBody::ToolCall { .. } | ItemBody::Action { .. })
                    ),
                    "{key} row {i}: {kinds:?}"
                );
                recorded += 1;
            }
        }
        assert!(recorded > 0, "the gate recorded no call");
        w.finish().await;
    }
}
