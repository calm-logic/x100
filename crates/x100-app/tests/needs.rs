//! What needs the builder, in the window, against a real daemon on the fake clock: the sidebar's
//! row counts every project's items and marks the new ones, the list shows them with what can be
//! done, a button there handles one, and the desktop is notified once for each item added while
//! the window is open, never for what waited when it opened, and not with notifications off.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use x100_core::fold::{Key, WaitingKind};
use x100_core::id::ProjectId;
use x100_core::settings::DaemonSetting;
use x100_proto::{CreateProject, PauseProject, ResumeProject, SetDaemonSetting};

fn project(run: &Run, client: &x100_client::Client) -> ProjectId {
    let project = run
        .rt
        .block_on(client.request(CreateProject {
            dir: None,
            settings: None,
        }))
        .expect("a project")
        .project;
    run.rt
        .block_on(client.wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ())))
        .unwrap();
    project
}

fn pause(run: &Run, client: &x100_client::Client, project: ProjectId) {
    run.rt
        .block_on(client.request(PauseProject { project }))
        .expect("paused");
}

#[test]
fn the_list_spans_projects_and_the_desktop_hears_of_each_new_item_once() {
    let mut run = Run::start();
    let client = run.client();
    let first = project(&run, &client);
    let second = project(&run, &client);
    let third = project(&run, &client);
    // Waiting before the window opens: listed, never notified.
    pause(&run, &client, first);

    let sent: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let noted = Arc::clone(&sent);
    let (window, mut vcx) = run.open_noting(
        client.clone(),
        Arc::new(move |t, b| noted.lock().unwrap().push((t, b))),
    );
    pump_until(&mut vcx, "the first project's pause is listed", |vcx| {
        vcx.read(|cx| window.read(cx).unwrap().session().read(cx).needs().len()) == 1
    });
    assert!(
        sent.lock().unwrap().is_empty(),
        "nothing waiting at the start is notified"
    );

    // The window shows the first project, as the builder chose it. The window opens on the
    // lowest project id, and ids made in the same millisecond come in no set order, so the test
    // chooses rather than relies on it.
    let session = vcx.read(|cx| window.read(cx).unwrap().session().clone());
    session.update(&mut vcx, |s, cx| s.select(first, cx));
    pump(&mut vcx);

    // The second is paused elsewhere.
    pause(&run, &client, second);
    pump_until(&mut vcx, "the second project's pause is listed", |vcx| {
        vcx.read(|cx| window.read(cx).unwrap().session().read(cx).needs().len()) == 2
    });
    {
        let sent = sent.lock().unwrap();
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert!(sent[0].0.contains("Paused"), "{sent:?}");
    }
    let unseen = vcx.read(|cx| window.read(cx).unwrap().session().read(cx).unseen());
    assert_eq!(unseen, 1, "the sidebar marks the new item");
    assert!(bounds(&mut vcx, "needs-you").is_some());

    // A new item in the project in front, in a window with the focus, is not notified: the
    // builder is looking at it. Out of focus, it is.
    let front = vcx
        .read(|cx| window.read(cx).unwrap().session().read(cx).selected())
        .expect("a project is in front");
    assert_eq!(front, first, "the project the builder chose is in front");
    let listed = |vcx: &mut gpui::VisualTestContext| {
        vcx.read(|cx| window.read(cx).unwrap().session().read(cx).needs().len())
    };
    let readd = |vcx: &mut gpui::VisualTestContext, what: &'static str| {
        if client.project(front).is_some_and(|p| p.is_paused()) {
            let before = listed(vcx);
            run.rt
                .block_on(client.request(ResumeProject { project: front }))
                .expect("resumed");
            pump_until(vcx, "the front project's pause leaves", |vcx| {
                listed(vcx) == before - 1
            });
        }
        let before = listed(vcx);
        pause(&run, &client, front);
        pump_until(vcx, what, |vcx| listed(vcx) == before + 1);
    };
    vcx.update(|window, _| window.activate_window());
    pump(&mut vcx);
    readd(&mut vcx, "the front project is paused again");
    assert_eq!(
        sent.lock().unwrap().len(),
        1,
        "the project in front is not notified"
    );
    vcx.deactivate_window();
    pump(&mut vcx);
    readd(&mut vcx, "the front project is paused once more");
    assert_eq!(
        sent.lock().unwrap().len(),
        2,
        "out of focus, it is notified"
    );
    vcx.update(|window, _| window.activate_window());
    pump(&mut vcx);

    // With notifications off, a new item is listed and nothing is sent.
    run.rt
        .block_on(client.request(SetDaemonSetting {
            setting: DaemonSetting::DesktopNotifications(false),
        }))
        .unwrap();
    run.rt
        .block_on(client.wait_for(WAIT, |s| {
            (!s.daemon.settings().desktop_notifications).then_some(())
        }))
        .unwrap();
    pause(&run, &client, third);
    pump_until(&mut vcx, "the third project's pause is listed", |vcx| {
        vcx.read(|cx| window.read(cx).unwrap().session().read(cx).needs().len()) == 3
    });
    assert_eq!(sent.lock().unwrap().len(), 2, "notifications are off");

    // The list, opened from the sidebar, shows all three and clears the mark.
    click(&mut vcx, "needs-you");
    pump(&mut vcx);
    let unseen = vcx.read(|cx| window.read(cx).unwrap().session().read(cx).unseen());
    assert_eq!(unseen, 0);
    let rows = vcx.read(|cx| {
        let shell = window.read(cx).unwrap();
        shell.needs().expect("the list is open").read(cx).rows(cx)
    });
    let projects: Vec<ProjectId> = rows.iter().filter_map(|r| r.item.project).collect();
    assert_eq!(projects.len(), 3);
    for p in [first, second, third] {
        assert!(projects.contains(&p));
    }
    assert!(
        rows.iter()
            .all(|r| r.item.waiting.kind == WaitingKind::Paused)
    );

    // Resume, from the list, takes the second project's item off.
    let at = rows
        .iter()
        .position(|r| r.item.project == Some(second))
        .unwrap();
    let selector: &'static str = Box::leak(format!("need-{at}-resume").into_boxed_str());
    click(&mut vcx, selector);
    pump_for(
        &mut vcx,
        &client,
        ("the second project resumes", WAIT),
        |s| (!s.projects.get(&second)?.is_paused()).then_some(()),
    );
    pump_until(&mut vcx, "the item leaves the list", |vcx| {
        vcx.read(|cx| {
            window
                .read(cx)
                .unwrap()
                .session()
                .read(cx)
                .needs()
                .iter()
                .all(|i| !(i.project == Some(second) && i.waiting.key() == Key::Paused))
        })
    });
}
