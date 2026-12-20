mod common;

use common::*;
use ratatui::crossterm::event::KeyCode;
use x100_client::words;
use x100_core::fold::ProjectState;
use x100_core::id::ProjectId;
use x100_tui::app::Tab;
use x100_tui::remember::Remember;

const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0xf8, 0xcf, 0xc0,
    0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0xc9, 0xfe, 0x92, 0xef, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

struct Open {
    run: Run,
    project: ProjectId,
    screen: Screen,
}

fn script() -> Open {
    let run = Run::start();
    let project = run.fernleaf_project();
    let client = run.client.clone();
    run.rt
        .block_on(client.upload_file(project, "sketch.png", "image/png", PNG.to_vec()))
        .expect("the picture is held");
    run.rt
        .block_on(client.upload_file(project, "notes.md", "text/markdown", b"# Notes\n".to_vec()))
        .expect("the note is held");
    run.rt
        .block_on(client.send_chat(project, BRIEF, vec![], None))
        .expect("the first message is sent");
    run.settle(project);
    let mut screen = run.tui(Remember::none());
    screen.tui.app.open_project(project);
    screen.wait_for("main's spec file shows the Specs tab", |s| {
        s.contains("3 Specs")
    });
    Open {
        run,
        project,
        screen,
    }
}

impl Open {
    fn state(&self) -> ProjectState {
        self.run.client.project(self.project).expect("the project")
    }

    fn tab(&mut self, tab: Tab) -> String {
        self.screen.tui.app.set_tab(tab);
        self.screen.text()
    }

    fn wait(&mut self, what: &str, done: impl FnMut(&str) -> bool) -> String {
        self.screen.wait_for(what, done)
    }
}

fn shows(screen: &str, what: &str) {
    assert!(screen.contains(what), "{what:?} is not on\n{screen}");
}

#[test]
fn the_chat_shows_the_conversation_and_sending_reaches_the_lead() {
    let mut o = script();
    o.tab(Tab::Chat);
    let text = o.wait("the lead thread is read", |s| {
        s.contains("Launch Fernleaf") && s.contains("(asks you)")
    });
    let p = o.state();
    assert!(!p.chat().is_empty());
    for entry in p.chat() {
        if let x100_core::fold::ChatItem::Message(id) = &entry.item {
            let body = &p.message(*id).unwrap().message.body;
            for line in body.lines() {
                shows(&text, line);
            }
        }
    }
    shows(&text, "Forest greens or ocean blues?");
    let tag = text
        .lines()
        .position(|l| l.ends_with("(asks you)"))
        .expect("the question's header is tagged");
    assert!(
        text.lines()
            .nth(tag + 2)
            .is_some_and(|l| l.contains("Forest greens or ocean blues?")),
        "{text}"
    );

    o.screen.type_text("Forest greens, please");
    o.screen.press(KeyCode::Enter);
    let question = p
        .open_questions()
        .next()
        .expect("the open question")
        .message
        .id;
    o.wait("the answer is on screen", |s| {
        s.contains("\n      free-form: Forest greens, please")
    });
    let p = o.state();
    let answer = p
        .messages()
        .find(|m| m.message.body == "free-form: Forest greens, please")
        .expect("the daemon holds the answer");
    assert_eq!(answer.message.in_reply_to, Some(question));
}

#[test]
fn the_agents_tab_lists_each_run_indented_under_the_run_that_delegated_it() {
    let mut o = script();
    let text = o.tab(Tab::Agents);
    let p = o.state();
    let rows = x100_client::team_view::tree(&p, &Default::default());
    assert_eq!(rows.len(), p.run_rows().len());
    assert!(rows.iter().any(|r| r.depth >= 2), "{rows:#?}");
    let short = |title: &str| title.chars().take(12).collect::<String>();
    let col = |row: &x100_client::team_view::RunNode| {
        let label = short(&row.label);
        let line = text
            .lines()
            .find(|l| l.contains(&label) && l.contains(&row.name))
            .unwrap_or_else(|| panic!("no row for {} {} on\n{text}", row.label, row.name));
        assert!(
            line.contains(x100_client::team_view::phase_word(row.phase)),
            "{line}"
        );
        line.chars()
            .take_while(|c| !['●', '○', '◐'].contains(c))
            .count()
    };
    let top = col(&rows[0]);
    assert_eq!(rows[0].depth, 0);
    for row in &rows {
        assert_eq!(col(row), top + 2 * row.depth, "{row:?} on\n{text}");
    }

    o.screen.press(KeyCode::Char('d'));
    let text = o.screen.text();
    let live: Vec<_> = p.live_leases().collect();
    assert!(!live.is_empty());
    for d in live {
        let agent = p.agent(d.run.agent).unwrap();
        let line = text
            .lines()
            .find(|l| l.starts_with(&agent.name) && l.contains(words::lease_state(&d.state)))
            .unwrap_or_else(|| panic!("no connection row for {} on\n{text}", agent.name));
        assert!(
            line.contains(&d.grant.model.0) && line.contains(&words::tokens(d.spent.usage.total()))
        );
    }
}

#[test]
fn specs_tasks_files_budget_and_preview_show_the_held_state() {
    let mut o = script();
    let p = o.state();

    o.tab(Tab::Specs);
    let text = o.wait("main's spec files are listed", |s| {
        s.contains("specs/brief.md")
    });
    let launch = p
        .tasks()
        .find(|t| t.task.title == "Launch Fernleaf")
        .expect("the lead raised the launch");
    assert_eq!(
        launch.task.specs,
        vec![x100_core::spec::SpecLink::parse("specs/brief.md#launch").unwrap()]
    );
    let number = x100_client::roadmap::task_numbers(&p)[&launch.task.id];
    let code = x100_client::roadmap::task_code(number);
    let line = text
        .lines()
        .find(|l| l.contains("Launch") && l.contains("#launch"))
        .unwrap_or_else(|| panic!("no Launch heading on\n{text}"));
    assert!(line.contains(&code), "{code} links the heading: {line}");
    shows(&text, "Spec files under specs/ on main at ");
    assert!(!text.contains("LINKS MAIN DOES NOT HAVE"), "{text}");

    assert!(
        o.screen
            .select(&x100_tui::page::Target::SpecFile("specs/brief.md".into())),
        "the file row is selectable"
    );
    o.screen.press(KeyCode::Enter);
    let text = o.wait("the file is read", |s| {
        s.contains("A waitlist page for Fernleaf, a plant shop.")
    });
    shows(&text, "specs/brief.md on main at ");
    shows(&text, "## Launch");
    o.screen.press(KeyCode::Esc);
    o.wait("the list is back", |s| s.contains("#launch"));
    assert!(
        o.screen
            .select(&x100_tui::page::Target::Task(launch.task.id)),
        "the heading row leads to its task"
    );
    o.screen.press(KeyCode::Enter);
    o.wait("the task's thread opens", |s| s.contains("Launch Fernleaf"));
    o.screen.press(KeyCode::Esc);

    let text = o.tab(Tab::Tasks);
    assert_eq!(p.tasks().count(), 8);
    let finished: Vec<_> = p
        .tasks()
        .filter(|t| p.rollup(t.task.id).unwrap().phase == x100_core::task::Phase::Done)
        .collect();
    assert!(!finished.is_empty(), "the script finishes some work");
    for t in &finished {
        assert!(
            !text.contains(&t.task.title),
            "{} is folded away in\n{text}",
            t.task.title
        );
    }
    o.screen.press(KeyCode::Char('f'));
    let text = o.screen.text();
    for t in p.tasks() {
        let line = text
            .lines()
            .find(|l| l.contains(&t.task.title))
            .unwrap_or_else(|| panic!("no row for {} on\n{text}", t.task.title));
        assert!(
            line.contains(x100_client::roadmap::Status::of(&p, t).label()),
            "{line}"
        );
    }

    let text = o.tab(Tab::Budget);
    let view = p.budget().unwrap();
    shows(
        &text,
        &format!("{} tokens", words::tokens(view.usage.total())),
    );
    assert!(!text.contains('$'), "{text}");
    for a in p.agents() {
        shows(&text, &a.name);
    }
    shows(&text, "USAGE WINDOWS");
    shows(&text, "It reports no windows");
    shows(&text, "Nothing is waiting for capacity.");
    o.wait("the machine's room is shown", |s| {
        s.contains("connections live") && s.contains("free of") && s.contains("floor")
    });
    let text = o.tab(Tab::Preview);
    assert!(p.project().unwrap().preview.is_none());
    shows(&text, "No development build is running yet");
}

#[test]
fn the_log_lists_the_projects_events_newest_first() {
    let mut o = script();
    let p = o.state();
    o.screen.tui.app.set_tab(Tab::Log);
    let newest = p.seq().unwrap();
    let text = o.wait("the log is read", |s| s.contains("Completed:"));
    let events = o
        .run
        .rt
        .block_on(
            o.run
                .client
                .read_events_before(o.project, None, x100_tui::logfeed::PAGE),
        )
        .unwrap();
    let mut files = Default::default();
    let rows = x100_tui::logfeed::rows(
        &events.iter().rev().cloned().collect::<Vec<_>>(),
        &p,
        &o.run.client.state().daemon,
        &mut files,
    );
    assert_eq!(events[0].seq, newest);
    let lines: Vec<&str> = text
        .lines()
        .skip(4)
        .take_while(|l| !l.contains("PgUp/PgDn scroll"))
        .filter(|l| !l.trim().is_empty())
        .collect();
    for (shown, row) in lines.iter().zip(rows.iter().rev()) {
        assert!(
            shown.contains(&row.who) && shown.contains(&row.at),
            "{shown} is not {row:?}"
        );
        let head: String = row.text.chars().take(60).collect();
        assert!(shown.contains(&head), "{shown} is not {row:?}");
    }
    assert!(lines.len() > 20);
    o.screen.press(KeyCode::Char('h'));
    let housekeeping = o.wait("housekeeping is visible", |s| {
        s.contains("Saved a checkpoint")
    });
    assert!(housekeeping.contains("h: hide housekeeping"));
    o.screen.press(KeyCode::Char('a'));
    let audit = o.wait("the audit is visible", |s| s.contains("Audit: every event"));
    assert!(
        audit.contains("Carried out:") || audit.contains("Rated as"),
        "{audit}"
    );
    o.screen.press(KeyCode::Char('a'));
    o.screen.press(KeyCode::Char('h'));
    assert!(
        o.wait("compact is restored", |s| s
            .contains("h: show housekeeping"))
            .contains("Completed:")
    );
}

#[test]
fn settings_change_what_the_daemon_holds_and_a_credential_value_is_never_shown() {
    let mut o = script();
    let text = o.tab(Tab::Settings);
    let p = o.state();
    let s = &p.project().unwrap().settings;
    shows(&text, words::ask_me_about(s.ask_me_about));
    assert!(!text.contains("udget") && !text.contains('$'), "{text}");
    shows(
        &text,
        &format!(
            "Effort range              {} to {}",
            words::effort(s.effort.min()),
            words::effort(s.effort.max())
        ),
    );
    for h in o.run.client.state().daemon.harnesses() {
        let mark = if s.allowed.contains(&h.id) {
            "[x]"
        } else {
            "[ ]"
        };
        let models: Vec<&str> = h.models.iter().map(|m| m.model.0.as_str()).collect();
        shows(
            &text,
            &format!(
                "{mark} {}  {}",
                words::harness(&o.run.client.state().daemon, h.id),
                models.join(", ")
            ),
        );
    }

    o.screen.press(KeyCode::Enter);
    let next = words::ask_me_about(x100_core::action::AskMeAbout::MediumAndUp);
    o.wait("Ask me about changed", |s| s.contains(next));
    assert_eq!(
        o.state().project().unwrap().settings.ask_me_about,
        x100_core::action::AskMeAbout::MediumAndUp
    );

    let secret = "sk-test-0123456789-never-shown";
    let mut frames = vec![o.screen.text()];
    o.screen.press(KeyCode::Char('c'));
    for (answer, secret_step) in [
        ("github", false),
        ("api.github.com", false),
        ("git", false),
        (secret, true),
    ] {
        frames.push(o.screen.text());
        o.screen.type_text(answer);
        let typed = o.screen.text();
        if secret_step {
            assert!(
                !typed.contains(secret) && typed.contains("•••••"),
                "{typed}"
            );
        }
        frames.push(typed);
        o.screen.press(KeyCode::Enter);
    }
    let text = o.wait("the credential is listed", |s| s.contains("api.github.com"));
    frames.push(text.clone());
    shows(&text, "github");
    let daemon = o.run.client.state().daemon;
    let held: Vec<_> = daemon.credentials().collect();
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].credential.name, "github");
    assert!(held[0].credential.scope.commands.contains("git"));
    let project = o.screen.tui.app.project_ui().unwrap().id;
    assert_eq!(
        held[0].credential.vault,
        x100_core::credential::VaultScope::Project(project)
    );
    assert!(
        frames.iter().all(|f| !f.contains(secret)),
        "the value was drawn"
    );
}

#[test]
fn tab_keys_and_dots() {
    let mut o = script();
    o.screen.press(KeyCode::Tab);
    assert_eq!(o.screen.tui.app.project_ui().unwrap().tab, Tab::Agents);
    o.screen.press(KeyCode::BackTab);
    assert_eq!(o.screen.tui.app.project_ui().unwrap().tab, Tab::Chat);
    o.screen.press(KeyCode::Tab);
    o.screen.press(KeyCode::Tab);
    assert_eq!(o.screen.tui.app.project_ui().unwrap().tab, Tab::Specs);
    o.screen.press(KeyCode::Char('4'));
    assert_eq!(o.screen.tui.app.project_ui().unwrap().tab, Tab::Tasks);
    o.screen.press(KeyCode::Char('3'));
    let client = o.run.client.clone();
    let under = o.state().roots()[0].task.id;
    o.run
        .rt
        .block_on(client.comment(
            o.project,
            x100_core::comment::Target::Task(under),
            "Dot me",
            None,
        ))
        .unwrap();
    let text = o.wait("Tasks has a dot", |s| s.contains("4 Tasks•"));
    shows(&text, "4 Tasks•");
}

#[test]
fn with_specs_off_the_specs_tab_is_hidden_and_on_shows_it_again() {
    let mut o = script();
    let set = |o: &Open, on: bool| {
        o.run
            .rt
            .block_on(
                o.run
                    .client
                    .change_setting(o.project, x100_core::project::SettingChange::Specs(on)),
            )
            .expect("the setting is taken");
    };
    shows(&o.tab(Tab::Agents), "3 Specs");

    set(&o, false);
    let text = o.wait("the Specs tab goes", |s| !s.contains("Specs"));
    shows(&text, "4 Tasks");
    o.screen.press(KeyCode::Tab);
    assert_eq!(o.screen.tui.app.project_ui().unwrap().tab, Tab::Tasks);
    o.screen.press(KeyCode::Char('3'));
    assert_eq!(o.screen.tui.app.project_ui().unwrap().tab, Tab::Tasks);

    set(&o, true);
    o.wait("the Specs tab is back", |s| s.contains("3 Specs"));
    o.screen.press(KeyCode::Char('3'));
    assert_eq!(o.screen.tui.app.project_ui().unwrap().tab, Tab::Specs);
}

#[test]
fn a_tasks_link_opens_its_heading_shows_missing_and_hides_with_the_specs_toggle() {
    use x100_tui::page::{Setting, Target};
    let mut o = script();
    let launch = o
        .state()
        .tasks()
        .find(|t| t.task.title == "Launch Fernleaf")
        .expect("the lead raised the launch")
        .task
        .id;
    let link = x100_core::spec::SpecLink::parse("specs/brief.md#launch").unwrap();
    let dir = o.run.rt.block_on(code_dir(&o.run.client, o.project));
    let preamble: String = (1..=60)
        .map(|n| format!("Line {n} of the preamble.\n\n"))
        .collect();
    let long = format!(
        "# Brief\n\n{preamble}## Launch\nA waitlist page for Fernleaf.\n\n## Later\n\n{preamble}"
    );
    commit_files(&dir, &[("specs/brief.md", &long)], "A longer brief");

    o.tab(Tab::Tasks);
    assert!(o.screen.select(&Target::Task(launch)));
    o.screen.press(KeyCode::Enter);
    let text = o.wait("the task shows its link", |s| {
        s.contains("Spec specs/brief.md#launch")
    });
    assert!(
        !text.contains("specs specs/"),
        "the link is shown once: {text}"
    );
    assert!(o.screen.select(&Target::SpecLink(link.clone())));

    let toggle = |o: &mut Open, on: bool| {
        let settings = o.tab(Tab::Settings);
        shows(&settings, "next lease");
        assert!(o.screen.select(&Target::Setting(Setting::Specs)));
        o.screen.press(KeyCode::Enter);
        let client = o.run.client.clone();
        let project = o.project;
        o.wait("the toggle reaches the daemon", |_| {
            client
                .project(project)
                .and_then(|p| p.project().map(|p| p.settings.specs))
                == Some(on)
        });
        o.tab(Tab::Tasks)
    };
    let off = toggle(&mut o, false);
    assert!(!off.contains("Spec specs/brief.md#launch"), "{off}");
    assert!(!o.screen.select(&Target::SpecLink(link.clone())));
    let on = toggle(&mut o, true);
    shows(&on, "Spec specs/brief.md#launch");

    assert!(o.screen.select(&Target::SpecLink(link.clone())));
    o.screen.press(KeyCode::Enter);
    let text = o.wait("the file opens at the heading", |s| {
        s.contains("## Launch") && !s.contains("specs/brief.md on main at")
    });
    capture("spec-link-opened", &text);
    let first = text
        .lines()
        .skip(2)
        .find(|l| !l.trim().is_empty())
        .unwrap_or_default();
    assert_eq!(
        first.trim(),
        "## Launch",
        "the heading is at the top: {text}"
    );
    assert_eq!(o.screen.tui.app.project_ui().unwrap().tab, Tab::Specs);
    assert_eq!(
        o.screen.tui.app.selected(),
        Some(Target::SpecLink(link.clone()))
    );

    commit_files(
        &dir,
        &[("specs/brief.md", "# Brief\n\n## Opening\nRenamed.\n")],
        "The heading is renamed",
    );
    o.screen.press(KeyCode::Esc);
    o.tab(Tab::Tasks);
    o.screen.press(KeyCode::Esc);
    assert!(o.screen.select(&Target::Task(launch)));
    o.screen.press(KeyCode::Enter);
    let text = o.wait("the link is marked missing", |s| {
        s.contains("specs/brief.md#launch  main has no such heading")
    });
    capture("spec-link-missing", &text);
}

#[test]
fn the_settings_page_shows_code_mode_off_and_enter_turns_it_on_and_off_again() {
    use x100_tui::page::{Setting, Target};
    let mut o = script();
    let settings = o.tab(Tab::Settings);
    shows(&settings, "Code Mode (experimental)");
    assert!(!o.state().project().unwrap().settings.code_mode);
    assert!(o.screen.select(&Target::Setting(Setting::CodeMode)));
    for on in [true, false] {
        o.screen.press(KeyCode::Enter);
        let client = o.run.client.clone();
        let project = o.project;
        o.wait("the toggle reaches the daemon", |_| {
            client
                .project(project)
                .and_then(|p| p.project().map(|p| p.settings.code_mode))
                == Some(on)
        });
    }
}
