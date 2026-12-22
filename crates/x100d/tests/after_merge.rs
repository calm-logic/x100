mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::*;
use x100_client::Client;
use x100_core::after_merge::{AfterMerge, AfterMergeOutcome};
use x100_core::agent::AgentEvent;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::git::CommitId;
use x100_core::id::{AgentId, ProjectId};
use x100_core::inbox::InboxItem;
use x100_core::project::SettingChange;

fn quoted(path: &Path) -> String {
    format!("'{}'", path.display())
}

fn waiting_command(marks: &Path) -> String {
    let m = |name: &str| quoted(&marks.join(name));
    format!(
        "echo $$ > {pid}\necho \"$X100_DAEMON_PID\" > {daemon}\nwhile [ ! -e {go} ]; do sleep \
         0.05; done\necho \"done for $X100_COMMIT\"\ntouch {done}",
        pid = m("pid"),
        daemon = m("daemon"),
        go = m("go"),
        done = m("done"),
    )
}

async fn file(path: &Path) -> String {
    let until = std::time::Instant::now() + WAIT;
    loop {
        if let Ok(text) = std::fs::read_to_string(path)
            && text.ends_with('\n')
        {
            return text.trim().to_owned();
        }
        assert!(
            std::time::Instant::now() < until,
            "{} was never written",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn set_up(env: &Env, daemon: &mut DaemonProc) -> (Client, ProjectId) {
    let client = daemon.client(env).await;
    let project = create_project(&client, env, "site").await;
    let marks = env.dir.path().join("marks");
    std::fs::create_dir_all(&marks).unwrap();
    let after = AfterMerge {
        on_host: true,
        ..AfterMerge::new(waiting_command(&marks))
    };
    client
        .change_setting(project, SettingChange::AfterMerge(Some(after)))
        .await
        .expect("the builder sets it");
    (client, project)
}

fn running(p: &ProjectState) -> bool {
    p.project().is_some_and(|p| p.after_merge.running.is_some())
}

fn recorded(env: &Env, project: ProjectId) -> (usize, Vec<String>) {
    let clock: Arc<dyn x100_core::time::Clock> = Arc::new(x100_core::time::FakeClock::new(
        x100_core::time::Timestamp::from_millis(1_794_387_600_000),
    ));
    let store = x100_store::ProjectStore::open(&x100_store::project_dir(&env.data, project), clock)
        .expect("the project's store opens");
    let log = store
        .log
        .read_after(None, usize::MAX)
        .expect("the log reads");
    let started = log
        .iter()
        .filter(|e| matches!(e.event, ProjectEvent::AfterMergeStarted(_)))
        .count();
    let ended = log
        .iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::AfterMergeFinished { output, .. } => Some(output.clone()),
            _ => None,
        })
        .collect();
    (started, ended)
}

fn notices(env: &Env, project: ProjectId) -> Vec<(AgentId, CommitId, AfterMergeOutcome, String)> {
    let clock: Arc<dyn x100_core::time::Clock> = Arc::new(x100_core::time::FakeClock::new(
        x100_core::time::Timestamp::from_millis(1_794_387_600_000),
    ));
    let store = x100_store::ProjectStore::open(&x100_store::project_dir(&env.data, project), clock)
        .expect("the project's store opens");
    let log = store
        .log
        .read_after(None, usize::MAX)
        .expect("the log reads");
    log.into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::Agent {
                agent,
                event:
                    AgentEvent::Delivered {
                        what:
                            InboxItem::AfterMergeFailed {
                                commit,
                                outcome,
                                output,
                            },
                        ..
                    },
            } => Some((agent, commit, outcome, output)),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_host_run_goes_on_through_a_restart_and_is_recorded_once_when_it_ends() {
    let env = Env::new();
    let mut daemon = env.spawn();
    let (client, project) = set_up(&env, &mut daemon).await;
    let marks = env.dir.path().join("marks");
    let commit = client
        .request(x100_proto::RunAfterMerge { project })
        .await
        .expect("it runs")
        .commit;
    let pid: u32 = file(&marks.join("pid")).await.parse().unwrap();
    let first = daemon.pid();
    assert_eq!(file(&marks.join("daemon")).await, first.to_string());

    drop(client);
    daemon.terminate();
    assert!(common::running(pid), "the command ended with the daemon");

    let mut daemon = env.spawn();
    let client = daemon.client(&env).await;
    let p = caught_up(&client, project).await;
    assert!(running(&p), "the new daemon has it under way");
    assert!(common::running(pid));
    std::fs::write(marks.join("go"), "").unwrap();
    let last = until_while(&client, project, "the run ends", running, |p| {
        let r = &p.project()?.after_merge;
        r.running.is_none().then(|| r.last.clone())?
    })
    .await;
    assert_eq!(last.commit, commit);
    assert_eq!(last.outcome, AfterMergeOutcome::Passed);
    drop(client);
    daemon.terminate();
    let (started, ended) = recorded(&env, project);
    assert_eq!((started, ended.len()), (1, 1));
    assert!(
        ended[0].contains(&format!("done for {}", commit.0)),
        "{ended:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_host_run_that_ends_while_the_daemon_is_down_is_recorded_once_by_the_next() {
    let env = Env::new();
    let mut daemon = env.spawn();
    let (client, project) = set_up(&env, &mut daemon).await;
    let marks = env.dir.path().join("marks");
    client
        .request(x100_proto::RunAfterMerge { project })
        .await
        .expect("it runs");
    file(&marks.join("pid")).await;

    drop(client);
    daemon.kill9();
    std::fs::write(marks.join("go"), "").unwrap();
    let until = std::time::Instant::now() + WAIT;
    while !marks.join("done").exists() {
        assert!(std::time::Instant::now() < until, "the command never ended");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let mut daemon = env.spawn();
    let client = daemon.client(&env).await;
    let last = until_while(
        &client,
        project,
        "the run is recorded ended",
        running,
        |p| {
            let r = &p.project()?.after_merge;
            r.running.is_none().then(|| r.last.clone())?
        },
    )
    .await;
    assert_eq!(last.outcome, AfterMergeOutcome::Passed);
    std::fs::remove_file(marks.join("done")).unwrap();
    client
        .request(x100_proto::RunAfterMerge { project })
        .await
        .expect("a new run starts");
    until_while(&client, project, "the second run ends", running, |p| {
        let r = &p.project()?.after_merge;
        (r.running.is_none() && marks.join("done").exists()).then_some(())
    })
    .await;
    drop(client);
    daemon.terminate();
    let (started, ended) = recorded(&env, project);
    assert_eq!((started, ended.len()), (2, 2));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_run_is_told_to_the_project_lead_and_stays_told_after_a_restart() {
    let env = Env::new();
    let mut daemon = env.spawn();
    let client = daemon.client(&env).await;
    let project = create_project(&client, &env, "site").await;
    let after = AfterMerge {
        on_host: true,
        ..AfterMerge::new("echo the install broke; exit 3")
    };
    client
        .change_setting(project, SettingChange::AfterMerge(Some(after)))
        .await
        .expect("the builder sets it");
    let ran = client
        .request(x100_proto::RunAfterMerge { project })
        .await
        .expect("it runs")
        .commit;
    let ended = |p: &ProjectState| {
        let r = &p.project()?.after_merge;
        (r.running.is_none()).then(|| r.last.clone())?
    };
    let last = until_while(&client, project, "the run ends", |_| true, ended).await;
    let failed = AfterMergeOutcome::Failed { exit: Some(3) };
    assert_eq!(last.outcome, failed);
    let lead = client
        .request(x100_proto::GetProject { project })
        .await
        .expect("the project")
        .project()
        .expect("it exists")
        .lead;
    drop(client);
    daemon.terminate();
    let expected = vec![(lead, ran, failed, "the install broke".to_owned())];
    assert_eq!(notices(&env, project), expected);

    let mut daemon = env.spawn();
    let client = daemon.client(&env).await;
    caught_up(&client, project).await;
    daemon.terminate();
    assert_eq!(notices(&env, project), expected);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_release_pipeline_is_kept_across_a_restart_with_the_after_merge_command_first() {
    use x100_core::pipeline::{Stage, StageEnvironment};

    let env = Env::new();
    let mut daemon = env.spawn();
    let client = daemon.client(&env).await;
    let project = create_project(&client, &env, "site").await;
    let stage = |name: &str, command: &str, environment, needs_yes| Stage {
        name: name.into(),
        command: command.into(),
        environment,
        needs_yes,
    };
    let after = AfterMerge::new("make install");
    client
        .change_setting(project, SettingChange::AfterMerge(Some(after.clone())))
        .await
        .expect("the builder sets the after-merge command");
    let stages = vec![
        stage("ship", "make ship", StageEnvironment::Staging, true),
        stage(
            "release",
            "make release",
            StageEnvironment::Production,
            true,
        ),
    ];
    client
        .change_setting(project, SettingChange::Pipeline(stages.clone()))
        .await
        .expect("the builder sets the pipeline");
    let empty = stage("ship", "  ", StageEnvironment::Development, false);
    assert!(
        client
            .change_setting(project, SettingChange::Pipeline(vec![empty]))
            .await
            .is_err(),
        "a stage with an empty command is refused"
    );
    drop(client);
    daemon.terminate();

    let mut daemon = env.spawn();
    let client = daemon.client(&env).await;
    let p = caught_up(&client, project).await;
    let settings = &p.project().unwrap().settings;
    assert_eq!(settings.pipeline, stages);
    let names: Vec<_> = settings.stages().into_iter().map(|s| s.name).collect();
    assert_eq!(names, ["after-merge", "ship", "release"]);
    assert_eq!(settings.stages()[0], Stage::after_merge(&after));
    let purposes: Vec<_> = p.environments().map(|e| e.purpose).collect();
    assert!(
        !purposes.contains(&x100_core::environment::EnvironmentPurpose::Production)
            && !purposes.contains(&x100_core::environment::EnvironmentPurpose::Staging),
        "the stages name a purpose with no environment yet, so none is made for it: {purposes:?}"
    );
    drop(client);
    daemon.terminate();
}
