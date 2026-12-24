mod common;

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle};
use x100_app::review::ReviewView;
use x100_app::shell::Shell;
use x100_app::tabs::{MainPanel, Open};
use x100_client::Client;
use x100_client::review::{LINE_ROWS, Row};
use x100_core::comment::Said;
use x100_core::id::{ProjectId, TaskId};
use x100_core::review::AgentsReview;

fn review(
    window: WindowHandle<Shell>,
    vcx: &mut VisualTestContext,
    project: ProjectId,
    task: TaskId,
) -> Entity<ReviewView> {
    pump_until(vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Tasks").is_some()
    });
    let main: Entity<MainPanel> = vcx.read(|cx| {
        window
            .read(cx)
            .unwrap()
            .project(project)
            .unwrap()
            .main
            .clone()
    });
    vcx.update(|_, cx| main.update(cx, |m, cx| m.follow(Open::Review(task), cx)));
    let view: Entity<ReviewView> = vcx
        .read(|cx| main.read(cx).shown_view())
        .expect("the review");
    pump_until(vcx, "the diff is read and laid out", |vcx| {
        vcx.read(|cx| matches!(view.read(cx).diff(), Some(Ok(_))))
            && bounds(vcx, "review-line-site.html-10-row-0").is_some()
    });
    view
}

fn page(view: &Entity<ReviewView>, vcx: &VisualTestContext) -> (usize, usize) {
    vcx.read(|cx| match view.read(cx).diff() {
        Some(Ok(d)) => (d.page, d.pages),
        other => panic!("the diff is not read: {other:?}"),
    })
}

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
    let (mut run, client, project, task) = held_merge();
    let (window, mut vcx) = run.open(client.clone());
    let view = review(window, &mut vcx, project, task);
    let pane = bounds(&mut vcx, "review-diff-pane").expect("the diff's pane");
    assert_eq!(page(&view, &vcx), (0, 1));
    for paging in ["review-prev", "review-next"] {
        assert!(
            bounds(&mut vcx, paging).is_none(),
            "one page offers no {paging}"
        );
    }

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
    let last = leak(format!("review-line-site.html-10-row-{}", rows.len() - 1));
    click(&mut vcx, last);
    assert_eq!(vcx.read(|cx| view.read(cx).picked()), Some(key));
    icon_with_tip(&mut vcx, "review-comment-send", "Comment on this line");
    click(&mut vcx, "review-comment-input");
    vcx.simulate_input("Say which river.");
    click(&mut vcx, "review-comment-send");
    pump_until(&mut vcx, "the comment is on its line", |vcx| {
        bounds(vcx, "review-comment").is_some()
    });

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
    icon_with_tip(
        &mut vcx,
        "review-show-all-vendor.js-1",
        &format!("Show all: {hidden} more characters"),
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

#[test]
fn each_check_names_the_file_with_the_whole_of_its_output() {
    let (mut run, client, project, task) = held_merge();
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

#[test]
fn a_diff_of_two_pages_offers_next_then_previous_as_icons() {
    let (mut run, client, project, task) = held_merge_of_two_pages();
    let (window, mut vcx) = run.open(client.clone());
    let view = review(window, &mut vcx, project, task);
    assert_eq!(page(&view, &vcx), (0, 2));
    assert!(
        bounds(&mut vcx, "review-prev").is_none(),
        "nothing comes before"
    );
    icon_with_tip(&mut vcx, "review-next", "Next page");
    click(&mut vcx, "review-next");
    pump_until(&mut vcx, "the second page is read", |vcx| {
        vcx.read(|cx| matches!(view.read(cx).diff(), Some(Ok(d)) if d.page == 1))
    });
    assert!(
        bounds(&mut vcx, "review-next").is_none(),
        "nothing comes after"
    );
    icon_with_tip(&mut vcx, "review-prev", "Previous page");
    click(&mut vcx, "review-prev");
    pump_until(&mut vcx, "the first page is read again", |vcx| {
        vcx.read(|cx| matches!(view.read(cx).diff(), Some(Ok(d)) if d.page == 0))
    });
    assert!(bounds(&mut vcx, "review-prev").is_none());
}

#[test]
fn what_agents_review_is_chosen_from_a_list_in_settings() {
    let (mut run, client, project) = Run::settings_project();
    let (_window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-Tasks").is_some()
    });
    click(&mut vcx, "tab-Settings");
    let agents = |client: &Client| {
        client.with_state(|s| {
            s.projects[&project]
                .project()
                .unwrap()
                .settings
                .review
                .agents
        })
    };
    assert_eq!(agents(&client), AgentsReview::FinishedWork);
    for (option, chosen) in [
        ("review-agents-every-part", AgentsReview::EveryPart),
        ("review-agents-finished-work", AgentsReview::FinishedWork),
    ] {
        click(&mut vcx, "review-agents-switch");
        click(&mut vcx, option);
        pump_until(&mut vcx, "the choice is saved", |_| {
            agents(&client) == chosen
        });
        assert!(bounds(&mut vcx, option).is_none(), "the list closes");
    }
}
