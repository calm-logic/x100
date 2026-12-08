mod common;

use common::*;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use x100_core::id::{AgentId, ProjectId};
use x100_core::skill::{SkillName, SkillOrigin, SkillScope};
use x100_proto::CreateProject;
use x100_tui::app::{AgentMode, Tab};
use x100_tui::page::Target;
use x100_tui::remember::Remember;

const SCRIPT: &str = r##"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
repeat = true
steps = [
  { call = { post = { to = "lead", text = "ok", attachments = [] } } },
]
"##;

struct Shelf {
    run: Run,
    project: ProjectId,
    _lead: AgentId,
    screen: Screen,
}

fn shelf() -> Shelf {
    let run = Run::scripted(SCRIPT, &[]);
    let dir = run.daemon.dir.path().join("shelf");
    std::fs::create_dir_all(&dir).expect("the project's folder");
    let client = run.client.clone();
    let project = run.rt.block_on(async {
        let project = client
            .request(CreateProject {
                source: x100_proto::ProjectSource::Local {
                    path: dir.to_string_lossy().into_owned(),
                },
                settings: None,
            })
            .await
            .expect("the project is created")
            .project;
        client
            .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ()))
            .await
            .expect("the client holds it");
        project
    });
    run.settle(project);
    let lead = client.project(project).unwrap().project().unwrap().lead;
    let mut screen = run.tui(Remember::none());
    screen.tui.app.open_project(project);
    screen.tui.app.set_tab(Tab::Team);
    screen.tui.app.open_agent(lead);
    Shelf {
        run,
        project,
        _lead: lead,
        screen,
    }
}

impl Shelf {
    fn wait(&mut self, what: &str, done: impl FnMut(&str) -> bool) -> String {
        self.screen.wait_for(what, done)
    }

    fn skills(&self) -> x100_proto::Skills {
        self.run
            .rt
            .block_on(self.run.client.list_skills(Some(self.project), None))
            .expect("the daemon reads the skills")
    }

    fn answer(&mut self, text: &str) {
        self.screen.type_text(text);
        self.screen.press(KeyCode::Enter);
    }
}

#[test]
fn skills_are_shown_as_the_daemon_reads_them_with_no_memory_pane() {
    let mut s = shelf();
    let skills = s.skills();
    assert!(skills.skills.len() >= 5, "{skills:?}");
    s.screen.press(KeyCode::Char('k'));
    let text = s.wait("the skills are read", |t| !t.contains("Reading skills"));
    assert!(!text.contains("m memory"), "{text}");
    assert!(text.contains("LIBRARY SKILLS"), "{text}");
    for k in &skills.skills {
        let line = format!("{} · version {}", k.name.0, k.version.0);
        assert!(text.contains(&line), "{line:?} is not on\n{text}");
        let start: String = k.description.chars().take(40).collect();
        assert!(text.contains(&start), "{start:?} is not on\n{text}");
    }
}

#[test]
fn a_skill_is_written_and_rewritten_from_the_agents_page() {
    let mut s = shelf();
    s.screen.press(KeyCode::Char('k'));
    s.wait("the skills are read", |t| !t.contains("Reading skills"));
    assert_eq!(
        s.screen
            .tui
            .app
            .project_ui()
            .unwrap()
            .agent
            .as_ref()
            .unwrap()
            .mode,
        AgentMode::Skills
    );

    s.screen.press(KeyCode::Char('n'));
    s.answer("triage");
    s.answer("p");
    s.answer("When a bug report arrives.");
    s.screen.type_text("Reproduce it first.");
    s.screen
        .tui
        .app
        .key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT));
    s.screen.type_text("Then write the failing test.");
    let typing = s.screen.text();
    assert!(
        typing.contains("> Then write the failing test."),
        "the prompt shows the line being typed:\n{typing}"
    );
    s.screen.press(KeyCode::Enter);
    let text = s.wait("the skill is written", |t| t.contains("triage · version 1"));
    assert!(text.contains("Wrote the skill triage, version 1"), "{text}");

    let name = SkillName("triage".into());
    let find = |s: &Shelf| {
        s.skills()
            .skills
            .into_iter()
            .find(|k| k.name == name)
            .expect("the daemon has the skill")
    };
    let written = find(&s);
    assert_eq!(written.origin, SkillOrigin::Project);
    assert_eq!(written.version.0, 1);
    assert_eq!(written.description, "When a bug report arrives.");
    assert!(
        written
            .body
            .contains("\n\nReproduce it first.\nThen write the failing test.\n"),
        "{:?}",
        written.body
    );
    assert!(text.contains("When a bug report arrives."), "{text}");
    assert!(text.contains("PROJECT SKILLS"), "{text}");

    assert!(
        s.screen
            .select(&Target::Skill(SkillScope::Project, name.clone()))
    );
    s.screen.press(KeyCode::Char('e'));
    let asked = s.screen.text();
    assert!(
        asked.contains("> When a bug report arrives."),
        "the description is there to change:\n{asked}"
    );
    s.screen.ctrl('u');
    s.answer("When a bug is reported or found.");
    s.screen.press(KeyCode::Enter);
    let text = s.wait("the skill is rewritten", |t| {
        t.contains("triage · version 2")
    });
    let rewritten = find(&s);
    assert_eq!(rewritten.version.0, 2);
    assert_eq!(rewritten.description, "When a bug is reported or found.");
    assert!(
        rewritten
            .body
            .contains("\n\nReproduce it first.\nThen write the failing test.\n"),
        "{:?}",
        rewritten.body
    );
    assert!(text.contains("When a bug is reported or found."), "{text}");
}

#[test]
fn cli_lists_reads_and_writes_skills_with_base_revision() {
    let s = shelf();
    let run_cli = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_x100"))
            .arg("--socket")
            .arg(s.run.daemon.socket())
            .args(args)
            .output()
            .expect("x100 runs")
    };
    let list = run_cli(&["skills"]);
    assert!(list.status.success(), "{list:?}");
    let listed = String::from_utf8(list.stdout).unwrap();
    for name in [
        "brand-kit",
        "brand-voice",
        "build-and-verify",
        "design",
        "executive-summary",
    ] {
        assert!(listed.contains(name), "missing {name} in:\n{listed}");
    }

    let read = run_cli(&["skills", "read", "design"]);
    assert!(read.status.success(), "{read:?}");
    let body = String::from_utf8(read.stdout).unwrap();
    assert!(body.contains("name: design"), "{body}");

    let project_arg = s.project.to_string();
    let override_body = "---\nname: design\ndescription: Custom design.\n---\n\nCustom rules.\n";
    let write = run_cli(&[
        "skills",
        "write",
        "design",
        "--scope",
        "project",
        "--project",
        &project_arg,
        "--",
        override_body,
    ]);
    assert!(write.status.success(), "{write:?}");
    let out = String::from_utf8(write.stdout).unwrap();
    let rev = out.trim().split('\t').nth(2).unwrap().to_owned();

    let proj_list = run_cli(&["skills", "--project", &project_arg]);
    assert!(proj_list.status.success(), "{proj_list:?}");
    let proj_listed = String::from_utf8(proj_list.stdout).unwrap();
    assert!(proj_listed.contains("shadows:library"), "{proj_listed}");

    let conflict = run_cli(&[
        "skills",
        "write",
        "design",
        "--scope",
        "project",
        "--project",
        &project_arg,
        "--",
        "---\nname: design\ndescription: Stale.\n---\n\nStale.\n",
    ]);
    assert!(!conflict.status.success(), "missing --base must fail");

    let updated = run_cli(&[
        "skills",
        "write",
        "design",
        "--scope",
        "project",
        "--project",
        &project_arg,
        "--base",
        &rev,
        "--",
        "---\nname: design\ndescription: Custom v3.\n---\n\nUpdated rules.\n",
    ]);
    assert!(updated.status.success(), "{updated:?}");
    let read_back = run_cli(&["skills", "read", "design", "--project", &project_arg]);
    assert!(read_back.status.success());
    assert!(
        String::from_utf8(read_back.stdout)
            .unwrap()
            .contains("Updated rules.")
    );
}
