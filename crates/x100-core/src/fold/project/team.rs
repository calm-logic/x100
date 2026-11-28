//! Events about the team: agents, their drivers, processes and spend.

use super::{Ch, ProjectPart, ProjectState, Stamp};
use crate::agent::{self, Agent, AgentEvent, AgentState, Position};
use crate::driver::{self, Driver, DriverEvent, Purpose};
use crate::event::{ProjectEvent, Seq};
use crate::fold::records::{AgentRecord, DriverRecord, RunningProcess, Spent};
use crate::fold::{Corrupt, Fail, Record, on, unknown};
use crate::id::{AgentId, DriverId, MessageId};
use crate::inbox::InboxItem;
use crate::ledger::{Charge, ChargeSource, Payer};
use crate::machine::{MachineKind, Rejected};
use crate::party::Party;
use crate::process::{Exposed, Process, ProcessName};
use crate::team::{TeamError, TeamOp};
use crate::time::Timestamp;
use crate::wait::WaitOn;

impl ProjectState {
    pub(super) fn agent_added(&mut self, s: Stamp, a: &Agent, ch: &mut Ch) -> Result<(), Fail> {
        let op = TeamOp::Join {
            agent: a.id,
            position: a.position.clone(),
        };
        self.change_team(&op, Record::Agent(a.id))?;
        let mut rec = AgentRecord::new(a.id, &a.role, &a.charter, s.at, a.appearance);
        rec.driver = a.driver.clone();
        rec.max_concurrency = a.max_concurrency.max(1);
        self.agents.insert(a.id, rec);
        ch.part(ProjectPart::Team)
            .part(ProjectPart::Sidebar)
            .record(Record::Agent(a.id));
        if matches!(
            a.position,
            Position::Lead { .. }
                | Position::Worker {
                    manager: true,
                    budget: Some(_),
                    ..
                }
        ) {
            ch.part(ProjectPart::Budget).part(ProjectPart::Settings);
        }
        Ok(())
    }

    pub(super) fn driver_started(&mut self, s: Stamp, d: &Driver, ch: &mut Ch) -> Result<(), Fail> {
        let id = d.id;
        if self.drivers.contains_key(&id) {
            return Err((Some(Record::Driver(id)), Corrupt::Duplicate));
        }
        let team = &self.project_mut()?.team;
        if team.is_retired(d.agent) {
            return Err((
                Some(Record::Agent(d.agent)),
                TeamError::Retired(d.agent).into(),
            ));
        }
        // The half of "every driver is compatible when it starts" that the log alone can
        // show. Allow-lists, cool-offs and budgets are the router's to check.
        let range = team
            .effort(d.agent)
            .ok_or(unknown(Record::Agent(d.agent)))?;
        // A builder chat message may override the chief's effort for that turn beyond its
        // standing effort range without widening the standing range permanently.
        let builder_override = self.agent(d.agent).is_some_and(|a| {
            a.inbox.waiting().any(|item_id| {
                matches!(
                    a.items.get(&item_id),
                    Some(crate::inbox::InboxItem::Message { message })
                        if self.message(*message).is_some_and(|m| {
                            m.message.route == crate::message::Route::BuilderToCeo
                                && m.message.effort == Some(d.effort)
                        })
                )
            })
        });
        if !range.contains(d.effort) && !builder_override {
            let cause = Corrupt::OutOfRange {
                effort: d.effort,
                range,
            };
            return Err((Some(Record::Driver(id)), cause));
        }
        if d.purpose == Purpose::Work {
            let limit = self
                .agents
                .get(&d.agent)
                .map_or(1, |a| a.max_concurrency.max(1)) as usize;
            let live = self.acting_drivers(d.agent);
            if live.len() >= limit {
                return Err((Some(Record::Driver(id)), Corrupt::SecondDriver(live[0])));
            }
            if let Some(task) = d.task
                && let Some(other) = self.acting_driver_for(d.agent, Some(task))
            {
                return Err((Some(Record::Driver(id)), Corrupt::SecondDriver(other)));
            }
        }
        self.agent_mut(d.agent)?.drivers.push(id);
        self.drivers.insert(
            id,
            DriverRecord {
                driver: d.clone(),
                state: driver::DriverState::INITIAL,
                started: s.at,
                ended: None,
                turns: 0,
                context: None,
                spent: Spent::default(),
                task: d.task,
            },
        );
        ch.part(ProjectPart::Team)
            .record(Record::Driver(id))
            .record(Record::Agent(d.agent));
        Ok(())
    }

    pub(super) fn process_started(
        &mut self,
        s: Stamp,
        p: &Process,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let record = Record::Agent(p.agent);
        let running = RunningProcess {
            command: p.command.clone(),
            started: s.at,
            exposed: None,
        };
        let processes = &mut self.agent_mut(p.agent)?.processes;
        if processes.contains_key(&p.name) {
            return Err((Some(record), Corrupt::Duplicate));
        }
        processes.insert(p.name.clone(), running);
        ch.part(ProjectPart::Team).record(record);
        Ok(())
    }

    pub(super) fn port_exposed(
        &mut self,
        agent: AgentId,
        name: &ProcessName,
        exposed: Exposed,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let record = Record::Agent(agent);
        let process = self
            .agent_mut(agent)?
            .processes
            .get_mut(name)
            .ok_or(unknown(record))?;
        if process.exposed.is_some() {
            return Err((Some(record), Corrupt::Duplicate));
        }
        process.exposed = Some(exposed);
        let command = process.command.clone();
        ch.part(ProjectPart::Team).record(record);
        let project = self.project_mut()?;
        project.preview_command = Some(crate::process::PreviewCommand {
            command,
            port: exposed.port,
        });
        ch.part(ProjectPart::Preview);
        Ok(())
    }

    /// The process's end closes its exposed port, so a preview at that address would open
    /// nothing: it is cleared, whatever ended the process. A preview set elsewhere since stays.
    pub(super) fn process_stopped(
        &mut self,
        agent: &AgentId,
        name: &ProcessName,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let record = Record::Agent(*agent);
        let ended = self
            .agent_mut(*agent)?
            .processes
            .remove(name)
            .ok_or(unknown(record))?;
        ch.part(ProjectPart::Team).record(record);
        let project = self.project_mut()?;
        if let (Some(exposed), Some(preview)) = (ended.exposed, &project.preview)
            && exposed.serves(preview)
        {
            project.preview = None;
            ch.part(ProjectPart::Preview);
        }
        Ok(())
    }

    pub(super) fn agent_event(
        &mut self,
        seq: Seq,
        id: AgentId,
        event: &AgentEvent,
        whole: &ProjectEvent,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let record = Record::Agent(id);
        let rec = self.agents.get(&id).ok_or(unknown(record))?;
        let next = agent::next(&rec.state, event).map_err(on(record))?;
        let was_working = rec.state == AgentState::Working;
        if let Some(op) = TeamOp::from_event(whole) {
            self.change_team(&op, record)?;
        }
        let rec = self.agents.get_mut(&id).ok_or(unknown(record))?;
        match event {
            AgentEvent::Delivered { item, what } => {
                rec.inbox.deliver(*item, seq).map_err(on(record))?;
                rec.items.insert(*item, what.clone());
            }
            AgentEvent::WaitOpened(wait) => {
                if rec.waits.contains_key(&wait.id) {
                    return Err((Some(record), Corrupt::Duplicate));
                }
                if let WaitOn::Reply { message, from } = wait.on {
                    let m = self
                        .messages
                        .get_mut(&message)
                        .ok_or(unknown(Record::Message(message)))?;
                    m.awaited = true;
                    ch.record(Record::Message(message));
                    if from == Party::Builder {
                        ch.part(ProjectPart::Chat);
                    }
                }
                rec.waits.insert(wait.id, wait.clone());
            }
            AgentEvent::WaitEnded { wait, .. } => {
                rec.waits.remove(wait).ok_or(unknown(record))?;
            }
            // Waiting on its waits with none open would be waiting on nothing, for ever.
            AgentEvent::StillWaiting if rec.waits.is_empty() => {
                return Err((
                    Some(record),
                    Corrupt::Rejected(Rejected {
                        machine: MachineKind::Agent,
                        state: rec.state.name(),
                        event: event.name(),
                    }),
                ));
            }
            AgentEvent::EffortSet(_) => {
                ch.part(ProjectPart::Settings);
            }
            AgentEvent::BudgetSet(_) | AgentEvent::Promoted { .. } | AgentEvent::Reinstated => {
                ch.part(ProjectPart::Settings).part(ProjectPart::Budget);
            }
            AgentEvent::AppearanceSet(look) => {
                rec.appearance = *look;
                ch.part(ProjectPart::Looks);
            }
            AgentEvent::DriverSet(pin) => {
                rec.driver = pin.clone();
                ch.part(ProjectPart::Team).part(ProjectPart::Settings);
            }
            AgentEvent::MaxConcurrencySet(limit) => {
                rec.max_concurrency = (*limit).max(1);
                ch.part(ProjectPart::Team).part(ProjectPart::Settings);
            }
            AgentEvent::CharterSet { charter } => rec.charter = charter.clone(),
            AgentEvent::Demoted { .. } => {
                ch.part(ProjectPart::Settings).part(ProjectPart::Budget);
            }
            _ => {}
        }
        if was_working != (next == AgentState::Working)
            || next == AgentState::Retired
            || matches!(event, AgentEvent::Reinstated)
        {
            ch.part(ProjectPart::Sidebar);
        }
        rec.state = next;
        ch.part(ProjectPart::Team).record(record);
        Ok(())
    }

    pub(super) fn driver_event(
        &mut self,
        at: Timestamp,
        id: DriverId,
        event: &DriverEvent,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let record = Record::Driver(id);
        let rec = self.drivers.get(&id).ok_or(unknown(record))?;
        let next = driver::next(&rec.state, event).map_err(on(record))?;
        let agent = rec.driver.agent;
        // A lab driver runs an arm of a trial, not the agent's work, so the agent's inbox is not
        // its business.
        if rec.driver.purpose == Purpose::Work {
            let a = self.agent_mut(agent)?;
            match event {
                DriverEvent::TurnStarted { given } | DriverEvent::ItemsGiven { given, .. } => {
                    a.inbox.give(given, id).map_err(on(record))?;
                    let read: Vec<MessageId> = given
                        .iter()
                        .filter_map(|i| match a.items.get(i) {
                            Some(InboxItem::Message { message }) => Some(*message),
                            _ => None,
                        })
                        .collect();
                    self.builder_read(&read, ch);
                }
                DriverEvent::TurnEnded => {
                    for item in a.inbox.turn_completed(id) {
                        a.items.remove(&item);
                    }
                }
                DriverEvent::Failed(_) | DriverEvent::Stopped(_) | DriverEvent::TurnInterrupted => {
                    a.inbox.turn_lost(id);
                }
                _ => {}
            }
        }
        let current = self
            .agents
            .get(&agent)
            .and_then(|a| a.open_tasks.last().copied());
        let rec = self.drivers.get_mut(&id).ok_or(unknown(record))?;
        match event {
            DriverEvent::TurnStarted { .. } => {
                rec.turns += 1;
                rec.task = current;
            }
            DriverEvent::ContextReported(fill) => rec.context = Some(*fill),
            _ => {}
        }
        if !next.is_live() {
            rec.ended = Some(at);
        }
        rec.state = next;
        ch.part(ProjectPart::Team)
            .record(record)
            .record(Record::Agent(agent));
        Ok(())
    }

    pub(super) fn charged(&mut self, c: &Charge, ch: &mut Ch) -> Result<(), Fail> {
        if let ChargeSource::Turn { driver, agent } = c.source {
            self.agent_mut(agent)?;
            let d = self
                .drivers
                .get_mut(&driver)
                .ok_or(unknown(Record::Driver(driver)))?;
            d.spent.add(c.cost, c.usage);
            let task = d.task;
            if c.payer != Payer::Lab {
                self.agent_mut(agent)?.spent.add(c.cost, c.usage);
                if let Some(t) = task.and_then(|t| self.tasks.get_mut(&t)) {
                    t.spent += c.cost;
                }
            }
            ch.part(ProjectPart::Team)
                .record(Record::Driver(driver))
                .record(Record::Agent(agent));
        }
        self.spend.charge(c.payer, c.cost);
        self.round_charged(c.cost);
        self.usage += c.usage;
        ch.part(ProjectPart::Budget);
        Ok(())
    }
}
