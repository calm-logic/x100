//! Priority survives the daemon restart with its author, history and assignee acknowledgment.

mod common;
#[path = "handoff/rig.rs"]
mod rig;

use x100_core::capacity::Priority;
use x100_core::comment::Target;
use x100_core::task::TaskState;

const TURNS: &str = r#"
[[turn]]
when = { input_contains = "\nSCENARIO PRIORITY" }
steps = [
  { call = { set_up_project = { name = "Priority", intent = "Ordered work.", brief = "Priority work.", priority = "urgent" } } },
]
[[turn]]
when = { input_contains = "A task for you: SCENARIO PRIORITY" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Plans.", effort = { min = "low", max = "high" }, budget = 1000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Plan", ask = "Make the plan.", attachments = [] } }, effort = "low" } }, save = "plan" },
  { call = { prioritize = { task = "{{plan.task}}", priority = "later" } } },
  { call = { wait = { on = { report = "{{plan.task}}" }, task = "{{input:Current task}}", progress = { note = "With Tech." } } } },
]
[[turn]]
when = { input_contains = "Make the plan urgent" }
steps = [
  { call = { prioritize = { task = "{{plan.task}}", priority = "urgent" } } },
  { call = { wait = { on = { report = "{{plan.task}}" }, task = "{{input:Current task}}", progress = { note = "Plan is urgent now." } } } },
]
[[turn]]
when = { input_contains = "A task for you: Plan" }
steps = [
  { call = { schedule = { when = { once = { at = 1795000000000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Review plan." } } } }, save = "job" },
  { call = { wait = { on = { job = "{{job.job}}" }, task = "{{input:Current task}}", progress = { note = "Plan waits for review." } } } },
]
[[turn]]
when = { input_contains = "priority from later to urgent" }
steps = [
  { call = { wait = { on = { job = "{{job.job}}" }, task = "{{input:Current task}}", progress = { note = "Priority change seen." } } } },
]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn priority_changes_and_their_history_survive_a_daemon_restart() {
    let mut rig = rig::Rig::start("priority", TURNS).await;
    rig.client
        .send_chat(rig.project, "SCENARIO PRIORITY", vec![], None)
        .await
        .unwrap();
    let task = common::until(&rig.client, rig.project, "the plan waits for review", |p| {
        if let Some(failed) = p.tasks().find(|t| {
            matches!(&t.state,
            TaskState::InReview(_, r) | TaskState::Done(_, r)
            if matches!(&r.outcome, x100_core::task::Outcome::Failed(_)))
        }) {
            panic!(
                "priority work failed before the plan was ready: {:?}",
                failed.state
            );
        }
        let t = p.tasks().find(|t| t.task.title == "Plan")?;
        (t.priority == Priority::Later
            && t.progress.as_ref()?.note == "Plan waits for review."
            && !common::working(p))
        .then_some(t.task.id)
    })
    .await;
    let builder_task = rig
        .state()
        .tasks()
        .find(|t| t.task.title == "SCENARIO PRIORITY")
        .unwrap()
        .task
        .id;
    rig.client
        .comment(
            rig.project,
            Target::Task(builder_task),
            "Make the plan urgent",
            None,
        )
        .await
        .unwrap();
    common::until(
        &rig.client,
        rig.project,
        "the assignee acknowledges the priority change",
        |p| {
            let t = p.task(task)?;
            (t.priority == Priority::Urgent
                && t.progress.as_ref()?.note == "Priority change seen."
                && !common::working(p))
            .then_some(())
        },
    )
    .await;
    let before = rig.state().task(task).unwrap().clone();
    assert!(matches!(before.state, TaskState::InProgress(_)));
    assert_eq!(
        before
            .thread
            .iter()
            .filter(|e| serde_json::to_value(&e.said)
                .unwrap()
                .get("priority_changed")
                .is_some())
            .count(),
        2
    );
    rig.kill_and_restart_daemon().await;
    common::until(
        &rig.client,
        rig.project,
        "the priority and history are replayed",
        |p| {
            let t = p.task(task)?;
            (t.priority == Priority::Urgent && t.thread == before.thread).then_some(())
        },
    )
    .await;
    let after = rig.state();
    assert_eq!(after.task(task).unwrap().state, before.state);
    assert_eq!(after.task(task).unwrap().progress, before.progress);
    let builder_task = after
        .tasks()
        .find(|t| t.task.title == "SCENARIO PRIORITY")
        .unwrap();
    assert_eq!(builder_task.priority, Priority::Urgent);
    rig.finish().await;
}
