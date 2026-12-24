mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use x100_client::{Client, ClientError, Options};
use x100_core::settings::DaemonSetting;
use x100_proto::{CreateProject, ErrorCode, ProjectSource, RescanHarnesses, SetDaemonSetting};

const NEVER: Duration = Duration::from_secs(60 * 60);

struct Opened {
    env: Env,
    helper: PathBuf,
    stop: x100d::Stop,
    task: tokio::task::JoinHandle<x100d::Ended>,
    client: Client,
}

async fn started_without_a_sandbox(recheck: Duration) -> Opened {
    let env = Env::new();
    let helper = env.dir.path().join("helper");
    program::write_program(&helper, "#!/bin/sh\nexit 1\n");
    let mut config = env.config();
    config.sandbox_helper = Some(helper.clone());
    config.sandbox_recheck = recheck;
    let daemon = x100d::Daemon::start(config)
        .await
        .expect("the daemon starts");
    let stop = daemon.stop_handle();
    let task = tokio::spawn(daemon.run());
    let mut options = Options::new(env.socket(), "test");
    options.startup_timeout = HUNG;
    let client = Client::connect(options).await.unwrap();
    on_any_host(&client).await;
    client
        .request(SetDaemonSetting {
            setting: DaemonSetting::RunWithoutSandbox(false),
        })
        .await
        .unwrap();
    Opened {
        env,
        helper,
        stop,
        task,
        client,
    }
}

impl Opened {
    async fn is_refused_a_project(&self) {
        let refused = self
            .client
            .request(CreateProject {
                source: ProjectSource::New {
                    name: "early".into(),
                },
                settings: None,
            })
            .await
            .unwrap_err();
        assert!(
            matches!(&refused, ClientError::Rpc(e) if e.code == ErrorCode::Unavailable),
            "{refused:?}"
        );
    }

    fn mend_the_sandbox(&self) {
        let mended = self.helper.with_extension("new");
        std::fs::copy(Path::new(env!("CARGO_BIN_EXE_x100d-sandbox")), &mended).unwrap();
        std::fs::rename(mended, &self.helper).unwrap();
    }

    async fn an_agent_answers_from_a_sandbox(&self) {
        let project = create_project(&self.client, &self.env, "site").await;
        self.client
            .send_chat(project, "Hello.", vec![], None)
            .await
            .unwrap();
        until(&self.client, project, "the lead's turn ends", |p| {
            p.leases()
                .any(|l| l.state == x100_core::run::LeaseState::Warm)
                .then_some(())
        })
        .await;
        assert!(!self.env.recorded_sandboxes().is_empty());
    }

    async fn stop(self) {
        self.stop.now();
        self.task.await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rescan_checks_the_sandbox_again() {
    if available::skip_without_sandbox() {
        return;
    }
    let opened = started_without_a_sandbox(NEVER).await;
    opened.is_refused_a_project().await;
    let still = opened.client.request(RescanHarnesses {}).await.unwrap_err();
    assert!(
        still.to_string().contains("no sandbox can be made"),
        "{still}"
    );
    opened.is_refused_a_project().await;

    opened.mend_the_sandbox();
    let found = opened.client.request(RescanHarnesses {}).await.unwrap();
    assert!(!found.harnesses.is_empty());
    opened.an_agent_answers_from_a_sandbox().await;
    opened.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_daemon_that_could_make_no_sandbox_tries_again_by_itself() {
    if available::skip_without_sandbox() {
        return;
    }
    let opened = started_without_a_sandbox(Duration::from_millis(100)).await;
    opened.is_refused_a_project().await;
    opened.mend_the_sandbox();
    opened
        .client
        .wait_for(HUNG, |s| {
            s.daemon
                .machines()
                .any(|m| !m.harnesses.is_empty())
                .then_some(())
        })
        .await
        .expect("the daemon finds its agent program");
    opened.an_agent_answers_from_a_sandbox().await;
    opened.stop().await;
}
