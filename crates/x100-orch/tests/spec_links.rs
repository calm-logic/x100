mod common;

use common::*;
use x100_core::action::ActionEvent;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::spec::SpecLink;
use x100_core::task::TaskState;

const HEAD: &str = r#"
[harness]
name = "fake-spec-links"

[[model]]
model = "fake-long"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Build the signup" }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "Build the signup", ask = "Spec it, then build it.", attachments = [] } }, effort = "low" } } },
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]
"#;

const ON_THE_BRANCH: &str = r##"
[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Build the signup" }
steps = [
  { write = "specs/product.md", content = "# Product\n\n## Signup\nA form that takes an email.\n\n## Sign in\nLater.\n\n## Billing\nLater.\n" },
  { run = "git add specs && git -c user.name=Tech -c user.email=tech@example.invalid commit -qm 'The product spec'" },
  { call = { delegate = { name = "Coder", task = { new = { title = "Signup form", ask = "The form.", attachments = [], specs = ["specs/product.md#sign-up"] } }, effort = "low" } } },
  { call = { delegate = { name = "Coder", task = { new = { title = "Signup form", ask = "The form.", attachments = [], specs = ["specs/product.md#signup"] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "The form is delegated.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Signup form" }
steps = [
  { write = "signup.html", content = "<form></form>\n" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Form written.", no_evidence = "This test has no browser.", coverage = [{ requirement = "The form", met = true, how = "Read it." }] } } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Form written.", no_evidence = "This test has no browser.", coverage = [{ requirement = "The form", spec = "specs/product.md#signup", met = true, how = "Read it." }] } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

const IN_DOCS: &str = r##"
[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Build the signup" }
steps = [
  { write = "docs/product.md", content = "# Product\n\n## Signup\nA form.\n" },
  { write = "specs/product.md", content = "# Product\n\n## Signup\nA form.\n" },
  { run = "git add docs specs && git -c user.name=Tech -c user.email=tech@example.invalid commit -qm 'Two copies'" },
  { call = { delegate = { name = "Coder", task = { new = { title = "Signup form", ask = "The form.", attachments = [], specs = ["specs/product.md#signup"] } }, effort = "low" } } },
  { call = { delegate = { name = "Coder", task = { new = { title = "Signup form", ask = "The form.", attachments = [], specs = ["docs/product.md#signup"] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "The form is delegated.", done = 20 } } } },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

const RAISES: &str = r##"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Plan the signup" }
steps = [
  { call = { task = { raise = { title = "Signup", ask = "People sign up.", attachments = [] } } } },
  { text = "Raised." },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

const FIRST: &str = r##"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Plan the signup" }
steps = [
  { call = { task = { raise = { title = "Signup", ask = "People sign up.", attachments = [] } } } },
  { text = "Raised." },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Plan the billing" }
steps = [
  { call = { task = { raise = { title = "Billing", ask = "People pay.", attachments = [], specs = ["specs/billing.md#billing"] } } } },
  { write = "specs/billing.md", content = "# Billing\n\n## Billing\nPeople pay.\n" },
  { run = "git add specs && git -c user.name=Lead -c user.email=lead@example.invalid commit -qm 'The billing spec'" },
  { call = { task = { raise = { title = "Billing", ask = "People pay.", attachments = [], specs = ["specs/billing.md#billing"] } } } },
  { text = "Raised." },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

fn commit_on_main(w: &World, path: &str, text: &str) {
    let dir = w.project_dir();
    let file = dir.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
    for args in [vec!["add", "-A"], vec!["commit", "-qm", "A spec on main"]] {
        let out = std::process::Command::new("git")
            .current_dir(&dir)
            .args([
                "-c",
                "user.name=Builder",
                "-c",
                "user.email=b@example.invalid",
            ])
            .args(&args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
    }
}

async fn answered(w: &World, body: &str) {
    w.say(body).await;
    w.until("the lead has answered", |s| {
        s.agent(w.lead).is_some_and(|a| !a.leases.is_empty()) && quiet(s)
    })
    .await;
}

async fn world(turns: &str, before: impl FnOnce(&World)) -> World {
    let script = format!("{HEAD}{turns}");
    let w = World::new(Setup::new(&script)).await;
    before(&w);
    w
}

fn set(w: &World, change: SettingChange) {
    w.store
        .log
        .append(Actor::Builder, ProjectEvent::SettingChanged(change))
        .expect("the builder's setting is taken");
}

fn failures(w: &World) -> Vec<String> {
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::Action {
                event: ActionEvent::Failed { error },
                ..
            } => Some(error),
            _ => None,
        })
        .collect()
}

fn titled<'a>(s: &'a ProjectState, title: &str) -> Vec<&'a x100_core::fold::TaskRecord> {
    s.tasks().filter(|t| t.task.title == title).collect()
}

fn link(text: &str) -> SpecLink {
    SpecLink::parse(text).expect("a link")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_link_to_a_heading_committed_only_on_the_callers_branch_is_stored_as_written() {
    let w = world(ON_THE_BRANCH, |_| {}).await;
    w.send("Build the signup").await;
    w.until("the form is reported", |s| {
        titled(s, "Signup form")
            .iter()
            .any(|t| matches!(t.state, TaskState::InReview(..)))
    })
    .await;
    let s = w.state();
    let form = titled(&s, "Signup form");
    assert_eq!(form.len(), 1, "the refused delegation opened nothing");
    assert_eq!(form[0].task.specs, vec![link("specs/product.md#signup")]);

    let git = x100_store::Git::new(w.project_dir());
    assert_eq!(
        git.committed_text("HEAD", "specs/product.md").unwrap(),
        None,
        "main does not have the spec"
    );
    let site = form[0]
        .task
        .parent
        .expect("the form is part of Tech's task");
    assert_eq!(s.task(site).unwrap().task.title, "Build the signup");
    let tech = w.agent("Tech");
    assert!(
        git.committed_text(
            &format!("x100/{tech}-{}", s.task_run(tech, site).unwrap().run.id),
            "specs/product.md"
        )
        .unwrap()
        .is_some_and(|t| t.contains("## Signup")),
        "Tech's branch has it"
    );

    let failed = failures(&w);
    let missing = failed
        .iter()
        .find(|f| f.contains("#sign-up"))
        .unwrap_or_else(|| panic!("the missing anchor is refused: {failed:#?}"));
    assert!(missing.contains("#signup"), "{missing}");
    assert!(missing.contains("#sign-in"), "{missing}");

    let uncovered = failed
        .iter()
        .find(|f| f.contains("coverage"))
        .unwrap_or_else(|| panic!("the report without the item is refused: {failed:#?}"));
    assert!(uncovered.contains("specs/product.md#signup"), "{uncovered}");
    let report = form[0].state.report().expect("the second report is taken");
    assert_eq!(
        report.coverage[0].spec.as_deref(),
        Some("specs/product.md#signup")
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_spec_folder_is_a_setting_and_a_markdown_file_outside_it_is_no_spec() {
    let w = world(IN_DOCS, |w| set(w, SettingChange::SpecDir("docs".into()))).await;
    w.send("Build the signup").await;
    w.until("the form is delegated", |s| {
        !titled(s, "Signup form").is_empty()
    })
    .await;
    let s = w.state();
    let form = titled(&s, "Signup form");
    assert_eq!(form.len(), 1);
    assert_eq!(form[0].task.specs, vec![link("docs/product.md#signup")]);
    let failed = failures(&w);
    assert!(
        failed
            .iter()
            .any(|f| f.contains("specs/product.md#signup") && f.contains("docs/")),
        "{failed:#?}"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_top_level_raise_needs_a_spec_link_only_while_specs_are_on_and_a_spec_file_exists() {
    for on in [true, false] {
        let w = world(RAISES, |w| {
            set(w, SettingChange::Specs(on));
            commit_on_main(w, "specs/plan.md", "# Plan\n\n## Signup\nA form.\n");
        })
        .await;
        answered(&w, "Plan the signup").await;
        let s = w.state();
        let raised = titled(&s, "Signup");
        let failed = failures(&w);
        if on {
            assert!(raised.is_empty(), "with specs on the raise is refused");
            assert!(
                failed
                    .iter()
                    .any(|f| f.contains("`specs`") && f.contains("`specs/plan.md`")),
                "the refusal names the field and the spec file: {failed:#?}"
            );
        } else {
            assert_eq!(
                raised.len(),
                1,
                "with specs off it is admitted: {failed:#?}"
            );
            assert!(raised[0].task.specs.is_empty());
        }
        w.finish().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_projects_first_top_level_task_needs_no_spec_link() {
    let w = world(FIRST, |_| {}).await;
    answered(&w, "Plan the signup").await;
    let s = w.state();
    let signup = titled(&s, "Signup");
    assert_eq!(
        signup.len(),
        1,
        "with no spec file a top-level task needs no link: {:#?}",
        failures(&w)
    );
    assert!(signup[0].task.specs.is_empty());
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_link_to_a_missing_spec_says_how_to_add_it_and_once_the_lead_commits_it_links() {
    let w = world(FIRST, |_| {}).await;
    w.say("Plan the billing").await;
    w.until("the billing task is raised", |s| {
        !titled(s, "Billing").is_empty()
    })
    .await;
    let s = w.state();
    let failed = failures(&w);
    let missing = failed
        .iter()
        .find(|f| f.contains("specs/billing.md#billing"))
        .unwrap_or_else(|| panic!("the link to a missing file is refused: {failed:#?}"));
    assert!(
        missing.contains("in your checkout")
            && missing.contains("commit it on your branch")
            && missing.contains("raise the task again")
            && missing.contains("lands on main with the task's merge"),
        "the refusal says how to add it: {missing}"
    );
    let billing = titled(&s, "Billing");
    assert_eq!(
        billing.len(),
        1,
        "the spec on the lead's branch links: {failed:#?}"
    );
    assert_eq!(
        billing[0].task.specs,
        vec![link("specs/billing.md#billing")]
    );
    w.finish().await;
}
