//! A harness's program run as a driver of it would be, but for no project, in a throwaway
//! sandbox: here, to ask it for its models (PRD-87). Discovery never runs a program on the host;
//! the daemon asks through [`Orchestrator::probe_models`] once the orchestrator is up.

use std::time::Duration;

use x100_core::driver::Purpose;
use x100_core::id::{AgentId, DriverId, HarnessId, ProjectId};
use x100_drivers::catalog::{self, DiscoveredModel, ProbeFailure};
use x100_vault::Requester;

use crate::{Orchestrator, new_id, spec};

/// Past [`catalog::PROBE_TIMEOUT`], in which the probe ends the process it started: the
/// sandbox, with anything left in it, is destroyed then whatever the probe's thread is doing.
const BACKSTOP: Duration = Duration::from_secs(4);

impl Orchestrator {
    /// Asks the program of `harness` for its models, in a sandbox of its own made for this and
    /// destroyed after, on failure too. It sees the login its drivers run on, laid out as theirs
    /// is, and nothing else of the builder's; its route is theirs, with no key. Where no sandbox
    /// can be made it is not asked at all, `run_without_sandbox` or not.
    pub async fn probe_models(
        &self,
        harness: HarnessId,
    ) -> Result<Vec<DiscoveredModel>, ProbeFailure> {
        let failed = |why: String| ProbeFailure::Failed(why);
        let program = self
            .shared
            .harness(harness)
            .ok_or_else(|| failed(format!("harness {harness} is not registered")))?;
        let login = spec::login(&self.shared, harness, &*program);
        if !program.login_files().is_empty() && login.is_none() {
            return Err(failed("it runs on a login, and none is known".into()));
        }
        let clock = &*self.shared.clock;
        // A project that is none of the daemon's: the gate refuses whatever it is asked of it,
        // and no egress of it is recorded in any project's log.
        let requester = Requester {
            project: new_id(clock, ProjectId::new),
            agent: new_id(clock, AgentId::new),
            driver: new_id(clock, DriverId::new),
            purpose: Purpose::Work,
        };
        let settings = (self.shared.settings)();
        let probe = self
            .shared
            .sandboxes
            .place_probe(
                &settings,
                requester,
                login,
                &program.login_hosts(),
                &spec::provider_hosts(&*program),
            )
            .await
            .map_err(failed)?;
        let asked = match program.probe_command(&probe.state, probe.login.as_ref()) {
            Err(e) => Err(failed(format!("its home could not be laid out: {e}"))),
            Ok(None) => Err(failed("its program is not asked for models".into())),
            Ok(Some(mut command)) => {
                command.env.extend(probe.env.iter().cloned());
                let wrap = probe.wrap.clone();
                let run = tokio::task::spawn_blocking(move || catalog::ask(&command, &wrap));
                match tokio::time::timeout(catalog::PROBE_TIMEOUT + BACKSTOP, run).await {
                    Ok(Ok(asked)) => asked,
                    Ok(Err(e)) => Err(failed(format!("the probe stopped: {e}"))),
                    Err(_) => Err(ProbeFailure::TimedOut),
                }
            }
        };
        self.shared.sandboxes.end_probe(probe).await;
        asked
    }
}
