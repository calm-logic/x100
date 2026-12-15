use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::mpsc;
use x100_core::capacity::Account;
use x100_core::fold::{DaemonState, LeaseRecord, Project};
use x100_core::harness::{Harness, HarnessKind, HarnessModel, ModelChoice, ModelName};
use x100_core::inbox::InboxItem;
use x100_core::run::{Failure, LeaseEvent, LeaseGrant, LeaseStart, Run, RunPurpose, View};
use x100_core::thread::{InputKind, ItemBody};
use x100_core::time::Timestamp;
use x100_harness::{ConnectionOutput, Entry};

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
    let (agent, lease, task) = (start.agent, start.lease, start.task);
    let actor_redactor = shared.redactor.clone();
    let mut actor = Actor_ {
        shared,
        ctx,
        agent,
        lease,
        task,
        grant: None,
        control: None,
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
    actor.forget_processes().await;
    actor.shared.fleet.release(lease);
    let _ = msgs.send(Msg::Exited {
        agent,
        lease,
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
            not_resumed,
            run_task,
            ..
        } = start;
        let (agent, lease, self_task) = (self.agent, self.lease, self.task);
        let harness = self.shared.harness(choice.harness);
        self.offer = harness
            .as_ref()
            .and_then(|h| h.models().into_iter().find(|m| m.model == choice.model));
        let given = first.clone();
        let resumed_from = resume.as_ref().map(|r| r.from);
        let (why, previous, long_cache, purpose, parent, run_task) = self
            .read(move |s| {
                let task = given
                    .iter()
                    .find_map(|i| match s.agent(agent)?.items.get(i)? {
                        InboxItem::Task { task } => Some(*task),
                        _ => None,
                    });
                let continued = s
                    .run(lease.run)
                    .and_then(|r| r.run.continues)
                    .filter(|_| s.leases_of_run(lease.run).all(|l| !l.receipts.accepted));
                let why = match (handoff, resumed_from, continued) {
                    (Some(h), _, _) => LeaseStart::Handoff(h),
                    (None, Some(from), _) => LeaseStart::Resumed { from },
                    (None, None, Some(from)) => LeaseStart::Continued {
                        from,
                        why: not_resumed,
                    },
                    (None, None, None) => {
                        task.map_or(LeaseStart::Wake, |task| LeaseStart::NewTask { task })
                    }
                };
                let purpose = match s.run(lease.run) {
                    Some(r) => r.run.purpose,
                    None if s.is_lead(agent) && self_task.is_none() => RunPurpose::Lead,
                    None => RunPurpose::Work,
                };
                let parent = self_task
                    .or(task)
                    .and_then(|t| s.task(t))
                    .and_then(|r| r.state.assignment())
                    .and_then(|a| a.parent_run)
                    .or_else(|| s.parent_run_of(agent))
                    .filter(|_| purpose == RunPurpose::Work);
                let long_cache = s.delegates(agent);
                (
                    why,
                    s.agent(agent).and_then(|a| a.leases.last().copied()),
                    long_cache,
                    purpose,
                    parent,
                    s.run_task(agent, run_task),
                )
            })
            .await;
        let run = Run {
            continues: None,
            id: lease.run,
            agent,
            purpose,
            task: run_task,
            parent,
        };
        let grant = LeaseGrant {
            harness: choice.harness,
            model: choice.model.clone(),
            effort: choice.effort,
            machine: choice.machine,
            view: harness.as_ref().map_or(View::Headless, |h| h.view()),
            why: why.clone(),
            chosen: choice.chosen,
        };
        self.grant = Some(grant.clone());
        let started = {
            let ctx = Arc::clone(&self.ctx);
            blocking(move || ctx.commit(|s, _| (route::started(s, run, lease, grant), ())))
                .await
                .map_err(|e| format!("the log refused a connection's events: {e}"))
        };
        if let Err(e) = started {
            eprintln!("x100: connection {lease} could not be recorded, so it did not start: {e}");
            return Exit::Refused;
        }
        #[cfg(feature = "testing")]
        self.shared.testing.after_grant(agent, lease).await;
        let Some(harness) = harness else {
            let detail = format!("harness {} is not registered", choice.harness);
            return self.fail(error(detail)).await;
        };
        let ready = match self.ready(&first).await {
            Ok(r) => r,
            Err(detail) => return self.fail(error(detail)).await,
        };
        let (task, run) = (self.task, self.lease.run);
        let (dir, hands_out) = self
            .read(move |s| {
                let branched = s.branch_run(run, task);
                let dir = git_of(s).map(|g| branches::worktree_dir(&g, agent, branched));
                (dir, s.is_lead(agent))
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
            lease,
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
            source: Some(format!("x100:{lease}:start_pack")),
            ..Entry::of(ItemBody::Input {
                kind: InputKind::StartPack,
                text: split.full(),
                inbox: Vec::new(),
            })
        })
        .await;
        self.record(Entry {
            source: Some(format!("x100:{lease}:lease_start")),
            ..Entry::of(ItemBody::ConnectionStarted {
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
        let tools = self.shared.desk.issue(lease, Arc::clone(&self.ctx));
        let spec = spec::build(
            &self.shared,
            &self.ctx,
            &*harness,
            lease,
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
                    "x100: connection {lease} could not resume prior session ({e}); starting fresh"
                );
                self.pending_initial = (!split.initial.is_empty()).then(|| split.initial.clone());
                let fresh = spec::build(
                    &self.shared,
                    &self.ctx,
                    &*harness,
                    lease,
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
        let control = handle.control();
        self.control = Some(control.clone());
        let session = handle.info().session.clone();
        let launched = LeaseEvent::Launched {
            session: session.clone(),
        };
        if let Err(detail) = self.event(launched).await {
            return self.fail(error(detail)).await;
        }
        if let Some(session) = session {
            let _ = msgs.send(Msg::Session {
                agent,
                lease,
                task: self.task,
                session,
                dir: session_dir,
            });
        }
        if let Err(detail) = self.begin_turn(&control, first, ready).await {
            return self.fail(error(detail)).await;
        }
        let mut last_turn_check = tokio::time::interval(LAST_TURN_CHECK);
        loop {
            tokio::select! {
                cmd = cmds.recv() => match cmd {
                    Some(Cmd::Inbox) => self.steer(&control).await,
                    Some(Cmd::Turn { items, carried }) => {
                        self.carried = carried;
                        let ready = match self.ready(&items).await {
                            Ok(r) => r,
                            Err(detail) => return self.fail(error(detail)).await,
                        };
                        if let Err(detail) = self.begin_turn(&control, items, ready).await {
                            return self.fail(error(detail)).await;
                        }
                    }
                    Some(Cmd::Stop(how, ack)) => {
                        control.last_words().await;
                        let exit = match self.catch_up(&control, &mut handle, msgs).await {
                            Some(exit) => exit,
                            None => self.stopped(how).await,
                        };
                        let _ = ack.send(());
                        return exit;
                    }
                    Some(Cmd::End(why, over, ack)) => {
                        let over = over.map(LeaseEvent::OverShare);
                        let ending = over.into_iter().chain([LeaseEvent::Retired(why)]);
                        self.end(ending.collect(), Vec::new(), None).await;
                        let _ = ack.send(());
                        return Exit::Quiet;
                    }
                    Some(Cmd::Compact(over)) => {
                        if let Err(detail) = self.compact(&control, over).await {
                            return self.fail(error(detail)).await;
                        }
                    }
                    Some(Cmd::Resize(size, ack)) => {
                        let _ = ack.send(control.resize(size).await.is_ok());
                    }
                    Some(Cmd::CaughtUp { settled, ack }) => {
                        if settled {
                            control.settled().await;
                        }
                        if let Some(exit) = self.catch_up(&control, &mut handle, msgs).await {
                            return exit;
                        }
                        self.say_what_waited().await;
                        let _ = ack.send(());
                    }
                    Some(Cmd::Interrupt(ack)) => {
                        let running = self.turn.is_some() && self.handing_off.is_none();
                        self.interrupting = running && control.interrupt().await.is_ok();
                        let _ = ack.send(self.interrupting);
                    }
                    None => return self.stopped(How::Shutdown).await,
                },
                out = handle.next() => match out {
                    Some(out) => {
                        if let Some(exit) = self.take(&control, out, msgs).await {
                            return exit;
                        }
                    }
                    None => return self.fail(Failure::StreamBroke).await,
                },
                _ = tokio::time::sleep_until(self.streams.due().unwrap_or_else(tokio::time::Instant::now)),
                    if self.streams.due().is_some() => self.flush_streams().await,
                _ = last_turn_check.tick(), if self.handing_off.is_some() => {
                    if self.last_turn_overdue() {
                        return self.fail(Failure::LastTurnFailed).await;
                    }
                }
            }
        }
    }

    async fn catch_up(
        &mut self,
        control: &x100_harness::ConnectionControl,
        handle: &mut x100_harness::ConnectionHandle,
        msgs: &mpsc::UnboundedSender<Msg>,
    ) -> Option<Exit> {
        while let Some(out) = handle.try_next() {
            if let Some(exit) = self.take(control, out, msgs).await {
                return Some(exit);
            }
        }
        None
    }

    async fn take(
        &mut self,
        control: &x100_harness::ConnectionControl,
        out: ConnectionOutput,
        msgs: &mpsc::UnboundedSender<Msg>,
    ) -> Option<Exit> {
        if let ConnectionOutput::Failed(f) = out {
            return Some(self.fail(f).await);
        }
        let exit = match self.on_output(control, out, msgs).await {
            Err(detail) => return Some(self.fail(error(detail)).await),
            Ok(Some(exit)) => exit,
            Ok(None) if self.ended => Exit::Quiet,
            Ok(None) => return None,
        };
        control.stop().await;
        Some(exit)
    }

    async fn carry_session(&self, r: Resume, to: std::path::PathBuf) -> Option<Resume> {
        let Some(from) = r.dir.clone().filter(|from| *from != to) else {
            return Some(r);
        };
        let (session, lease) = (r.session.clone(), self.lease);
        let copied = blocking(move || spec::carry_session(&from, &to, &session)).await;
        match copied {
            Ok(n) if n > 0 => Some(r),
            Ok(_) => {
                eprintln!(
                    "x100: connection {lease} found no files of session {} to resume; starting fresh",
                    r.session
                );
                None
            }
            Err(e) => {
                eprintln!(
                    "x100: connection {lease} could not copy session {} to resume it ({e}); starting \
                     fresh",
                    r.session
                );
                None
            }
        }
    }

    async fn start_pack(&self, why: LeaseStart, workspace: String) -> pack::Split {
        let (ctx, agent, shared) = (Arc::clone(&self.ctx), self.agent, Arc::clone(&self.shared));
        let task = self.task;
        let lease = self.lease;
        let window = self.window();
        let cap = self
            .too_long
            .and_then(|t| t.caps(window))
            .map(|c| c.initial);
        let share = (self.shared.settings)().start_pack_share.value();
        let connection_model = self
            .grant
            .as_ref()
            .map(|d| (d.model.clone(), self.offer.as_ref().map(|o| o.tier)));
        blocking(move || {
            let allowed_models = ctx.store.log.with_state(|s| {
                let (Some(project), Some(current)) = (s.project(), s.lease(lease)) else {
                    return String::new();
                };
                format_allowed_models(&shared, project, current)
            });
            let pack = pack::Pack {
                why,
                workspace,
                window_tokens: window,
                share_percent: share,
                connection_model,
                allowed_models,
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
}

fn format_allowed_models(shared: &Shared, project: &Project, current: &LeaseRecord) -> String {
    let allowed = &project.settings.allowed;
    let installed = shared.installed();
    let now = shared.clock.now();
    let fixed = project.chat_pick.as_ref().and_then(|p| p.fixed_model());
    shared.daemon.with_state(|d| {
        let mut images = Vec::new();
        let mut lines = Vec::new();
        for h in d.harnesses().filter(|h| allowed.contains(&h.id)) {
            if installed.harnesses.contains(&h.id) && codex_login(h) && d.is_blocked(h.id).is_none()
            {
                images.extend(image_choice(d, h, project.settings.effort, fixed, now));
            }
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
        if current.run.purpose != RunPurpose::Review {
            let on_login = current.run.agent != project.lead
                && d.harness(current.grant.harness).is_some_and(codex_login);
            lines.push(image_generation(on_login, &images, fixed));
        }
        lines.join("\n")
    })
}

fn codex_login(h: &Harness) -> bool {
    h.kind == HarnessKind::CodexTerminal && h.login.is_some() && h.credential.is_none()
}

fn image_choice(
    d: &DaemonState,
    h: &Harness,
    range: x100_core::effort::EffortRange,
    fixed: Option<&ModelName>,
    now: Timestamp,
) -> Option<ModelChoice> {
    let windows = d.windows(&Account::of(h));
    let settings = d.settings();
    h.models.iter().find_map(|m| {
        if fixed.is_some_and(|model| *model != m.model) {
            return None;
        }
        let of = HarnessModel {
            harness: h.id,
            model: m.model.clone(),
        };
        if d.cooling_off(&of).is_some()
            || windows.iter().any(|w| {
                w.window.covers(&m.model)
                    && w.used_at(now, settings.limit_fallback) >= settings.new_work_below
            })
        {
            return None;
        }
        let effort = m
            .levels
            .iter()
            .map(|(level, _)| *level)
            .filter(|level| fixed.is_some() || range.contains(*level))
            .min()?;
        Some(ModelChoice {
            harness: Some(h.id),
            model: of.model,
            effort,
        })
    })
}

fn image_generation(on_login: bool, choices: &[ModelChoice], fixed: Option<&ModelName>) -> String {
    let here = if on_login {
        "You are on a Codex login. If assigned image generation, use `image_gen` directly. "
    } else {
        ""
    };
    let route = if choices.is_empty() {
        "No eligible Codex login for delegation.".to_owned()
    } else if let Some(model) = fixed {
        format!(
            "A Codex login offers `{}`. Fix subagents selects that model and x100 chooses \
             the harness. Omit `models`.",
            model.0
        )
    } else {
        let models = serde_json::to_string(choices).expect("model choices serialize");
        format!(
            "For a new image task use only these Codex login entries in `delegate.models`: {models}"
        )
    };
    format!("\nCODEX IMAGE GENERATION. {here}{route}")
}
