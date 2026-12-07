use std::sync::Arc;

use tokio::sync::mpsc;
use x100_core::driver::DriverEvent;
use x100_core::event::ProjectEvent;
use x100_core::id::AgentId;
use x100_core::party::Actor;
use x100_core::terminal::Chunk;
use x100_core::thread::{InputKind, ItemBody, NewThreadItem, ThreadKey};
use x100_harness::{ConnectionControl, ConnectionOutput, Entry, Spent, TurnEnd};
use x100_store::UpsertOutcome;

use crate::admit;
use crate::project::Msg;
use crate::redact;
use crate::route;
use crate::store::blocking;

use super::{Actor_, Exit, Open, Recorded, scrub_environment_request};

fn item_author(agent: AgentId, body: &ItemBody) -> String {
    match body {
        ItemBody::Input {
            kind: InputKind::Builder,
            ..
        } => "builder".into(),
        ItemBody::Input { .. }
        | ItemBody::Action { .. }
        | ItemBody::Compaction { .. }
        | ItemBody::DriverStarted { .. }
        | ItemBody::ModelChange { .. }
        | ItemBody::Warning { .. }
        | ItemBody::Error { .. }
        | ItemBody::CaptureGap { .. }
        | ItemBody::Usage { .. }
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
        format!("x100:{}:{}", self.driver, self.seq)
    }

    pub(super) fn build_item(&mut self, mut entry: Entry) -> Option<NewThreadItem> {
        scrub_environment_request(&mut entry.body);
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
        let (agent, driver, run, at) = (self.agent, self.driver, self.run, self.ctx.clock.now());
        let mut item = entry.item(agent, driver, run, at, || self.next_item_id());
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
        match blocking(move || ctx.store.threads.upsert(item)).await {
            Ok((UpsertOutcome::Duplicate(_), _)) => Recorded::Duplicate,
            Ok(_) => Recorded::Stored,
            Err(e) => {
                eprintln!("x100: thread of {}: {e}", self.agent);
                Recorded::Failed
            }
        }
    }

    pub(super) async fn confirm_steers(&self, confirmed_text: &str) {
        if confirmed_text.is_empty() {
            return;
        }
        let thread = ThreadKey::driver(self.agent, self.driver).to_string();
        let raw = confirmed_text.to_owned();
        let redacted = self.shared.redactor.redact_str(confirmed_text);
        let ctx = Arc::clone(&self.ctx);
        let _ = blocking(move || -> x100_store::Result<()> {
            let unread = ctx.store.threads.unread_steers(&thread)?;
            for steer in unread {
                let ItemBody::Input { text, .. } = &steer.body else {
                    continue;
                };
                let needle = text.trim();
                if !needle.is_empty() && (raw.contains(needle) || redacted.contains(needle)) {
                    ctx.store.threads.mark_steer_read(&thread, &steer.item_id)?;
                }
            }
            Ok(())
        })
        .await;
    }

    pub(super) async fn record_chunk(&self, chunk: Chunk) {
        let (ctx, driver) = (Arc::clone(&self.ctx), self.driver);
        if let Err(e) = blocking(move || ctx.store.terminals.append(driver, chunk)).await {
            eprintln!("x100: terminal of {driver}: {e}");
        }
    }

    pub(super) async fn on_output(
        &mut self,
        control: &ConnectionControl,
        out: ConnectionOutput,
        msgs: &mpsc::UnboundedSender<Msg>,
    ) -> Result<Option<Exit>, String> {
        let spent = out.spent();
        let out = match out.entry(self.run) {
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
            ConnectionOutput::InputConfirmed(text) => self.confirm_steers(&text).await,
            ConnectionOutput::PermissionRequest(request) => {
                let at = (&self.shared, &self.ctx, self.agent, self.driver);
                let decision = admit::hook(at, &request).await;
                let _ = control.answer(request.id, decision).await;
            }
            ConnectionOutput::Context(fill) => {
                self.event(DriverEvent::ContextReported(fill)).await?;
            }
            ConnectionOutput::Usage(windows) => {
                if let Some(harness) = self.record.as_ref().map(|r| r.harness) {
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
                let (ctx, driver) = (Arc::clone(&self.ctx), self.driver);
                blocking(move || {
                    ctx.writer().append_with_items(
                        vec![(
                            Actor::Daemon,
                            ProjectEvent::Driver {
                                driver,
                                event: DriverEvent::Compacted,
                            },
                        )],
                        item.into_iter().collect(),
                    )
                })
                .await
                .map_err(|e| format!("the log refused a driver's events: {e}"))?;
                let _ = msgs.send(Msg::Compacted {
                    agent: self.agent,
                    driver: self.driver,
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
        let streaming = entry.streaming;
        let after =
            (entry.parent.is_none() && follows(&entry.body, streaming)).then(|| entry.body.clone());
        if self.record(entry).await == Recorded::Duplicate {
            return;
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
                });
            }
            ItemBody::ToolResult {
                call,
                output,
                is_error,
            } => {
                self.open.retain(|o| o.id != call);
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
                    });
                }
            }
            ItemBody::Command { call, .. } => self.open.retain(|o| o.id != call),
            _ => {}
        }
    }

    pub(super) async fn charge(&mut self, spent: Spent) {
        if spent.usage.cache_write_long > 0 {
            self.observed_cache_ttl = Some(x100_router::LONG_CACHE_LIFETIME);
        }
        let Some(record) = self.record.clone() else {
            return;
        };
        let ctx = Arc::clone(&self.ctx);
        let charged = blocking(move || {
            ctx.commit(|s, clock| {
                let events =
                    route::charged(s, clock, &record, spent.usage, spent.cost, spent.basis);
                (events, ())
            })
        })
        .await;
        if let Err(e) = charged {
            eprintln!("x100: charge for {}: {e}", self.driver);
        }
    }
}
