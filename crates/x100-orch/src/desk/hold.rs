use std::sync::Arc;
use std::time::Duration;

use x100_core::comment::Target;
use x100_core::driver::DriverEvent;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, DriverId, InboxItemId, RunId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::message::Route;
use x100_core::party::{Actor, Party};
use x100_core::thread::{InputKind, ItemBody, NewThreadItem, ReadState, ThreadKey};

use super::{Desk, Ticket, fence};
use crate::ctx::ProjectCtx;
use crate::store::blocking;
use crate::tools::END_THE_TURN;
use crate::{Shared, pack};

pub const HOLD: Duration = Duration::from_secs(240);

pub(crate) const IDLE_LIMIT: Duration = Duration::from_secs(30 * 60);

const LOOK_EVERY: Duration = Duration::from_secs(1);

pub(crate) const CARRY_ON: &str = "This is what reached your inbox while you waited. Your turn \
     goes on: deal with it now, then `report` or `wait` again.";

pub(crate) const NOTHING_YET: &str = "Nothing has reached your inbox yet. Call `wait` again to \
     keep waiting: it resumes the wait you have, in this turn.";

pub(crate) const OVER_SHARE: &str = "Your context is past the share of its window x100 keeps it \
     under. End the turn now, with at most one short sentence: your wait stays open, whatever \
     reaches your inbox brings your next turn, and before it x100 compacts your context or gives \
     your work to a new driver.";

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
        driver: DriverId,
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
            .with_state(|s| s.driver(driver).map(|d| d.driver.harness));
        harness
            .and_then(|h| shared.harness(h))
            .is_some_and(|h| h.supports().holds_calls)
    }

    pub(super) async fn hold(&self, ticket: &Ticket, reply: String) -> String {
        let (ctx, driver) = (Arc::clone(&ticket.ctx), ticket.driver);
        let Some((agent, task, turn)) = ctx.store.log.with_state(|s| {
            let agent = fence(s, driver).ok()?;
            let d = s.driver(driver)?;
            Some((agent, d.driver.task, d.turns))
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
                    s.driver(driver)
                        .and_then(|d| d.context)
                        .is_some_and(|fill| fill.past(share))
                })
            });
            if past {
                break Held::OverShare;
            }
            match self
                .take(&ctx, (agent, driver, turn), task, Take::Everything)
                .await
            {
                Some(Ok(text)) => break Held::Arrived(text),
                Some(Err(())) => break Held::EndTurn,
                None => {}
            }
            let running = ctx.store.log.with_state(|s| {
                s.driver(driver).is_some_and(|d| {
                    d.state == x100_core::driver::DriverState::Running && d.turns == turn
                })
            });
            let draining = self
                .shared
                .get()
                .and_then(std::sync::Weak::upgrade)
                .is_some_and(|s| s.draining.load(std::sync::atomic::Ordering::SeqCst));
            if self.closed(driver) || !running || draining {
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
                self.waited(driver, None);
                (CARRY_ON, Some(text))
            }
            Held::NothingYet if self.waited(driver, Some(hold)) >= IDLE_LIMIT => {
                (END_THE_TURN, None)
            }
            Held::NothingYet => (NOTHING_YET, None),
            Held::EndTurn => (END_THE_TURN, None),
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
        let (ctx, driver) = (Arc::clone(&ticket.ctx), ticket.driver);
        let Some((agent, task, turn)) = ctx.store.log.with_state(|s| {
            let agent = fence(s, driver).ok()?;
            let d = s.driver(driver)?;
            Some((agent, d.driver.task, d.turns))
        }) else {
            return reply;
        };
        match self
            .take(&ctx, (agent, driver, turn), task, Take::Steers)
            .await
        {
            Some(Ok(text)) => format!("{reply}\n\n{STEER}\n{text}"),
            _ => reply,
        }
    }

    fn closed(&self, driver: DriverId) -> bool {
        self.passes
            .lock()
            .expect("desk lock")
            .get(&driver)
            .is_none_or(|p| p.closed)
    }

    fn waited(&self, driver: DriverId, more: Option<Duration>) -> Duration {
        let mut passes = self.passes.lock().expect("desk lock");
        let Some(pass) = passes.get_mut(&driver) else {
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
        (agent, driver, turn): (AgentId, DriverId, u32),
        task: Option<TaskId>,
        which: Take,
    ) -> Option<Result<String, ()>> {
        let pick = move |s: &ProjectState| -> Vec<InboxItemId> {
            let running = s.driver(driver).is_some_and(|d| {
                d.state == x100_core::driver::DriverState::Running && d.turns == turn
            });
            if !running || s.is_paused() {
                return Vec::new();
            }
            let Some(a) = s.agent(agent) else {
                return Vec::new();
            };
            if which == Take::Everything && !a.inbox.has_waking_item() {
                return Vec::new();
            }
            a.inbox
                .waiting()
                .filter(|i| !stops(s, a.items.get(i)))
                .filter(|i| which == Take::Everything || is_steer(s, agent, a.items.get(i)))
                .collect()
        };
        let items = ctx.store.log.with_state(pick);
        if items.is_empty() {
            return None;
        }
        let ready_ctx = Arc::clone(ctx);
        let wanted = items.clone();
        let ready =
            blocking(move || crate::driver::ready_for(&ready_ctx, agent, task, &wanted)).await;
        let Ok(ready) = ready else {
            return Some(Err(()));
        };
        let give_ctx = Arc::clone(ctx);
        let redactor = self
            .shared
            .get()
            .and_then(std::sync::Weak::upgrade)
            .map(|s| s.redactor.clone());
        let given = blocking(move || {
            give_ctx.commit_with_items(|s, clock| {
                let still: Vec<InboxItemId> =
                    pick(s).into_iter().filter(|i| items.contains(i)).collect();
                if still.is_empty() {
                    return (Vec::new(), Vec::new(), None);
                }
                let text = pack::turn_input(s, agent, task, &still, &ready.notes);
                let run_id = s
                    .driver(driver)
                    .map(|d| d.driver.run)
                    .unwrap_or_else(|| RunId::from_driver(driver));
                let acting = s.driver(driver).and_then(|d| d.task).or(task);
                let stored_text = match &redactor {
                    Some(r) => r.redact_str(&text),
                    None => text.clone(),
                };
                let first_id = still[0];
                let (kind, read_state, tag, via) = match which {
                    Take::Everything => (
                        InputKind::WaitResult,
                        None,
                        "wait",
                        x100_core::driver::Via::Wait,
                    ),
                    Take::Steers => (
                        InputKind::Steer,
                        Some(ReadState::Unread),
                        "steer",
                        x100_core::driver::Via::Steer,
                    ),
                };
                let mut item = NewThreadItem::for_run(
                    &ThreadKey::driver(agent, driver),
                    run_id,
                    format!("x100:{driver}:{tag}:{first_id}"),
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
                    ProjectEvent::Driver {
                        driver,
                        event: DriverEvent::ItemsGiven { given: still, via },
                    },
                ));
                (events, vec![item], Some(text))
            })
        })
        .await;
        match given {
            Ok(Some(text)) => Some(Ok(text)),
            Ok(None) => None,
            Err(e) => {
                eprintln!("x100: {driver} could not be given what arrived: {e}");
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

fn stops(s: &ProjectState, item: Option<&InboxItem>) -> bool {
    let Some(InboxItem::Comment { on, comment }) = item else {
        return false;
    };
    s.thread(on.clone()).is_some_and(|thread| {
        thread
            .iter()
            .any(|e| e.comment().is_some_and(|c| c.id == *comment && c.stop))
    })
}

fn is_steer(s: &ProjectState, agent: AgentId, item: Option<&InboxItem>) -> bool {
    if let Some(InboxItem::Message { message }) = item {
        return s.message(*message).is_some_and(|m| match m.message.route {
            Route::BuilderToAgent { to } => to == agent,
            Route::Between { from, to } => {
                to == agent
                    && s.project()
                        .is_some_and(|p| p.team.is_within(agent, from) && from != agent)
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
    let supervisor = s
        .project()
        .and_then(|p| p.team.parent(agent))
        .map_or(Party::Builder, Party::Agent);
    s.thread(on.clone())
        .and_then(|thread| {
            thread
                .iter()
                .find_map(|e| e.comment().filter(|c| c.id == *comment).map(|c| c.by))
        })
        .is_some_and(|by| by == supervisor || by == Party::Builder)
}
