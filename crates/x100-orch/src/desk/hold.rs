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
use x100_core::stuck::StuckWork;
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

pub(crate) const COMES_WITH_THIS: &str = "A message for you comes with this result. Deal with it \
     now, then `report` or `wait` again.";

pub(crate) const NOTHING_YET: &str = "Nothing has reached your inbox yet. Write nothing, and \
     call `wait` again to keep waiting: it resumes the wait you have.";

pub(crate) const OVER_SHARE: &str = "Your context is past the share of its window x100 keeps it \
     under. Stop here: make no more tool calls and write nothing more. Your wait stays open, \
     whatever reaches your inbox wakes you, and before that x100 compacts your context or gives \
     your work to a new connection.";

pub(crate) const STEER: &str = "STEER (act on this now):";

pub(crate) struct Delivery {
    pub items: Vec<InboxItemId>,
    pub text: String,
}

enum Held {
    Arrived(String),
    ComesWithThis,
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
        let mut looks = 0;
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
                .with_state(|s| something_is_for_another_turn(s, agent, lease))
            {
                break Held::EndTurn;
            }
            let refused = self.refused_for_tool(ticket, agent, turn);
            if !refused.is_empty() {
                break Held::Arrived(refused);
            }
            match self
                .take(&ctx, (agent, lease, turn), task, Take::Everything)
                .await
            {
                Some(Ok(delivery)) => break Held::Arrived(delivery.text),
                Some(Err(())) => break Held::EndTurn,
                None => {}
            }
            if looks > 1 && self.lets_a_steer_through(&ctx, agent, lease) {
                break Held::ComesWithThis;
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
                _ = look.tick() => looks += 1,
            }
        };
        let (next, arrived) = match held {
            Held::Arrived(text) => {
                self.waited(lease, None);
                (CARRY_ON, Some(text))
            }
            Held::ComesWithThis => {
                self.waited(lease, None);
                (COMES_WITH_THIS, None)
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
        let Some((agent, turn)) = ctx.store.log.with_state(|s| {
            let agent = fence(s, lease).ok()?;
            Some((agent, s.lease(lease)?.turns))
        }) else {
            return reply;
        };
        let mut reply = reply;
        if let Some(delivery) = self.take_steers(&ctx, agent, lease, turn).await {
            reply.push_str(&format!("\n\n{}", delivery.text));
        }
        let refused = self.refused_for_tool(ticket, agent, turn);
        if !refused.is_empty() {
            reply.push_str("\n\n");
            reply.push_str(&refused);
        }
        reply
    }

    fn lets_a_steer_through(&self, ctx: &ProjectCtx, agent: AgentId, lease: Lease) -> bool {
        let unread: Vec<InboxItemId> = ctx.store.log.with_state(|s| {
            s.agent(agent)
                .map(|a| a.inbox.unread_steers(lease).collect())
                .unwrap_or_default()
        });
        let mut passes = self.passes.lock().expect("desk lock");
        let Some(pass) = passes.get_mut(&lease) else {
            return false;
        };
        let new = unread.iter().any(|i| !pass.let_through.contains(i));
        pass.let_through = unread;
        new
    }

    fn refused_for_tool(&self, ticket: &Ticket, agent: AgentId, turn: u32) -> String {
        let ctx = &ticket.ctx;
        let lease = ticket.lease;
        let mut texts = Vec::new();
        ctx.store.log.with_state(|s| {
            let Some(d) = running(s, agent, lease, turn) else {
                return;
            };
            let Some(a) = s.agent(agent) else { return };
            let mut passes = self.passes.lock().expect("desk lock");
            let Some(pass) = passes
                .get_mut(&lease)
                .filter(|p| !p.closed && (ticket.waiting || p.waits == 0))
            else {
                return;
            };
            for (seq, delivery) in pass.refused_steers.drain(..) {
                let items = delivery.items;
                if seq == turn
                    && items.iter().all(|id| {
                        a.inbox.unread_steers(lease).any(|i| i == *id)
                            && is_steer(s, agent, d.task, a.items.get(id))
                    })
                    && s.taken_in_a_turn(agent, items.clone()) == items
                {
                    texts.push(format!("{STEER}\n{}", delivery.text));
                }
            }
        });
        texts.join("\n\n")
    }

    pub(crate) async fn steer_refused(
        &self,
        ctx: &Arc<ProjectCtx>,
        agent: AgentId,
        lease: Lease,
        turn: u32,
        items: Vec<InboxItemId>,
    ) {
        let ctx = Arc::clone(ctx);
        let thread = ThreadKey::run(agent, lease.run).to_string();
        let rows = blocking(move || ctx.store.threads.unread_steers(&thread)).await;
        let rows = match rows {
            Ok(rows) => rows,
            Err(e) => {
                eprintln!("x100: could not look up the steer {lease} refused: {e}");
                return;
            }
        };
        let Some(text) = rows
            .into_iter()
            .filter(|row| row.lease == Some(lease) && row.turn == Some(turn))
            .find_map(|row| match row.body {
                ItemBody::Input {
                    kind: InputKind::Steer,
                    text,
                    inbox,
                } if inbox == items => Some(text),
                _ => None,
            })
        else {
            return;
        };
        let mut passes = self.passes.lock().expect("desk lock");
        if let Some(pass) = passes.get_mut(&lease).filter(|p| !p.closed) {
            pass.refused_steers.push((turn, Delivery { items, text }));
        }
    }

    pub(crate) async fn take_steers(
        &self,
        ctx: &Arc<ProjectCtx>,
        agent: AgentId,
        lease: Lease,
        turn: u32,
    ) -> Option<Delivery> {
        if self
            .passes
            .lock()
            .expect("desk lock")
            .get(&lease)
            .is_none_or(|pass| pass.closed || pass.waits > 0)
        {
            return None;
        }
        let mut delivery = self
            .take(ctx, (agent, lease, turn), None, Take::Steers)
            .await?
            .ok()?;
        delivery.text = format!("{STEER}\n{}", delivery.text);
        Some(delivery)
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
    ) -> Option<Result<Delivery, ()>> {
        let pick = move |s: &ProjectState| which.pick(s, agent, lease, turn);
        let items = ctx.store.log.with_state(pick);
        if items.is_empty() {
            return None;
        }
        let ready = match which {
            Take::Steers => crate::branches::Ready::default(),
            Take::Everything => {
                let ready_ctx = Arc::clone(ctx);
                let wanted = items.clone();
                let ready = blocking(move || {
                    crate::connection::ready_for(&ready_ctx, agent, lease.run, task, &wanted)
                })
                .await;
                let Ok(ready) = ready else {
                    return Some(Err(()));
                };
                ready
            }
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
                let (acting, started_for) = match which {
                    Take::Everything => (s.acting_now(lease).or(task), task),
                    Take::Steers => {
                        let active = s.lease(lease).and_then(|d| d.task);
                        (active, active)
                    }
                };
                let text = pack::turn_input(s, agent, started_for, &still, &ready.notes);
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
                        event: LeaseEvent::ItemsGiven {
                            given: still.clone(),
                            via,
                        },
                    },
                ));
                if which == Take::Everything
                    && let Some(task) = s.starts_on_given(lease)
                {
                    let event = x100_core::task::TaskEvent::Started;
                    events.push((Actor::Daemon, ProjectEvent::Task { task, event }));
                }
                (events, vec![item], Some(Delivery { items: still, text }))
            })
        })
        .await;
        match given {
            Ok(Some(delivery)) => Some(Ok(delivery)),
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

fn running(
    s: &ProjectState,
    agent: AgentId,
    lease: Lease,
    turn: u32,
) -> Option<&x100_core::fold::LeaseRecord> {
    let d = s.lease(lease)?;
    (d.state == x100_core::run::LeaseState::Running
        && d.turns == turn
        && !needs_handoff(s, d)
        && !s.is_paused()
        && fence(s, lease) == Ok(agent)
        && s.run(lease.run)?.is_open())
    .then_some(d)
}

impl Take {
    fn pick(self, s: &ProjectState, agent: AgentId, lease: Lease, turn: u32) -> Vec<InboxItemId> {
        let Some(d) = running(s, agent, lease, turn) else {
            return Vec::new();
        };
        let Some(a) = s.agent(agent) else {
            return Vec::new();
        };
        if self == Take::Everything && !a.inbox.has_waking_item() {
            return Vec::new();
        }
        let waiting = a.inbox.waiting();
        let wanted = waiting
            .filter(|i| self == Take::Everything || is_steer(s, agent, d.task, a.items.get(i)))
            .collect();
        s.taken_in_a_turn(agent, wanted)
    }
}

fn needs_handoff(s: &ProjectState, d: &x100_core::fold::LeaseRecord) -> bool {
    let pick = x100_router::pick_for(s, d.run.agent, d.run.purpose);
    if !s.is_lead(d.run.agent)
        && !pick.fixed
        && d.run.purpose != x100_core::run::RunPurpose::Review
        && d.run
            .task
            .and_then(|task| s.task(task))
            .and_then(|t| t.state.assignment())
            .is_some_and(|a| !a.models.is_empty())
    {
        return false;
    }
    pick.model.is_some_and(|m| m != d.grant.model)
        || pick.effort.is_some_and(|e| e != d.grant.effort)
}

fn something_is_for_another_turn(s: &ProjectState, agent: AgentId, lease: Lease) -> bool {
    let Some(a) = s.agent(agent).filter(|_| !s.is_paused()) else {
        return false;
    };
    let waking: Vec<InboxItemId> = a.inbox.waiting().filter(|i| a.inbox.wakes(*i)).collect();
    (!waking.is_empty() && s.lease(lease).is_some_and(|d| needs_handoff(s, d)))
        || s.taken_in_a_turn(agent, waking.clone()) != waking
}

fn is_steer(
    s: &ProjectState,
    agent: AgentId,
    acting: Option<TaskId>,
    item: Option<&InboxItem>,
) -> bool {
    if let Some(InboxItem::Message { message }) = item {
        return s.message(*message).is_some_and(|m| match m.message.route {
            Route::BuilderToLead => s.is_lead(agent),
            Route::BuilderToAgent { to } => to == agent,
            Route::Between { from, to } => {
                to == agent && from != agent && s.descends_from(agent, from)
            }
            _ => false,
        });
    }
    if let Some(InboxItem::Stuck { work, .. }) = item {
        return work.iter().any(|w| {
            match w {
                StuckWork::Unreported { task, .. } => s.every_part_in_since(*task),
                StuckWork::LastPart { task, .. } => s.last_part_since(*task),
                _ => None,
            }
            .is_some()
        });
    }
    let Some(InboxItem::Comment { on, comment }) = item else {
        return false;
    };
    let Target::Task(task) = on else {
        return false;
    };
    if Some(*task) != acting {
        return false;
    }
    let assigned = s
        .task(*task)
        .filter(|t| !t.state.is_finished())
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

#[cfg(test)]
mod tests {
    use super::*;
    use x100_core::task::Opening;
    use x100_core::testing::LogBuilder;
    use x100_core::time::FakeClock;

    #[test]
    fn only_the_running_tasks_builder_and_supervisor_comments_can_steer_its_turn_once() {
        let f = x100_core::testing::fernleaf();
        let lease = f.backend_lease;
        let start = f
            .log
            .iter()
            .position(|e| {
                matches!(
                    &e.event,
                    ProjectEvent::Lease { lease: l, event: LeaseEvent::TurnStarted { .. } }
                        if *l == lease
                )
            })
            .unwrap();
        let mut log = LogBuilder::after(f.log[..=start].to_vec());
        let turn = log.state().lease(lease).unwrap().turns;
        let clock = FakeClock::new(log.now());
        let active = log.state().task(f.api).unwrap();
        let mut task = active.task.clone();
        let other = TaskId::from_u128(99999);
        task.id = other;
        let opening = Opening::Delegated(active.state.assignment().unwrap().clone());
        log.push(
            Actor::Agent(f.tech),
            ProjectEvent::TaskOpened { task, opening },
        );
        for (by, task, text) in [
            (Party::Builder, other, "different task"),
            (Party::Agent(f.frontend), f.api, "peer"),
            (Party::Agent(f.tech), f.api, "supervisor"),
            (Party::Builder, f.api, "builder"),
        ] {
            let (_, _, events) = crate::comments::comment(
                log.state(),
                &clock,
                by,
                Target::Task(task),
                text,
                None,
                None,
                &[],
                &[],
            )
            .unwrap();
            for (by, event) in events {
                log.push(by, event);
            }
        }
        let waiting: Vec<_> = log
            .state()
            .agent(f.backend)
            .unwrap()
            .inbox
            .waiting()
            .collect();
        assert_eq!(waiting.len(), 4);
        let pick = |s: &ProjectState, turn| Take::Steers.pick(s, f.backend, lease, turn);
        assert!(pick(log.state(), turn + 1).is_empty());
        assert!(
            Take::Steers
                .pick(log.state(), f.tech, lease, turn)
                .is_empty()
        );
        let given = pick(log.state(), turn);
        assert_eq!(given, waiting[2..]);
        log.push(
            Actor::Daemon,
            ProjectEvent::Lease {
                lease,
                event: LeaseEvent::ItemsGiven {
                    given,
                    via: x100_core::run::Via::Steer,
                },
            },
        );
        assert!(pick(log.state(), turn).is_empty());
        log.push(
            Actor::Daemon,
            ProjectEvent::Lease {
                lease,
                event: LeaseEvent::TurnEnded,
            },
        );
        assert!(pick(log.state(), turn).is_empty());
        assert_eq!(
            log.state()
                .agent(f.backend)
                .unwrap()
                .inbox
                .waiting()
                .collect::<Vec<_>>(),
            waiting
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_lead_keeps_its_turn_task_and_only_a_refused_batch_rides_one_tool_result() {
        let f = x100_core::testing::fernleaf();
        let (start, lease) = f
            .log
            .iter()
            .enumerate()
            .find_map(|(i, e)| match &e.event {
                ProjectEvent::Lease {
                    lease,
                    event: LeaseEvent::TurnStarted { .. },
                } => Some((i, *lease)),
                _ => None,
            })
            .unwrap();
        let mut log = LogBuilder::after(f.log[..=start].to_vec());
        let lead = f.lead;
        let turn = log.state().lease(lease).unwrap().turns;
        let active = log.state().task(f.brief).unwrap();
        let mut task = active.task.clone();
        let other = TaskId::from_u128(90001);
        task.id = other;
        let opening = Opening::Delegated(active.state.assignment().unwrap().clone());
        log.push(Actor::Builder, ProjectEvent::TaskOpened { task, opening });
        log.push(
            Actor::Daemon,
            ProjectEvent::Task {
                task: other,
                event: x100_core::task::TaskEvent::Started,
            },
        );
        assert_eq!(log.state().current_task(lead).unwrap().task.id, other);
        let dir = tempfile::tempdir().unwrap();
        let ctx = ProjectCtx::holding(dir.path(), log.finish());
        let desk = Desk::new(
            Arc::new(x100_core::settings::DaemonSettings::default),
            x100_vault::Redactor::for_values(&[]),
        );
        let endpoint = desk.issue(lease, Arc::clone(&ctx));
        let mut batches = Vec::new();
        for text in ["uncertain", "refused"] {
            let events = crate::comments::comment(
                &ctx.store.log.state(),
                &*ctx.clock,
                Party::Builder,
                Target::Task(f.brief),
                text,
                None,
                None,
                &[],
                &[],
            )
            .unwrap()
            .2;
            ctx.store.log.append_all(events).unwrap();
            let given = ctx
                .store
                .log
                .with_state(|s| Take::Steers.pick(s, lead, lease, turn));
            assert_eq!(given.len(), 1);
            let mut row = NewThreadItem::for_run(
                &ThreadKey::run(lead, lease.run),
                lease,
                lease.run,
                steer_item_id(lease, given[0]),
                ctx.clock.now(),
                ItemBody::Input {
                    kind: InputKind::Steer,
                    text: text.into(),
                    inbox: given.clone(),
                },
            );
            row.turn = Some(turn);
            row.read_state = Some(ReadState::Unread);
            let event = LeaseEvent::ItemsGiven {
                given: given.clone(),
                via: x100_core::run::Via::Steer,
            };
            ctx.store
                .log
                .commit_with_items(
                    vec![(Actor::Daemon, ProjectEvent::Lease { lease, event })],
                    vec![row],
                )
                .unwrap();
            batches.push(given);
            assert_eq!(
                ctx.store.log.state().lease(lease).unwrap().task,
                Some(f.brief)
            );
        }
        let ticket = desk
            .admit(lease, &endpoint.token, crate::tools::Tool::ReadLog)
            .unwrap();
        desk.steer_refused(&ctx, lead, lease, turn + 1, batches[0].clone())
            .await;
        desk.steer_refused(&ctx, lead, lease, turn, batches[1].clone())
            .await;
        assert!(desk.take_steers(&ctx, lead, lease, turn).await.is_none());
        assert_eq!(
            desk.steer(&ticket, "answer".into()).await,
            format!("answer\n\n{STEER}\nrefused")
        );
        assert_eq!(desk.steer(&ticket, "again".into()).await, "again");
        drop(ticket);
        let wait = desk
            .admit(lease, &endpoint.token, crate::tools::Tool::Wait)
            .unwrap();
        desk.steer_refused(&ctx, lead, lease, turn, batches[0].clone())
            .await;
        let held = tokio::time::timeout(Duration::from_secs(2), desk.hold(&wait, "{}".into()))
            .await
            .unwrap();
        let held: serde_json::Value = serde_json::from_str(&held).unwrap();
        assert_eq!(held["arrived"], format!("{STEER}\nuncertain"));
        assert_eq!(held["next"], CARRY_ON);
        assert!(desk.refused_for_tool(&wait, lead, turn).is_empty());
        assert_eq!(
            ctx.store
                .log
                .state()
                .agent(lead)
                .unwrap()
                .inbox
                .unread_steers(lease)
                .count(),
            2
        );
        assert_eq!(
            ctx.store.threads.read_agent(lead, None, 10).unwrap().len(),
            2
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_wait_returns_once_for_a_steer_the_harness_took_and_the_model_has_not_read() {
        let f = x100_core::testing::fernleaf();
        let (start, lease) = f
            .log
            .iter()
            .enumerate()
            .find_map(|(i, e)| match &e.event {
                ProjectEvent::Lease {
                    lease,
                    event: LeaseEvent::TurnStarted { .. },
                } => Some((i, *lease)),
                _ => None,
            })
            .unwrap();
        let log = LogBuilder::after(f.log[..=start].to_vec());
        let turn = log.state().lease(lease).unwrap().turns;
        let dir = tempfile::tempdir().unwrap();
        let ctx = ProjectCtx::holding(dir.path(), log.finish());
        let desk = Desk::new(
            Arc::new(x100_core::settings::DaemonSettings::default),
            x100_vault::Redactor::for_values(&[]),
        );
        let endpoint = desk.issue(lease, Arc::clone(&ctx));
        let steer = |text: &str| {
            let (_, _, events) = crate::comments::comment(
                &ctx.store.log.state(),
                &*ctx.clock,
                Party::Builder,
                Target::Task(f.brief),
                text,
                None,
                None,
                &[],
                &[],
            )
            .unwrap();
            ctx.store.log.append_all(events).unwrap();
            let given = ctx
                .store
                .log
                .with_state(|s| Take::Steers.pick(s, f.lead, lease, turn));
            assert_eq!(given.len(), 1);
            let event = LeaseEvent::ItemsGiven {
                given: given.clone(),
                via: x100_core::run::Via::Steer,
            };
            let event = ProjectEvent::Lease { lease, event };
            ctx.store
                .log
                .append_all(vec![(Actor::Daemon, event)])
                .unwrap();
            given
        };
        let wait = desk
            .admit(lease, &endpoint.token, crate::tools::Tool::Wait)
            .unwrap();
        let held = async || {
            let limit = LOOK_EVERY * 4;
            let held = tokio::time::timeout(limit, desk.hold(&wait, "{}".into())).await;
            held.ok()
                .map(|held| serde_json::from_str::<serde_json::Value>(&held).unwrap())
        };
        let through = Some(serde_json::json!({ "next": COMES_WITH_THIS }));

        steer("first");
        assert_eq!(held().await, through);
        assert_eq!(held().await, None, "the same steer ends one wait only");
        let items = steer("second");
        assert_eq!(held().await, through);

        let event = LeaseEvent::SteerRead { items };
        let read = ProjectEvent::Lease { lease, event };
        ctx.store
            .log
            .append_all(vec![(Actor::Daemon, read)])
            .unwrap();
        assert_eq!(held().await, None, "a steer that was read ends no wait");
    }
}
