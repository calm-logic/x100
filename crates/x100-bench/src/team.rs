use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, Instant};

use x100_client::Client;
use x100_core::action::Decision;
use x100_core::capacity::ByteCount;
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::{Key, ProjectState, Stuck, Waiting, WaitingKind};
use x100_core::id::ProjectId;
use x100_core::money::Money;
use x100_core::settings::DaemonSetting;
use x100_core::signal::Trigger;
use x100_proto::{CreateProject, CreateTasks, SetDaemonSetting, TaskEditResult};

use crate::arm::Given;
use crate::record::{
    CacheRow, Ending, OperatorAct, ReflectionRow, RoundEnding, RoundRow, RunResult,
};
use crate::run::Ctx;
use crate::task::{Rule, Waits};

pub struct Ran {
    pub ending: Ending,
    pub project: ProjectId,
    pub given: Given,
    pub operator: Vec<OperatorAct>,
    pub rounds: Vec<RoundRow>,
    pub scored_at: Vec<x100_core::event::Seq>,
}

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
    let mut daemon_settings = vec![DaemonSetting::SandboxPrograms(ctx.shown.clone())];
    if ctx.fake {
        daemon_settings.extend([
            DaemonSetting::MemoryFloor(ByteCount(0)),
            DaemonSetting::DiskFloor(ByteCount(0)),
        ]);
    }
    for setting in daemon_settings {
        client
            .request(SetDaemonSetting { setting })
            .await
            .map_err(|e| format!("the daemon took no setting: {e}"))?;
    }
    let settings = ctx
        .arm
        .project_settings(setup, &ctx.task.operator, harness)
        .expect("an x100 arm");
    copy_dir(&ctx.task.start, &ctx.code)?;
    write_request(&ctx.code, &ctx.task.brief)?;
    let project = client
        .request(CreateProject {
            source: x100_proto::ProjectSource::Local {
                path: ctx.code.display().to_string(),
                name: None,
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
    let hidden = crate::eval::hide_suite(ctx)?;
    let mut climb = Climb {
        hidden,
        rounds: Vec::new(),
        scored_at: Vec::new(),
        best: None,
    };
    let ending = watch(ctx, client, project, &mut operator, &mut climb, started).await;
    Ok(Ran {
        ending,
        project,
        given,
        operator: operator.acts,
        rounds: climb.rounds,
        scored_at: climb.scored_at,
    })
}

struct Climb {
    hidden: std::path::PathBuf,
    rounds: Vec<RoundRow>,
    scored_at: Vec<x100_core::event::Seq>,
    best: Option<f64>,
}

impl Climb {
    fn spent_before(&self) -> Money {
        self.rounds.last().map_or(Money::ZERO, |r| r.spent)
    }

    async fn score(
        &mut self,
        ctx: &Ctx<'_>,
        p: &ProjectState,
        ended: RoundEnding,
    ) -> Result<(), String> {
        let spent = spent(p);
        let at = crate::eval::Scored {
            round: self.rounds.len() as u32 + 1,
            ended,
            spent,
            round_spent: Money::from_micros(spent.micros() - self.spent_before().micros()),
        };
        let row = crate::eval::round(ctx, &ctx.code, &self.hidden, at, &mut self.best).await?;
        self.rounds.push(row);
        self.scored_at.extend(p.seq());
        Ok(())
    }

    fn told(&self) -> String {
        crate::eval::told(self.rounds.len() as u32 + 1, self.best, &self.rounds)
    }

    fn title(&self) -> String {
        crate::eval::round_title(self.rounds.len() as u32 + 1, self.best, &self.rounds)
    }
}

fn at_rest(p: &ProjectState) -> bool {
    if p.is_live() {
        return false;
    }
    let all_spent = p
        .budget()
        .is_some_and(|b| b.project.spent >= b.project.budget);
    let waking = p
        .agents()
        .any(|a| a.state != x100_core::agent::AgentState::Retired && a.inbox.has_waking_item());
    let merging = !p.promoting().is_empty();
    all_spent || !(waking || merging)
}

fn spent(p: &ProjectState) -> Money {
    p.budget().map_or(Money::ZERO, |b| b.project.spent)
}

async fn watch(
    ctx: &Ctx<'_>,
    client: &Client,
    project: ProjectId,
    operator: &mut Operator<'_>,
    climb: &mut Climb,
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
        let round = climb.rounds.len() as u32 + 1;
        if let Err(ending) = operator.answer(client, project, &p, &waiting, round).await {
            return ending;
        }
        if started.elapsed() >= ctx.wall_limit {
            return Ending::WallClock;
        }
        if at_rest(&p) && last_change.elapsed() >= ctx.quiet {
            match rested(ctx, client, project, &p, climb).await {
                Ok(Some(ending)) => return ending,
                Ok(None) => last_change = Instant::now(),
                Err(why) => return Ending::Failed { why },
            }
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

async fn rested(
    ctx: &Ctx<'_>,
    client: &Client,
    project: ProjectId,
    p: &ProjectState,
    climb: &mut Climb,
) -> Result<Option<Ending>, String> {
    let moved = climb.spent_before() != spent(p);
    let all_spent = p
        .budget()
        .is_some_and(|b| b.project.spent >= b.project.budget);
    if all_spent {
        if moved {
            climb.score(ctx, p, RoundEnding::Budget).await?;
        }
        return Ok(Some(Ending::Budget));
    }
    if !moved {
        return Ok(Some(Ending::Idle));
    }
    climb.score(ctx, p, RoundEnding::Rested).await?;
    let round = climb.rounds.len() + 1;
    let created = client
        .request(CreateTasks {
            project,
            items: vec![serde_json::json!({
                "request_id": format!("round-{round}"),
                "title": climb.title(),
                "ask": climb.told(),
            })],
        })
        .await
        .map_err(|e| format!("the round could not be given: {e}"))?;
    match &created[..] {
        [TaskEditResult::Applied(_)] => Ok(None),
        other => Err(format!("the round could not be given: {other:?}")),
    }
}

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
        round: u32,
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
                round: Some(round),
                waits: Some(waits),
                what: words(p, item),
                did,
                waited_ms: seen.elapsed().as_millis() as u64,
            });
        }
        Ok(())
    }
}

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

fn waits(kind: &WaitingKind) -> Option<Waits> {
    Some(match kind {
        WaitingKind::Held { .. } => Waits::Held,
        WaitingKind::Merge { .. } => Waits::Merge,
        WaitingKind::Check { .. } => Waits::Check,
        WaitingKind::Question { .. } => Waits::Question,
        WaitingKind::Budget { .. } => return None,
        WaitingKind::Stuck { why, .. } => match why {
            Stuck::NoRoom(_) => Waits::NoRoom,
            Stuck::WaitedTooLong { .. } => Waits::WaitedTooLong,
            Stuck::ConnectionsFailed { .. } => Waits::ConnectionsFailed,
            Stuck::GaveUp { .. } => Waits::GaveUp,
            Stuck::CannotSee { .. } => Waits::CannotSee,
            Stuck::Unanswered { .. } => Waits::Unanswered,
        },
        WaitingKind::Stopped { .. } => Waits::Stopped,
        WaitingKind::Paused => Waits::Paused,
        WaitingKind::Harness { .. } => Waits::Harness,
        WaitingKind::AfterMerge { .. } => return None,
    })
}

fn words(p: &ProjectState, item: &Waiting) -> String {
    match &item.kind {
        WaitingKind::Held { action, agent } => {
            let what = p
                .action(*action)
                .and_then(|a| a.classification.as_ref().map(|c| c.why.clone()))
                .unwrap_or_default();
            format!(
                "an action of {} held for the builder: {what}",
                p.name_of(*agent)
            )
        }
        WaitingKind::Merge { agent, .. } => format!("a merge of {}'s work held", p.name_of(*agent)),
        WaitingKind::Check { agent, outcome, .. } => format!(
            "the check before a merge of {}'s work did not run its course: {outcome:?}",
            p.name_of(*agent)
        ),
        WaitingKind::Question { message } => {
            let body = p
                .messages()
                .find(|m| m.message.id == *message)
                .map(|m| m.message.body.clone())
                .unwrap_or_default();
            format!("the project lead's question: {}", first_line(&body))
        }
        WaitingKind::Budget { .. } => format!("{}", x100_core::ledger::BudgetSpent),
        WaitingKind::Stuck { agent, why } => format!("{} is stuck: {why:?}", p.name_of(*agent)),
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

pub async fn result(
    ctx: &Ctx<'_>,
    client: &Client,
    ran: Ran,
    seconds: f64,
) -> Result<RunResult, String> {
    let p = client
        .project(ran.project)
        .ok_or("the daemon no longer serves the project")?;
    let read = whole_log(client, ran.project).await;
    let events = match (read, &ran.ending) {
        (Ok(events), _) => events,
        (Err(_), Ending::Failed { .. }) => Vec::new(),
        (Err(e), _) => return Err(format!("the project's log could not be read: {e}")),
    };
    let spent = spent(&p);
    let reflections = reflection_rows(&events, &p, &ran.scored_at);
    let mut waiting = p.waiting();
    waiting.extend(client.with_state(|s| s.daemon.waiting([&p])));
    let windows = client.with_state(|s| {
        s.daemon
            .allowances()
            .iter()
            .map(|a| format!("{a:?}"))
            .collect()
    });
    let rounds = ran.rounds;
    let scored: Vec<crate::curve::Scored> = rounds
        .iter()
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
        reflections,
        operator: ran.operator,
        waiting_at_end: waiting.iter().map(|w| words(&p, w)).collect(),
        windows,
        cache,
        seconds,
    })
}

async fn whole_log(
    client: &Client,
    project: ProjectId,
) -> Result<Vec<Envelope<ProjectEvent>>, x100_client::ClientError> {
    let mut events: Vec<Envelope<ProjectEvent>> = Vec::new();
    loop {
        let after = events.last().map(|e| e.seq);
        let page = client.read_events_after(project, after, u32::MAX).await?;
        if page.is_empty() {
            return Ok(events);
        }
        events.extend(page);
    }
}

fn reflection_rows(
    events: &[Envelope<ProjectEvent>],
    p: &ProjectState,
    scored_at: &[x100_core::event::Seq],
) -> Vec<ReflectionRow> {
    let started: Vec<_> = events
        .iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::ReflectionStarted(r) => Some((r.task, e.seq)),
            _ => None,
        })
        .collect();
    let round_of = |seq| scored_at.iter().filter(|at| **at < seq).count() as u32 + 1;
    p.reflections()
        .iter()
        .map(|r| ReflectionRow {
            round: started
                .iter()
                .find(|(t, _)| *t == r.reflection.task)
                .map(|(_, seq)| round_of(*seq)),
            trigger: match r.reflection.trigger {
                Trigger::Builder => "the builder's Reflect now".into(),
                Trigger::Accepted { .. } => "the builder's task was accepted".into(),
                Trigger::Schedule => "the schedule".into(),
            },
            signals: r.signals,
            proposals: r.proposals.len(),
        })
        .collect()
}

fn write_request(code: &Path, brief: &str) -> Result<(), String> {
    let dir = code.join(x100_core::spec::SPEC_DIR);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join("request.md");
    std::fs::write(&path, format!("# Request\n\n## Request\n\n{brief}\n"))
        .map_err(|e| format!("{}: {e}", path.display()))
}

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
