//! A `wait` held open inside the turn, and steering on any other call's answer.
//!
//! For a harness that keeps one of the daemon's tool calls open ([`Support::holds_calls`]), the
//! desk does not answer a `wait` as soon as it is recorded. It holds the call until something
//! reaches the agent's inbox, and answers with it, in the words a turn's input uses, so the agent
//! deals with it in the same turn. What it answers with is given to the turn
//! ([`DriverEvent::ItemsGiven`]), so the inbox hands it out once, and a turn that does not end
//! gives it back. After [`HOLD`] it answers that nothing came yet, and the agent calls `wait`
//! again, which resumes the wait it has. A session that has waited for
//! [`IDLE_LIMIT`] with nothing is told to end its turn, as every `wait` did before. So is one whose
//! context is past the daemon's `retire_at_context` share, with nothing given to it: a turn held
//! open can grow for half an hour, and before the next turn x100 brings the driver back under the
//! share, by compacting it or by giving the agent a new driver.
//!
//! No lock is held while the call is open: the desk follows the log, as a client does, and takes
//! the writer lock only to give what arrived. A driver that is ending is not held up: a closed
//! pass ends the hold, so [`super::Desk::close`] waits a second at most. Nor is a daemon that drains
//! to start again on a new build: a held `wait` ends its turn within a second, and none is held
//! while it drains.
//!
//! Any other call's answer carries what the agent's supervisor or the builder said on its task
//! since its turn began, as a steer to act on now, given to the turn the same way.
//!
//! [`Support::holds_calls`]: x100_core::harness::Support::holds_calls

use std::sync::Arc;
use std::time::Duration;

use x100_core::comment::Target;
use x100_core::driver::DriverEvent;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, DriverId, InboxItemId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::message::Route;
use x100_core::party::{Actor, Party};

use super::{Desk, Ticket, fence};
use crate::ctx::ProjectCtx;
use crate::store::blocking;
use crate::tools::END_THE_TURN;
use crate::{Shared, pack};

/// How long one `wait` is held open: inside the 600 s x100's `MCP_TOOL_TIMEOUT` gives a Claude
/// Code call (60 s without it), with Claude Code's move of a call to the background after two
/// minutes turned off (`HELD` in `x100-drivers`), and inside Codex's own; inside the providers'
/// five minute prompt cache, so a `wait` called again reads its context from the cache; and far
/// inside the driver's stall limit while a tool runs.
pub const HOLD: Duration = Duration::from_secs(240);

/// How long a session waits with nothing before its turn ends. Then its driver goes warm and
/// retires as after any turn, so a quiet agent costs a few cached calls, not a session for ever.
pub(crate) const IDLE_LIMIT: Duration = Duration::from_secs(30 * 60);

/// How often a held call looks at the project's clock and the desk, between events of the log.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// What `wait` answers with, besides what the recorded wait said.
pub(crate) const CARRY_ON: &str = "This is what reached your inbox while you waited. Your turn \
     goes on: deal with it now, then `report` or `wait` again.";

/// What `wait` answers after [`HOLD`] with nothing.
pub(crate) const NOTHING_YET: &str = "Nothing has reached your inbox yet. Call `wait` again to \
     keep waiting: it resumes the wait you have, in this turn.";

/// What `wait` answers when the driver's context is past the daemon's share of its window.
pub(crate) const OVER_SHARE: &str = "Your context is past the share of its window x100 keeps it \
     under. End the turn now, with at most one short sentence: your wait stays open, whatever \
     reaches your inbox brings your next turn, and before it x100 compacts your context or gives \
     your work to a new driver.";

/// The line before a steer added to a call's answer.
pub(crate) const STEER: &str = "STEER (act on this now):";

enum Held {
    /// The input text of what was given to the turn.
    Arrived(String),
    NothingYet,
    /// The driver is ending, or what arrived needs a turn of its own.
    EndTurn,
    /// The driver's context is past the daemon's share of its window.
    OverShare,
}

/// Whether a `wait`'s answer is final as it stands, so a harness that holds calls returns it at
/// once: it says it is `over` and gives no `next`, as when what the call observes has happened
/// already and the inbox holds nothing to wait for. An answer that gives a `next` waits for
/// the inbox as before.
pub(super) fn answers_now(reply: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(reply)
        .is_ok_and(|v| v.get("over").is_some() && v.get("next").is_none())
}

impl Desk {
    /// Whether `driver`'s harness keeps a tool call open long enough to hold a `wait`.
    pub(super) fn holds(
        &self,
        shared: Option<&Arc<Shared>>,
        ctx: &ProjectCtx,
        driver: DriverId,
    ) -> bool {
        let Some(shared) = shared else {
            return false;
        };
        // One turn at a time, as on the fake clock: a held `wait` would keep every other agent's
        // turn from starting, so `wait` ends the turn as it always did.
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

    /// Holds a recorded `wait` open, and answers it with what arrived, or that nothing did.
    pub(super) async fn hold(&self, ticket: &Ticket, reply: String) -> String {
        let (ctx, driver) = (Arc::clone(&ticket.ctx), ticket.driver);
        // The turn it was called in, by number: a call left open after that turn stopped gives
        // nothing to the next one.
        let Some((agent, task, turn)) = ctx.store.log.with_state(|s| {
            let agent = fence(s, driver).ok()?;
            let d = s.driver(driver)?;
            Some((agent, d.driver.task, d.turns))
        }) else {
            return reply;
        };
        // Followed from the last event, so an event after it is heard and none before is missed:
        // what arrived meanwhile is still waiting in the inbox, which is read first.
        let Ok(mut follow) = ctx.store.log.follow_after(ctx.store.log.last()) else {
            return reply;
        };
        let shared = self.shared.get().and_then(std::sync::Weak::upgrade);
        let hold = shared.as_ref().map_or(HOLD, |s| s.wait_hold);
        let share = shared.map(|s| (s.settings)().retire_at_context);
        let until = ctx.clock.now() + hold;
        let mut look = tokio::time::interval(LOOK_EVERY);
        let held = loop {
            // Checked before anything is given, so a driver past the share takes nothing more.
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
            // Ending, or its turn is over, stopped on request: nobody reads the answer now.
            let running = ctx.store.log.with_state(|s| {
                s.driver(driver).is_some_and(|d| {
                    d.state == x100_core::driver::DriverState::Running && d.turns == turn
                })
            });
            // A daemon draining for a new build waits for this turn to end.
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

    /// Adds to a call's answer what the agent's supervisor or the builder said on its task since
    /// its turn began, given to the turn as a steer.
    pub(super) async fn steer(&self, ticket: &Ticket, reply: String) -> String {
        let (ctx, driver) = (Arc::clone(&ticket.ctx), ticket.driver);
        // The turn it was called in, by number: a call left open after that turn stopped gives
        // nothing to the next one.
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

    /// Whether `driver`'s pass is closed or gone: it is ending.
    fn closed(&self, driver: DriverId) -> bool {
        self.passes
            .lock()
            .expect("desk lock")
            .get(&driver)
            .is_none_or(|p| p.closed)
    }

    /// Counts `more` as waited with nothing, or starts again for `None`, and says the total.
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

    /// Gives the running turn what waits in the agent's inbox, or only the steers among it, and
    /// says it in the words of a turn's input. `None` when there is nothing to give, or the turn
    /// is not running; `Err` when what waits needs a turn of its own, because the branch could
    /// not be made ready for it here.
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
            // A comment that stopped the turn is for the next one, never this one.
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
        let given = blocking(move || {
            give_ctx.commit(|s, _| {
                // Read again under the lock: another call of the same turn may have taken them.
                let still: Vec<InboxItemId> =
                    pick(s).into_iter().filter(|i| items.contains(i)).collect();
                if still.is_empty() {
                    return (Vec::new(), None);
                }
                let text = pack::turn_input(s, agent, task, &still, &ready.notes);
                let mut events: Vec<(Actor, ProjectEvent)> = ready
                    .events
                    .into_iter()
                    .map(|e| (Actor::Daemon, e))
                    .collect();
                events.push((
                    Actor::Daemon,
                    ProjectEvent::Driver {
                        driver,
                        event: DriverEvent::ItemsGiven {
                            given: still,
                            via: match which {
                                Take::Everything => x100_core::driver::Via::Wait,
                                Take::Steers => x100_core::driver::Via::Steer,
                            },
                        },
                    },
                ));
                (events, Some(text))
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

/// A comment with `stop`, which stopped the turn it arrived in.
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

/// What the agent is steered with while it works: a comment on one of its tasks by its supervisor
/// or the builder, a direct steer from the builder, or a direct message from an agent above it in
/// its own branch.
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
