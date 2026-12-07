use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::mpsc;
use x100_core::driver::{Driver, DriverEvent, Failure, RunPurpose, StartReason, View};
use x100_core::id::RunId;
use x100_core::inbox::InboxItem;
use x100_core::thread::{InputKind, ItemBody};
use x100_harness::{ConnectionControl, ConnectionOutput, Entry};

use crate::Shared;
use crate::branches;
use crate::ctx::{ProjectCtx, git_of};
use crate::pack;
use crate::project::Msg;
use crate::redact;
use crate::route;
use crate::spec;
use crate::store::blocking;

use super::{
    Actor_, Cmd, Exit, How, LAST_TURN_CHECK, Prompt, Resume, Start, error, start_failure, streams,
};

pub(crate) async fn run(
    shared: Arc<Shared>,
    ctx: Arc<ProjectCtx>,
    start: Start,
    mut cmds: mpsc::UnboundedReceiver<Cmd>,
    msgs: mpsc::UnboundedSender<Msg>,
) {
    let (agent, driver, task) = (start.agent, start.driver, start.task);
    let actor_redactor = shared.redactor.clone();
    let mut actor = Actor_ {
        shared,
        ctx,
        agent,
        driver,
        run: RunId::from_driver(driver),
        task,
        record: None,
        carried: start.carried.clone(),
        ended: false,
        offer: None,
        turn: None,
        screen: redact::Screen::new(&actor_redactor),
        open: Vec::new(),
        handing_off: None,
        observed_cache_ttl: None,
        interrupting: false,
        too_long: start.too_long,
        prompt: Prompt::default(),
        pending_initial: None,
        launched: false,
        login: None,
        acting: task,
        turns: 0,
        seq: 0,
        calls: HashMap::new(),
        streams: streams::Streams::default(),
    };
    let exit = actor.drive(start, &mut cmds, &msgs).await;
    if let Some(rest) = actor.screen.finish(actor.ctx.clock.now()) {
        actor.record_chunk(rest).await;
    }
    let processes = Arc::clone(&actor.shared.processes);
    if let Err(e) = blocking(move || processes.forget(driver)).await {
        eprintln!("x100: could not cross driver {driver}'s process off the list: {e}");
    }
    actor.shared.fleet.release(driver);
    let _ = msgs.send(Msg::Exited {
        agent,
        driver,
        task,
        exit,
    });
}

impl Actor_ {
    async fn drive(
        &mut self,
        start: Start,
        cmds: &mut mpsc::UnboundedReceiver<Cmd>,
        msgs: &mpsc::UnboundedSender<Msg>,
    ) -> Exit {
        let Start {
            choice,
            first,
            handoff,
            resume,
            ..
        } = start;
        let (agent, driver, self_task) = (self.agent, self.driver, self.task);
        let harness = self.shared.harness(choice.harness);
        self.offer = harness
            .as_ref()
            .and_then(|h| h.models().into_iter().find(|m| m.model == choice.model));
        let given = first.clone();
        let resumed_from = resume.as_ref().map(|r| r.from);
        let (why, previous, long_cache, purpose, run, parent_run) = self
            .read(move |s| {
                let task = given
                    .iter()
                    .find_map(|i| match s.agent(agent)?.items.get(i)? {
                        InboxItem::Task { task } => Some(*task),
                        _ => None,
                    });
                let why = match (handoff, resumed_from) {
                    (Some(h), _) => StartReason::Handoff(h),
                    (None, Some(from)) => StartReason::Resumed { from },
                    (None, None) => {
                        task.map_or(StartReason::Wake, |task| StartReason::NewTask { task })
                    }
                };
                let is_ceo = s.project().is_some_and(|p| p.team.ceo() == agent);
                let purpose = if is_ceo && self_task.is_none() {
                    RunPurpose::Lead
                } else {
                    RunPurpose::Work
                };
                let task_parent_run = self_task
                    .or(task)
                    .and_then(|t| s.task(t))
                    .and_then(|r| r.state.assignment())
                    .and_then(|a| a.parent_run);
                let fallback_run = || {
                    if purpose == RunPurpose::Lead {
                        let existing_lead = s
                            .agent(agent)
                            .into_iter()
                            .flat_map(|a| a.drivers.iter().rev())
                            .filter_map(|id| s.driver(*id))
                            .find(|d| {
                                d.driver.purpose == RunPurpose::Lead && d.driver.task.is_none()
                            })
                            .map(|d| d.driver.run);
                        (
                            existing_lead.unwrap_or_else(|| RunId::from_driver(driver)),
                            None,
                        )
                    } else {
                        (RunId::from_driver(driver), task_parent_run)
                    }
                };
                let (run, parent_run) = match &why {
                    StartReason::Handoff(h) => s
                        .driver(h.replaces)
                        .map(|prev| (prev.driver.run, prev.driver.parent_run))
                        .unwrap_or_else(fallback_run),
                    StartReason::Resumed { from } => s
                        .driver(*from)
                        .filter(|prev| prev.driver.task == self_task)
                        .map(|prev| (prev.driver.run, prev.driver.parent_run))
                        .unwrap_or_else(fallback_run),
                    _ => fallback_run(),
                };
                let long_cache = matches!(
                    s.project().and_then(|p| p.team.position(agent)),
                    Some(
                        x100_core::agent::Position::Ceo { .. }
                            | x100_core::agent::Position::Lead { .. }
                    )
                );
                (
                    why,
                    s.agent(agent).and_then(|a| a.drivers.last().copied()),
                    long_cache,
                    purpose,
                    run,
                    parent_run,
                )
            })
            .await;
        self.run = run;
        let record = Driver {
            id: driver,
            run,
            parent_run,
            agent,
            harness: choice.harness,
            model: choice.model.clone(),
            effort: choice.effort,
            machine: choice.machine,
            purpose,
            view: harness.as_ref().map_or(View::Headless, |h| h.view()),
            why: why.clone(),
            chosen: choice.chosen,
            task: self.task,
        };
        self.record = Some(record.clone());
        let started = {
            let ctx = Arc::clone(&self.ctx);
            blocking(move || ctx.commit(|s, _| (route::started(s, record), ())))
                .await
                .map_err(|e| format!("the log refused a driver's events: {e}"))
        };
        if let Err(e) = started {
            eprintln!("x100: driver {driver} could not be recorded, so it did not start: {e}");
            return Exit::Refused;
        }
        let Some(harness) = harness else {
            let detail = format!("harness {} is not registered", choice.harness);
            return self.fail(error(detail)).await;
        };
        let ready = match self.ready(&first).await {
            Ok(r) => r,
            Err(detail) => return self.fail(error(detail)).await,
        };
        let task = self.task;
        let (dir, hands_out) = self
            .read(move |s| {
                let dir = git_of(s).map(|g| branches::worktree_dir(&g, agent, task));
                (dir, branches::hands_out(s, agent))
            })
            .await;
        let Some(dir) = dir else {
            return self
                .fail(error("The project has no code directory".into()))
                .await;
        };
        let placed = match spec::place(
            &self.shared,
            &self.ctx,
            agent,
            driver,
            self.task,
            choice.harness,
            &*harness,
            &dir,
        )
        .await
        {
            Ok(p) => p,
            Err(detail) => return self.fail(error(detail)).await,
        };
        if placed.contained {
            self.login = spec::login(&self.shared, choice.harness, &*harness)
                .map(crate::sandbox::ShownLogin::now);
        }
        let workspace = spec::workspace(hands_out, placed.contained, placed.toolchain.as_deref());
        let split = self.start_pack(why, workspace).await;
        self.prompt.initial = split.initial.len();
        self.record(Entry {
            source: Some(format!("x100:{driver}:start_pack")),
            ..Entry::of(ItemBody::Input {
                kind: InputKind::StartPack,
                text: split.full(),
                inbox: Vec::new(),
            })
        })
        .await;
        self.record(Entry {
            source: Some(format!("x100:{driver}:driver_start")),
            ..Entry::of(ItemBody::DriverStarted {
                from: previous,
                model: choice.model.0.clone(),
                effort: choice.effort,
            })
        })
        .await;
        let session_dir = placed
            .state
            .parent()
            .map(|home| home.join("x100-sessions").join(choice.harness.to_string()));
        let resume = match (resume, &session_dir) {
            (Some(r), Some(to)) => self.carry_session(r, to.clone()).await,
            (r, _) => r,
        };
        let moved = resume
            .as_ref()
            .filter(|r| r.task != self.task)
            .map(|r| pack::moved_on(r.task, self.task));
        let resume_id = resume.map(|r| r.session);
        let initial_context = if resume_id.is_some() {
            moved.unwrap_or_default()
        } else {
            split.initial.clone()
        };
        self.pending_initial = (!initial_context.is_empty()).then(|| initial_context.clone());
        let tools = self.shared.desk.issue(driver, Arc::clone(&self.ctx));
        let spec = spec::build(
            &self.shared,
            &self.ctx,
            &*harness,
            driver,
            &choice,
            dir.clone(),
            split.system.clone(),
            &placed,
            tools.clone(),
            spec::SessionOpts {
                initial_context,
                resume: resume_id.clone(),
                session_dir: session_dir.clone(),
                long_cache,
            },
        );
        let mut handle = match harness.start(spec).await {
            Ok(h) => h,
            Err(e) if resume_id.is_some() => {
                eprintln!(
                    "x100: driver {driver} could not resume prior session ({e}); starting fresh"
                );
                self.pending_initial = (!split.initial.is_empty()).then(|| split.initial.clone());
                let fresh = spec::build(
                    &self.shared,
                    &self.ctx,
                    &*harness,
                    driver,
                    &choice,
                    dir,
                    split.system,
                    &placed,
                    tools,
                    spec::SessionOpts {
                        initial_context: split.initial,
                        resume: None,
                        session_dir: session_dir.clone(),
                        long_cache,
                    },
                );
                match harness.start(fresh).await {
                    Ok(h) => h,
                    Err(e) => return self.fail(start_failure(e)).await,
                }
            }
            Err(e) => return self.fail(start_failure(e)).await,
        };
        self.launched = true;
        if let Some(session) = handle.info().session.clone() {
            let _ = msgs.send(Msg::Session {
                agent,
                driver,
                task: self.task,
                session,
                dir: session_dir,
            });
        }
        let control = handle.control();
        if let Err(detail) = self.begin_turn(&control, first, ready, msgs).await {
            return self.abort(&control, detail).await;
        }
        let mut last_turn_check = tokio::time::interval(LAST_TURN_CHECK);
        loop {
            tokio::select! {
                cmd = cmds.recv() => match cmd {
                    Some(Cmd::Turn { items, carried }) => {
                        self.carried = carried;
                        let ready = match self.ready(&items).await {
                            Ok(r) => r,
                            Err(detail) => return self.abort(&control, detail).await,
                        };
                        if let Err(detail) = self.begin_turn(&control, items, ready, msgs).await {
                            return self.abort(&control, detail).await;
                        }
                    }
                    Some(Cmd::Stop(how, ack)) => {
                        let exit = self.stopped(how, &control).await;
                        let _ = ack.send(());
                        return exit;
                    }
                    Some(Cmd::End(why, over, ack)) => {
                        let over = over.map(DriverEvent::OverShare);
                        let ending = over.into_iter().chain([DriverEvent::Retired(why)]);
                        self.end(ending.collect(), Vec::new(), None).await;
                        control.stop().await;
                        let _ = ack.send(());
                        return Exit::Quiet;
                    }
                    Some(Cmd::Compact(over)) => {
                        if let Err(detail) = self.compact(&control, over).await {
                            return self.abort(&control, detail).await;
                        }
                    }
                    Some(Cmd::Resize(size, ack)) => {
                        let _ = ack.send(control.resize(size).await.is_ok());
                    }
                    Some(Cmd::Interrupt(ack)) => {
                        let running = self.turn.is_some() && self.handing_off.is_none();
                        self.interrupting = running && control.interrupt().await.is_ok();
                        let _ = ack.send(self.interrupting);
                    }
                    None => return self.stopped(How::Shutdown, &control).await,
                },
                out = handle.next() => match out {
                    Some(ConnectionOutput::Failed(f)) => return self.fail(f).await,
                    Some(out) => {
                        match self.on_output(&control, out, msgs).await {
                            Err(detail) => return self.abort(&control, detail).await,
                            Ok(Some(exit)) => {
                                control.stop().await;
                                return exit;
                            }
                            Ok(None) => {}
                        }
                        if self.ended {
                            control.stop().await;
                            return Exit::Quiet;
                        }
                    }
                    None => return self.fail(Failure::StreamBroke).await,
                },
                _ = tokio::time::sleep_until(self.streams.due().unwrap_or_else(tokio::time::Instant::now)),
                    if self.streams.due().is_some() => self.flush_streams().await,
                _ = last_turn_check.tick(), if self.handing_off.is_some() => {
                    if self.last_turn_overdue() {
                        let exit = self.fail(Failure::LastTurnFailed).await;
                        control.stop().await;
                        return exit;
                    }
                }
            }
        }
    }

    async fn carry_session(&self, r: Resume, to: std::path::PathBuf) -> Option<Resume> {
        let Some(from) = r.dir.clone().filter(|from| *from != to) else {
            return Some(r);
        };
        let (session, driver) = (r.session.clone(), self.driver);
        let copied = blocking(move || spec::carry_session(&from, &to, &session)).await;
        match copied {
            Ok(n) if n > 0 => Some(r),
            Ok(_) => {
                eprintln!(
                    "x100: driver {driver} found no files of session {} to resume; starting fresh",
                    r.session
                );
                None
            }
            Err(e) => {
                eprintln!(
                    "x100: driver {driver} could not copy session {} to resume it ({e}); starting \
                     fresh",
                    r.session
                );
                None
            }
        }
    }

    async fn start_pack(&self, why: StartReason, workspace: String) -> pack::Split {
        let (ctx, agent, shared) = (Arc::clone(&self.ctx), self.agent, Arc::clone(&self.shared));
        let task = self.task;
        let window = self.window();
        let cap = self
            .too_long
            .and_then(|t| t.caps(window))
            .map(|c| c.initial);
        let share = (self.shared.settings)().start_pack_share.value();
        let driver_model = self
            .record
            .as_ref()
            .map(|d| (d.model.clone(), self.offer.as_ref().map(|o| o.tier)));
        blocking(move || {
            let allowed_drivers = format_allowed_drivers(&ctx, &shared);
            let pack = pack::Pack {
                why,
                workspace,
                window_tokens: window,
                share_percent: share,
                driver_model,
                allowed_drivers,
                cap,
                task,
            };
            pack::build_split(
                &ctx.store,
                Some(&ctx.data_dir),
                ctx.git().as_ref(),
                agent,
                &pack,
            )
        })
        .await
    }

    async fn abort(&mut self, control: &ConnectionControl, detail: String) -> Exit {
        let exit = self.fail(error(detail)).await;
        control.stop().await;
        exit
    }
}

fn format_allowed_drivers(ctx: &ProjectCtx, shared: &Shared) -> String {
    let allowed = ctx
        .store
        .log
        .with_state(|s| s.project().map(|p| p.settings.allowed.clone()))
        .unwrap_or_default();
    if allowed.is_empty() {
        return String::new();
    }
    shared.daemon.with_state(|d| {
        let mut lines = Vec::new();
        for h in d.harnesses().filter(|h| allowed.contains(&h.id)) {
            let models: Vec<_> = h
                .models
                .iter()
                .map(|m| format!("{} ({})", m.model.0, m.tier.name()))
                .collect();
            let provider = h
                .kind
                .provider()
                .and_then(|p| serde_json::to_value(p).ok())
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_else(|| h.kind.name().to_owned());
            let label = match &h.label {
                Some(l) => format!("{}, {l}", h.kind.name()),
                None => h.kind.name().to_owned(),
            };
            lines.push(format!(
                "- provider `{provider}` ({label}, harness `{}`): {}",
                h.id,
                models.join(", ")
            ));
        }
        lines.join("\n")
    })
}
