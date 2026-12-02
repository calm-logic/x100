//! A reviewer sees the work it is asked to accept, in-process on the fake harness and the fake
//! clock. A worker writes a converter on its task branch and reports it with its coverage, one
//! requirement not met; its lead's inbox item carries the merge request (the reported commit,
//! the files with their lines, the coverage with what is not met first), and `read_merge_request`
//! gives the lead the diff of that commit against main and a file as the commit has it.

mod common;

use common::*;
use x100_core::inbox::InboxItem;
use x100_core::task::TaskState;

const SCRIPT: &str = r#"
[harness]
name = "fake-review-sees"

[[model]]
model = "fake-long"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Convert files" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds the converter.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Build the converter", ask = "Markdown to text.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Build the converter" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Converter", charter = "Writes the converter." } }, task = { new = { title = "Write the converter", ask = "Markdown to text, keeping non-Latin text and tables.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Delegated.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "A task for you: Write the converter" }
steps = [
  { write = "convert.py", content = "import sys\n\ndef convert(text):\n    return text.replace('#', '')\n" },
  { write = "README.md", content = "Converter.\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Converter written.", no_evidence = "No pages.", coverage = [
    { requirement = "Non-Latin text is kept", met = true, how = "converted a Japanese file of my own", ran = { command = "python3 convert.py ja.md", result = "text intact" } },
    { requirement = "Tables are kept", met = false, how = "converted a file with a table", ran = { command = "python3 convert.py table.md", result = "table rows lost" } },
  ] } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Converter written." }
steps = [
  { call = { read_merge_request = { task = "{{input:Report on}}" } } },
  { call = { read_merge_request = { task = "{{input:Report on}}", file = "convert.py" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Reading the work.", done = 50 } } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted: {{input}}" }]
"#;

/// What each `read_merge_request` the lead made answered, in order, once it has answered.
fn reads(w: &World, lead: x100_core::id::AgentId) -> Vec<String> {
    let items: Vec<_> = w
        .store
        .transcripts
        .read(lead, None, 1_000)
        .unwrap()
        .into_iter()
        .map(|(_, e)| e.item)
        .collect();
    let calls: Vec<String> = items
        .iter()
        .filter_map(|i| match i {
            x100_core::transcript::Item::ToolCall { call, name, .. }
                if name == "read_merge_request" =>
            {
                Some(call.clone())
            }
            _ => None,
        })
        .collect();
    calls
        .iter()
        .filter_map(|call| {
            items.iter().find_map(|i| match i {
                x100_core::transcript::Item::ToolResult {
                    call: c,
                    output,
                    is_error,
                } if c == call => {
                    assert!(!is_error, "{output}");
                    Some(output.clone())
                }
                _ => None,
            })
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lead_reviewing_its_workers_report_sees_the_merge_request_and_reads_it() {
    let w = World::new(Setup::new(SCRIPT)).await;
    w.send("Convert files").await;
    w.until("the converter is reported", |s| {
        s.tasks().any(|t| {
            t.task.title == "Write the converter" && matches!(t.state, TaskState::InReview(..))
        })
    })
    .await;
    let lead = w.agent("Tech");
    let worker = w.agent("Converter");
    w.until("the lead's two reads are answered", |_| {
        reads(&w, lead).len() == 2
    })
    .await;
    let state = w.state();
    let task = state
        .tasks()
        .find(|t| t.task.title == "Write the converter")
        .unwrap();
    let change = task
        .state
        .report()
        .and_then(|r| r.change.clone())
        .expect("the report carries its merge request");
    let branch = format!("x100/{worker}-{}", task.task.id);
    assert_eq!(change.branch, branch);
    let git = x100_store::Git::new(w.project_dir());
    assert_eq!(
        git.resolve(&branch).unwrap(),
        change.commit,
        "the summary names the commit the report made"
    );

    let item = x100_orch::pack::describe(&state, lead, &InboxItem::Report { task: task.task.id });
    let short = &change.commit.0[..12];
    for words in [
        format!("Merge request: {branch} at {short}"),
        "2 files, +5 -0.".to_owned(),
        "  convert.py added +4 -0".to_owned(),
        "  README.md added +1 -0".to_owned(),
        "Coverage, 1 of 2 NOT MET:".to_owned(),
        "NOT MET: Tables are kept. Checked: converted a file with a table. Shown by: ran \
         `python3 convert.py table.md`: table rows lost."
            .to_owned(),
    ] {
        assert!(item.contains(&words), "{words:?} is not in: {item}");
    }
    assert!(
        item.find("NOT MET: Tables").unwrap() < item.find("met: Non-Latin").unwrap(),
        "{item}"
    );

    let read = reads(&w, lead);
    let (diff, file) = (&read[0], &read[1]);
    assert!(
        diff.contains(&format!(
            "{branch} at {} (the reported commit)",
            change.commit.0
        )),
        "{diff}"
    );
    assert!(diff.contains("=== convert.py (added)"), "{diff}");
    assert!(diff.contains("@@ -0 +1 @@\n+    1 import sys"), "{diff}");
    assert!(
        diff.contains("+    4     return text.replace('#', '')"),
        "{diff}"
    );
    assert!(
        file.contains("convert.py, lines 1 to 4 of 4:") && file.contains("    1 import sys"),
        "{file}"
    );
    w.finish().await;
}
