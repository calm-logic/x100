use std::sync::Arc;
use std::time::Duration;

use x100_core::comment::Target;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, InboxItemId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::message::Route;
use x100_core::party::{Actor, Party};
use x100_core::run::{Lease, LeaseEvent};
use x100_core::thread::{InputKind, ItemBody, NewThreadItem, ReadState, ThreadKey, steer_item_id};

use super::{Desk, Ticket, fence};
use crate::ctx::ProjectCtx;
use crate::store::blocking;
use crate::tools::STOP_HERE;
use crate::{Shared, pack};

pub const HOLD: Duration = Duration::from_secs(240);

pub(crate) const IDLE_LIMIT: Duration = Duration::from_secs(30 * 60);

const LOOK_EVERY: Duration = Duration::from_secs(1);

pub(crate) const CARRY_ON: &str = "This is what reached your inbox while you waited. Deal \
     with it now, then `report` or `wait` again.";

pub(crate) const NOTHING_YET: &str = "Nothing has reached your inbox yet. Write nothing, and \
     call `wait` again to keep waiting: it resumes the wait you have.";

pub(crate) const OVER_SHARE: &str = "Your context is past the share of its window x100 keeps it \
     under. Stop here: make no more tool calls and write nothing more. Your wait stays open, \
     whatever reaches your inbox wakes you, and before that x100 compacts your context or gives \
     your work to a new connection.";

pub(crate) const STEER: &str = "STEER (act on this now):";

enum Held {
    Arrived(String),
    NothingYet,
    EndTurn,
    OverShare,
}

pub(super) fn answers_now(reply: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(reply)
        .is_ok_and(|v| v.get("over").is_some() && v.get("next").is_none())
}

impl Desk {
    pub(super) fn holds(
        &self,
        shared: Option<&Arc<Shared>>,
        ctx: &ProjectCtx,
        lease: Lease,
    ) -> bool {
        let Some(shared) = shared else {
            return false;
        };
        if shared.serial || shared.draining.load(std::sync::atomic::Ordering::SeqCst) {
            return false;
        }
        let harness = ctx
            .store
            .log
            .with_state(|s| s.lease(lease).map(|d| d.grant.harness));
        harness
            .and_then(|h| shared.harness(h))
            .is_some_and(|h| h.supports().holds_calls)
    }

    pub(super) async fn hold(&self, ticket: &Ticket, reply: String) -> String {
        let (ctx, lease) = (Arc::clone(&ticket.ctx), ticket.lease);
        let Some((agent, task, turn)) = ctx.store.log.with_state(|s| {
            let agent = fence(s, lease).ok()?;
            let d = s.lease(lease)?;
            Some((agent, d.run.task, d.turns))
        }) else {
            return reply;
        };
        let Ok(mut follow) = ctx.store.log.follow_after(ctx.store.log.last()) else {
            return reply;
        };
        let shared = self.shared.get().and_then(std::sync::Weak::upgrade);
        let hold = shared.as_ref().map_or(HOLD, |s| s.wait_hold);
        let share = shared.map(|s| (s.settings)().retire_at_context);
        let until = ctx.clock.now() + hold;
        let mut look = tokio::time::interval(LOOK_EVERY);
        let held = loop {
            let past = share.is_some_and(|share| {
                ctx.store.log.with_state(|s| {
                    s.lease(lease)
                        .and_then(|d| d.context)
                        .is_some_and(|fill| fill.past(share))
                })
            });
            if past {
                break Held::OverShare;
            }
            if ctx
                .store
                .log
                .with_state(|s| something_is_for_another_turn(s, agent))
            {
                break Held::EndTurn;
            }
            match self
                .take(&ctx, (agent, lease, turn), task, Take::Everything)
                .await
            {
                Some(Ok(text)) => break Held::Arrived(text),
                Some(Err(())) => break Held::EndTurn,
                None => {}
            }
            let running = ctx.store.log.with_state(|s| {
                s.lease(lease).is_some_and(|d| {
                    d.state == x100_core::run::LeaseState::Running && d.turns == turn
                })
            });
            let draining = self
                .shared
                .get()
                .and_then(std::sync::Weak::upgrade)
                .is_some_and(|s| s.draining.load(std::sync::atomic::Ordering::SeqCst));
            if self.closed(lease) || !running || draining {
                break Held::EndTurn;
            }
            if ctx.clock.now() >= until {
                break Held::NothingYet;
            }
            tokio::select! {
                event = follow.recv() => if event.is_none() {
                    break Held::EndTurn;
                },
                _ = look.tick() => {}
            }
        };
        let (next, arrived) = match held {
            Held::Arrived(text) => {
                self.waited(lease, None);
                (CARRY_ON, Some(text))
            }
            Held::NothingYet if self.waited(lease, Some(hold)) >= IDLE_LIMIT => (STOP_HERE, None),
            Held::NothingYet => (NOTHING_YET, None),
            Held::EndTurn => (STOP_HERE, None),
            Held::OverShare => (OVER_SHARE, None),
        };
        let mut answer = match serde_json::from_str::<serde_json::Value>(&reply) {
            Ok(serde_json::Value::Object(m)) => m,
            _ => serde_json::Map::new(),
        };
        if let Some(text) = arrived {
            answer.insert("arrived".into(), text.into());
        }
        answer.insert("next".into(), next.into());
        serde_json::Value::Object(answer).to_string()
    }

    pub(super) async fn steer(&self, ticket: &Ticket, reply: String) -> String {
        let (ctx, lease) = (Arc::clone(&ticket.ctx), ticket.lease);
        let Some((agent, task, turn)) = ctx.store.log.with_state(|s| {
            let agent = fence(s, lease).ok()?;
            let d = s.lease(lease)?;
            Some((agent, d.run.task, d.turns))
        }) else {
            return reply;
        };
        match self
            .take(&ctx, (agent, lease, turn), task, Take::Steers)
            .await
        {
            Some(Ok(text)) => format!("{reply}\n\n{STEER}\n{text}"),
            _ => reply,
        }
    }

    pub(super) fn closed(&self, lease: Lease) -> bool {
        self.passes
            .lock()
            .expect("desk lock")
            .get(&lease)
            .is_none_or(|p| p.closed)
    }

    fn waited(&self, lease: Lease, more: Option<Duration>) -> Duration {
        let mut passes = self.passes.lock().expect("desk lock");
        let Some(pass) = passes.get_mut(&lease) else {
            return Duration::ZERO;
        };
        pass.idle = match more {
            Some(more) => pass.idle + more,
            None => Duration::ZERO,
        };
        pass.idle
    }

    async fn take(
        &self,
        ctx: &Arc<ProjectCtx>,
        (agent, lease, turn): (AgentId, Lease, u32),
        task: Option<TaskId>,
        which: Take,
    ) -> Option<Result<String, ()>> {
        let pick = move |s: &ProjectState| -> Vec<InboxItemId> {
            let running = s
                .lease(lease)
                .is_some_and(|d| d.state == x100_core::run::LeaseState::Running && d.turns == turn);
            if !running || s.is_paused() {
                return Vec::new();
            }
            let Some(a) = s.agent(agent) else {
                return Vec::new();
            };
            if which == Take::Everything && !a.inbox.has_waking_item() {
                return Vec::new();
            }
            let waiting = a.inbox.waiting();
            let wanted = waiting
                .filter(|i| which == Take::Everything || is_steer(s, agent, a.items.get(i)))
                .collect();
            s.taken_in_a_turn(agent, wanted)
        };
        let items = ctx.store.log.with_state(pick);
        if items.is_empty() {
            return None;
        }
        let ready_ctx = Arc::clone(ctx);
        let wanted = items.clone();
        let ready = blocking(move || {
            crate::connection::ready_for(&ready_ctx, agent, lease.run, task, &wanted)
        })
        .await;
        let Ok(ready) = ready else {
            return Some(Err(()));
        };
        let give_ctx = Arc::clone(ctx);
        let Some(redactor) = self
            .shared
            .get()
            .and_then(std::sync::Weak::upgrade)
            .map(|s| s.redactor.clone())
        else {
            eprintln!(
                "x100: input for connection {lease} is not stored: nothing can clear it of credential values"
            );
            return Some(Err(()));
        };
        let given = blocking(move || {
            give_ctx.commit_with_items(|s, clock| {
                let still: Vec<InboxItemId> =
                    pick(s).into_iter().filter(|i| items.contains(i)).collect();
                if still.is_empty() {
                    return (Vec::new(), Vec::new(), None);
                }
                let text = pack::turn_input(s, agent, task, &still, &ready.notes);
                let acting = s.acting_now(lease).or(task);
                let stored_text = redactor.redact_str(&text);
                let first_id = still[0];
                let (kind, read_state, source, via) = match which {
                    Take::Everything => (
                        InputKind::WaitResult,
                        None,
                        format!("x100:{lease}:wait:{first_id}"),
                        x100_core::run::Via::Wait,
                    ),
                    Take::Steers => (
                        InputKind::Steer,
                        Some(ReadState::Unread),
                        steer_item_id(lease, first_id),
                        x100_core::run::Via::Steer,
                    ),
                };
                let mut item = NewThreadItem::for_run(
                    &ThreadKey::run(agent, lease.run),
                    lease,
                    lease.run,
                    source,
                    clock.now(),
                    ItemBody::Input {
                        kind,
                        text: stored_text,
                        inbox: still.clone(),
                    },
                );
                item.task_id = acting;
                item.turn = (turn > 0).then_some(turn);
                item.read_state = read_state;
                let mut events: Vec<(Actor, ProjectEvent)> = ready
                    .events
                    .into_iter()
                    .map(|e| (Actor::Daemon, e))
                    .collect();
                events.push((
                    Actor::Daemon,
                    ProjectEvent::Lease {
                        lease,
                        event: LeaseEvent::ItemsGiven { given: still, via },
                    },
                ));
                events.extend(s.starts_on_given(lease).map(|task| {
                    let event = x100_core::task::TaskEvent::Started;
                    (Actor::Daemon, ProjectEvent::Task { task, event })
                }));
                (events, vec![item], Some(text))
            })
        })
        .await;
        match given {
            Ok(Some(text)) => Some(Ok(text)),
            Ok(None) => None,
            Err(e) => {
                eprintln!("x100: {lease} could not be given what arrived: {e}");
                None
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Take {
    Everything,
    Steers,
}

fn something_is_for_another_turn(s: &ProjectState, agent: AgentId) -> bool {
    let Some(a) = s.agent(agent).filter(|_| !s.is_paused()) else {
        return false;
    };
    let waking: Vec<InboxItemId> = a.inbox.waiting().filter(|i| a.inbox.wakes(*i)).collect();
    s.taken_in_a_turn(agent, waking.clone()) != waking
}

fn is_steer(s: &ProjectState, agent: AgentId, item: Option<&InboxItem>) -> bool {
    if let Some(InboxItem::Message { message }) = item {
        return s.message(*message).is_some_and(|m| match m.message.route {
            Route::BuilderToAgent { to } => to == agent,
            Route::Between { from, to } => {
                to == agent && from != agent && s.descends_from(agent, from)
            }
            _ => false,
        });
    }
    let Some(InboxItem::Comment { on, comment }) = item else {
        return false;
    };
    let Target::Task(task) = on else {
        return false;
    };
    let assigned = s
        .task(*task)
        .and_then(|t| t.state.assignment())
        .is_some_and(|a| a.assignee == agent);
    if !assigned {
        return false;
    }
    let supervisor = s.parent_of(agent).map_or(Party::Builder, Party::Agent);
    s.thread(on.clone())
        .and_then(|thread| {
            thread
                .iter()
                .find_map(|e| e.comment().filter(|c| c.id == *comment).map(|c| c.by))
        })
        .is_some_and(|by| by == supervisor || by == Party::Builder)
}
