//! The team benchmark runner and its independent scoring helpers.
//!
//! Team scoring is intentionally owned by the benchmark. The daemon only runs ordinary work,
//! and this module observes the resulting project and scores a clean checkout with `x100-bench
//! score` when a run is complete.

use std::path::Path;
use std::time::Duration;

use x100_client::Client;
use x100_core::id::ProjectId;
use x100_proto::CreateProject;

use crate::arm::Given;
use crate::curve;
use crate::record::{Ending, OperatorAct, RoundRow, RunResult};
use crate::run::Ctx;

pub struct Ran {
    pub ending: Ending,
    pub project: ProjectId,
    pub given: Given,
    pub operator: Vec<OperatorAct>,
}

/// Runs an ordinary x100 team. The daemon no longer owns rounds or an eval command; completion
/// and scoring are observed by the benchmark after the team has finished its work.
pub async fn run(ctx: &Ctx<'_>, client: &Client) -> Result<Ran, String> {
    let harness = client
        .with_state(|s| {
            s.daemon
                .harnesses()
                .find(|h| h.kind.name() == ctx.setup.harness)
                .map(|h| h.id)
        })
        .ok_or_else(|| format!("the daemon has no harness {:?}", ctx.setup.harness))?;
    copy_dir(&ctx.task.start, &ctx.code)?;
    let project = client
        .request(CreateProject {
            dir: Some(ctx.code.display().to_string()),
            settings: Some(
                ctx.arm
                    .project_settings(ctx.setup, &ctx.task.operator, harness)
                    .ok_or("the team arm has no project settings")?,
            ),
        })
        .await
        .map_err(|e| format!("the project could not be created: {e}"))?
        .project;
    client
        .wait_for(Duration::from_secs(30), |s| {
            s.projects.get(&project)?.project().map(drop)
        })
        .await
        .map_err(|_| "the client never saw the project".to_owned())?;
    let given = Given {
        budget: ctx.setup.budget,
        round_budget: ctx.setup.round_budget,
        harness: ctx.setup.harness.clone(),
        model: ctx.setup.model.clone(),
        project: client
            .project(project)
            .and_then(|p| p.project().map(|p| p.settings.clone())),
    };
    client
        .send_chat(project, ctx.task.brief.clone(), vec![], None)
        .await
        .map_err(|e| format!("the brief could not be sent: {e}"))?;
    let ended = client
        .wait_for(ctx.wall_limit, |s| {
            s.projects.get(&project).filter(|p| !p.is_live()).map(drop)
        })
        .await
        .is_ok();
    Ok(Ran {
        ending: if ended {
            Ending::Idle
        } else {
            Ending::WallClock
        },
        project,
        given,
        operator: vec![OperatorAct {
            round: None,
            waits: None,
            what: ctx.task.brief.lines().next().unwrap_or_default().to_owned(),
            did: "sent the brief".into(),
            waited_ms: 0,
        }],
    })
}

pub async fn result(
    ctx: &Ctx<'_>,
    client: &Client,
    ran: Ran,
    seconds: f64,
) -> Result<RunResult, String> {
    let spent = client
        .project(ran.project)
        .and_then(|p| p.budget().map(|b| b.project.spent))
        .unwrap_or_default();
    let rounds: Vec<RoundRow> = Vec::new();
    Ok(RunResult {
        task: ctx.task.name.clone(),
        arm: ctx.arm,
        run: ctx.run,
        on: ctx.on.clone(),
        fake: ctx.fake,
        given: ran.given,
        max_score: ctx.task.max_score,
        ending: ran.ending,
        spent,
        figures: curve::figures(&[], ctx.setup.budget, ctx.task.max_score),
        rounds,
        team_changes: Vec::new(),
        reflections: Vec::new(),
        operator: ran.operator,
        waiting_at_end: Vec::new(),
        chief: None,
        windows: Vec::new(),
        cache: None,
        seconds,
    })
}

pub fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let entry = entry.map_err(|e| format!("{}: {e}", from.display()))?;
        let (src, dst) = (entry.path(), to.join(entry.file_name()));
        if src.is_dir() {
            copy_dir(&src, &dst)?;
        } else {
            std::fs::copy(&src, &dst).map_err(|e| format!("{}: {e}", src.display()))?;
        }
    }
    Ok(())
}

pub(crate) fn objective_command(scorer: &Path, browser: &Path) -> String {
    format!(
        "{} score --suite \"$X100_HIDDEN\" --app \"$X100_CHECKOUT\" --browser {}",
        quote(scorer),
        quote(browser)
    )
}

fn quote(p: &Path) -> String {
    format!("'{}'", p.display().to_string().replace('\'', "'\\''"))
}
