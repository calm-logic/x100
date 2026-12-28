use std::sync::Arc;

use tokio::sync::mpsc;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, InboxItemId};
use x100_core::party::Actor;
use x100_core::run::{Lease, LeaseEvent};
use x100_core::terminal::Chunk;
use x100_core::thread::{InputKind, ItemBody, NewThreadItem, ThreadKey};
use x100_harness::{ConnectionControl, ConnectionOutput, Entry, Spent, TurnEnd};
use x100_store::UpsertOutcome;

use crate::admit;
use crate::ctx::Events;
use crate::project::Msg;
use crate::redact;
use crate::route;
use crate::store::blocking;
use crate::turns;

use super::{Actor_, Block, Exit, Open, Recorded, scrub_daemon_call};

fn item_author(agent: AgentId, body: &ItemBody) -> String {
    match body {
        ItemBody::Input {
            kind: InputKind::Builder,
            ..
        } => "builder".into(),
        ItemBody::Input { .. }
        | ItemBody::Action { .. }
        | ItemBody::Compaction { .. }
        | ItemBody::ConnectionStarted { .. }
        | ItemBody::ModelChange { .. }
        | ItemBody::Warning { .. }
        | ItemBody::Error { .. }
        | ItemBody::CaptureGap { .. }
        | ItemBody::Usage { .. }
        | ItemBody::ModelRequest
        | ItemBody::TurnStarted
        | ItemBody::TurnEnded { .. } => "daemon".into(),
        _ => agent.to_string(),
    }
}

fn follows(body: &ItemBody, streaming: bool) -> bool {
    match body {
        ItemBody::Text { text } => !streaming && !text.trim().is_empty(),
        ItemBody::ToolCall { .. } | ItemBody::ToolResult { .. } | ItemBody::Command { .. } => true,
        _ => false,
    }
}

impl Actor_ {
    pub(super) fn next_item_id(&mut self) -> String {
        self.seq += 1;
        format!("x100:{}:{}", self.lease, self.seq)
    }

    pub(super) fn build_item(&mut self, mut entry: Entry) -> Option<NewThreadItem> {
        scrub_daemon_call(&mut entry.body, &self.open);
        let Some(body) = redact::value(&self.shared.redactor, &entry.body) else {
            eprintln!(
                "x100: an item of {}'s thread could not be cleared of credential values and is left out",
                self.agent
            );
            return None;
        };
        entry.body = body;
        let (turn, task_id) = entry
            .parent
            .as_ref()
            .or(entry.describes.as_ref())
            .and_then(|call| self.calls.get(call).copied())
            .map_or(
                ((self.turns > 0).then_some(self.turns), self.acting),
                |(t, task)| (Some(t), task),
            );
        let author = item_author(self.agent, &entry.body);
        let (agent, lease, at) = (self.agent, self.lease, self.ctx.clock.now());
        let mut item = entry.item(agent, lease, at, || self.next_item_id());
        item.task_id = task_id;
        item.turn = turn;
        item.author = author;
        Some(item)
    }

    pub(super) async fn thread_item(&mut self, body: ItemBody) {
        self.record(Entry::of(body)).await;
    }

    pub(super) async fn record(&mut self, entry: Entry) -> Recorded {
        let Some(item) = self.build_item(entry) else {
            return Recorded::Failed;
        };
        let ctx = Arc::clone(&self.ctx);
        match blocking(move || ctx.store.threads.upsert_from_live(item)).await {
            Ok((UpsertOutcome::Duplicate(_), _)) => Recorded::Duplicate,
            Ok((_, stored)) => Recorded::Stored(Box::new(stored)),
            Err(e) => {
                eprintln!("x100: thread of {}: {e}", self.agent);
                Recorded::Failed
            }
        }
    }

    pub(super) async fn steer(&self, control: &ConnectionControl) {
        if !self
            .turn
            .as_ref()
            .is_some_and(|t| t.accepted && t.steer_ready)
            || self.interrupting
            || self.handing_off.is_some()
            || self
                .shared
                .draining
                .load(std::sync::atomic::Ordering::SeqCst)
        {
            return;
        }
        let Some(delivery) = self
            .shared
            .desk
            .take_steers(&self.ctx, self.agent, self.lease, self.turns)
            .await
        else {
            return;
        };
        if let Err(e) = control
            .steer(self.turns, delivery.items.clone(), delivery.text)
            .await
        {
            if matches!(
                e,
                x100_harness::InputError::NotInTurn | x100_harness::InputError::Unsupported(_)
            ) {
                self.shared
                    .desk
                    .steer_refused(
                        &self.ctx,
                        self.agent,
                        self.lease,
                        self.turns,
                        delivery.items,
                    )
                    .await;
            }
            eprintln!("x100: {} did not take a steer: {e}", self.lease);
        }
    }

    pub(super) async fn confirm_steers(&self, confirmed_text: &str) {
        if confirmed_text.is_empty() {
            return;
        }
        let (agent, lease) = (self.agent, self.lease);
        let turn = self.turns;
        let thread = ThreadKey::run(agent, lease.run).to_string();
        let arrived = serde_json::from_str::<serde_json::Value>(confirmed_text).ok();
        let arrived = arrived.as_ref().and_then(|v| v.get("arrived")?.as_str());
        let raw = arrived.unwrap_or(confirmed_text).to_owned();
        let redacted = self.shared.redactor.redact_str(&raw);
        let ctx = Arc::clone(&self.ctx);
        let confirmed = blocking(move || -> x100_store::Result<()> {
            let read: Vec<Vec<InboxItemId>> = ctx
                .store
                .threads
                .unread_steers(&thread)?
                .into_iter()
                .filter(|steer| steer.lease == Some(lease) && steer.turn == Some(turn))
                .filter_map(|steer| match steer.body {
                    ItemBody::Input { text, inbox, .. } => {
                        let needle = text.trim();
                        let seen = !needle.is_empty()
                            && (raw.contains(needle) || redacted.contains(needle));
                        seen.then_some(inbox)
                    }
                    _ => None,
                })
                .collect();
            if read.is_empty() {
                return Ok(());
            }
            ctx.commit(|s, _| (steers_read(s, agent, lease, &read), ()))
        })
        .await;
        if let Err(e) = confirmed {
            eprintln!("x100: a steer {lease} read is not in the log: {e}");
        }
    }

    pub(super) async fn record_chunk(&self, chunk: Chunk) {
        let (ctx, lease) = (Arc::clone(&self.ctx), self.lease);
        if let Err(e) = blocking(move || ctx.store.terminals.append(lease, chunk)).await {
            eprintln!("x100: terminal of {lease}: {e}");
        }
    }

    pub(super) async fn on_output(
        &mut self,
        control: &ConnectionControl,
        out: ConnectionOutput,
        msgs: &mpsc::UnboundedSender<Msg>,
    ) -> Result<Option<Exit>, String> {
        if self.turn.as_ref().is_some_and(|t| !t.accepted)
            && self.handing_off.is_none()
            && out.accepts_prompt()
        {
            let (ctx, lease) = (Arc::clone(&self.ctx), self.lease);
            blocking(move || ctx.commit(|s, _| (super::prompt_accepted(s, lease), ())))
                .await
                .map_err(|e| format!("the log refused a connection's events: {e}"))?;
            if let Some(turn) = self.turn.as_mut() {
                turn.accepted = true;
            }
            if !matches!(out, ConnectionOutput::TurnEnded(_)) {
                self.steer(control).await;
            }
        }
        let spent = out.spent();
        let out = match out.entry(self.lease.run) {
            Ok(entry) => {
                let now = tokio::time::Instant::now();
                if let Some(entry) = self.streams.admit(entry, now) {
                    self.entered(entry, spent).await;
                }
                return Ok(None);
            }
            Err(out) => out,
        };
        match out {
            ConnectionOutput::SteerRefused { turn, items } => {
                if turn == self.turns && self.turn.is_some() {
                    self.shared
                        .desk
                        .steer_refused(&self.ctx, self.agent, self.lease, turn, items)
                        .await;
                }
            }
            ConnectionOutput::SteerReady(seq) => {
                if let Some(turn) = self.turn.as_mut().filter(|_| seq == self.turns) {
                    turn.steer_ready = true;
                    self.steer(control).await;
                }
            }
            ConnectionOutput::InputConfirmed(text) => self.confirm_steers(&text).await,
            ConnectionOutput::PermissionRequest(request) => {
                let at = (&self.shared, &self.ctx, self.agent, self.lease);
                let decision = admit::hook(at, &request).await;
                let _ = control.answer(request.id, decision).await;
            }
            ConnectionOutput::Context(fill) => {
                self.event(LeaseEvent::ContextReported(fill)).await?;
            }
            ConnectionOutput::BackgroundWork => {
                self.event(LeaseEvent::BackgroundWork).await?;
            }
            ConnectionOutput::Usage(windows) => {
                if let Some(harness) = self.grant.as_ref().map(|r| r.harness) {
                    let shared = Arc::clone(&self.shared);
                    blocking(move || route::usage_heard(&shared, harness, windows, None, None))
                        .await;
                }
            }
            ConnectionOutput::TurnEnded(TurnEnd::Completed) => {
                self.flush_streams().await;
                self.open.clear();
                if let Some((reason, _)) = self.handing_off {
                    return self.last_turn_ended(reason).await.map(Some);
                }
                self.finish_turn(control, msgs).await?;
            }
            ConnectionOutput::TurnEnded(TurnEnd::Interrupted) if self.interrupting => {
                self.flush_streams().await;
                self.interrupting = false;
                self.open.clear();
                self.turn_interrupted(msgs).await?;
            }
            ConnectionOutput::TurnEnded(TurnEnd::Interrupted) => {
                return Err("a turn was interrupted that nobody asked to interrupt".into());
            }
            ConnectionOutput::Compacted => {
                let item = self.build_item(Entry::of(ItemBody::Compaction {
                    detail: Some("compacted".into()),
                }));
                let (ctx, lease) = (Arc::clone(&self.ctx), self.lease);
                blocking(move || {
                    ctx.writer().append_with_items(
                        vec![(
                            Actor::Daemon,
                            ProjectEvent::Lease {
                                lease,
                                event: LeaseEvent::Compacted,
                            },
                        )],
                        item.into_iter().collect(),
                    )
                })
                .await
                .map_err(|e| format!("the log refused a connection's events: {e}"))?;
                let _ = msgs.send(Msg::Compacted {
                    agent: self.agent,
                    lease: self.lease,
                    task: self.task,
                });
            }
            ConnectionOutput::Terminal(chunk) => {
                if let Some(chunk) = self.screen.chunk(chunk) {
                    self.record_chunk(chunk).await;
                }
            }
            ConnectionOutput::Input(_) | ConnectionOutput::Failed(_) => {}
            other => eprintln!("x100: an output of {other:?} has no place in a thread"),
        }
        Ok(None)
    }

    pub(super) async fn flush_streams(&mut self) {
        for entry in self.streams.release() {
            self.entered(entry, None).await;
        }
    }

    pub(super) async fn entered(&mut self, entry: Entry, spent: Option<Spent>) {
        let at = self.ctx.clock.now();
        let streaming = entry.streaming;
        let own = entry.parent.is_none();
        let after = (own && follows(&entry.body, streaming)).then(|| entry.body.clone());
        match self.record(entry).await {
            Recorded::Duplicate => return,
            Recorded::Stored(row) if own => {
                let asks = self
                    .turn
                    .as_ref()
                    .is_some_and(|t| t.prose.asks_for_the_waits(&row));
                let waits = match asks {
                    true => self.read(ProjectState::lead_waits).await,
                    false => Vec::new(),
                };
                let before = self.turn.as_mut().and_then(|t| t.prose.saw(&row, &waits));
                self.say_before_a_wait(before).await;
            }
            Recorded::Stored(_) | Recorded::Failed => {}
        }
        if let Some(spent) = spent {
            self.charge(spent).await;
        }
        let Some(body) = after else {
            return;
        };
        match body {
            ItemBody::Text { text } => {
                if let Some(turn) = &mut self.turn {
                    turn.last_text = Some(self.shared.redactor.redact_str(&text));
                }
            }
            ItemBody::ToolCall { call, name, input } => {
                if self.turns > 0 {
                    self.calls.insert(call.clone(), (self.turns, self.acting));
                }
                self.open.push(Open {
                    id: call,
                    name,
                    input,
                    since: at,
                });
            }
            ItemBody::ToolResult {
                call,
                output,
                is_error,
            } => {
                self.answered(&call).await;
                if !is_error {
                    self.confirm_steers(&output).await;
                }
            }
            ItemBody::Command { call, command, .. } if streaming => {
                if !self.open.iter().any(|o| o.id == call) {
                    self.open.push(Open {
                        id: call,
                        name: "command".into(),
                        input: serde_json::json!({ "command": command }),
                        since: at,
                    });
                }
            }
            ItemBody::Command { call, .. } => self.answered(&call).await,
            _ => {}
        }
    }

    async fn answered(&mut self, call: &str) {
        let now = self.ctx.clock.now();
        let since = self.open.iter().find(|o| o.id == call).map(|o| o.since);
        self.open.retain(|o| o.id != call);
        let Some(since) = since.filter(|s| now.since(*s) > x100_router::DEFAULT_WARM) else {
            return;
        };
        if self.long_cache {
            return;
        }
        let (ctx, lease) = (Arc::clone(&self.ctx), self.lease);
        let told = blocking(move || {
            ctx.commit(|s, _| {
                let event = LeaseEvent::LongPause;
                let paused = s
                    .counts_long_pause(since)
                    .then_some((Actor::Daemon, ProjectEvent::Lease { lease, event }));
                (paused.into_iter().collect(), ())
            })
        })
        .await;
        if let Err(e) = told {
            eprintln!("x100: a long pause of {lease} is not in the log: {e}");
        }
    }

    pub(super) async fn say_what_was_cut_off(&mut self, notice: impl Fn(&str) -> bool) {
        let Some(turn) = &mut self.turn else {
            return;
        };
        let mut block = turn.prose.cut_off();
        block.words.retain(|w| !notice(&w.text));
        self.say(block).await;
    }

    pub(super) async fn say_what_waited(&mut self) {
        if !self.turn.as_ref().is_some_and(|t| t.prose.waits_open()) {
            return;
        }
        let waits = self.read(ProjectState::lead_waits).await;
        let before = self.turn.as_mut().and_then(|t| t.prose.waited(&waits));
        self.say_before_a_wait(before).await;
    }

    async fn say_before_a_wait(&mut self, before: Option<Block>) {
        if let Some(block) = before {
            self.say(block).await;
        }
    }

    async fn say(&mut self, block: Block) {
        if self.handing_off.is_some() || block.words.is_empty() {
            return;
        }
        let (ctx, agent, lease) = (Arc::clone(&self.ctx), self.agent, self.lease);
        let said = blocking(move || {
            ctx.commit(|s, clock| {
                let said = turns::lead_said(s, clock, agent, lease.run, block);
                (said.into_iter().collect(), ())
            })
        })
        .await;
        if let Err(e) = said {
            eprintln!("x100: what the project lead wrote in {lease} is not in its chat: {e}");
        }
    }

    pub(super) async fn charge(&mut self, spent: Spent) {
        if spent.usage.cache_write_long > 0 {
            self.observed_cache_ttl = Some(x100_router::LONG_CACHE_LIFETIME);
        }
        if self.grant.is_none() {
            return;
        }
        let (ctx, lease, agent) = (Arc::clone(&self.ctx), self.lease, self.agent);
        let charged = blocking(move || {
            ctx.commit(|s, clock| {
                let events =
                    route::charged(s, clock, lease, agent, spent.usage, spent.cost, spent.basis);
                (events, ())
            })
        })
        .await;
        if let Err(e) = charged {
            eprintln!("x100: charge for {}: {e}", self.lease);
        }
    }
}

fn steers_read(
    s: &ProjectState,
    agent: AgentId,
    lease: Lease,
    read: &[Vec<InboxItemId>],
) -> Events {
    let Some(a) = s.agent(agent) else {
        return Vec::new();
    };
    let unread: Vec<InboxItemId> = a.inbox.unread_steers(lease).collect();
    read.iter()
        .filter(|items| !items.is_empty() && items.iter().all(|i| unread.contains(i)))
        .map(|items| {
            let event = LeaseEvent::SteerRead {
                items: items.clone(),
            };
            (Actor::Daemon, ProjectEvent::Lease { lease, event })
        })
        .collect()
}
