//! An x100 arm: a project on a daemon, driven by the operator's script, watched until its run
//! ends, and read back into a result.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, Instant};

use x100_client::Client;
use x100_core::action::Decision;
use x100_core::agent::{AgentState, Position};
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::{ChangedBy, Key, ProjectState, Stuck, Waiting, WaitingKind};
use x100_core::id::ProjectId;
use x100_core::ledger::BudgetReached;
use x100_core::objective::{Direction, EvalOutcome, Objective, RoundEnd, RoundState};
use x100_core::signal::Trigger;
use x100_core::team::TeamStep;
use x100_proto::{CreateProject, PauseProject, ResumeProject, SetDaemonSetting};

use crate::arm::Given;
use crate::record::{
    CacheRow, Ending, OperatorAct, ReflectionRow, RoundEnding, RoundRow, RunResult, TeamChangeRow,
};
use crate::run::Ctx;
use crate::task::{Rule, Waits};

/// What a run of an x100 arm leaves before it is read into a result.
pub struct Ran {
    pub ending: Ending,
    pub project: ProjectId,
    pub given: Given,
    pub operator: Vec<OperatorAct>,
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
            source: x100_proto::ProjectSource::Local {
                path: ctx.code.display().to_string(),
            },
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
    if let Err(ending) = objective(ctx, client, project, started).await {
        return Ok(Ran {
            ending,
            project,
            given,
            operator: operator.acts,
        });
    }
    let ending = watch(ctx, client, project, &mut operator, started).await;
    Ok(Ran {
        ending,
        project,
        given,
        operator: operator.acts,
    })
}

/// Once the chief takes the brief, sets the objective and puts the suite in its hidden
/// directory. The project is paused meanwhile, so no round can end before the suite is there and
/// every arm's first round starts from the same place: the chief holding the brief's task.
async fn objective(
    ctx: &Ctx<'_>,
    client: &Client,
    project: ProjectId,
    started: Instant,
) -> Result<(), Ending> {
    let left = ctx.wall_limit.saturating_sub(started.elapsed());
    client
        .wait_for(left, |s| {
            let state = s.projects.get(&project)?;
            let chief = state.project()?.ceo;
            state
                .tasks()
                .find(|task| {
                    task.task.parent.is_none()
                        && task.state.assignment().is_some_and(|a| a.assignee == chief)
                })
                .map(|_| ())
        })
        .await
        .map_err(|_| match client.project(project) {
            Some(p) if !p.waiting().is_empty() => Ending::Blocked {
                on: words(&p, &p.waiting()[0]),
            },
            _ => Ending::Failed {
                why: "the chief never took the brief".into(),
            },
        })?;
    let failed = |why: String| Ending::Failed { why };
    client
        .request(PauseProject { project })
        .await
        .map_err(|e| failed(format!("the project could not be paused: {e}")))?;
    client
        .set_objective(
            project,
            Some(Objective {
                command: objective_command(&ctx.scorer, &ctx.browser),
                dir: "".into(),
                direction: Direction::Higher,
                eval_limit: ctx.task.eval_limit,
                round_budget: ctx.setup.round_budget,
                round_time: None,
                network: false,
            }),
        )
        .await
        .map_err(|e| failed(format!("the objective could not be set: {e}")))?;
    let hidden = client
        .wait_for(Duration::from_secs(30), |s| {
            s.projects
                .get(&project)?
                .objective()
                .map(|o| o.hidden.clone())
        })
        .await
        .map_err(|_| failed("the objective has no hidden directory".into()))?;
    copy_dir(&ctx.task.suite, &hidden).map_err(failed)?;
    client
        .request(ResumeProject { project })
        .await
        .map_err(|e| failed(format!("the project could not be resumed: {e}")))?;
    client
        .wait_for(Duration::from_secs(30), |s| {
            (s.projects.get(&project)?.paused_since().is_none()).then_some(())
        })
        .await
        .map_err(|_| failed("the project never resumed".into()))?;
    Ok(())
}

/// The objective's command: this program, as copied for the run, playing the suite against the
/// copy of main with the browser.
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

/// Watches the project, answering what waits for the builder by the operator's script, until
/// the run ends.
async fn watch(
    ctx: &Ctx<'_>,
    client: &Client,
    project: ProjectId,
    operator: &mut Operator<'_>,
    started: Instant,
) -> Ending {
    let mut changes = client.changes();
    let mut last_change = Instant::now();
    loop {
        let Some(p) = client.project(project) else {
            return Ending::Failed {
                why: "the daemon no longer serves the project".into(),
            };
        };
        let mut waiting = p.waiting();
        waiting.extend(client.with_state(|s| s.daemon.waiting([&p])));
        if let Err(ending) = operator.answer(client, project, &p, &waiting).await {
            return ending;
        }
        let at_rest = !p.is_live() && !scoring(&p);
        let spent = p
            .budget()
            .is_some_and(|b| b.project.spent >= b.project.budget);
        if spent && at_rest {
            return Ending::Budget;
        }
        if at_rest && last_change.elapsed() >= ctx.quiet {
            return Ending::Idle;
        }
        if started.elapsed() >= ctx.wall_limit {
            return Ending::WallClock;
        }
        tokio::select! {
            changed = changes.recv() => {
                match changed {
                    Ok(x100_client::Change::Connection { connected: false })
                    | Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        return Ending::Failed {
                            why: "the connection to the daemon was lost".into(),
                        };
                    }
                    _ => last_change = Instant::now(),
                }
            }
            () = tokio::time::sleep(Duration::from_millis(250)) => {}
        }
    }
}

/// A round has ended and waits for its score.
fn scoring(p: &ProjectState) -> bool {
    p.latest_round()
        .is_some_and(|r| matches!(r.state, RoundState::Ended(_)))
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
                round: open_round(p),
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
    let Some(waits) = waits(&item.kind) else {
        return Ok(None);
    };
    match script.on.get(&waits) {
        Some(rule) => Ok(Some((waits, rule))),
        None => Err(Ending::Blocked { on: words(p, item) }),
    }
}

/// The kind of an item, as the operator's script names it; `None` for the project's budget,
/// which is the end of the run, not something to answer.
fn waits(kind: &WaitingKind) -> Option<Waits> {
    Some(match kind {
        WaitingKind::Held { .. } => Waits::Held,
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
            Stuck::WaitedTooLong { .. } => Waits::WaitedTooLong,
            Stuck::DriversFailed { .. } => Waits::DriversFailed,
            Stuck::GaveUp { .. } => Waits::GaveUp,
            Stuck::Unanswered { .. } => Waits::Unanswered,
            // A benchmark's project is made initialized.
        },
        WaitingKind::Stopped { .. } => Waits::Stopped,
        WaitingKind::Paused => Waits::Paused,
        WaitingKind::Harness { .. } => Waits::Harness,
        // A benchmark's project sets no after-merge command.
        WaitingKind::AfterMerge { .. } => return None,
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
        WaitingKind::Stuck { agent, why } => format!("{} is stuck: {why:?}", role(*agent)),
        WaitingKind::Stopped { target } => format!("stopped work: {target:?}"),
        WaitingKind::Paused => "the project is paused".into(),
        WaitingKind::Harness { why, .. } => format!("a harness is blocked: {why:?}"),
        WaitingKind::AfterMerge { outcome, .. } => {
            format!("the after-merge command did not pass: {outcome:?}")
        }
    }
}

fn first_line(s: &str) -> String {
    let line = s.lines().next().unwrap_or_default();
    line.chars().take(160).collect()
}

fn open_round(p: &ProjectState) -> Option<u32> {
    p.latest_round()
        .filter(|r| r.state == RoundState::Open)
        .map(|r| r.round.number.0)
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
    let read = client
        .read_events(
            ran.project,
            x100_proto::Page::OldestFirst {
                after: None,
                limit: u32::MAX,
            },
        )
        .await;
    // A run that failed because its daemon went away is recorded from what the client last
    // held, without the log's history.
    let events = match (read, &ran.ending) {
        (Ok(events), _) => events,
        (Err(_), Ending::Failed { .. }) => Vec::new(),
        (Err(e), _) => return Err(format!("the project's log could not be read: {e}")),
    };
    let at_opening = teams_at_openings(&events)?;
    let spent = p.budget().map_or(Default::default(), |b| b.project.spent);
    let mut best = crate::curve::FLOOR;
    let rounds: Vec<RoundRow> = p
        .rounds()
        .map(|r| {
            let (ended, scored) = match &r.state {
                RoundState::Scored(end, s) => (round_ending(end), Some(s)),
                RoundState::Ended(end) => (round_ending(end), None),
                RoundState::Open => (RoundEnding::Open, None),
                RoundState::Dropped => (RoundEnding::Dropped, None),
            };
            let (score, eval_failed) = crate::curve::admit(
                scored.and_then(|s| s.outcome.score()).map(|s| s.get()),
                scored.and_then(|s| match &s.outcome {
                    EvalOutcome::Failed(f) => Some(format!("{f:?}")),
                    EvalOutcome::Score(_) => None,
                }),
                ctx.task.max_score,
            );
            if let Some(s) = score {
                best = best.max(s);
            }
            RoundRow {
                round: r.round.number.0,
                ended,
                scored: scored.is_some(),
                spent: scored.map_or(spent, |s| s.spent),
                round_spent: scored.map_or(r.spent, |s| s.round_spent),
                score,
                best,
                summary: scored.map(|s| s.summary.clone()).unwrap_or_default(),
                eval_failed,
                team: at_opening
                    .iter()
                    .find(|(n, _)| *n == r.round.number.0)
                    .map(|(_, t)| t.clone())
                    .unwrap_or_default(),
            }
        })
        .collect();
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
    let reflections = reflection_rows(&events, &p);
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

fn round_ending(end: &RoundEnd) -> RoundEnding {
    match end {
        RoundEnd::Reported { .. } => RoundEnding::Reported,
        RoundEnd::Budget => RoundEnding::Budget,
        RoundEnd::Time => RoundEnding::Time,
    }
}

/// The team at each round's opening: the log folded to it.
fn teams_at_openings(events: &[Envelope<ProjectEvent>]) -> Result<Vec<(u32, Vec<String>)>, String> {
    let mut s = ProjectState::default();
    let mut out = Vec::new();
    for e in events {
        s.apply(e)
            .map_err(|err| format!("the log does not fold at {}: {err:?}", e.seq.0))?;
        if let ProjectEvent::RoundOpened(r) = &e.event {
            out.push((r.number.0, team_lines(&s)));
        }
    }
    Ok(out)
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

/// Each reflection, with the round that was open when it started.
fn reflection_rows(events: &[Envelope<ProjectEvent>], p: &ProjectState) -> Vec<ReflectionRow> {
    let mut round = None;
    let mut started = Vec::new();
    for e in events {
        match &e.event {
            ProjectEvent::RoundOpened(r) => round = Some(r.number.0),
            ProjectEvent::ReflectionStarted(r) => started.push((r.task, round)),
            _ => {}
        }
    }
    p.reflections()
        .iter()
        .map(|r| ReflectionRow {
            round: started
                .iter()
                .find(|(t, _)| *t == r.reflection.task)
                .and_then(|(_, n)| *n),
            trigger: match r.reflection.trigger {
                Trigger::Builder => "the builder's Reflect now".into(),
                Trigger::RoundEnd { round } => format!("round {} was scored", round.0),
                Trigger::Stalled { round } => format!("the score stalled at round {}", round.0),
                Trigger::Accepted { .. } => "the builder's task was accepted".into(),
                Trigger::Schedule => "the schedule".into(),
            },
            signals: r.signals,
            proposals: r.proposals.len(),
        })
        .collect()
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
