mod common;

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle};
use x100_app::budget::{BudgetModel, BudgetTab};
use x100_app::log::{LogView, Names, PAGE};
use x100_app::notice::Outcome;
use x100_app::preview::PreviewView;
use x100_app::settings::{SettingsModel, SettingsView};
use x100_app::shell::Shell;
use x100_app::specs::SpecsView;
use x100_app::tabs::{MainPanel, Tab};
use x100_app::tasks::TasksView;
use x100_app::viewer::FileView;
use x100_client::Client;
use x100_client::loglines::LogLines;
use x100_client::roadmap::{Folding, Roadmap, Row, Status};
use x100_core::action::AskMeAbout;
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::ProjectId;
use x100_core::project::SettingChange;

const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0xf8, 0xcf, 0xc0,
    0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0xc9, 0xfe, 0x92, 0xef, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

struct Open {
    run: Run,
    client: Client,
    project: ProjectId,
    window: WindowHandle<Shell>,
    vcx: VisualTestContext,
}

fn wait_for_fernleaf_tabs(vcx: &mut VisualTestContext) {
    pump_until(vcx, "the strip includes Fernleaf's specs", |vcx| {
        bounds(vcx, "tab-Tasks").is_some() && bounds(vcx, "tab-Specs").is_some()
    });
}

fn script() -> Open {
    let mut run = Run::start();
    let client = run.client();
    let project = run.fernleaf_project(&client);
    run.rt
        .block_on(client.upload_file(project, "sketch.png", "image/png", PNG.to_vec()))
        .expect("the picture is held");
    run.rt
        .block_on(client.upload_file(project, "notes.md", "text/markdown", b"# Notes\n".to_vec()))
        .expect("the note is held");
    run.rt
        .block_on(client.send_chat(
            project,
            "Launch Fernleaf\nA landing page for Fernleaf, a plant shop, with a waitlist.",
            vec![],
            None,
        ))
        .expect("the first message is sent");
    run.settle(&client, project);
    let (window, mut vcx) = run.open(client.clone());
    wait_for_fernleaf_tabs(&mut vcx);
    Open {
        run,
        client,
        project,
        window,
        vcx,
    }
}

impl Open {
    fn state(&self) -> ProjectState {
        self.client.project(self.project).expect("the project")
    }

    fn main(&self) -> Entity<MainPanel> {
        self.vcx.read(|cx| {
            self.window
                .read(cx)
                .unwrap()
                .project(self.project)
                .unwrap()
                .main
                .clone()
        })
    }

    fn open<V: 'static>(&mut self, tab: Tab) -> Entity<V> {
        let selector = leak(format!("tab-{}", tab.name()));
        click(&mut self.vcx, selector);
        let main = self.main();
        self.vcx
            .read(|cx| main.read(cx).tab_view::<V>(tab))
            .expect("the tab's view")
    }

    fn click(&mut self, selector: String) {
        click(&mut self.vcx, leak(selector));
    }

    fn pump_until(&mut self, what: &str, done: impl FnMut(&mut VisualTestContext) -> bool) {
        pump_until(&mut self.vcx, what, done);
    }

    fn until_state(&mut self, what: &str, done: impl Fn(&ProjectState) -> bool) {
        let (client, project) = (self.client.clone(), self.project);
        pump_until(&mut self.vcx, what, move |_| {
            done(&client.project(project).expect("the project"))
        });
    }
}

fn shown_rows(vcx: &VisualTestContext, tasks: &Entity<TasksView>) -> Vec<Row> {
    vcx.read(|cx| {
        tasks
            .read(cx)
            .rows()
            .iter()
            .filter_map(|r| r.read(cx).shown().cloned())
            .collect()
    })
}

fn scroll_down(vcx: &mut VisualTestContext) {
    vcx.simulate_event(gpui::ScrollEvent {
        position: gpui::point(gpui::px(900.), gpui::px(500.)),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-1000.))),
        ..Default::default()
    });
    pump(vcx);
}

#[test]
fn fernleaf_tabs_show_and_change_the_daemons_state() {
    let mut o = script();
    let checks = [
        (
            "every_tab_shows_what_the_client_holds_after_the_script",
            every_tab_shows_what_the_client_holds_after_the_script as fn(&mut Open),
        ),
        (
            "the_log_lists_the_newest_events_first_and_lays_out_only_what_is_in_view",
            the_log_lists_the_newest_events_first_and_lays_out_only_what_is_in_view
                as fn(&mut Open),
        ),
        (
            "one_task_changing_redraws_its_row_alone",
            one_task_changing_redraws_its_row_alone as fn(&mut Open),
        ),
        (
            "removing_a_file_reaches_the_daemon_and_shows_in_the_log",
            removing_a_file_reaches_the_daemon_and_shows_in_the_log as fn(&mut Open),
        ),
        (
            "changing_ask_me_about_reaches_the_daemon_and_the_log",
            changing_ask_me_about_reaches_the_daemon_and_the_log as fn(&mut Open),
        ),
        (
            "toggling_a_configured_harness_reaches_the_daemon",
            toggling_a_configured_harness_reaches_the_daemon as fn(&mut Open),
        ),
        (
            "the_hidden_effort_range_is_preserved",
            the_hidden_effort_range_is_preserved as fn(&mut Open),
        ),
        (
            "the_hidden_delegation_bounds_are_preserved",
            the_hidden_delegation_bounds_are_preserved as fn(&mut Open),
        ),
        (
            "editing_review_keeps_the_hidden_check_directory",
            editing_review_keeps_the_hidden_check_directory as fn(&mut Open),
        ),
        (
            "credentials_are_added_with_a_value_and_a_scope",
            credentials_are_added_with_a_value_and_a_scope as fn(&mut Open),
        ),
        (
            "a_log_of_many_pages_is_read_by_the_page_and_laid_out_by_the_screenful",
            a_log_of_many_pages_is_read_by_the_page_and_laid_out_by_the_screenful as fn(&mut Open),
        ),
    ];
    for (i, (name, check)) in checks.into_iter().enumerate() {
        if i != 0 {
            o.vcx.update(|window, _| window.remove_window());
            (o.window, o.vcx) = o.run.open(o.client.clone());
            wait_for_fernleaf_tabs(&mut o.vcx);
        }
        eprintln!("checking {name}");
        check(&mut o);
    }
}

fn every_tab_shows_what_the_client_holds_after_the_script(o: &mut Open) {
    let state = o.state();

    let specs = o.open::<SpecsView>(Tab::Specs);
    let launch = state
        .tasks()
        .find(|t| t.task.title == "Launch Fernleaf")
        .expect("the lead raised the launch");
    o.pump_until("main's spec file is listed", |vcx| {
        vcx.read(|cx| {
            let s = specs.read(cx);
            s.list().and_then(|l| l.as_ref().ok()).is_some_and(|l| {
                l.files.len() == 1
                    && l.files[0].path == "specs/brief.md"
                    && l.files[0]
                        .headings
                        .iter()
                        .any(|h| h.anchor == "launch" && h.tasks == [launch.task.id])
                    && l.missing.is_empty()
            })
        })
    });
    assert!(bounds(&mut o.vcx, "spec-file-0").is_some());
    assert!(
        bounds(&mut o.vcx, "spec-task-0-1-0").is_some(),
        "the Launch heading names its task"
    );
    o.click("spec-task-0-1-0".into());
    o.pump_until("the heading's task opens", |vcx| {
        bounds(vcx, "thread-list-task").is_some()
    });
    o.click("tab-Specs".into());
    o.click("spec-file-0".into());
    let main = o.main();
    let file =
        vcx_read(&o.vcx, |cx| main.read(cx).shown_view::<FileView>()).expect("the file's tab");
    o.pump_until("main's spec file is read", |vcx| {
        vcx.read(|cx| {
            let shown = file.read(cx).loaded();
            shown.is_some_and(|f| f.path == "specs/brief.md" && f.data == FERNLEAF_SPEC.as_bytes())
        })
    });

    let tasks = o.open::<TasksView>(Tab::Tasks);
    let want = Roadmap::read(&state, &Folding::everything());
    assert!(want.rows.len() >= 2, "{want:?}");
    o.pump_until("the rows show the roadmap", |vcx| {
        shown_rows(vcx, &tasks) == want.rows
    });
    assert!(
        want.rows.iter().any(|t| t.status == Status::InProgress)
            && want
                .rows
                .iter()
                .any(|t| t.branch == x100_core::task::Phase::Done),
        "the script leaves work in progress, and finished rows remain in sight: {want:?}"
    );

    assert!(
        bounds(&mut o.vcx, "tab-Files").is_none(),
        "Files tab is removed"
    );

    let budget = o.open::<BudgetTab>(Tab::Budget);
    let daemon = o.client.state().daemon;
    let want = BudgetModel::read(&state, &daemon, None).expect("a budget");
    assert!(
        want.view.project.spent.micros() > 0,
        "the script spends money"
    );
    assert_eq!(
        want.view.project.budget,
        x100_core::money::Money::from_dollars(50)
    );
    assert_eq!(Tab::Budget.name(), "Usage");
    let usage = want.view.usage;
    let all = usage.all_input() + usage.output;
    assert!(all > 0);
    assert!(bounds(&mut o.vcx, leak(format!("usage-total-{all}"))).is_some());
    o.pump_until("the usage is shown", |vcx| {
        vcx.read(|cx| {
            budget.read(cx).shown().cloned().is_some_and(|mut shown| {
                let machine = shown.capacity.machine.take();
                machine.is_some_and(|m| m.cap > 0) && shown == want
            })
        })
    });
    assert_eq!(want.capacity.allowances.len(), 1);
    assert!(want.capacity.allowances[0].windows.is_empty());
    assert!(want.capacity.queue.is_empty());

    let preview = o.open::<PreviewView>(Tab::Preview);
    assert_eq!(
        vcx_read(&o.vcx, |cx| preview.read(cx).address().map(str::to_owned)),
        state.project().unwrap().preview
    );
    assert!(bounds(&mut o.vcx, "preview-link").is_none());
    assert!(
        bounds(&mut o.vcx, "tab-Infra").is_none(),
        "Infra tab is hidden when no remote infra exists yet"
    );

    let settings = o.open::<SettingsView>(Tab::Settings);
    let daemon = o.client.state().daemon;
    let want = SettingsModel::read(&state, &daemon).expect("settings");
    o.pump_until("the settings are shown", |vcx| {
        vcx.read(|cx| settings.read(cx).shown().cloned()) == Some(want.clone())
    });
}

fn vcx_read<R>(vcx: &VisualTestContext, f: impl FnOnce(&gpui::App) -> R) -> R {
    vcx.read(f)
}

fn the_log_lists_the_newest_events_first_and_lays_out_only_what_is_in_view(o: &mut Open) {
    let log = o.open::<LogView>(Tab::Log);
    let seq = o.state().seq().expect("events");
    o.pump_until("the log has caught up", |vcx| {
        vcx.read(|cx| log.read(cx).caught_up(cx))
    });
    let (count, newest, drawn) = vcx_read(&o.vcx, |cx| {
        let l = log.read(cx);
        (
            l.lines().len(),
            l.lines().iter().take(30).cloned().collect::<Vec<_>>(),
            l.drawn(),
        )
    });
    assert!(count > 100, "the script leaves a long log: {count}");
    assert!(
        drawn > 0 && drawn < 60 && drawn < count,
        "{drawn} of {count} rows were laid out"
    );
    assert_eq!(newest[0].seq, seq);
    let mut events = o
        .run
        .rt
        .block_on(o.client.read_events_before(o.project, None, 1000))
        .expect("the log");
    events.reverse();
    let state = o.state();
    let daemon = o.client.state().daemon;
    let files = Default::default();
    let names = Names {
        project: &state,
        daemon: &daemon,
        files: &files,
    };
    let mut projected = LogLines::default();
    projected.add_newer(&events, &names);
    assert!(
        projected.len() < events.len(),
        "{} lines for {} events: the projection folds the log",
        projected.len(),
        events.len()
    );
    let want: Vec<_> = projected
        .iter()
        .take(30)
        .map(|l| (l.seq, l.who.clone(), l.text.clone()))
        .collect();
    let shown: Vec<_> = newest
        .iter()
        .map(|l| (l.seq, l.who.clone(), l.text.clone()))
        .collect();
    assert_eq!(shown, want);
    assert!(newest.windows(2).all(|w| w[0].seq > w[1].seq));
    let compact_rows = o.vcx.read(|cx| {
        log.read(cx)
            .visible()
            .into_iter()
            .cloned()
            .collect::<Vec<_>>()
    });
    let compact = o.vcx.read(|cx| log.read(cx).visible().len());
    icon_with_tip(&mut o.vcx, "log-housekeeping", "Show housekeeping");
    icon_with_tip(&mut o.vcx, "log-audit", "Compact outcomes · Show audit");
    click(&mut o.vcx, "log-housekeeping");
    icon_with_tip(&mut o.vcx, "log-housekeeping", "Hide housekeeping");
    let housekeeping = o.vcx.read(|cx| log.read(cx).visible().len());
    assert!(
        housekeeping > compact,
        "the same loaded history includes housekeeping"
    );
    click(&mut o.vcx, "log-audit");
    icon_with_tip(
        &mut o.vcx,
        "log-audit",
        "Audit: every event · Show compact outcomes",
    );
    o.vcx.read(|cx| {
        let view = log.read(cx);
        assert!(view.audit());
        assert_eq!(view.visible().len(), view.lines().raw_iter().len());
        assert!(view.visible().len() > housekeeping);
    });
    click(&mut o.vcx, "log-audit");
    click(&mut o.vcx, "log-housekeeping");
    assert_eq!(o.vcx.read(|cx| log.read(cx).visible().len()), compact);
    o.vcx.read(|cx| {
        let view = log.read(cx);
        assert_eq!(
            view.visible().into_iter().cloned().collect::<Vec<_>>(),
            compact_rows
        );
        for (i, row) in compact_rows.iter().enumerate() {
            assert_eq!(
                view.lines()
                    .view_get(x100_client::loglines::View::Compact, i),
                Some(row)
            );
        }
    });
}

fn removing_a_file_reaches_the_daemon_and_shows_in_the_log(o: &mut Open) {
    let sketch = o
        .state()
        .files()
        .find(|f| f.file.name == "sketch.png")
        .expect("sketch.png uploaded")
        .file
        .id;
    o.run
        .rt
        .block_on(o.client.remove_file(o.project, sketch))
        .expect("file removed");
    o.until_state("the daemon has removed it", |p| {
        !p.files().any(|f| f.file.name == "sketch.png")
    });
    let newest = o
        .run
        .rt
        .block_on(o.client.read_events_before(o.project, None, 1))
        .unwrap();
    assert!(
        matches!(newest[0].event, ProjectEvent::FileRemoved { .. }),
        "{:?}",
        newest[0].event
    );
    let log = o.open::<LogView>(Tab::Log);
    o.pump_until("the log shows the removal", |vcx| {
        vcx.read(|cx| {
            log.read(cx)
                .lines()
                .front()
                .map(|l| (l.who.clone(), l.text.clone()))
        }) == Some(("You".into(), "Removed sketch.png to save space".into()))
    });
}

fn changing_ask_me_about_reaches_the_daemon_and_the_log(o: &mut Open) {
    o.open::<SettingsView>(Tab::Settings);
    assert!(bounds(&mut o.vcx, "ask").is_none());
    assert_eq!(
        o.state().project().unwrap().settings.ask_me_about,
        AskMeAbout::HighRiskOnly
    );
    let pick = o.state().project().unwrap().chat_pick.clone();
    o.click("model-picker".into());
    assert!(bounds(&mut o.vcx, "model-approvals-HighRiskOnly").is_some());
    o.click("model-approvals".into());
    assert!(bounds(&mut o.vcx, "ask-3").is_some());
    o.click("model-approvals".into());
    assert!(bounds(&mut o.vcx, "ask-3").is_none());
    o.click("model-approvals".into());
    o.vcx.simulate_keystrokes("escape");
    pump(&mut o.vcx);
    assert!(bounds(&mut o.vcx, "model-picker-popover").is_some());
    assert!(bounds(&mut o.vcx, "ask-3").is_none());
    o.click("model-approvals".into());
    o.click("ask-3".into());
    o.until_state("the daemon holds the new setting", |p| {
        p.project().unwrap().settings.ask_me_about == AskMeAbout::EveryDecision
    });
    o.pump_until("the picker shows the new project approval level", |vcx| {
        bounds(vcx, "model-approvals-EveryDecision").is_some()
    });
    assert!(bounds(&mut o.vcx, "ask-3").is_none());
    o.vcx.simulate_keystrokes("escape");
    pump(&mut o.vcx);
    assert!(bounds(&mut o.vcx, "model-picker-popover").is_none());
    assert_eq!(o.state().project().unwrap().chat_pick, pick);
    let log = o.open::<LogView>(Tab::Log);
    o.pump_until("the log says so", |vcx| {
        vcx.read(|cx| log.read(cx).lines().front().map(|l| l.text.clone()))
            == Some("Changed Ask me about to Every decision".into())
    });
}

fn toggling_a_configured_harness_reaches_the_daemon(o: &mut Open) {
    let settings = o.open::<SettingsView>(Tab::Settings);
    let daemon = o.client.state().daemon;
    let model = SettingsModel::read(&o.state(), &daemon).unwrap();
    assert!(
        !model.harnesses.is_empty(),
        "configured harnesses are listed"
    );
    let idx = 0;
    let harness = model.harnesses[idx].id;
    let target = !model.harnesses[idx].allowed;
    o.click(format!("harness-{idx}"));
    o.until_state("the daemon updates the harness allowance", |p| {
        p.project().unwrap().settings.allowed.contains(&harness) == target
    });
    o.pump_until("the tab reflects the harness toggle", |vcx| {
        vcx.read(|cx| settings.read(cx).shown().map(|m| m.harnesses[idx].allowed)) == Some(target)
    });
}

fn the_hidden_effort_range_is_preserved(o: &mut Open) {
    o.open::<SettingsView>(Tab::Settings);
    let medium = EffortRange::new(Effort::Low, Effort::Medium).unwrap();
    assert_eq!(
        o.state().project().unwrap().settings.effort,
        EffortRange::FULL
    );
    for selector in [
        "effort-min",
        "effort-max",
        "budget-field",
        "after-merge",
        "check-dir",
    ] {
        assert!(
            bounds(&mut o.vcx, selector).is_none(),
            "{selector} is hidden"
        );
    }
    o.run
        .rt
        .block_on(
            o.client
                .change_setting(o.project, SettingChange::Effort(medium)),
        )
        .unwrap();
    o.until_state("the daemon holds the new range", |p| {
        p.project().unwrap().settings.effort == medium
    });
    let log = o.open::<LogView>(Tab::Log);
    o.pump_until("the log says so", |vcx| {
        vcx.read(|cx| log.read(cx).lines().front().map(|l| l.text.clone()))
            == Some("Set the project's effort range to Low to Medium".into())
    });
}

fn the_hidden_delegation_bounds_are_preserved(o: &mut Open) {
    o.open::<SettingsView>(Tab::Settings);
    let held = |p: &ProjectState| {
        let s = &p.project().unwrap().settings;
        (s.max_delegation_depth, s.max_open_children)
    };
    assert_eq!(held(&o.state()), (4, 32));
    assert!(bounds(&mut o.vcx, "max-delegation-depth-field").is_none());
    assert!(bounds(&mut o.vcx, "max-open-children-field").is_none());
    o.run
        .rt
        .block_on(
            o.client
                .change_setting(o.project, SettingChange::MaxDelegationDepth(41)),
        )
        .unwrap();
    o.until_state("the daemon holds the new depth", |p| held(p) == (41, 32));
    o.run
        .rt
        .block_on(
            o.client
                .change_setting(o.project, SettingChange::MaxOpenChildren(62)),
        )
        .unwrap();
    o.until_state("the daemon holds the new bound", |p| held(p) == (41, 62));
    let log = o.open::<LogView>(Tab::Log);
    o.pump_until("the log says so", |vcx| {
        vcx.read(|cx| log.read(cx).lines().front().map(|l| l.text.clone()))
            == Some("Allowed each run at most 62 children open at once".into())
    });
}

fn editing_review_keeps_the_hidden_check_directory(o: &mut Open) {
    use x100_core::review::{CheckCommand, DEFAULT_CHECK_LIMIT};
    let mut check = CheckCommand {
        command: "cargo test".into(),
        dir: "server".into(),
        network: false,
        limit: DEFAULT_CHECK_LIMIT,
    };
    o.run
        .rt
        .block_on(
            o.client
                .change_setting(o.project, SettingChange::Check(Some(check.clone()))),
        )
        .unwrap();
    o.until_state("the saved check has a subfolder", |p| {
        p.project().unwrap().settings.review.check.as_ref() == Some(&check)
    });
    o.open::<SettingsView>(Tab::Settings);
    assert!(bounds(&mut o.vcx, "check-dir").is_none());
    o.click("check-network".into());
    check.network = true;
    o.until_state("only the network flag changed", |p| {
        p.project().unwrap().settings.review.check.as_ref() == Some(&check)
    });
}

fn credentials_are_added_with_a_value_and_a_scope(o: &mut Open) {
    let settings = o.open::<SettingsView>(Tab::Settings);
    let creds = vcx_read(&o.vcx, |cx| settings.read(cx).credentials().clone());
    let before = vcx_read(&o.vcx, |cx| creds.read(cx).shown().len());
    scroll_down(&mut o.vcx);
    o.click("cred-add-open".into());
    o.vcx.simulate_input("Stripe test key");
    scroll_down(&mut o.vcx);
    o.click("cred-value".into());
    o.vcx.simulate_input("sk_test_not_a_real_key");
    scroll_down(&mut o.vcx);
    o.click("cred-add-send".into());
    o.pump_until("the add has an answer", |vcx| {
        let outcome = vcx.read(|cx| creds.read(cx).outcome().cloned());
        outcome != Some(Outcome::Working)
            && (outcome.is_some() || vcx.read(|cx| creds.read(cx).shown().len()) > before)
    });
    let outcome = vcx_read(&o.vcx, |cx| creds.read(cx).outcome().cloned());
    let after = vcx_read(&o.vcx, |cx| creds.read(cx).shown().len());
    assert_eq!(outcome, None, "the daemon took it");
    assert_eq!(after, before + 1);
    let added = vcx_read(&o.vcx, |cx| creds.read(cx).shown().last().cloned()).unwrap();
    assert_eq!(added.name, "Stripe test key");
    let held: Vec<_> = vcx_read(&o.vcx, |cx| creds.read(cx).shown().to_vec());
    assert!(!format!("{held:?}").contains("sk_test_not_a_real_key"));
}

#[test]
fn running_without_a_sandbox_is_shown_and_set_from_settings() {
    if common::available::skip_without_sandbox() {
        return;
    }
    let (mut run, client, project) = Run::settings_project();
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Tasks").is_some()
    });
    let mut o = Open {
        run,
        client,
        project,
        window,
        vcx,
    };
    let settings = o.open::<SettingsView>(Tab::Settings);
    let part = vcx_read(&o.vcx, |cx| settings.read(cx).sandbox().clone());
    let shown = vcx_read(&o.vcx, |cx| part.read(cx).shown().clone());
    assert!(!shown.uncontained);
    assert_eq!(shown.missing, None, "a sandbox can be made on this machine");
    scroll_down(&mut o.vcx);
    o.click("run-without-sandbox".into());
    assert!(vcx_read(&o.vcx, |cx| part.read(cx).asking()));
    assert!(
        !o.client
            .with_state(|s| s.daemon.settings().run_without_sandbox),
        "nothing changes until the builder says so"
    );
    for (on, selector) in [
        (true, "run-without-sandbox-confirm"),
        (false, "run-without-sandbox"),
    ] {
        o.click(selector.into());
        o.pump_until("the setting changes", |vcx| {
            vcx.read(|cx| {
                part.read(cx).shown().uncontained == on && part.read(cx).outcome().is_none()
            })
        });
        assert_eq!(
            vcx_read(&o.vcx, |cx| part.read(cx).outcome().cloned()),
            None
        );
    }
}

fn one_task_changing_redraws_its_row_alone(o: &mut Open) {
    let tasks = o.open::<TasksView>(Tab::Tasks);
    assert!(bounds(&mut o.vcx, "tasks-pill-status").is_none());
    let all = Folding::everything();
    let rows = |vcx: &VisualTestContext| -> Vec<(Row, usize)> {
        vcx.read(|cx| {
            tasks
                .read(cx)
                .rows()
                .iter()
                .map(|r| {
                    let r = r.read(cx);
                    (r.shown().cloned().expect("drawn"), r.renders())
                })
                .collect()
        })
    };
    let want = Roadmap::read(&o.state(), &all).rows;
    assert_eq!(want.len(), o.state().tasks().count());
    o.pump_until("the rows show the tasks", |vcx| {
        rows(vcx).iter().map(|(m, _)| m.clone()).collect::<Vec<_>>() == want
    });
    let before = rows(&o.vcx);

    let at = START + std::time::Duration::from_secs(3 * 3600);
    o.run
        .rt
        .block_on(o.client.request(x100_proto::SetClock { at }))
        .expect("the clock moves");
    o.run.settle(&o.client, o.project);
    let want = Roadmap::read(&o.state(), &all).rows;
    o.pump_until("the rows follow the state", |vcx| {
        rows(vcx).iter().map(|(m, _)| m.clone()).collect::<Vec<_>>() == want
    });
    let after = rows(&o.vcx);
    let mut changed = 0;
    let mut alone = 0;
    for (id, b) in before.iter().map(|(m, n)| (m.id, (m, n))) {
        let (m, n) = after
            .iter()
            .find(|(m, _)| m.id == id)
            .map(|(m, n)| (m, n))
            .expect("a task is not removed");
        if m != b.0 {
            changed += 1;
            assert!(n > b.1, "{} changed and was not redrawn", m.title);
        } else {
            alone += 1;
            assert_eq!(n, b.1, "{} did not change and was redrawn", m.title);
        }
    }
    assert!(
        changed >= 1,
        "the clock moving changes at least one task: {before:?} {after:?}"
    );
    assert!(alone >= 1, "at least one task is left alone: {before:?}");
}

fn a_log_of_many_pages_is_read_by_the_page_and_laid_out_by_the_screenful(o: &mut Open) {
    const EXTRA: usize = PAGE as usize * 10;
    let before = o.state().seq().unwrap().0;
    let levels = [
        AskMeAbout::Nothing,
        AskMeAbout::HighRiskOnly,
        AskMeAbout::MediumAndUp,
        AskMeAbout::EveryDecision,
    ];
    let events = levels.into_iter().cycle().take(EXTRA).map(|level| {
        (
            x100_core::party::Actor::Builder,
            ProjectEvent::SettingChanged(x100_core::project::SettingChange::AskMeAbout(level)),
        )
    });
    o.vcx.update(|window, _| window.remove_window());
    o.run.seed_events(
        o.project,
        START + std::time::Duration::from_secs(3 * 3600),
        events.collect(),
    );
    o.client = o.run.client();
    (o.window, o.vcx) = o.run.open(o.client.clone());
    pump_until(&mut o.vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Tasks").is_some()
    });
    let seq = o.state().seq().unwrap().0;
    assert!(
        seq - before >= EXTRA as u64,
        "{} events were written",
        seq - before
    );

    let log = o.open::<LogView>(Tab::Log);
    o.pump_until("the first page is in", |vcx| {
        vcx.read(|cx| log.read(cx).caught_up(cx))
    });
    let (loaded, drawn) = vcx_read(&o.vcx, |cx| {
        (log.read(cx).lines().len(), log.read(cx).drawn())
    });
    assert!(
        (1..=PAGE as usize).contains(&loaded),
        "{loaded} lines were made for {seq} events"
    );
    assert!(drawn > 0 && drawn < 60, "{drawn} rows were laid out");

    o.pump_until("two older pages have been read", |vcx| {
        scroll_down(vcx);
        vcx.read(|cx| log.read(cx).lines().len()) >= loaded + 2 * PAGE as usize
    });
    let (lines, drawn): (Vec<_>, _) = vcx_read(&o.vcx, |cx| {
        let l = log.read(cx);
        (l.lines().iter().map(|l| l.seq.0).collect(), l.drawn())
    });
    assert!(drawn < 60, "{drawn} rows were laid out");
    assert!(
        (lines.len() as u64) < seq / 2,
        "{} lines for a few screenfuls",
        lines.len()
    );
    assert!(
        lines.windows(2).all(|w| w[0] == w[1] + 1),
        "the loaded lines are one run of events, newest first"
    );
    assert_eq!(lines[0], seq);
}

#[test]
fn with_specs_off_the_specs_tab_is_hidden_and_on_shows_it_again() {
    let mut o = script();
    let set = |o: &Open, on: bool| {
        o.run
            .rt
            .block_on(
                o.client
                    .change_setting(o.project, x100_core::project::SettingChange::Specs(on)),
            )
            .expect("the setting is taken");
    };
    assert!(bounds(&mut o.vcx, "tab-Specs").is_some());

    set(&o, false);
    pump_until(&mut o.vcx, "the Specs tab goes", |vcx| {
        bounds(vcx, "tab-Specs").is_none()
    });
    assert!(bounds(&mut o.vcx, "tab-Tasks").is_some());
    assert!(!o.state().project().unwrap().settings.specs);

    set(&o, true);
    pump_until(&mut o.vcx, "the Specs tab is back", |vcx| {
        bounds(vcx, "tab-Specs").is_some()
    });

    o.open::<x100_app::settings::SettingsView>(Tab::Settings);
    o.click("project-specs".into());
    pump_until(&mut o.vcx, "the toggle turns specs off", |vcx| {
        bounds(vcx, "tab-Specs").is_none()
    });
    assert!(!o.state().project().unwrap().settings.specs);
}

#[test]
fn a_tasks_link_opens_its_heading_shows_missing_and_hides_with_specs_off() {
    let mut o = script();
    let launch = o
        .state()
        .tasks()
        .find(|t| t.task.title == "Launch Fernleaf")
        .expect("the lead raised the launch")
        .task
        .id;
    let dir = o.run.rt.block_on(code_dir(&o.client, o.project));
    let preamble: String = (1..=60)
        .map(|n| format!("Line {n} of the preamble.\n\n"))
        .collect();
    let long = format!(
        "# Brief\n\n{preamble}## Launch\nA waitlist page for Fernleaf.\n\n{preamble}## Later\nMore.\n"
    );
    commit_files(&dir, &[("specs/brief.md", &long)], "A longer brief");
    let set = |o: &Open, on: bool| {
        o.run
            .rt
            .block_on(
                o.client
                    .change_setting(o.project, x100_core::project::SettingChange::Specs(on)),
            )
            .expect("the setting is taken");
    };
    let open_launch = |o: &mut Open| {
        let main = o.main();
        o.vcx.update(|_, cx| {
            main.update(cx, |m, cx| m.follow(x100_app::tabs::Open::Task(launch), cx))
        });
    };

    open_launch(&mut o);
    o.pump_until("the task shows its link", |vcx| {
        bounds(vcx, "task-spec-link-0").is_some()
    });
    assert!(bounds(&mut o.vcx, "task-spec-missing-0").is_none());
    set(&o, false);
    o.pump_until("specs off hides the link", |vcx| {
        bounds(vcx, "task-spec-link-0").is_none()
    });
    set(&o, true);
    o.pump_until("specs on shows the link again", |vcx| {
        bounds(vcx, "task-spec-link-0").is_some()
    });

    o.click("task-spec-link-0".into());
    let main = o.main();
    o.pump_until("the file opens scrolled to the heading", |vcx| {
        let shown = vcx.read(|cx| {
            main.read(cx)
                .shown_view::<FileView>()
                .and_then(|f| f.read(cx).loaded().map(|l| l.path.clone()))
        });
        let (Some(path), Some(view), Some(at)) = (
            shown,
            bounds(vcx, "file-markdown"),
            bounds(vcx, "file-heading"),
        ) else {
            return false;
        };
        path == "specs/brief.md" && (at.top() - view.top()).abs() < gpui::px(60.)
    });

    commit_files(
        &dir,
        &[("specs/brief.md", "# Brief\n\n## Opening\nRenamed.\n")],
        "The heading is renamed",
    );
    open_launch(&mut o);
    o.run
        .rt
        .block_on(o.client.send_chat(o.project, "Renamed.", vec![], None))
        .expect("the message is sent");
    o.pump_until("the link is marked missing", |vcx| {
        bounds(vcx, "task-spec-missing-0").is_some()
    });
}

#[test]
fn the_primary_actions_are_glass_buttons() {
    let mut o = script();
    assert!(
        bounds(&mut o.vcx, "primary-send").is_none(),
        "Send stays hidden until the composer has content"
    );
    o.click(format!("tab-{}", Tab::Settings.name()));
    o.pump_until("Settings is drawn", |vcx| {
        bounds(vcx, "decision-add-open").is_some()
    });
    assert!(
        bounds(&mut o.vcx, "primary-decision-add-open").is_none(),
        "Settings buttons do not use the special glass button style"
    );
    let (window, project) = (o.window, o.project);
    let composer = o.vcx.read(|cx| {
        let chat = window
            .read(cx)
            .unwrap()
            .project(project)
            .unwrap()
            .chat
            .clone();
        chat.read(cx).composer().clone()
    });
    o.vcx
        .update(|window, cx| composer.update(cx, |c, cx| c.focus(window, cx)));
    o.vcx.simulate_input("Forest greens.");
    pump(&mut o.vcx);
    assert!(
        bounds(&mut o.vcx, "primary-send").is_some(),
        "Send in the composer"
    );
    let before = o.state().messages().count();
    click(&mut o.vcx, "send");
    o.until_state("the message reaches the daemon", move |s| {
        s.messages().count() > before
    });
}

#[test]
fn the_settings_page_has_a_code_mode_toggle_that_is_off_until_clicked() {
    let mut o = script();
    o.open::<x100_app::settings::SettingsView>(Tab::Settings);
    assert!(bounds(&mut o.vcx, "project-code-mode").is_some());
    assert!(!o.state().project().unwrap().settings.code_mode);
    o.click("project-code-mode".into());
    let (client, project) = (o.client.clone(), o.project);
    o.pump_until("the toggle turns Code Mode on", move |_| {
        client
            .project(project)
            .and_then(|p| p.project().map(|p| p.settings.code_mode))
            == Some(true)
    });
}
