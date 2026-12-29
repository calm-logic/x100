use super::{Ch, ProjectPart, ProjectState, Stamp};
use crate::agent::{self, Agent, AgentEvent, AgentState};
use crate::fold::records::{AgentRecord, CannotSee, LeaseRecord, RunRecord, RunningProcess, Spent};
use crate::fold::{Corrupt, Fail, Record, on, unknown};
use crate::id::{AgentId, MessageId, RunId, TaskId};
use crate::inbox::InboxItem;
use crate::ledger::{Charge, ChargeSource};
use crate::machine::{MachineKind, Rejected};
use crate::process::{Exposed, Process, ProcessName};
use crate::run::{self, Lease, LeaseEvent, LeaseGrant, Run, RunEvent};
use crate::time::Timestamp;

impl ProjectState {
    pub(super) fn agent_added(&mut self, s: Stamp, a: &Agent, ch: &mut Ch) -> Result<(), Fail> {
        let record = Record::Agent(a.id);
        if self.agents.contains_key(&a.id) {
            return Err((Some(record), Corrupt::Duplicate));
        }
        if agent::takes_leads_name(&a.name) {
            return Err((Some(record), Corrupt::LeadsName(a.name.clone())));
        }
        self.agents
            .insert(a.id, AgentRecord::new(a.id, &a.name, s.at));
        ch.part(ProjectPart::Team)
            .part(ProjectPart::Sidebar)
            .record(record);
        Ok(())
    }

    pub(super) fn run_opened(&mut self, s: Stamp, r: &Run, ch: &mut Ch) -> Result<(), Fail> {
        let record = Record::Run(r.id);
        if self.runs.contains_key(&r.id) {
            return Err((Some(record), Corrupt::Duplicate));
        }
        self.live_agent(r.agent)?;
        if let Some(open) = self.open_run(r.agent, r.task) {
            return Err((Some(record), Corrupt::SecondOpenRun(open.run.id)));
        }
        if self.assignment_over(r) {
            return Err((Some(record), Corrupt::RunOver(r.id)));
        }
        if r.purpose == run::RunPurpose::Review
            && !run::may_review(
                r.agent,
                r.task.and_then(|t| self.tasks.get(&t)).map(|t| &t.state),
            )
        {
            return Err((Some(record), Corrupt::NotAReviewer(r.id)));
        }
        if let Some(from) = r.continues
            && !self.continuable(r.agent, from)
        {
            return Err((Some(record), Corrupt::NotContinuable(from)));
        }
        self.runs.insert(
            r.id,
            RunRecord {
                run: r.clone(),
                opened_at: s.seq,
                opened: s.at,
                closed: None,
                generations: 0,
                checkpoint: None,
                cannot_see: None,
                looked_again: None,
            },
        );
        self.lineage.opened(r);
        ch.part(ProjectPart::Team)
            .record(record)
            .record(Record::Agent(r.agent));
        Ok(())
    }

    pub(super) fn run_event(
        &mut self,
        s: Stamp,
        id: RunId,
        event: &RunEvent,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        match event {
            RunEvent::LeaseGranted { generation, grant } => {
                self.lease_granted(s, id, *generation, grant, ch)
            }
            RunEvent::Checkpointed { commit } => {
                let run = self.runs.get_mut(&id).ok_or(unknown(Record::Run(id)))?;
                run.checkpoint = Some(commit.clone());
                ch.record(Record::Run(id));
                Ok(())
            }
            RunEvent::CannotSee { what } => self.cannot_see(s, id, what, ch),
        }
    }

    fn cannot_see(&mut self, s: Stamp, id: RunId, what: &str, ch: &mut Ch) -> Result<(), Fail> {
        let record = Record::Run(id);
        let run = self.runs.get(&id).ok_or(unknown(record))?;
        let task = run
            .run
            .task
            .and_then(|t| self.tasks.get(&t))
            .map(|t| &t.state);
        let reviewing = run.run.purpose == run::RunPurpose::Review
            && run.is_open()
            && s.by == crate::party::Actor::Agent(run.run.agent)
            && !run::run_over(&run.run, task);
        if !reviewing {
            return Err((Some(record), Corrupt::NotAReviewer(id)));
        }
        if run.cannot_see.is_some() {
            return Err((Some(record), Corrupt::AlreadyWaitingOnTheBuilder(id)));
        }
        let run = self.runs.get_mut(&id).ok_or(unknown(record))?;
        run.cannot_see = Some(CannotSee {
            what: what.to_owned(),
            at: s.at,
        });
        ch.part(ProjectPart::Team).record(record);
        Ok(())
    }

    fn blocked_run(&self, s: Stamp, agent: AgentId, task: TaskId) -> Result<RunId, Fail> {
        let record = Record::Agent(agent);
        if s.by != crate::party::Actor::Builder {
            return Err((Some(record), Corrupt::BuildersOnly));
        }
        self.lineage
            .runs_of(agent)
            .iter()
            .filter_map(|r| self.runs.get(r))
            .find(|r| r.is_open() && r.cannot_see.is_some() && r.run.task == Some(task))
            .map(|r| r.run.id)
            .ok_or((Some(record), Corrupt::NotWaitingOnTheBuilder(agent)))
    }

    fn lease_granted(
        &mut self,
        s: Stamp,
        id: RunId,
        generation: u32,
        grant: &LeaseGrant,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let lease = Lease {
            run: id,
            generation,
        };
        let record = Some(Record::Lease(lease));
        let r = self.runs.get(&id).ok_or(unknown(Record::Run(id)))?;
        let (run, open, generations) = (r.run.clone(), r.is_open(), r.generations);
        self.live_agent(run.agent)?;
        let acting = self.acting_leases(run.agent);
        let holding = run::Holding {
            open,
            generations,
            live: self.live_lease_of(id),
            acting: &acting,
            on_task: run
                .task
                .and_then(|task| self.acting_lease_for(run.agent, Some(task))),
        };
        run::grantable(&holding, generation).map_err(|u| (record, ungranted(id, u)))?;
        self.agent_mut(run.agent)?.leases.push(lease);
        if let Some(r) = self.runs.get_mut(&id) {
            r.generations = generation;
        }
        let agent = run.agent;
        self.leases.insert(
            lease,
            LeaseRecord {
                lease,
                task: run.task,
                run,
                grant: grant.clone(),
                state: run::LeaseState::INITIAL,
                receipts: run::Receipts::default(),
                session: None,
                started: s.at,
                ended: None,
                turns: 0,
                turn_started: None,
                context: None,
                spent: Spent::default(),
                background: false,
            },
        );
        ch.part(ProjectPart::Team)
            .record(Record::Lease(lease))
            .record(Record::Run(id))
            .record(Record::Agent(agent));
        Ok(())
    }

    pub(super) fn close_runs(&mut self, at: Timestamp, ch: &mut Ch) {
        let ended: Vec<RunId> = self
            .runs
            .values()
            .filter(|r| r.is_open() && self.assignment_over(&r.run))
            .map(|r| r.run.id)
            .collect();
        for id in ended {
            if let Some(r) = self.runs.get_mut(&id) {
                r.closed = Some(at);
                ch.record(Record::Run(id));
            }
        }
    }

    fn continuable(&self, agent: AgentId, from: RunId) -> bool {
        self.runs.get(&from).is_some_and(|c| {
            c.run.agent == agent && !c.is_open() && c.run.purpose == crate::run::RunPurpose::Work
        })
    }

    pub(super) fn live_agent(&self, agent: AgentId) -> Result<(), Fail> {
        match self.agents.get(&agent).map(|a| &a.state) {
            None => Err((Some(Record::Agent(agent)), Corrupt::NotAnAgent(agent))),
            Some(AgentState::Retired) => Err((Some(Record::Agent(agent)), Corrupt::Retired(agent))),
            Some(_) => Ok(()),
        }
    }

    fn assignment_over(&self, run: &Run) -> bool {
        let retired = self
            .agents
            .get(&run.agent)
            .is_some_and(|a| a.state == AgentState::Retired);
        retired
            || run
                .task
                .is_some_and(|t| run::run_over(run, self.tasks.get(&t).map(|r| &r.state)))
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
        s: Stamp,
        id: AgentId,
        event: &AgentEvent,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let record = Record::Agent(id);
        let unblocked = match event {
            AgentEvent::Delivered {
                what: InboxItem::LookAgain { task, .. },
                ..
            } => Some(self.blocked_run(s, id, *task)?),
            _ => None,
        };
        if let AgentEvent::Delivered { item, what } = event {
            self.lead_was_sent(id, *item, what);
        }
        let seq = s.seq;
        let rec = self.agents.get(&id).ok_or(unknown(record))?;
        let next = agent::next(&rec.state, event).map_err(on(record))?;
        let was_working = rec.state == AgentState::Working;
        let rec = self.agents.get_mut(&id).ok_or(unknown(record))?;
        match event {
            AgentEvent::Delivered { item, what } => {
                match what.is_only_for_the_running_turn() {
                    true => rec.inbox.notify(*item, seq),
                    false => rec.inbox.deliver(*item, seq),
                }
                .map_err(on(record))?;
                rec.items.insert(*item, what.clone());
            }
            AgentEvent::WaitOpened(wait) => {
                if rec.waits.contains_key(&wait.id) {
                    return Err((Some(record), Corrupt::Duplicate));
                }
                rec.waits.insert(wait.id, wait.clone());
            }
            AgentEvent::WaitEnded { wait, .. } => {
                rec.waits.remove(wait).ok_or(unknown(record))?;
            }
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
            _ => {}
        }
        if was_working != (next == AgentState::Working) || next == AgentState::Retired {
            ch.part(ProjectPart::Sidebar);
        }
        rec.state = next;
        if let Some(run) = unblocked.and_then(|r| self.runs.get_mut(&r)) {
            run.cannot_see = None;
            run.looked_again = Some(s.at);
            ch.record(Record::Run(run.run.id));
        }
        ch.part(ProjectPart::Team).record(record);
        Ok(())
    }

    pub(super) fn lease_event(
        &mut self,
        Stamp { seq, at, .. }: Stamp,
        id: Lease,
        event: &LeaseEvent,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let record = Record::Lease(id);
        let open = self
            .runs
            .get(&id.run)
            .ok_or(unknown(Record::Run(id.run)))?
            .is_open();
        run::admit(self.live_lease_of(id.run), id).map_err(|e| (Some(record), e.into()))?;
        if !open
            && matches!(
                event,
                LeaseEvent::TurnStarted { .. } | LeaseEvent::ItemsGiven { .. }
            )
        {
            return Err((Some(record), Corrupt::RunClosed(id.run)));
        }
        let rec = self.leases.get(&id).ok_or(unknown(record))?;
        let next = run::next(&rec.state, event).map_err(on(record))?;
        let receipts = run::received(rec.receipts, event).ok_or((
            Some(record),
            Corrupt::Rejected(Rejected {
                machine: MachineKind::Lease,
                state: rec.state.name(),
                event: event.name(),
            }),
        ))?;
        let agent = rec.run.agent;
        let removed = self
            .agent_mut(agent)?
            .inbox
            .apply(id, event)
            .map_err(on(record))?;
        for item in removed {
            self.conversations.remove(item);
            self.agent_mut(agent)?.items.remove(&item);
        }
        let a = self.agent_mut(agent)?;
        if let LeaseEvent::TurnStarted { given } | LeaseEvent::ItemsGiven { given, .. } = event {
            let read: Vec<MessageId> = given
                .iter()
                .filter_map(|i| match a.items.get(i) {
                    Some(InboxItem::Message { message }) => Some(*message),
                    _ => None,
                })
                .collect();
            self.builder_read(&read, id.run, seq, ch);
        }
        if *event == LeaseEvent::LongPause {
            self.long_pauses.push(at);
        }
        let lead_started = matches!(event, LeaseEvent::TurnStarted { .. }) && self.is_lead(agent);
        if lead_started {
            self.conversations
                .start(seq, event.read().unwrap_or_default());
            self.lead_turn.started();
        }
        if let Some(read) = event.read() {
            self.lead_read(seq, agent, read);
        }
        let current = self
            .agents
            .get(&agent)
            .and_then(|a| a.open_tasks.last().copied());
        let rec = self.leases.get_mut(&id).ok_or(unknown(record))?;
        let mut turn_on = None;
        match event {
            LeaseEvent::BackgroundWork => rec.background = true,
            LeaseEvent::TurnEnded => rec.background = false,
            LeaseEvent::TurnStarted { .. } => {
                rec.background = false;
                rec.turns += 1;
                rec.turn_started = Some(at);
                rec.task = run::acts_for(rec.run.task, current);
                turn_on = rec.task;
            }
            LeaseEvent::ItemsGiven {
                via: run::Via::Wait,
                ..
            } => rec.task = run::acts_for(rec.run.task, current),
            LeaseEvent::Launched { session } => rec.session.clone_from(session),
            LeaseEvent::ContextReported(fill) => rec.context = Some(*fill),
            LeaseEvent::CompactionStarted => rec.context = None,
            _ => {}
        }
        if !next.is_live() {
            rec.ended = Some(at);
        }
        rec.state = next;
        rec.receipts = receipts;
        if let Some(t) = turn_on.and_then(|t| self.tasks.get_mut(&t)) {
            t.turns += 1;
            ch.part(ProjectPart::Tasks).record(Record::Task(t.task.id));
        }
        ch.part(ProjectPart::Team)
            .record(record)
            .record(Record::Agent(agent));
        Ok(())
    }

    pub(super) fn charged(&mut self, c: &Charge, ch: &mut Ch) -> Result<(), Fail> {
        if let ChargeSource::Turn { lease, agent } = c.source {
            self.agent_mut(agent)?;
            let d = self
                .leases
                .get_mut(&lease)
                .ok_or(unknown(Record::Lease(lease)))?;
            d.spent.add(c.cost, c.usage);
            let task = d.task;
            self.agent_mut(agent)?.spent.add(c.cost, c.usage);
            if let Some(t) = task.and_then(|t| self.tasks.get_mut(&t)) {
                t.spent += c.cost;
            }
            ch.part(ProjectPart::Team)
                .record(Record::Lease(lease))
                .record(Record::Agent(agent));
        }
        self.spent += c.cost;
        self.usage += c.usage;
        ch.part(ProjectPart::Budget);
        Ok(())
    }
}

fn ungranted(run: RunId, why: run::Ungranted) -> Corrupt {
    match why {
        run::Ungranted::RunClosed => Corrupt::RunClosed(run),
        run::Ungranted::OutOfOrder { expected } => Corrupt::GenerationOutOfOrder { expected },
        run::Ungranted::Held(lease) => Corrupt::SecondLiveLease(lease),
        run::Ungranted::AgentFull(lease) => Corrupt::AgentFull(lease),
    }
}
