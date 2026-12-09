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
  { call = { form_team = { team_leads = [{ role = "Tech", charter = "Builds the signup.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Build the signup", ask = "Spec it, then build it.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]
"#;

const ON_THE_BRANCH: &str = r##"
[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Build the signup" }
steps = [
  { write = "specs/product.md", content = "# Product\n\n## Signup\nA form that takes an email.\n\n## Sign in\nLater.\n\n## Billing\nLater.\n" },
  { run = "git add specs && git -c user.name=Tech -c user.email=tech@example.invalid commit -qm 'The product spec'" },
  { call = { delegate = { to = { new_worker = { role = "Coder", charter = "Writes the form." } }, task = { new = { title = "Signup form", ask = "The form.", attachments = [], specs = ["specs/product.md#sign-up"] } }, effort = "low" } } },
  { call = { delegate = { to = { new_worker = { role = "Coder", charter = "Writes the form." } }, task = { new = { title = "Signup form", ask = "The form.", attachments = [], specs = ["specs/product.md#signup"] } }, effort = "low" } } },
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
  { call = { delegate = { to = { new_worker = { role = "Coder", charter = "Writes the form." } }, task = { new = { title = "Signup form", ask = "The form.", attachments = [], specs = ["specs/product.md#signup"] } }, effort = "low" } } },
  { call = { delegate = { to = { new_worker = { role = "Coder", charter = "Writes the form." } }, task = { new = { title = "Signup form", ask = "The form.", attachments = [], specs = ["docs/product.md#signup"] } }, effort = "low" } } },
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
  { call = { raise_task = { title = "Signup", ask = "People sign up.", attachments = [] } } },
  { text = "Raised." },
]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"##;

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

#[tokio::test(flavor = "multi_thread")]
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
    let site = titled(&s, "Build the signup")[0].task.id;
    let tech = w.agent("Tech");
    assert!(
        git.committed_text(&format!("x100/{tech}-{site}"), "specs/product.md")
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

#[tokio::test(flavor = "multi_thread")]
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

#[tokio::test(flavor = "multi_thread")]
async fn a_top_level_raise_needs_a_spec_link_only_while_specs_are_on() {
    for on in [true, false] {
        let w = world(RAISES, |w| set(w, SettingChange::Specs(on))).await;
        w.say("Plan the signup").await;
        w.until("the lead has answered", |s| {
            s.agent(w.lead).is_some_and(|a| !a.leases.is_empty()) && quiet(s)
        })
        .await;
        let s = w.state();
        let raised = titled(&s, "Signup");
        let failed = failures(&w);
        if on {
            assert!(raised.is_empty(), "with specs on the raise is refused");
            assert!(
                failed.iter().any(|f| f.contains("`specs`")),
                "the refusal names the field: {failed:#?}"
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
