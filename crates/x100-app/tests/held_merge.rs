mod common;

use std::time::Duration;

use common::*;
use gpui::{Entity, VisualTestContext, WindowHandle};
use x100_app::shell::Shell;
use x100_app::tabs::{MainPanel, Tab};
use x100_app::tasks::TasksView;
use x100_core::action::ActionState;
use x100_core::id::{ActionId, ProjectId};

const SECOND: Duration = Duration::from_secs(1);

struct Merge {
    run: Run,
    client: x100_client::Client,
    window: WindowHandle<Shell>,
    vcx: VisualTestContext,
    project: ProjectId,
    action: ActionId,
}

fn open_merge() -> Merge {
    let (mut run, client, project, task) = held_merge();
    let action = client
        .project(project)
        .unwrap()
        .held_actions()
        .find(|a| matches!(a.action.request, x100_core::action::Request::Merge { task: t, .. } if t == Some(task)))
        .map(|a| a.action.id)
        .expect("the merge is held");
    let (window, mut vcx) = run.open(client.clone());
    pump_until(&mut vcx, "the dock holds the merge", |vcx| {
        bounds(vcx, "dock-kind-merge").is_some()
    });
    Merge {
        run,
        client,
        window,
        vcx,
        project,
        action,
    }
}

impl Merge {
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

    fn state_is(&self, to: ActionState) {
        let (client, project, action) = (self.client.clone(), self.project, self.action);
        self.run
            .rt
            .block_on(client.wait_for(WAIT, move |s| {
                (s.projects.get(&project)?.action(action)?.state == to).then_some(())
            }))
            .unwrap_or_else(|_| panic!("{action} did not become {to:?}"));
    }
}

#[test]
fn a_held_merge_offers_review_approve_and_send_back_and_names_its_task() {
    let mut m = open_merge();
    for selector in [
        "dock-review",
        "dock-approve",
        "dock-deny",
        "dock-task",
        "dock-time",
    ] {
        assert!(bounds(&mut m.vcx, selector).is_some(), "{selector}");
    }
    assert!(
        bounds(&mut m.vcx, "dock-thread").is_none(),
        "a merge has no run"
    );
}

#[test]
fn review_opens_the_merges_diff_in_the_tasks_tab() {
    let mut m = open_merge();
    click(&mut m.vcx, "dock-review");
    let main = m.main();
    pump_until(&mut m.vcx, "the review opens", |vcx| {
        vcx.read(|cx| {
            main.read(cx).open_tab() == Tab::Tasks
                && main
                    .read(cx)
                    .tab_view::<TasksView>(Tab::Tasks)
                    .is_some_and(|t| t.read(cx).review().is_some())
        })
    });
    pump_until(&mut m.vcx, "the diff is drawn", |vcx| {
        bounds(vcx, "review-diff-pane").is_some()
    });
    assert!(
        bounds(&mut m.vcx, "dock-approve").is_some(),
        "the dock stays"
    );
    assert_eq!(
        m.client
            .project(m.project)
            .unwrap()
            .action(m.action)
            .unwrap()
            .state,
        ActionState::Held
    );
}

#[test]
fn the_task_link_opens_the_task_in_the_tasks_tab() {
    let mut m = open_merge();
    click(&mut m.vcx, "dock-task");
    let main = m.main();
    pump_until(&mut m.vcx, "the Tasks tab opens", |vcx| {
        vcx.read(|cx| main.read(cx).open_tab() == Tab::Tasks)
    });
}

#[test]
fn approve_lands_the_merge() {
    let mut m = open_merge();
    click(&mut m.vcx, "dock-approve");
    m.state_is(ActionState::CarriedOut);
}

#[test]
fn alt_n_sends_the_merge_back_after_a_second_on_screen() {
    let mut m = open_merge();
    click(&mut m.vcx, "composer-input");
    m.vcx.simulate_keystrokes("alt-n");
    pump(&mut m.vcx);
    std::thread::sleep(Duration::from_millis(200));
    pump(&mut m.vcx);
    assert_eq!(
        m.client
            .project(m.project)
            .unwrap()
            .action(m.action)
            .unwrap()
            .state,
        ActionState::Held,
        "the first second is not enough"
    );
    m.vcx.executor().advance_clock(SECOND);
    m.vcx.simulate_keystrokes("alt-n");
    m.state_is(ActionState::Denied);
}
