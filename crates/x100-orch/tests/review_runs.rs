mod common;

use common::mcp::{Answer, Client};
use common::*;
use serde_json::{Value, json};
use x100_core::agent::AgentEvent;
use x100_core::event::ProjectEvent;
use x100_core::fold::{Key, Stuck, WaitingKind};
use x100_core::fold::{ProjectState, RunRecord};
use x100_core::id::{AgentId, RunId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::need::How;
use x100_core::party::{Actor, Party};
use x100_core::run::RunEvent;
use x100_core::run::RunPurpose;
use x100_core::stuck::StuckWork;
use x100_core::task::{ReviewState, TaskEvent, TaskState, Verdict};
use x100_core::thread::{InputKind, ItemBody, ThreadKey};
use x100_core::thread_search::Query;
use x100_store::thread_search::Reader;

const NEEDLE: &str = "quokkaneedle";

const SCRIPT: &str = r#"
[harness]
name = "fake-review-runs"

[[model]]
model = "fake-long"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", input_contains = "Part H is in." }
steps = [{ call = { cannot_see = { task = "{{input:Report on}}", what = "The page at / answers 502: no dev server runs in my checkout." } } }]

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", input_contains = "Part K is in." }
steps = [{ call = { cannot_see = { task = "{{input:Report on}}", what = "The recording of the form is empty." } } }]

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", input_contains = "Part D is in." }
steps = [{ call = { cannot_see = { task = "{{input:Report on}}", what = "The build needs a key my sandbox lacks." } } }]

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", input_contains = "asks you to look again" }
steps = [{ call = { review = { task = "{{input:Task}}", verdict = "accept" } } }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Hide it" }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "Hold the parts", ask = "Hide.", attachments = [] } }, effort = "low" } } },
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Mine it" }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "Hold the parts", ask = "Mine.", attachments = [] } }, effort = "low" } } },
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Drop it" }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "Hold the parts", ask = "Drop.", attachments = [] } }, effort = "low" } } },
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Drop." }
steps = [
  { call = { delegate = { name = "Coder", task = { new = { title = "Dropped part", ask = "Build D.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Delegated.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Dropped part" }
steps = [
  { write = "d.txt", content = "D\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Part D is in." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Hide." }
steps = [
  { call = { delegate = { name = "Coder", task = { new = { title = "Hidden part", ask = "Build H.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Delegated.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Mine." }
steps = [
  { call = { delegate = { name = "Coder", task = { new = { title = "Kept part", ask = "Build K.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Delegated.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Hidden part" }
steps = [
  { write = "h.txt", content = "H\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Part H is in." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Kept part" }
steps = [
  { write = "k.txt", content = "K\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Part K is in." } } },
]

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", input_contains = "Feature written." }
steps = [{ text = "Reading the feature." }, { stall = true }]

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", input_contains = "Part V, first try." }
steps = [{ call = { review = { task = "{{input:Report on}}", verdict = { send_back = { note = "Add the tests." } } } } }]

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", initial_context_contains = "(Nudged part), which", input_contains = "Part N is in." }
steps = [{ text = "Reading N." }]

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", initial_context_contains = "(Nudged part), which", input_contains = "with no verdict on the report you review" }
steps = [{ call = { review = { task = "{{input:Task}}", verdict = "accept" } } }]

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", initial_context_contains = "x100 closed it: give a verdict before you stop.", input_contains = "Report on: " }
steps = [{ call = { review = { task = "{{input:Report on}}", verdict = "accept" } } }]

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", initial_context_contains = "(Replaced part), which", input_contains = "Part R is in." }
steps = [{ text = "Reading R." }]

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", initial_context_contains = "(Replaced part), which", input_contains = "with no verdict on the report you review" }
repeat = true
steps = [{ text = "Still reading R." }]

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", input_contains = "Report on: " }
repeat = true
steps = [{ call = { review = { task = "{{input:Report on}}", verdict = "accept" } } }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Nudge it" }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "Hold the parts", ask = "Nudge.", attachments = [] } }, effort = "low" } } },
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Replace it" }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "Hold the parts", ask = "Replace.", attachments = [] } }, effort = "low" } } },
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Nudge." }
steps = [
  { call = { delegate = { name = "Coder", task = { new = { title = "Nudged part", ask = "Build N.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Delegated.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Replace." }
steps = [
  { call = { delegate = { name = "Coder", task = { new = { title = "Replaced part", ask = "Build R.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Delegated.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Nudged part" }
steps = [
  { write = "n.txt", content = "N\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Part N is in." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Replaced part" }
steps = [
  { write = "r.txt", content = "R\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Part R is in." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Isolate fresh" }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "Build the feature", ask = "Fresh.", attachments = [] } }, effort = "low" } } },
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Isolate reused" }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "Build the feature", ask = "Reused.", attachments = [] } }, effort = "low" } } },
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Judge it" }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "Judge the part", ask = "Judge.", attachments = [] } }, effort = "low" } } },
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Fresh." }
steps = [
  { call = { delegate = { name = "Sib", task = { new = { title = "Write the sibling", ask = "Sibling.", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { name = "Author", task = { new = { title = "Write the feature", ask = "Feature.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Delegated.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Reused." }
steps = [
  { call = { delegate = { name = "Sib", task = { new = { title = "Write the sibling", ask = "Sibling.", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { name = "Author", task = { new = { title = "Write the first part", ask = "First part.", attachments = [] } }, effort = "low" } }, save = "first" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Delegated.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "The report it reviewed: The first part is in." }
steps = [
  { call = { delegate = { reuse = "{{first.run}}", task = { new = { title = "Write the feature", ask = "Feature.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Reused.", done = 40 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "Judge." }
steps = [
  { call = { delegate = { name = "Coder", task = { new = { title = "Part V", ask = "Build V.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Delegated.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Author\n", input_contains = "A task for you: Write the first part" }
steps = [
  { write = "first.txt", content = "First part.\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The first part is in." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Author", input_contains = "A task for you: Write the feature" }
steps = [
  { thinking = "Private reasoning about quokkaneedle in thinking." },
  { text = "Private words about quokkaneedle in text." },
  { run = "echo quokkaneedle in a tool result" },
  { call = { comment = { on = "{{input:Task}}", text = "Public note: the parser is in." } } },
  { write = "feature.txt", content = "The feature.\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Feature written." } } },
  { write = "scratch.txt", content = "quokkaneedle in an uncommitted file\n" },
]

[[turn]]
when = { start_pack_contains = "NAME: Sib\n", input_contains = "A task for you: Write the sibling" }
steps = [
  { call = { comment = { on = "{{input:Task}}", text = "Sibling note: halfway." } } },
  { call = { schedule = { when = { once = { at = 1894423600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } } },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Sibling holding.", done = 50 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A review of Part V: sent back." }
steps = [
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Coder adds the tests.", done = 40 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A review of Part V: accepted." }
steps = [
  { call = { schedule = { when = { once = { at = 1894423600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "V is in.", done = 90 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Part V" }
steps = [
  { write = "v.txt", content = "V\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Part V, first try." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "Add the tests." }
steps = [
  { write = "v_test.txt", content = "V tested\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Part V, second try." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n" }
repeat = true
steps = [
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Still delegated.", done = 50 } } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"#;

async fn world(brief: &str) -> World {
    let mut setup = Setup::new(SCRIPT);
    setup.serve = true;
    let w = World::new(setup).await;
    w.send(brief).await;
    w
}

fn titled(s: &ProjectState, title: &str) -> TaskId {
    s.tasks()
        .find(|t| t.task.title == title)
        .unwrap_or_else(|| panic!("no task {title}"))
        .task
        .id
}

fn reviews_of(s: &ProjectState, task: TaskId) -> Vec<&RunRecord> {
    s.runs()
        .filter(|r| r.run.purpose == RunPurpose::Review && r.run.task == Some(task))
        .collect()
}

fn work_runs_of(s: &ProjectState, agent: AgentId, task: TaskId) -> Vec<RunId> {
    let mut runs: Vec<RunId> = s
        .runs()
        .filter(|r| r.run.purpose == RunPurpose::Work && r.run.agent == agent)
        .filter(|r| s.leases_of_run(r.run.id).any(|l| l.task == Some(task)))
        .map(|r| r.run.id)
        .collect();
    runs.dedup();
    runs
}

fn tools_of(w: &World, agent: AgentId) -> Client {
    let lease = w
        .state()
        .acting_lease(agent)
        .unwrap_or_else(|| panic!("{agent} has a connection:\n{}", w.summary()));
    Client::new(&w.endpoints.lock().unwrap()[&lease].clone())
}

async fn search(tools: &Client, args: Value) -> Vec<Value> {
    let Answer { text, is_error } = tools.call("thread", args.clone()).await;
    assert!(!is_error, "{args}: {text}");
    let reply: Value = serde_json::from_str(&text).expect("the reply is JSON");
    reply["passages"]
        .as_array()
        .unwrap_or_else(|| panic!("{args}: {text}"))
        .clone()
}

fn builder_sees(w: &World, args: Value) -> usize {
    let q: Query = serde_json::from_value(args).expect("a query");
    w.store
        .search_threads(Reader::Builder, &q, |s| s.to_owned())
        .expect("the builder searches")
        .passages
        .len()
}

fn quoted(passages: &[Value]) -> String {
    passages
        .iter()
        .filter_map(|p| p["quote"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn delivered(w: &World, to: AgentId) -> Vec<(u64, InboxItem)> {
    w.log()
        .iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::Agent {
                agent,
                event: AgentEvent::Delivered { what, .. },
            } if *agent == to => Some((e.seq.0, what.clone())),
            _ => None,
        })
        .collect()
}

fn task_events(w: &World, task: TaskId) -> Vec<(u64, TaskEvent)> {
    w.log()
        .iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::Task { task: t, event } if *t == task => Some((e.seq.0, event.clone())),
            _ => None,
        })
        .collect()
}

fn only_the_review_runs(s: &ProjectState) -> bool {
    s.tasks()
        .any(|t| t.task.title == "Write the feature" && matches!(t.state, TaskState::InReview(..)))
        && quiet_but_reviewing(s)
}

async fn a_review_run_reads_only_what_its_task_shows(brief: &str, reused: bool) {
    let w = world(brief).await;
    w.until(
        "the feature's Review run reads while all else is quiet",
        only_the_review_runs,
    )
    .await;
    let s = w.state();
    let (feature, sibling) = (
        titled(&s, "Write the feature"),
        titled(&s, "Write the sibling"),
    );
    let (tech, author, sib) = (w.agent("Tech"), w.agent("Author"), w.agent("Sib"));
    let tech_run = s.latest_run(tech).expect("Tech's run").run.id;
    let author_runs = work_runs_of(&s, author, feature);
    assert_eq!(author_runs.len(), 1, "{author_runs:?}");
    let author_run = author_runs[0];
    if reused {
        let first = titled(&s, "Write the first part");
        let earlier = work_runs_of(&s, author, first);
        assert_eq!(earlier.len(), 1, "{earlier:?}");
        assert_eq!(
            s.run(author_run).unwrap().run.continues,
            Some(earlier[0]),
            "the author is a reuse of the run that did the first part"
        );
    }
    let sib_run = s.latest_run(sib).expect("Sib's run").run.id;

    let reviews = reviews_of(&s, feature);
    assert_eq!(reviews.len(), 1, "one report, one Review run");
    let review = reviews[0];
    assert_eq!(
        review.run.parent,
        Some(tech_run),
        "under the delegator's run"
    );
    assert!(review.is_open(), "the verdict is held, so the run is open");
    let reviewer = review.run.agent;
    assert!(
        ![author, tech, w.lead].contains(&reviewer),
        "the reviewer is an agent of its own"
    );
    assert!(
        s.agent(reviewer).unwrap().name.starts_with("Review of T-"),
        "{}",
        s.agent(reviewer).unwrap().name
    );

    for (agent, run) in [(author, author_run), (reviewer, review.run.id)] {
        let inputs: Vec<_> = w
            .store
            .threads
            .read_agent(agent, None, 10_000)
            .unwrap()
            .into_iter()
            .filter(|(_, row)| row.run_id == Some(run))
            .filter_map(|(_, row)| match row.body {
                ItemBody::Input {
                    kind: InputKind::InitialContext | InputKind::Delivery,
                    text,
                    ..
                } => Some(text),
                _ => None,
            })
            .collect();
        let prompt = inputs.join("\n");
        assert_eq!(
            prompt.matches("Feature.").count(),
            1,
            "the task brief for {agent}"
        );
        if agent == reviewer {
            assert_eq!(prompt.matches("Feature written.").count(), 1, "the report");
            assert!(!prompt.contains("Public note: the parser is in."));
            assert!(
                w.system_prompt(s.leases_of_run(review.run.id).next().unwrap().lease)
                    .unwrap()
                    .contains("`thread`")
            );
            assert!(!prompt.contains(NEEDLE));
        }
    }

    let project = w.project_dir();
    assert!(
        read(&task_worktree(&project, &s, author, feature).join("scratch.txt"))
            .is_some_and(|t| t.contains(NEEDLE)),
        "the author left the needle uncommitted"
    );
    let checkout = task_worktree(&project, &s, reviewer, feature);
    assert_eq!(
        read(&checkout.join("feature.txt")).as_deref(),
        Some("The feature.\n"),
        "the Review run's checkout holds the reported work"
    );
    assert!(
        !checkout.join("scratch.txt").exists(),
        "and not the author's uncommitted file"
    );

    let author_key = ThreadKey::run(author, author_run).to_string();
    let refused = [
        ("the needle anywhere", json!({ "query": NEEDLE })),
        (
            "the author's run thread by key",
            json!({ "thread": author_key }),
        ),
        (
            "the author's run by id",
            json!({ "thread": author_run.to_string() }),
        ),
        ("the lead thread", json!({ "thread": "lead" })),
        (
            "a sibling task's thread",
            json!({ "thread": sibling.to_string() }),
        ),
        (
            "a run it did not open",
            json!({ "thread": sib_run.to_string() }),
        ),
        ("its parent run", json!({ "thread": "parent" })),
    ];
    let reviewing = tools_of(&w, reviewer);
    reviewing.initialize().await;
    for (what, args) in &refused {
        if *what != "its parent run" {
            assert!(
                builder_sees(&w, args.clone()) > 0,
                "{what} holds something to refuse: {args}"
            );
        }
        let seen = search(&reviewing, args.clone()).await;
        assert!(seen.is_empty(), "the Review run read {what}: {seen:?}");
    }

    let task_thread = search(&reviewing, json!({ "thread": feature.to_string() })).await;
    let words = quoted(&task_thread);
    assert!(
        words.contains("Public note: the parser is in."),
        "the Review run reads the public note: {words}"
    );
    assert!(
        words.contains("Feature written."),
        "and the report: {words}"
    );
    assert!(!words.contains(NEEDLE), "{words}");

    let delegating = tools_of(&w, tech);
    delegating.initialize().await;
    let found = quoted(&search(&delegating, json!({ "query": NEEDLE })).await);
    for place in ["in thinking", "in text", "in a tool result"] {
        assert!(
            found.contains(&format!("{NEEDLE} {place}")),
            "the delegator's Work run finds the needle {place} in its child's thread: {found}"
        );
    }
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_review_run_of_a_fresh_authors_report_reads_its_task_and_nothing_of_the_authors_run() {
    a_review_run_reads_only_what_its_task_shows("Isolate fresh", false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_review_run_of_a_reused_authors_report_reads_its_task_and_nothing_of_the_authors_run() {
    a_review_run_reads_only_what_its_task_shows("Isolate reused", true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_delegator_hears_each_verdict_never_the_report_and_cannot_review() {
    let w = world("Judge it").await;
    w.until("Part V is merged", |s| {
        s.tasks()
            .any(|t| t.task.title == "Part V" && t.merged.is_some())
    })
    .await;
    w.settle().await;
    let s = w.state();
    let part = titled(&s, "Part V");
    let (tech, coder) = (w.agent("Tech"), w.agent("Coder"));
    let tech_run = s
        .runs()
        .find(|r| r.run.agent == tech && r.run.purpose == RunPurpose::Work)
        .expect("Tech's Work run")
        .run
        .id;

    let heard: Vec<(u64, InboxItem)> = delivered(&w, tech)
        .into_iter()
        .filter(|(_, i)| {
            matches!(i, InboxItem::Report { task } | InboxItem::Reviewed { task, .. } if *task == part)
        })
        .collect();
    let verdicts: Vec<Option<(RunId, Verdict)>> = heard
        .iter()
        .map(|(_, i)| match i {
            InboxItem::Reviewed { run, verdict, .. } => Some((*run, verdict.clone())),
            _ => None,
        })
        .collect();
    let sent_back = Verdict::SendBack {
        note: "Add the tests.".into(),
        effort: None,
    };
    assert!(
        matches!(
            &verdicts[..],
            [Some((first, back)), Some((second, Verdict::Accept))]
                if *back == sent_back && first != second
        ),
        "the delegator hears each verdict, from its own Review run, and never the report: {verdicts:?}"
    );

    let events = task_events(&w, part);
    let at = |pick: fn(&TaskEvent) -> bool, nth: usize| {
        events
            .iter()
            .filter(|(_, e)| pick(e))
            .nth(nth)
            .map(|(seq, _)| *seq)
            .unwrap_or_else(|| panic!("event {nth} not in {events:?}"))
    };
    let sent_back = at(
        |e| {
            matches!(
                e,
                TaskEvent::Reviewed(x100_core::task::Verdict::SendBack { .. })
            )
        },
        0,
    );
    let second_report = at(|e| matches!(e, TaskEvent::Reported(_)), 1);
    let merged = at(|e| matches!(e, TaskEvent::Merged { .. }), 0);
    let (first_heard, second_heard) = (heard[0].0, heard[1].0);
    assert!(
        sent_back < first_heard && first_heard < second_report,
        "the send back is heard at once, before the author reports again: \
         {sent_back} < {first_heard} < {second_report}"
    );
    assert!(
        merged < second_heard,
        "the accept is heard after the merge: {merged} < {second_heard}"
    );

    assert_eq!(
        work_runs_of(&s, coder, part).len(),
        1,
        "the send back continues the author's same run"
    );
    let reviews = reviews_of(&s, part);
    assert_eq!(
        reviews.len(),
        2,
        "a second report opens a second Review run"
    );
    for r in &reviews {
        assert!(
            cannot_see_events(&w, r.run.id).is_empty(),
            "a Review run that gives a verdict raises nothing"
        );
    }
    assert!(!waits_on_the_builder(&s));
    assert!(w.cards().is_empty(), "no card in the lead thread");
    assert_ne!(reviews[0].run.id, reviews[1].run.id);
    assert_ne!(reviews[0].run.agent, reviews[1].run.agent);
    for r in &reviews {
        assert_eq!(r.run.parent, Some(tech_run));
        assert!(!r.is_open(), "a Review run closes after its verdict");
        assert!(![tech, coder].contains(&r.run.agent));
    }

    let commit = match &events.iter().find(|(seq, _)| *seq == merged).unwrap().1 {
        TaskEvent::Merged { commit } => commit.clone(),
        _ => unreachable!(),
    };
    let git = x100_store::Git::new(w.project_dir());
    let main = git.resolve("main").expect("main");
    assert!(
        git.is_ancestor(&commit, &main).unwrap(),
        "the accept landed on main, as every accepted task does"
    );

    w.expect_review_refusals();
    let delegating = tools_of(&w, tech);
    delegating.initialize().await;
    assert!(!delegating.names().await.contains(&"review".to_owned()));
    let own = delegating
        .call(
            "review",
            json!({ "task": part.to_string(), "verdict": "accept" }),
        )
        .await;
    assert!(own.is_error, "{own:?}");
    assert!(
        own.text.contains("`review` is not offered to you"),
        "{}",
        own.text
    );
    w.finish().await;
}

fn nudges_to(w: &World, agent: AgentId) -> Vec<u32> {
    delivered(w, agent)
        .into_iter()
        .filter_map(|(_, i)| match i {
            InboxItem::Nudge { turns, .. } => Some(turns),
            _ => None,
        })
        .collect()
}

fn verdicts_to(w: &World, agent: AgentId, task: TaskId) -> Vec<(RunId, Verdict)> {
    delivered(w, agent)
        .into_iter()
        .filter_map(|(_, i)| match i {
            InboxItem::Reviewed {
                task: t,
                run,
                verdict,
                ..
            } if t == task => Some((run, verdict)),
            _ => None,
        })
        .collect()
}

fn retired(s: &ProjectState, agent: AgentId) -> bool {
    s.agent(agent)
        .is_some_and(|a| a.state == x100_core::agent::AgentState::Retired)
}

async fn merged(brief: &str, title: &str) -> (World, TaskId) {
    let w = world(brief).await;
    w.until("the part is merged", |s| {
        s.tasks()
            .any(|t| t.task.title == title && t.merged.is_some())
    })
    .await;
    w.settle().await;
    let task = titled(&w.state(), title);
    (w, task)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_review_run_whose_turn_ends_with_no_verdict_is_nudged_and_then_gives_one() {
    let (w, part) = merged("Nudge it", "Nudged part").await;
    let s = w.state();
    let reviews = reviews_of(&s, part);
    assert_eq!(reviews.len(), 1, "the nudged Review run kept the report");
    let (run, reviewer) = (reviews[0].run.id, reviews[0].run.agent);
    assert_eq!(
        nudges_to(&w, reviewer),
        [1],
        "one nudge, after its first turn"
    );
    assert_eq!(
        verdicts_to(&w, w.agent("Tech"), part),
        [(run, Verdict::Accept)],
        "the delegator hears the nudged run's verdict"
    );
    assert!(!reviews[0].is_open());
    assert!(
        retired(&s, reviewer),
        "the reviewer retired with its verdict"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_review_run_that_never_gives_a_verdict_hands_the_report_to_a_fresh_one() {
    let (w, part) = merged("Replace it", "Replaced part").await;
    let s = w.state();
    let mut reviews = reviews_of(&s, part);
    reviews.sort_by_key(|r| r.opened_at);
    assert_eq!(reviews.len(), 2, "the silent run, then a fresh one");
    let (silent, fresh) = (reviews[0], reviews[1]);
    assert_ne!(silent.run.agent, fresh.run.agent, "a new agent");
    assert_eq!(
        nudges_to(&w, silent.run.agent),
        [1, 2],
        "nudged after each of its first two turns, then closed after the third"
    );
    assert!(!silent.is_open() && retired(&s, silent.run.agent));
    assert!(
        verdicts_to(&w, silent.run.agent, part).is_empty()
            && nudges_to(&w, fresh.run.agent).is_empty()
    );
    assert_eq!(
        verdicts_to(&w, w.agent("Tech"), part),
        [(fresh.run.id, Verdict::Accept)],
        "one verdict reaches the delegator, from the fresh run"
    );
    let reviewed: Vec<_> = task_events(&w, part)
        .into_iter()
        .filter(|(_, e)| matches!(e, TaskEvent::Reviewed(_)))
        .collect();
    assert_eq!(reviewed.len(), 1, "{reviewed:?}");
    assert!(!fresh.is_open() && retired(&s, fresh.run.agent));
    w.finish().await;
}

fn cannot_see_events(w: &World, run: RunId) -> Vec<String> {
    w.log()
        .iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::Run {
                run: r,
                event: RunEvent::CannotSee { what },
            } if *r == run => Some(what.clone()),
            _ => None,
        })
        .collect()
}

fn waits_on_the_builder(s: &ProjectState) -> bool {
    s.waiting().iter().any(|i| {
        matches!(
            i.kind,
            WaitingKind::Stuck {
                why: Stuck::CannotSee { .. },
                ..
            }
        )
    })
}

fn stuck_reviews_told(w: &World, to: AgentId, task: TaskId) -> usize {
    delivered(w, to)
        .into_iter()
        .filter(|(_, i)| match i {
            InboxItem::Stuck { work, .. } => work
                .iter()
                .any(|s| matches!(s, StuckWork::Review { task: t, .. } if *t == task)),
            _ => false,
        })
        .count()
}

fn lease_endings(s: &ProjectState, run: RunId) -> Vec<x100_core::run::LeaseState> {
    s.leases_of_run(run).map(|l| l.state.clone()).collect()
}

fn waits_on_the_builder_ended() -> x100_core::run::LeaseState {
    x100_core::run::LeaseState::Ended(x100_core::run::EndReason::Retired(
        x100_core::run::RetireReason::WaitsOnTheBuilder,
    ))
}

fn retired_in_the_builders_decision(w: &World, task: TaskId, reviewer: AgentId) -> bool {
    let log = w.log();
    let Some(decided) = log.iter().position(|e| {
        e.by == Actor::Builder
            && matches!(&e.event, ProjectEvent::Task { task: t, event: TaskEvent::Reviewed(_) } if *t == task)
    }) else {
        return false;
    };
    log[decided + 1..]
        .iter()
        .take_while(|e| {
            matches!(
                &e.event,
                ProjectEvent::BranchUpdated { .. }
                    | ProjectEvent::Agent {
                        event: AgentEvent::Delivered { .. } | AgentEvent::Retired,
                        ..
                    }
            )
        })
        .any(|e| {
            matches!(&e.event, ProjectEvent::Agent { agent, event: AgentEvent::Retired } if *agent == reviewer)
        })
}

fn reviewed_items(w: &World, agent: AgentId, task: TaskId) -> Vec<InboxItem> {
    delivered(w, agent)
        .into_iter()
        .map(|(_, i)| i)
        .filter(|i| matches!(i, InboxItem::Reviewed { task: t, .. } if *t == task))
        .collect()
}

async fn waiting_on_the_builder(brief: &str, title: &str) -> (World, TaskId) {
    let mut setup = Setup::new(SCRIPT);
    setup.serve = true;
    setup.settings.stuck_review_after = std::time::Duration::from_secs(3600);
    let w = World::new(setup).await;
    w.send(brief).await;
    w.until("a Review run waits on the builder", waits_on_the_builder)
        .await;
    w.settle().await;
    let task = titled(&w.state(), title);
    (w, task)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_review_run_that_cannot_see_the_work_waits_on_the_builder_and_looks_again_in_the_same_run()
 {
    let (w, part) = waiting_on_the_builder("Hide it", "Hidden part").await;
    let s = w.state();
    let tech = w.agent("Tech");
    let reviews = reviews_of(&s, part);
    assert_eq!(reviews.len(), 1, "one Review run");
    let (run, reviewer) = (reviews[0].run.id, reviews[0].run.agent);
    let what = "The page at / answers 502: no dev server runs in my checkout.";
    assert_eq!(
        cannot_see_events(&w, run),
        [what],
        "one event, in the reviewer's words"
    );

    assert_eq!(w.cards().len(), 1, "one card in the lead thread");
    let card = w.open_card(Key::CannotSee(run));
    assert_eq!(
        cards::need_of(&card).waiting.kind,
        WaitingKind::Stuck {
            agent: reviewer,
            why: Stuck::CannotSee {
                task: part,
                run,
                what: what.into(),
            },
        },
        "the card names the task, the Review run and its words"
    );

    assert!(
        matches!(
            s.task(part).unwrap().state,
            TaskState::InReview(_, _, ReviewState::Requested)
        ),
        "the task stays In review"
    );
    assert!(
        !task_events(&w, part)
            .iter()
            .any(|(_, e)| matches!(e, TaskEvent::Reviewed(_))),
        "no verdict"
    );
    assert!(verdicts_to(&w, tech, part).is_empty(), "no Reviewed");
    assert!(reviews[0].is_open(), "the Review run stays open");
    assert_eq!(
        lease_endings(&s, run),
        [waits_on_the_builder_ended()],
        "its lease ends with the turn that told the builder"
    );
    assert!(!retired(&s, reviewer), "its agent waits for the builder");

    let since = s.run(run).unwrap().cannot_see.as_ref().unwrap().at;
    w.clock_to(since + std::time::Duration::from_secs(3 * 3600))
        .await;
    w.settle().await;
    let s = w.state();
    assert!(
        nudges_to(&w, reviewer).is_empty(),
        "never nudged while it waits"
    );
    assert_eq!(reviews_of(&s, part).len(), 1, "never replaced");
    assert_eq!(
        stuck_reviews_told(&w, tech, part),
        0,
        "the delegator gets no stuck-review notice past stuck_review_after"
    );
    assert!(waits_on_the_builder(&s), "the item still waits");

    w.orch
        .look_again(w.project, part, "The dev server runs again.".into())
        .await
        .expect("the builder answers");
    w.settled_card(&card, Some(Actor::Builder), How::LookedAgain);
    w.until("the hidden part is merged", |s| {
        s.task(part).is_some_and(|t| t.merged.is_some())
    })
    .await;
    w.settle().await;
    let s = w.state();
    assert!(!waits_on_the_builder(&s), "the item left with the answer");
    let looked: Vec<_> = delivered(&w, reviewer)
        .into_iter()
        .filter(|(_, i)| matches!(i, InboxItem::LookAgain { task, note } if *task == part && note == "The dev server runs again."))
        .collect();
    assert_eq!(
        looked.len(),
        1,
        "the same Review run got the builder's answer"
    );
    assert_eq!(reviews_of(&s, part).len(), 1, "the same Review run went on");
    let endings = lease_endings(&s, run);
    assert_eq!(
        endings.len(),
        2,
        "a look again opens a new lease on the same run: {endings:?}"
    );
    assert_eq!(endings[0], waits_on_the_builder_ended());
    assert!(retired(&s, reviewer), "it retired with its verdict");
    assert_eq!(
        verdicts_to(&w, tech, part),
        [(run, Verdict::Accept)],
        "and gave the verdict the delegator hears"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_builder_reviews_a_task_whose_review_run_cannot_see_the_work_itself() {
    let (w, part) = waiting_on_the_builder("Mine it", "Kept part").await;
    let s = w.state();
    let (run, reviewer) = (
        reviews_of(&s, part)[0].run.id,
        reviews_of(&s, part)[0].run.agent,
    );
    assert_eq!(lease_endings(&s, run), [waits_on_the_builder_ended()]);
    assert!(!retired(&s, reviewer));
    let tech = w.agent("Tech");
    let card = w.open_card(Key::CannotSee(run));
    w.orch
        .review(w.project, part, x100_orch::BuilderVerdict::Approve)
        .await
        .expect("the builder accepts through tasks.review");
    w.settled_card(&card, Some(Actor::Builder), How::Approved);
    w.until("the kept part is merged", |s| {
        s.task(part).is_some_and(|t| t.merged.is_some())
    })
    .await;
    w.settle().await;
    let s = w.state();
    assert!(matches!(s.task(part).unwrap().state, TaskState::Done(..)));
    let reviewed: Vec<_> = w
        .log()
        .into_iter()
        .filter(|e| {
            matches!(
                &e.event,
                ProjectEvent::Task { task, event: TaskEvent::Reviewed(Verdict::Accept) } if *task == part
            )
        })
        .map(|e| e.by)
        .collect();
    assert_eq!(reviewed, [Actor::Builder], "the builder's verdict");
    assert!(!waits_on_the_builder(&s));
    let reviews = reviews_of(&s, part);
    assert_eq!(reviews.len(), 1);
    assert!(
        !reviews[0].is_open(),
        "the Review run closed with the verdict"
    );
    assert!(
        retired_in_the_builders_decision(&w, part, reviewer),
        "the reviewer retires in the builder's decision commit"
    );
    let heard = reviewed_items(&w, tech, part);
    assert_eq!(
        heard,
        [InboxItem::Reviewed {
            task: part,
            run,
            verdict: Verdict::Accept,
            by: Party::Builder,
        }],
        "the delegator hears the accept after the merge, from the builder"
    );
    let told = x100_orch::pack::describe(&s, tech, &heard[0]);
    assert!(
        told.contains(
            "By: the builder, which decided it because its Review run could not see the work"
        ),
        "{told}"
    );
    assert!(!told.contains(&format!("By: {reviewer}")), "{told}");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_builder_cancels_a_task_whose_review_run_cannot_see_the_work() {
    let (w, part) = waiting_on_the_builder("Drop it", "Dropped part").await;
    let s = w.state();
    let (run, reviewer) = (
        reviews_of(&s, part)[0].run.id,
        reviews_of(&s, part)[0].run.agent,
    );
    let coder = w.agent("Coder");
    let tech = w.agent("Tech");
    let active: Vec<_> = s
        .task_branches(part)
        .filter(|b| b.worker == coder && b.status == x100_core::codebase::BranchStatus::Active)
        .map(|b| b.id)
        .collect();
    assert_eq!(
        active.len(),
        1,
        "the coder's branch is active while it waits"
    );
    let card = w.open_card(Key::CannotSee(run));
    w.orch
        .review(
            w.project,
            part,
            x100_orch::BuilderVerdict::Cancel {
                reason: "Not needed now.".into(),
            },
        )
        .await
        .expect("the builder cancels through tasks.review");
    w.settled_card(&card, Some(Actor::Builder), How::Cancelled);
    let s = w.state();
    let discard = Verdict::Discard {
        reason: "Not needed now.".into(),
    };
    assert_eq!(
        reviewed_items(&w, tech, part),
        [InboxItem::Reviewed {
            task: part,
            run,
            verdict: discard.clone(),
            by: Party::Builder,
        }],
        "the delegator hears the discard once, at once"
    );
    assert!(matches!(
        s.task(part).unwrap().state,
        TaskState::Cancelled(..)
    ));
    assert_eq!(
        s.task_branches(part)
            .filter(|b| active.contains(&b.id))
            .map(|b| b.status)
            .collect::<Vec<_>>(),
        [x100_core::codebase::BranchStatus::Discarded],
        "the coder's branch is discarded"
    );
    assert!(!waits_on_the_builder(&s), "the builder's item is gone");
    assert!(
        !reviews_of(&s, part)[0].is_open(),
        "the Review run closed with the verdict"
    );
    assert!(
        retired_in_the_builders_decision(&w, part, reviewer),
        "the reviewer retires in the builder's decision commit"
    );
    let told = x100_orch::pack::describe(&s, tech, &reviewed_items(&w, tech, part)[0]);
    assert!(
        told.contains(": discarded.") && told.contains("By: the builder"),
        "{told}"
    );
    w.settle().await;
    assert_eq!(
        reviewed_items(&w, tech, part).len(),
        1,
        "and hears it only once"
    );
    w.finish().await;
}
