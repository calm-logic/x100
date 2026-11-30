//! An x100 arm: a project on a daemon, driven by the operator's script, watched until its run
//! ends, and read back into a result.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use x100_client::Client;
use x100_core::action::{ActionKind, Decision};
use x100_core::agent::{AgentState, Position};
use x100_core::capacity::ByteCount;
use x100_core::fold::{ChangedBy, Key, ProjectState, Stuck, Waiting, WaitingKind};
use x100_core::id::ProjectId;
use x100_core::ledger::BudgetReached;
use x100_core::money::Money;
use x100_core::team::TeamStep;
use x100_proto::{CreateProject, PauseProject, ResumeProject, SetDaemonSetting};

use crate::arm::Given;
use crate::record::{
    CacheRow, Ending, OperatorAct, RoundEnding, RoundRow, RunResult, TeamChangeRow,
};
use crate::run::Ctx;
use crate::task::{Rule, Waits};

/// What a run of an x100 arm leaves before it is read into a result.
pub struct Ran {
    pub ending: Ending,
    pub project: ProjectId,
    pub given: Given,
    pub operator: Vec<OperatorAct>,
    /// Scores made by the benchmark runner, one for each exact project-main checkpoint.
    pub rounds: Vec<RoundRow>,
}

/// Runs the arm on the daemon `client` reaches, until it ends.
pub async fn run(ctx: &Ctx<'_>, client: &Client) -> Result<Ran, String> {
    let setup = ctx.setup;
    let harness = client
        .wait_for(Duration::from_secs(60), |s| {
            s.daemon
                .harnesses()
                .find(|h| h.kind.name() == setup.harness)
                .map(|h| h.id)
        })
        .await
        .map_err(|_| {
            format!(
                "the daemon has no harness {:?}: its log, {}, says why",
                setup.harness,
                ctx.dir.join("data/x100d.log").display()
            )
        })?;
    // The fake climb is a deterministic runner test, not a host-capacity test. Keep its isolated
    // daemon below the machine's usual 50 GiB floor so a nearly-full build volume cannot turn the
    // fake harness into a queued-driver test. Real-provider runs retain the daemon's floor.
    if ctx.fake {
        client
            .request(SetDaemonSetting {
                setting: x100_core::settings::DaemonSetting::DiskFloor(ByteCount::gib(1)),
            })
            .await
            .map_err(|e| format!("the fake daemon's disk floor could not be set: {e}"))?;
    }
    // The eval runs this program and the browser; agents see them too, as they see every
    // program the daemon lists, and neither holds anything of the suite.
    client
        .request(SetDaemonSetting {
            setting: x100_core::settings::DaemonSetting::SandboxPrograms(ctx.shown.clone()),
        })
        .await
        .map_err(|e| format!("the daemon took no programs: {e}"))?;
    let settings = ctx
        .arm
        .project_settings(setup, &ctx.task.operator, harness)
        .expect("an x100 arm");
    copy_dir(&ctx.task.start, &ctx.code)?;
    let project = client
        .request(CreateProject {
            dir: Some(ctx.code.display().to_string()),
            settings: Some(settings),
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
        budget: setup.budget,
        round_budget: setup.round_budget,
        harness: setup.harness.clone(),
        model: setup.model.clone(),
        project: client
            .project(project)
            .and_then(|p| p.project().map(|p| p.settings.clone())),
    };

    let started = Instant::now();
    let mut operator = Operator::new(ctx);
    // Every merge into main from here on is a checkpoint to score, including merges made while the
    // chief is still settling, so the baseline is the project's main before the brief is sent.
    let baseline = main_commit(&ctx.code).map_err(|e| format!("the project's main: {e}"))?;
    client
        .send_chat(project, ctx.task.brief.clone(), vec![], None)
        .await
        .map_err(|e| format!("the brief could not be sent: {e}"))?;
    operator.acts.push(OperatorAct {
        round: None,
        waits: None,
        what: ctx.task.brief.lines().next().unwrap_or_default().to_owned(),
        did: "sent the brief".into(),
        waited_ms: 0,
    });
    let hidden = ctx.dir.join("hidden");
    if let Err(ending) = prepare(ctx, client, project, started, &hidden).await {
        return Ok(Ran {
            ending,
            project,
            given,
            operator: operator.acts,
            rounds: Vec::new(),
        });
    }
    let initial = client
        .project(project)
        .ok_or_else(|| "the daemon no longer serves the project after setup".to_owned())?;
    client
        .send_chat(
            project,
            next_round(&initial, ctx.arm, 1, crate::curve::FLOOR, false, &[]),
            vec![],
            None,
        )
        .await
        .map_err(|e| format!("the first benchmark round could not be sent: {e}"))?;
    let (ending, rounds) = watch(
        ctx,
        client,
        project,
        &mut operator,
        started,
        baseline,
        hidden,
    )
    .await;
    Ok(Ran {
        ending,
        project,
        given,
        operator: operator.acts,
        rounds,
    })
}

/// Once the chief has set the project up, puts the suite in the runner's private directory.
/// Projects have no benchmark-specific scoring state: the runner scores ordinary task merges itself.
async fn prepare(
    ctx: &Ctx<'_>,
    client: &Client,
    project: ProjectId,
    started: Instant,
    hidden: &Path,
) -> Result<(), Ending> {
    let left = ctx.wall_limit.saturating_sub(started.elapsed());
    client
        .wait_for(left, |s| {
            s.projects
                .get(&project)?
                .project()?
                .is_set_up()
                .then_some(())
                // The brief's first turn is still folding its own events until no agent is
                // mid-turn. A round sent into that turn would be matched as part of the brief.
                // A chief waiting on a delegated report is Working but not mid-turn: it is settled.
                .filter(|_| s.projects.get(&project).is_some_and(|p| !mid_turn(p)))
        })
        .await
        .map_err(|_| {
            if started.elapsed() >= ctx.wall_limit {
                Ending::WallClock
            } else {
                match client.project(project) {
                    Some(p) if !p.waiting().is_empty() => Ending::Blocked {
                        on: words(&p, &p.waiting()[0]),
                    },
                    _ => Ending::Failed {
                        why: "the chief never set the project up".into(),
                    },
                }
            }
        })?;
    copy_dir(&ctx.task.suite, hidden).map_err(|e| Ending::Failed { why: e })?;
    Ok(())
}

/// Watches the project, answering what waits for the builder by the operator's script, until
/// the run ends.
async fn watch(
    ctx: &Ctx<'_>,
    client: &Client,
    project: ProjectId,
    operator: &mut Operator<'_>,
    started: Instant,
    mut last_main: String,
    hidden: PathBuf,
) -> (Ending, Vec<RoundRow>) {
    let mut changes = client.changes();
    let mut last_change = Instant::now();
    let mut rounds = Vec::new();
    let mut best = crate::curve::FLOOR;
    let mut previous_spent = Money::ZERO;
    let mut number = 1;
    loop {
        if started.elapsed() >= ctx.wall_limit {
            return (Ending::WallClock, rounds);
        }
        let Some(p) = client.project(project) else {
            return (
                Ending::Failed {
                    why: "the daemon no longer serves the project".into(),
                },
                rounds,
            );
        };
        let mut waiting = p.waiting();
        waiting.extend(client.with_state(|s| s.daemon.waiting([&p])));
        if let Err(ending) = operator.answer(client, project, &p, &waiting).await {
            return (ending, rounds);
        }

        let current_main = match main_commit(&ctx.code) {
            Ok(commit) => commit,
            Err(why) => {
                return (
                    Ending::Failed {
                        why: format!("the project's main: {why}"),
                    },
                    rounds,
                );
            }
        };
        if current_main != last_main {
            if let Err(e) = client.request(PauseProject { project }).await {
                return (
                    Ending::Failed {
                        why: format!("the project could not be paused for scoring: {e}"),
                    },
                    rounds,
                );
            }
            let _ = client
                .wait_for(Duration::from_secs(30), |s| {
                    s.projects
                        .get(&project)
                        .filter(|project| !project.is_live())
                        .map(|_| ())
                })
                .await;
            let prior_best = best;
            let row = score_checkpoint(
                ctx,
                &hidden,
                &current_main,
                number,
                &p,
                previous_spent,
                best,
            )
            .await;
            let stalled = row.score.is_none_or(|score| score <= prior_best);
            let scored = row.summary.clone();
            best = row.best;
            previous_spent = row.spent;
            rounds.push(row);
            last_main = current_main;
            number += 1;
            let spent = rounds.last().map_or(Money::ZERO, |r| r.spent);
            if let Err(e) = client.request(ResumeProject { project }).await {
                return (
                    Ending::Failed {
                        why: format!("the project could not resume after scoring: {e}"),
                    },
                    rounds,
                );
            }
            if spent < ctx.setup.budget && started.elapsed() < ctx.wall_limit {
                // A score can be observed while the chief's setup turn is still folding its team
                // events. Do not wake the next benchmark turn until the durable lead list is
                // visible to a fresh driver, since fake and real harnesses do not carry tool-call
                // variables across driver restarts.
                let expected_leads = p
                    .agents()
                    .filter(|a| {
                        p.project()
                            .and_then(|project| project.team.position(a.id))
                            .is_some_and(|position| matches!(position, Position::Lead { .. }))
                    })
                    .count()
                    + usize::from(
                        stalled
                            && p.project().is_some_and(|project| {
                                project.settings.reflection.reshape_team
                                    && !p.agents().any(|a| a.role == "Product")
                            }),
                    );
                let _ = client
                    .wait_for(Duration::from_secs(30), |s| {
                        s.projects.get(&project).and_then(|state| {
                            let project = state.project()?;
                            let leads = state
                                .agents()
                                .filter(|a| {
                                    project.team.position(a.id).is_some_and(|position| {
                                        matches!(position, Position::Lead { .. })
                                    })
                                })
                                .count();
                            (leads >= expected_leads).then_some(())
                        })
                    })
                    .await;
                let next = client.project(project).unwrap_or_else(|| p.clone());
                if let Err(e) = client
                    .send_chat(
                        project,
                        next_round(&next, ctx.arm, number, best, stalled, &scored),
                        vec![],
                        None,
                    )
                    .await
                {
                    return (
                        Ending::Failed {
                            why: format!("the next benchmark round could not be sent: {e}"),
                        },
                        rounds,
                    );
                }
            }
            last_change = Instant::now();
        }
        let at_rest = !mid_turn(&p);
        let spent = p
            .budget()
            .is_some_and(|b| b.project.spent >= b.project.budget);
        if spent && at_rest {
            return (Ending::Budget, rounds);
        }
        if at_rest && last_change.elapsed() >= ctx.quiet {
            return (Ending::Idle, rounds);
        }
        if started.elapsed() >= ctx.wall_limit {
            return (Ending::WallClock, rounds);
        }
        tokio::select! {
            changed = changes.recv() => {
                match changed {
                    Ok(x100_client::Change::Connection { connected: false })
                    | Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        return (
                            Ending::Failed {
                                why: "the connection to the daemon was lost".into(),
                            },
                            rounds,
                        );
                    }
                    _ => last_change = Instant::now(),
                }
            }
            () = tokio::time::sleep(Duration::from_millis(250)) => {}
        }
    }
}

/// Whether an agent of the project is running a turn now. A chief waiting on a delegated report is
/// `Working` but not mid-turn, and a warm driver is retained for reuse without doing work.
fn mid_turn(p: &ProjectState) -> bool {
    p.agents().any(|agent| {
        agent.state == AgentState::Working
            && p.acting_driver(agent.id)
                .and_then(|driver| p.driver(driver))
                .is_some_and(|driver| driver.state == x100_core::driver::DriverState::Running)
    })
}

/// The runner's prompt starts the next ordinary task cycle. It is a message, not a project task
/// or an Objective event, so the benchmark remains an external observer of x100.
fn next_round(
    p: &ProjectState,
    arm: crate::arm::Arm,
    round: u32,
    best: f64,
    stalled: bool,
    scored: &[String],
) -> String {
    // The checkpoint's public summary: the count, then the scenarios that failed. The old Objective
    // gave the chief these lines, and the chief needs them to know what to fix.
    let result: String = scored
        .iter()
        .map(|line| format!("{}\n", line.strip_prefix("summary: ").unwrap_or(line)))
        .collect();
    let signal = if stalled {
        "\nStall signal: the externally scored best has not improved. Consider a different team or approach."
    } else {
        ""
    };
    let leads = p
        .agents()
        .filter(|a| {
            p.project()
                .and_then(|project| project.team.position(a.id))
                .is_some_and(|position| matches!(position, Position::Lead { .. }))
        })
        .map(|a| format!("Lead {}: {}\n", a.role, a.id))
        .collect::<String>();
    let current = p
        .project()
        .and_then(|project| p.current_task(project.team.ceo()))
        .map(|task| format!("Task: {}\n", task.task.id))
        .unwrap_or_default();
    let evolving_marker = if arm == crate::arm::Arm::Evolving && best >= 3.0 {
        "\nEvolving history round."
    } else if arm == crate::arm::Arm::Evolving && stalled {
        let has_product = p.agents().any(|a| a.role == "Product");
        if !has_product {
            "\nEvolving stall awaiting Product."
        } else if best >= 3.0 {
            "\nEvolving history round."
        } else {
            "\nEvolving search round."
        }
    } else {
        ""
    };
    format!(
        "Benchmark round {round}.\nBest so far: {best}{signal}{evolving_marker}\n{result}{current}{leads}Continue the project's ordinary work and report the next completed task when it is ready."
    )
}

/// The project branch that the benchmark is scoring. Reading it from git keeps the record tied
/// to the exact checkpoint the daemon merged, rather than to whatever files a worker left in its
/// checkout.
fn main_commit(code: &Path) -> Result<String, String> {
    let output = Command::new("git")
        .args(["-C", &code.display().to_string(), "rev-parse", "main"])
        .output()
        .map_err(|e| format!("git rev-parse main: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Export one merged main commit into a private checkout, then run the hidden suite there. The
/// checkout and suite are runner-owned and are never included in the agents' sandbox programs.
async fn score_checkpoint(
    ctx: &Ctx<'_>,
    hidden: &Path,
    commit: &str,
    round: u32,
    p: &ProjectState,
    previous_spent: Money,
    best: f64,
) -> RoundRow {
    let spent = p
        .budget()
        .map_or(Money::ZERO, |budget| budget.project.spent);
    let round_spent = Money::from_micros(spent.micros().saturating_sub(previous_spent.micros()));
    let team = team_lines(p);
    let checkout = ctx
        .dir
        .join("checkpoints")
        .join(format!("{round}-{}", &commit[..commit.len().min(12)]));
    let result = export_checkpoint(&ctx.code, commit, &checkout)
        .and_then(|()| crate::suite::Suite::read(hidden).map(|suite| (suite, checkout.clone())));
    let result = match result {
        Ok((suite, checkout)) => match crate::score::play(&suite, &checkout, &ctx.browser).await {
            Ok(outcomes) => {
                let score = outcomes.iter().filter(|o| o.failed.is_none()).count() as f64;
                let mut summary = vec![format!(
                    "summary: {} of {} passed",
                    score as usize,
                    outcomes.len()
                )];
                summary.extend(
                    outcomes
                        .iter()
                        .filter_map(|o| {
                            o.failed
                                .as_ref()
                                .map(|_| format!("summary: failed: {}", o.name))
                        })
                        .take(crate::score::SUMMARY_LINES.saturating_sub(1)),
                );
                Ok((Some(score), summary, None))
            }
            Err(why) => Err(why),
        },
        Err(why) => Err(why),
    };
    let (score, summary, eval_failed) = match result {
        Ok(value) => value,
        Err(why) => (None, Vec::new(), Some(why)),
    };
    let (score, eval_failed) = crate::curve::admit(score, eval_failed, ctx.task.max_score);
    let best = score.map_or(best, |score| best.max(score));
    RoundRow {
        round,
        checkpoint: Some(commit.to_owned()),
        ended: RoundEnding::Reported,
        scored: true,
        spent,
        round_spent,
        score,
        best,
        summary,
        eval_failed,
        team,
    }
}

/// The command used by the solo scorer. Team scores call [`score_checkpoint`] directly so no
/// project Objective needs to carry this command.
pub(crate) fn score_command(scorer: &Path, browser: &Path) -> String {
    format!(
        "{} score --suite \"$X100_HIDDEN\" --app \"$X100_CHECKOUT\" --browser {}",
        quote(scorer),
        quote(browser)
    )
}

fn quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
}

fn export_checkpoint(code: &Path, commit: &str, checkout: &Path) -> Result<(), String> {
    std::fs::create_dir_all(checkout).map_err(|e| format!("checkpoint directory: {e}"))?;
    let archive = Command::new("git")
        .args(["-C", &code.display().to_string(), "archive", commit])
        .output()
        .map_err(|e| format!("git archive: {e}"))?;
    if !archive.status.success() {
        return Err(String::from_utf8_lossy(&archive.stderr).trim().to_owned());
    }
    let mut tar = Command::new("tar")
        .args(["-xf", "-", "-C", &checkout.display().to_string()])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("tar checkpoint: {e}"))?;
    use std::io::Write;
    tar.stdin
        .take()
        .ok_or("tar has no stdin")?
        .write_all(&archive.stdout)
        .map_err(|e| format!("write checkpoint: {e}"))?;
    let status = tar.wait().map_err(|e| format!("tar checkpoint: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("tar exited with {status}"))
    }
}

/// The operator: what it answers by its script, and what it did.
struct Operator<'a> {
    ctx: &'a Ctx<'a>,
    handled: BTreeSet<Key>,
    first_seen: std::collections::BTreeMap<Key, Instant>,
    acts: Vec<OperatorAct>,
}

impl<'a> Operator<'a> {
    fn new(ctx: &'a Ctx<'a>) -> Self {
        Operator {
            ctx,
            handled: BTreeSet::new(),
            first_seen: Default::default(),
            acts: Vec::new(),
        }
    }

    async fn answer(
        &mut self,
        client: &Client,
        project: ProjectId,
        p: &ProjectState,
        waiting: &[Waiting],
    ) -> Result<(), Ending> {
        for item in waiting {
            let key = item.key();
            if self.handled.contains(&key) {
                continue;
            }
            let Some((waits, rule)) = ruling(&self.ctx.task.operator, p, item)? else {
                continue;
            };
            let seen = *self.first_seen.entry(key).or_insert_with(Instant::now);
            let sent = match (rule, &item.kind) {
                (Rule::Leave, _) => Ok("left it to the team".to_owned()),
                (Rule::Approve | Rule::Deny, WaitingKind::Held { action, .. })
                | (Rule::Approve | Rule::Deny, WaitingKind::Merge { action, .. }) => {
                    let (decision, did) = match rule {
                        Rule::Approve => (Decision::Approved, "approved"),
                        _ => (Decision::Denied, "denied"),
                    };
                    client
                        .decide_action(project, *action, decision)
                        .await
                        .map(|()| did.to_owned())
                }
                (Rule::Answer(text), kind) => {
                    let reply_to = match kind {
                        WaitingKind::Question { message } => Some(*message),
                        _ => None,
                    };
                    client
                        .send_chat(project, text.clone(), vec![], reply_to)
                        .await
                        .map(|_| format!("wrote: {text}"))
                }
                (rule, _) => {
                    return Err(Ending::Failed {
                        why: format!("the script's {rule:?} cannot answer {waits:?}"),
                    });
                }
            };
            let did = sent.map_err(|e| Ending::Failed {
                why: format!("the operator could not act on {}: {e}", words(p, item)),
            })?;
            self.handled.insert(key);
            self.acts.push(OperatorAct {
                // Benchmark rounds belong to the runner, not to the project log.
                round: None,
                waits: Some(waits),
                what: words(p, item),
                did,
                waited_ms: seen.elapsed().as_millis() as u64,
            });
        }
        Ok(())
    }
}

/// The script's rule for `item`: none for what is not answered, or the run ends blocked naming an
/// item whose kind the script has no rule for.
fn ruling<'s>(
    script: &'s crate::task::Operator,
    p: &ProjectState,
    item: &Waiting,
) -> Result<Option<(Waits, &'s Rule)>, Ending> {
    let Some(waits) = waits(p, &item.kind) else {
        return Ok(None);
    };
    match script.on.get(&waits) {
        Some(rule) => Ok(Some((waits, rule))),
        None => Err(Ending::Blocked { on: words(p, item) }),
    }
}

/// The kind of an item, as the operator's script names it; `None` for the project's budget,
/// which is the end of the run, not something to answer.
fn waits(p: &ProjectState, kind: &WaitingKind) -> Option<Waits> {
    Some(match kind {
        WaitingKind::Held { action, .. } => {
            if p.action(*action)
                .and_then(|a| a.classification.as_ref())
                .is_some_and(|c| c.kind == ActionKind::TeamChange)
            {
                Waits::TeamChange
            } else {
                Waits::Held
            }
        }
        WaitingKind::Merge { .. } => Waits::Merge,
        WaitingKind::Check { .. } => Waits::Check,
        WaitingKind::Question { .. } => Waits::Question,
        WaitingKind::Budget { budget, .. } => match budget {
            BudgetReached::Project => return None,
            BudgetReached::Lead(_) => Waits::LeadBudget,
            BudgetReached::Lab => Waits::LabBudget,
        },
        WaitingKind::Stuck { why, .. } => match why {
            Stuck::NoDriver(_) => Waits::NoDriver,
            Stuck::WaitRanOut { .. } => Waits::WaitRanOut,
            Stuck::DriversFailed { .. } => Waits::DriversFailed,
            Stuck::GaveUp { .. } => Waits::GaveUp,
            Stuck::Unanswered { .. } => Waits::Unanswered,
            // A benchmark's project is made initialized.
            Stuck::NotInitialized => return None,
        },
        WaitingKind::Stopped { .. } => Waits::Stopped,
        WaitingKind::Paused => Waits::Paused,
        WaitingKind::Harness { .. } => Waits::Harness,
    })
}

/// An item in words: its kind and what it is about.
fn words(p: &ProjectState, item: &Waiting) -> String {
    let role = |a| p.agent(a).map_or("an agent".to_owned(), |r| r.role.clone());
    match &item.kind {
        WaitingKind::Held { action, agent } => {
            let what = p
                .action(*action)
                .and_then(|a| a.classification.as_ref().map(|c| c.why.clone()))
                .unwrap_or_default();
            format!("an action of {} held for the builder: {what}", role(*agent))
        }
        WaitingKind::Merge { agent, .. } => format!("a merge of {}'s work held", role(*agent)),
        WaitingKind::Check { agent, outcome, .. } => format!(
            "the check before a merge of {}'s work did not run its course: {outcome:?}",
            role(*agent)
        ),
        WaitingKind::Question { message } => {
            let body = p
                .messages()
                .find(|m| m.message.id == *message)
                .map(|m| m.message.body.clone())
                .unwrap_or_default();
            format!("the chief's question: {}", first_line(&body))
        }
        WaitingKind::Budget { budget, .. } => format!("{budget}"),
        WaitingKind::Stuck { agent, why } => {
            let failures = p
                .agent(*agent)
                .map(|a| {
                    a.drivers
                        .iter()
                        .filter_map(|id| p.driver(*id))
                        .map(|d| format!("{}: {:?}", d.driver.id, d.state))
                        .collect::<Vec<_>>()
                        .join("; ")
                })
                .unwrap_or_default();
            format!("{} is stuck: {why:?} ({failures})", role(*agent))
        }
        WaitingKind::Stopped { target } => format!("stopped work: {target:?}"),
        WaitingKind::Paused => "the project is paused".into(),
        WaitingKind::Harness { why, .. } => format!("a harness is blocked: {why:?}"),
    }
}

fn first_line(s: &str) -> String {
    let line = s.lines().next().unwrap_or_default();
    line.chars().take(160).collect()
}

/// Reads a finished run of an x100 arm into its result.
pub async fn result(
    ctx: &Ctx<'_>,
    client: &Client,
    ran: Ran,
    seconds: f64,
) -> Result<RunResult, String> {
    let p = client
        .project(ran.project)
        .ok_or("the daemon no longer serves the project")?;
    let spent = p.budget().map_or(Default::default(), |b| b.project.spent);
    let rounds = ran.rounds;
    let team_changes = p
        .team_history()
        .iter()
        .map(|c| TeamChangeRow {
            round: c.round.map(|r| r.0),
            by: match c.by {
                ChangedBy::Formed => "the chief, forming the first team",
                ChangedBy::Approved => "the builder, approving the chief's proposal",
                ChangedBy::Chief => "the chief, from a reflection",
                ChangedBy::Reverted => "the builder, reverting",
            }
            .into(),
            steps: c.change.steps.iter().map(|s| step_words(&p, s)).collect(),
            why: c.change.why.clone(),
            signals: c
                .change
                .signals
                .iter()
                .map(|seq| {
                    p.signals()
                        .iter()
                        .find(|g| g.seq == *seq)
                        .map_or(format!("event {}", seq.0), |g| {
                            format!("{:?}: {}", g.kind, g.words)
                        })
                })
                .collect(),
        })
        .collect();
    let reflections = Vec::new();
    let mut waiting = p.waiting();
    waiting.extend(client.with_state(|s| s.daemon.waiting([&p])));
    let chief = p.chief_rating().map(|r| {
        let rated = match r.difficulty() {
            Some(d) => format!("rated {d:?}"),
            None => "not rated (no decision model connected)".into(),
        };
        let effort = r
            .effort
            .map_or("its default effort".to_owned(), |e| format!("effort {e:?}"));
        format!("{rated}: the {:?} tier at {effort}", r.tier)
    });
    let windows = client.with_state(|s| {
        s.daemon
            .allowances()
            .iter()
            .map(|a| format!("{a:?}"))
            .collect()
    });
    let scored: Vec<crate::curve::Scored> = rounds
        .iter()
        .filter(|r| r.scored)
        .map(|r| crate::curve::Scored {
            spent: r.spent,
            score: r.score,
        })
        .collect();
    let cache = p.budget().map(|b| CacheRow {
        hit_rate: b.cache.hit_rate.map(|p| p.value()),
        cache_read: b.usage.cache_read,
        all_input: b.usage.all_input(),
        turns: b.cache.turns,
        warm_turns: b.cache.warm_turns,
        cold_starts: b.cache.cold_starts,
        resumed_starts: b.cache.resumed_starts,
    });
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
        figures: crate::curve::figures(&scored, ctx.setup.budget, ctx.task.max_score),
        rounds,
        team_changes,
        reflections,
        operator: ran.operator,
        waiting_at_end: waiting.iter().map(|w| words(&p, w)).collect(),
        chief,
        windows,
        cache,
        seconds,
    })
}

/// The live team, a line per lead with the workers under it, by the leads' roles.
pub fn team_lines(p: &ProjectState) -> Vec<String> {
    let Some(project) = p.project() else {
        return Vec::new();
    };
    let team = &project.team;
    let live = |a: &&x100_core::fold::AgentRecord| a.state != AgentState::Retired;
    p.agents()
        .filter(live)
        .filter(|a| matches!(team.position(a.id), Some(Position::Lead { .. })))
        .map(|lead| {
            let workers = p
                .agents()
                .filter(live)
                .filter(|w| team.parent(w.id) == Some(lead.id))
                .count();
            match workers {
                0 => lead.role.clone(),
                1 => format!("{}, with 1 worker", lead.role),
                n => format!("{}, with {n} workers", lead.role),
            }
        })
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn step_words(p: &ProjectState, step: &TeamStep) -> String {
    let role = |a| p.agent(a).map_or("an agent".to_owned(), |r| r.role.clone());
    match step {
        TeamStep::Join(agent) => format!("{} joins: {}", agent.role, agent.charter),
        TeamStep::Retire { agent } => format!("{} retires", role(*agent)),
        TeamStep::Reinstate { agent } => format!("{} comes back", role(*agent)),
        TeamStep::Move { agent, from, to } => {
            format!(
                "{} moves from {} to {}",
                role(*agent),
                role(*from),
                role(*to)
            )
        }
        TeamStep::Promote { agent, .. } => format!("{} becomes a lead", role(*agent)),
        TeamStep::Demote { agent, .. } => format!("{} is a worker again", role(*agent)),
        TeamStep::Charter { agent, to, .. } => format!("{}'s charter: {to}", role(*agent)),
    }
}

/// Copies the directory `from` into `to`, made if missing.
pub fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let entries = std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?;
    for entry in entries {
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

#[cfg(test)]
mod tests {
    use x100_core::id::{ActionId, AgentId, TaskId};
    use x100_core::review::CheckOutcome;
    use x100_core::time::Timestamp;

    use super::*;

    fn product_build() -> crate::task::Operator {
        crate::task::Task::read(Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../bench/tasks/product-build"
        )))
        .unwrap()
        .operator
    }

    fn item(kind: WaitingKind) -> Waiting {
        Waiting {
            kind,
            since: Timestamp::from_millis(0),
        }
    }

    #[test]
    fn a_check_that_could_not_run_blocks_the_run_naming_it() {
        let check = item(WaitingKind::Check {
            task: TaskId::from_u128(1),
            agent: AgentId::from_u128(2),
            outcome: CheckOutcome::CouldNotRun {
                why: "no sandbox could be made".into(),
            },
        });
        match ruling(&product_build(), &ProjectState::default(), &check) {
            Err(Ending::Blocked { on }) => assert_eq!(
                on,
                "the check before a merge of an agent's work did not run its course: \
                 CouldNotRun { why: \"no sandbox could be made\" }"
            ),
            other => panic!("not blocked: {other:?}"),
        }
    }

    #[test]
    fn a_merge_held_again_is_a_new_item_the_script_answers_as_the_first() {
        let script = product_build();
        let held = |action| {
            item(WaitingKind::Merge {
                action: ActionId::from_u128(action),
                task: TaskId::from_u128(1),
                agent: AgentId::from_u128(2),
            })
        };
        let (first, again) = (held(3), held(4));
        assert_ne!(first.key(), again.key(), "not taken as answered already");
        for merge in [&first, &again] {
            let rule = ruling(&script, &ProjectState::default(), merge).unwrap();
            assert_eq!(rule, Some((Waits::Merge, &Rule::Approve)));
        }
    }
}
