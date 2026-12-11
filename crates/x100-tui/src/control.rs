use x100_core::control::StopTarget;
use x100_core::id::ProjectId;
use x100_proto::{PauseProject, ResumeProject, StartWorkAgain, StopEverything, StopWork};

use crate::app::App;

impl App {
    pub(crate) fn pause(&mut self, project: ProjectId, pause: bool) {
        let client = self.client.clone();
        self.spawn(async move {
            if pause {
                client.request(PauseProject { project }).await?;
                Ok("Paused: no turn starts until you resume (P)".into())
            } else {
                client.request(ResumeProject { project }).await?;
                Ok("Resumed".into())
            }
        });
    }

    pub(crate) fn stop(&mut self, project: ProjectId, target: StopTarget) {
        let client = self.client.clone();
        self.info("Stopping…");
        self.spawn(async move {
            client.request(StopWork { project, target }).await?;
            Ok(
                "Stopped: its connections have ended and its work is kept. S starts it again"
                    .into(),
            )
        });
    }

    pub(crate) fn start_again(&mut self, project: ProjectId, target: StopTarget) {
        let client = self.client.clone();
        self.spawn(async move {
            client.request(StartWorkAgain { project, target }).await?;
            Ok("Started again".into())
        });
    }

    pub(crate) fn stop_or_start(&mut self, project: ProjectId, target: StopTarget) {
        let stopped = self
            .client
            .project(project)
            .is_some_and(|p| p.stops().contains_key(&target));
        if stopped {
            self.start_again(project, target);
        } else {
            self.stop(project, target);
        }
    }

    pub(crate) fn stop_everything(&mut self, confirmed: bool) {
        if !confirmed {
            self.stopping = true;
            return self.info("Press X again to stop every project's work now");
        }
        let client = self.client.clone();
        self.spawn(async move {
            client.request(StopEverything {}).await?;
            Ok("Stopped everything: every project is paused. Resume one to go on".into())
        });
    }
}
