use std::sync::Arc;

use tokio::sync::mpsc;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, InboxItemId};
use x100_core::inbox::InboxItem;
use x100_core::message::Route;
use x100_core::party::{Actor, Party};
use x100_core::run::{LeaseEvent, OverShare};
use x100_core::thread::{InputKind, ItemBody, NewThreadItem, ThreadKey, TurnEnd as Ended};
use x100_harness::{ConnectionControl, Entry};

use crate::branches::Ready;
use crate::pack;
use crate::project::Msg;
use crate::route;
use crate::store::blocking;
use crate::turns;

use super::{Actor_, Turn, end};

fn input_kind_for(state: &ProjectState, agent: AgentId, items: &[InboxItemId]) -> InputKind {
    if items.is_empty() {
        return InputKind::Delivery;
    }
    let Some(a) = state.agent(agent) else {
        return InputKind::Delivery;
    };
    let all_builder = items.iter().all(|id| match a.items.get(id) {
        Some(InboxItem::Message { message }) => state
            .message(*message)
            .is_some_and(|m| matches!(m.message.route, Route::BuilderToAgent { .. })),
        Some(InboxItem::Comment { on, comment }) => state.thread(on.clone()).is_some_and(|t| {
            t.iter().any(|e| {
                e.comment()
                    .is_some_and(|c| c.id == *comment && c.by == Party::Builder)
            })
        }),
        _ => false,
    });
    if all_builder {
        InputKind::Builder
    } else {
        InputKind::Delivery
    }
}

impl Actor_ {
    pub(super) async fn begin_turn(
        &mut self,
        control: &ConnectionControl,
        items: Vec<InboxItemId>,
        ready: Ready,
    ) -> Result<(), String> {
        let (agent, lease, task, mut notes) = (self.agent, self.lease, self.task, ready.notes);
        let build_cap = (self.shared.settings)().build_output_cap;
        let measured = self
            .read(move |s| {
                s.agent(agent)
                    .and_then(|a| a.build_output.clone())
                    .filter(|o| o.over(build_cap).is_some())
            })
            .await;
        if let Some(mut output) = measured {
            let note = blocking(move || {
                output
                    .dirs
                    .retain(|d| crate::buildout::is_cargo_target(&d.path));
                output.over(build_cap)
            })
            .await;
            notes.extend(note);
        }
        let window = self.window();
        let cap = self.too_long.and_then(|t| t.caps(window)).map(|c| c.turns);
        let budget = pack::turn_budget(window, cap);
        let (text, items, waits_before, owed_look_before, kind) = self
            .read(move |s| {
                let items = s.taken_at_a_start(agent, items);
                let (text, given) = pack::turn_input_within(s, agent, task, &items, &notes, budget);
                let kind = input_kind_for(s, agent, &given);
                let owed_look = task.is_some_and(|t| s.owes_a_look(agent, t));
                (text, given, turns::waits_opened(s, lease), owed_look, kind)
            })
            .await;
        self.prompt.turns += text.len();
        let turn_num = self.turns + 1;
        let pending_initial = self.pending_initial.clone();
        let stored_text = self.shared.redactor.redact_str(&text);
        let stored_initial = pending_initial
            .as_deref()
            .map(|i| self.shared.redactor.redact_str(i));
        let (ctx, lease, refreshed) = (Arc::clone(&self.ctx), self.lease, ready.events);
        let given = items.clone();
        let acting = blocking(move || {
            ctx.commit_with_items(|s, clock| {
                let events = turns::started(s, lease, given.clone(), refreshed);
                let current = s.agent(agent).and_then(|a| a.open_tasks.last().copied());
                let acting = x100_core::run::acts_for(task, current);
                let key = ThreadKey::run(agent, lease.run);
                let now = clock.now();
                let mut thread_items = Vec::new();
                let mut start_item = NewThreadItem::for_run(
                    &key,
                    lease,
                    lease.run,
                    format!("x100:{lease}:turn:{turn_num}:start"),
                    now,
                    ItemBody::TurnStarted,
                );
                start_item.task_id = acting;
                start_item.turn = Some(turn_num);
                thread_items.push(start_item);
                if let Some(init) = stored_initial {
                    let mut init_item = NewThreadItem::for_run(
                        &key,
                        lease,
                        lease.run,
                        format!("x100:{lease}:turn:{turn_num}:initial_context"),
                        now,
                        ItemBody::Input {
                            kind: InputKind::InitialContext,
                            text: init,
                            inbox: Vec::new(),
                        },
                    );
                    init_item.task_id = acting;
                    init_item.turn = Some(turn_num);
                    thread_items.push(init_item);
                }
                let mut input_item = NewThreadItem::for_run(
                    &key,
                    lease,
                    lease.run,
                    format!("x100:{lease}:turn:{turn_num}:input"),
                    now,
                    ItemBody::Input {
                        kind,
                        text: stored_text,
                        inbox: given,
                    },
                );
                input_item.task_id = acting;
                input_item.turn = Some(turn_num);
                input_item.author = if kind == InputKind::Builder {
                    "builder".into()
                } else {
                    "daemon".into()
                };
                thread_items.push(input_item);
                (events, thread_items, acting)
            })
        })
        .await
        .map_err(|e| format!("the log refused the start of a turn: {e}"))?;
        self.pending_initial = None;
        self.turn = Some(Turn {
            given: items,
            waits_before,
            owed_look_before,
            last_text: None,
            prose: Default::default(),
            accepted: false,
            steer_ready: false,
        });
        self.turns = turn_num;
        self.acting = acting;
        let _ = control.turn(text).await;
        Ok(())
    }

    pub(super) async fn turn_interrupted(
        &mut self,
        msgs: &mpsc::UnboundedSender<Msg>,
    ) -> Result<(), String> {
        self.say_what_was_cut_off(|_| false).await;
        if self.turn.take().is_none() {
            return Ok(());
        }
        let ended_item = self.build_item(Entry::of(ItemBody::TurnEnded {
            how: Ended::Interrupted,
        }));
        let (ctx, lease) = (Arc::clone(&self.ctx), self.lease);
        let lifetime = self
            .observed_cache_ttl
            .map_or(x100_router::DEFAULT_WARM, |o| {
                x100_router::DEFAULT_WARM.max(o)
            });
        let until = blocking(move || {
            ctx.commit_with_items(|s, clock| {
                let (told, notes) = turns::steers_unread(s, clock, lease);
                let until = clock.now() + lifetime;
                let job = x100_core::job::Job {
                    id: crate::ids::new_id(clock, x100_core::id::JobId::new),
                    when: x100_core::job::Schedule::Once { at: until },
                    does: x100_core::job::ProjectJob::Routine(
                        x100_core::job::ProjectRoutine::EndWarmPeriod { lease },
                    ),
                };
                let mut events = vec![
                    (
                        Actor::Daemon,
                        ProjectEvent::Lease {
                            lease,
                            event: LeaseEvent::TurnInterrupted,
                        },
                    ),
                    (Actor::Daemon, ProjectEvent::JobScheduled(job)),
                ];
                events.extend(told);
                let items = ended_item.into_iter().chain(notes).collect();
                (events, items, until)
            })
        })
        .await
        .map_err(|e| format!("the log refused the stop of a turn: {e}"))?;
        self.notify_turn_ended(msgs, turns::After::Warm { until })
            .await;
        Ok(())
    }

    async fn notify_turn_ended(&self, msgs: &mpsc::UnboundedSender<Msg>, after: turns::After) {
        #[cfg(feature = "testing")]
        self.shared.testing.before_turn_end_notice(self.agent).await;
        let _ = msgs.send(Msg::TurnEnded {
            agent: self.agent,
            lease: self.lease,
            task: self.task,
            after,
        });
    }

    pub(super) async fn compact(
        &mut self,
        control: &ConnectionControl,
        over: Option<OverShare>,
    ) -> Result<(), String> {
        let lease = self.lease;
        let events = over
            .map(LeaseEvent::OverShare)
            .into_iter()
            .chain([LeaseEvent::CompactionStarted])
            .map(|event| (Actor::Daemon, ProjectEvent::Lease { lease, event }))
            .collect();
        self.append(events).await?;
        control
            .compact()
            .await
            .map_err(|e| format!("the connection would not compact: {e}"))
    }

    pub(super) async fn finish_turn(
        &mut self,
        control: &ConnectionControl,
        msgs: &mpsc::UnboundedSender<Msg>,
    ) -> Result<(), String> {
        let Some(mut turn) = self.turn.take() else {
            return Ok(());
        };
        let run = self.lease.run;
        if self
            .ctx
            .store
            .log
            .with_state(|s| s.run(run).is_some_and(|r| !r.is_open()))
        {
            self.reap().await;
        }
        let ended_item = self.build_item(Entry::of(ItemBody::TurnEnded {
            how: Ended::Completed,
        }));
        let (ctx, agent, lease, task) = (Arc::clone(&self.ctx), self.agent, self.lease, self.task);
        let shared = Arc::clone(&self.shared);
        let waits = if turn.prose.waits_open() {
            self.read(ProjectState::lead_waits).await
        } else {
            Vec::new()
        };
        let mut close = turns::Close {
            agent,
            lease,
            grant: self.grant.clone(),
            carried: self.carried.clone(),
            given: turn.given,
            waits_before: turn.waits_before,
            owed_look_before: turn.owed_look_before,
            last_text: turn.last_text,
            last_block: turn.prose.ended(&waits),
            checkpoint: None,
            limit: (self.shared.settings)().turns_without_progress,
            observed_cache_ttl: self.observed_cache_ttl,
        };
        let harness = self.grant.as_ref().map(|r| r.harness);
        let after = blocking(move || {
            if let Some(harness) = harness {
                route::turn_completed(&shared, harness);
            }
            close.given = ctx.store.log.with_state(|s| {
                let Some(a) = s.agent(agent) else {
                    return Vec::new();
                };
                let unread: Vec<_> = a.inbox.unread_steers(lease).collect();
                a.inbox
                    .held_by(lease)
                    .filter(|i| !unread.contains(i))
                    .collect()
            });
            close.checkpoint = end::checkpoint(&ctx, agent, (lease.run, task));
            let saved = if ctx.store.log.with_state(|s| turns::gives_up(s, &close)) {
                end::save_work(&ctx, agent, lease)
            } else {
                Vec::new()
            };
            ctx.commit_with_items(|s, clock| {
                let (told, notes) = turns::steers_unread(s, clock, lease);
                let (closed, after) = turns::close(&shared, s, clock, close);
                let mut events = saved;
                events.extend(closed);
                events.extend(told);
                let items = ended_item.into_iter().chain(notes).collect();
                (events, items, after)
            })
        })
        .await
        .map_err(|e| format!("the log refused the end of a turn: {e}"))?;
        self.ended = after == turns::After::Retired;
        self.notify_turn_ended(msgs, after).await;
        if let turns::After::HandOff(reason) = after {
            self.last_turn(control, reason).await;
        }
        Ok(())
    }
}
