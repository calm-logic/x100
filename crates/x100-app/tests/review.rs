//! A merge's review in the window, against a real daemon on the fake harness, without a display:
//! a line of the diff longer than the pane wraps under itself inside the pane, with its end drawn,
//! and a click on its last row comments on that line; a line of 3,500 characters with no space
//! shows twelve rows and a row that shows the rest, which shows it all once clicked. Under each
//! check, the file with the whole of its output is named.

mod common;

use std::time::Duration;

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle};
use x100_app::review::ReviewView;
use x100_app::shell::Shell;
use x100_app::tabs::{MainPanel, Tab};
use x100_app::tasks::TasksView;
use x100_client::Client;
use x100_client::review::{LINE_ROWS, Row};
use x100_core::action::Request;
use x100_core::comment::Said;
use x100_core::id::{ProjectId, TaskId};
use x100_core::project::SettingChange;
use x100_core::review::{CheckCommand, CheckGates, MergeReview};
use x100_proto::CreateProject;

const SCRIPT: &str = include_str!("../screenshots/review.toml");

/// The merge of the builder's task into main, held for review, with a check before every merge,
/// as the terminal interface's review test sets it.
fn held() -> (Run, Client, ProjectId, TaskId) {
    let run = Run::scripted(SCRIPT);
    let client = run.client();
    run.long_waits(&client);
    let (project, task) = run.rt.block_on(async {
        let project = client
            .request(CreateProject {
                dir: None,
                settings: None,
            })
            .await
            .expect("the project is created")
            .project;
        client
            .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ()))
            .await
            .expect("the client holds it");
        client
            .send_chat(project, "Ship the Fernleaf site", vec![], None)
            .await
            .expect("the first message is sent");
        let question = client
            .wait_for(WAIT, |s| {
                let p = s.projects.get(&project)?;
                p.agent(p.project()?.ceo)?.waits.values().next()?;
                p.chat().iter().rev().find_map(|e| match e.item {
                    x100_core::fold::ChatItem::Message(m) => Some(m),
                    _ => None,
                })
            })
            .await
            .expect("the chief asks to be told to go");
        client
            .change_setting(project, SettingChange::MergeReview(Some(MergeReview::Main)))
            .await
            .unwrap();
        let check = CheckCommand {
            command: "true".into(),
            dir: "".into(),
            limit: Duration::from_secs(60),
            network: false,
            gates: CheckGates::Every,
        };
        client
            .change_setting(project, SettingChange::Check(Some(check)))
            .await
            .unwrap();
        client
            .send_chat(project, "Go ahead", vec![], Some(question))
            .await
            .unwrap();
        let task = client
            .wait_for(WAIT * 4, |s| {
                let p = s.projects.get(&project)?;
                let task = p
                    .tasks()
                    .find(|t| t.task.title == "Ship the Fernleaf site")?
                    .task
                    .id;
                p.held_actions()
                    .any(|a| a.action.request == Request::Merge { task })
                    .then_some(task)
            })
            .await
            .expect("the merge into main waits for review");
        (project, task)
    });
    run.settle(&client, project);
    (run, client, project, task)
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// The review of `task`, opened in place of the Tasks tab, with its diff read.
fn review(
    window: WindowHandle<Shell>,
    vcx: &mut VisualTestContext,
    project: ProjectId,
    task: TaskId,
) -> Entity<ReviewView> {
    pump_until(vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Tasks").is_some()
    });
    click(vcx, "tab-Tasks");
    let main: Entity<MainPanel> = vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .project(project)
            .unwrap()
            .main
            .clone()
    });
    let tasks: Entity<TasksView> = vcx
        .read(|cx| main.read(cx).tab_view::<TasksView>(Tab::Tasks))
        .expect("the tab's view");
    vcx.update(|_, cx| tasks.update(cx, |t, cx| t.open_review(task, cx)));
    let view = vcx.read(|cx| tasks.read(cx).review().cloned().expect("the review"));
    pump_until(vcx, "the diff is read and laid out", |vcx| {
        vcx.read(|cx| matches!(view.read(cx).diff(), Some(Ok(_))))
            && bounds(vcx, "review-line-site.html-10-row-0").is_some()
    });
    view
}

/// The text of line `n` of `path` in the page's rows.
fn line(view: &Entity<ReviewView>, vcx: &VisualTestContext, path: &str, n: u32) -> String {
    vcx.read(|cx| {
        view.read(cx)
            .rows()
            .iter()
            .find_map(|r| match r {
                Row::Line {
                    path: p, new, text, ..
                } if p == path && *new == Some(n) => Some(text.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no line {n} of {path}"))
    })
}

/// Turns the diff's pane under the pointer, as the wheel would, until `selector`'s centre is in
/// the window.
fn into_view(vcx: &mut VisualTestContext, selector: &'static str) {
    for _ in 0..40 {
        let pane = bounds(vcx, "review-diff-pane").expect("the diff's pane");
        let y = bounds(vcx, selector).map(|b| b.center().y);
        let by = match y {
            Some(y) if y < pane.top() => 200.,
            Some(y) if y <= pane.bottom() => return,
            _ => -200.,
        };
        vcx.simulate_event(gpui::ScrollEvent {
            position: pane.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(by))),
            ..Default::default()
        });
        pump(vcx);
    }
    panic!("{selector} never came into view");
}

#[test]
fn a_long_line_wraps_inside_the_pane_and_a_line_of_thousands_shows_all_on_request() {
    let (mut run, client, project, task) = held();
    let (window, mut vcx) = run.open(client.clone());
    let view = review(window, &mut vcx, project, task);
    let pane = bounds(&mut vcx, "review-diff-pane").expect("the diff's pane");

    // Line 10 of the page is longer than the pane: it is drawn whole, on rows inside the pane.
    let text = line(&view, &vcx, "site.html", 10);
    assert!(text.ends_with("by the river.</p>"), "{text}");
    let key = ("site.html".to_owned(), 10, false);
    let (rows, hidden) = vcx.read(|cx| view.read(cx).drawn(&text, &key));
    assert!(rows.len() > 1, "{rows:?}");
    assert_eq!((rows.concat(), hidden), (text.clone(), 0));
    for k in 0..rows.len() {
        let row = bounds(&mut vcx, leak(format!("review-line-site.html-10-row-{k}")))
            .unwrap_or_else(|| panic!("row {k} of line 10 is drawn"));
        assert!(row.right() <= pane.right(), "row {k} {row:?} in {pane:?}");
    }
    // A click on its last row comments on line 10.
    let last = leak(format!("review-line-site.html-10-row-{}", rows.len() - 1));
    click(&mut vcx, last);
    assert_eq!(vcx.read(|cx| view.read(cx).picked().cloned()), Some(key));

    // vendor.js is one line of 3,500 characters with no space: twelve rows, and the rest on
    // request.
    let bundle = line(&view, &vcx, "vendor.js", 1);
    assert!(bundle.len() > 3_000 && bundle.ends_with("899,900];"));
    let key = ("vendor.js".to_owned(), 1, false);
    let (rows, hidden) = vcx.read(|cx| view.read(cx).drawn(&bundle, &key));
    assert_eq!(rows.len(), LINE_ROWS);
    assert_eq!(rows.concat().len() + hidden, bundle.len());
    into_view(&mut vcx, "review-show-all-vendor.js-1");
    assert!(
        bounds(
            &mut vcx,
            leak(format!("review-line-vendor.js-1-row-{LINE_ROWS}"))
        )
        .is_none()
    );
    click(&mut vcx, "review-show-all-vendor.js-1");
    let (rows, hidden) = vcx.read(|cx| view.read(cx).drawn(&bundle, &key));
    assert_eq!((rows.concat(), hidden), (bundle.clone(), 0));
    let end = leak(format!("review-line-vendor.js-1-row-{}", rows.len() - 1));
    into_view(&mut vcx, end);
    assert!(bounds(&mut vcx, "review-show-all-vendor.js-1").is_none());
    let row = bounds(&mut vcx, end).expect("the line's last row is drawn");
    assert!(row.right() <= pane.right(), "{row:?} in {pane:?}");
}

/// Under each check that kept the whole of its output, the review names the file it is in.
#[test]
fn each_check_names_the_file_with_the_whole_of_its_output() {
    let (mut run, client, project, task) = held();
    let (window, mut vcx) = run.open(client.clone());
    let view = review(window, &mut vcx, project, task);
    let p = client.project(project).expect("the project");
    let kept: Vec<Option<String>> = p
        .task(task)
        .expect("the task")
        .thread
        .iter()
        .filter_map(|e| match &e.said {
            Said::Check(r) => Some(r.log.and_then(|id| Some(p.file(id)?.file.name.clone()))),
            _ => None,
        })
        .collect();
    assert!(
        kept.iter().flatten().any(|name| name.starts_with("check-")),
        "{kept:?}"
    );
    let shown = vcx.read(|cx| view.read(cx).shown().expect("the review").checks.clone());
    assert_eq!(
        shown
            .iter()
            .map(|c| c.log.clone().map(|l| l.1))
            .collect::<Vec<_>>(),
        kept
    );
    for (i, name) in kept.iter().enumerate() {
        let line = bounds(&mut vcx, leak(format!("review-check-log-{i}")));
        assert_eq!(line.is_some(), name.is_some(), "check {i}: {name:?}");
    }
}

/// The sidebar row of a project with a merge waiting for review counts what waits in it, the same
/// items the shared waiting list holds, and a click on the row opens the project on that review.
#[test]
fn a_merge_waiting_for_review_counts_on_its_project_row_and_a_click_opens_its_review() {
    let (mut run, client, project, task) = held();
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Tasks").is_some()
    });
    let shared = client.with_state(|s| {
        x100_client::waiting::Across::default()
            .update(&s.projects, &s.daemon)
            .into_iter()
            .filter(|i| i.project == Some(project))
            .count()
    });
    assert!(shared >= 1, "the merge waits");
    let line = vcx.read(|cx| {
        let sidebar = window.read(cx).unwrap().sidebar().clone();
        let lines = sidebar.read(cx).lines(cx);
        lines
            .into_iter()
            .find(|l| l.id == project)
            .expect("its row")
    });
    assert_eq!(
        line.waiting, shared,
        "the row counts the shared list's items"
    );
    let mark = bounds(&mut vcx, leak(format!("waiting-{}", line.name)));
    assert!(mark.is_some(), "the row shows its count");
    assert!(bounds(&mut vcx, "needs-you").is_none(), "no Needs you row");

    // On the Team tab, nothing of the review shows; a click on the row opens it.
    click(&mut vcx, "tab-Team");
    pump(&mut vcx);
    click(&mut vcx, leak(format!("project-{}", line.name)));
    let main: Entity<MainPanel> = vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .project(project)
            .unwrap()
            .main
            .clone()
    });
    pump_until(&mut vcx, "the review of the merge opens", |vcx| {
        vcx.read(|cx| {
            main.read(cx).open_tab() == Tab::Tasks
                && main
                    .read(cx)
                    .tab_view::<TasksView>(Tab::Tasks)
                    .and_then(|t| t.read(cx).review().map(|r| r.read(cx).task()))
                    == Some(task)
        })
    });
}
