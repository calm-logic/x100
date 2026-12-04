//! Events about the work: tasks, messages, jobs, actions, specs, files, memories, skills and
//! trials.

use std::collections::BTreeMap;

use super::{Ch, ProjectPart, ProjectState, Stamp};
use crate::action::{self, Action, ActionEvent, RoutineEgress};
use crate::capacity::Priority;
use crate::comment::{Said, ThreadEntry};
use crate::file::FileRef;
use crate::fold::records::{
    ActionRecord, Answer, ChatEntry, ChatItem, FileRecord, JobRecord, LoadedSkill, MessageRecord,
    Queueing, SkillRecord, SpecRecord, TaskRecord, TrialRecord,
};
use crate::fold::{Corrupt, Fail, Record, on, unknown};
use crate::git::CommitId;
use crate::id::{ActionId, AgentId, FileId, JobId, MessageId, TaskId, TrialId};
use crate::job::{self, Job, JobEvent, ProjectJob};
use crate::memory::{NoteName, SkillRef, SkillScope, SkillVersion};
use crate::message::Route;
use crate::money::Money;
use crate::party::{Actor, Party};
use crate::scratchpad::{ScratchError, ScratchId, Scratchpad};
use crate::size::SizeChange;
use crate::spec::SpecRevision;
use crate::task::{self, Opening, Task, TaskEvent, TaskState, Verdict};
use crate::time::Timestamp;
use crate::trial::{self, Trial, TrialEvent, TrialState};

impl ProjectState {
    pub(super) fn job_scheduled(
        &mut self,
        s: Stamp,
        j: &Job<ProjectJob>,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        if self.jobs.contains_key(&j.id) {
            return Err((Some(Record::Job(j.id)), Corrupt::Duplicate));
        }
        self.jobs.insert(j.id, JobRecord::new(j.clone(), s.at));
        job_changed(&j.does, j.id, ch);
        Ok(())
    }

    pub(super) fn job_event(
        &mut self,
        job: &JobId,
        event: &JobEvent,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let rec = self.jobs.get_mut(job).ok_or(unknown(Record::Job(*job)))?;
        rec.state = job::next(&rec.state, event).map_err(on(Record::Job(*job)))?;
        match event {
            JobEvent::Fired { at } => {
                rec.fired += 1;
                rec.last_fired = Some(*at);
            }
            JobEvent::Cancelled { by } => rec.cancelled_by = Some(*by),
        }
        job_changed(&rec.job.does, *job, ch);
        Ok(())
    }

    pub(super) fn action_proposed(
        &mut self,
        s: Stamp,
        a: &Action,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        if self.actions.contains_key(&a.id) {
            return Err((Some(Record::Action(a.id)), Corrupt::Duplicate));
        }
        self.agent_mut(a.agent)?;
        let proposal = matches!(
            &a.request,
            action::Request::Tool {
                call: crate::tool::ToolCall::ProposeChange(_),
                ..
            }
        );
        if proposal
            && self.project.as_ref().is_some_and(|p| p.ceo == a.agent)
            && let Some(open) = self.open_reflection_mut()
        {
            open.proposals.push(a.id);
        }
        if let action::Request::Merge { task } = &a.request
            && let Some(rec) = self.tasks.get_mut(task)
        {
            rec.merge = Some(a.id);
        }
        self.actions.insert(
            a.id,
            ActionRecord {
                action: a.clone(),
                state: action::ActionState::INITIAL,
                proposed: s.at,
                classification: None,
                decided: None,
                error: None,
            },
        );
        ch.record(Record::Action(a.id));
        Ok(())
    }

    pub(super) fn spec_written(
        &mut self,
        s: Stamp,
        spec: &SpecRevision,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        self.agent_mut(spec.author)?;
        self.specs.insert(
            spec.kind,
            SpecRecord {
                spec: spec.clone(),
                at: s.at,
            },
        );
        self.sync_legacy_spec(s, spec);
        ch.part(ProjectPart::Specs).record(Record::Spec(spec.kind));
        Ok(())
    }

    pub(super) fn file_added(&mut self, s: Stamp, f: &FileRef, ch: &mut Ch) -> Result<(), Fail> {
        if self.files.contains_key(&f.id) {
            return Err((Some(Record::File(f.id)), Corrupt::Duplicate));
        }
        self.files.insert(
            f.id,
            FileRecord {
                file: f.clone(),
                added: s.at,
                thread: Vec::new(),
            },
        );
        if let Some(e) = &f.evidence {
            self.evidence_recorded(s, e.task, f, ch);
            self.sync_legacy_file_evidence(s, f);
        }
        file_changed(f.id, f.attached_to.is_some(), ch);
        Ok(())
    }

    pub(super) fn file_removed(&mut self, file: &FileId, ch: &mut Ch) -> Result<(), Fail> {
        let removed = self
            .files
            .remove(file)
            .ok_or(unknown(Record::File(*file)))?;
        if let Some(e) = &removed.file.evidence {
            self.evidence_removed(e.task, *file, ch);
            self.evidences
                .remove(&crate::id::EvidenceId::from_file(*file));
        }
        self.file_thread_removed(&removed.thread, ch);
        file_changed(*file, removed.file.attached_to.is_some(), ch);
        Ok(())
    }

    pub(super) fn memory_written(
        &mut self,
        agent: &AgentId,
        note: &NoteName,
        commit: &CommitId,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        self.agent_mut(*agent)?
            .memories
            .insert(note.clone(), commit.clone());
        ch.part(ProjectPart::Team).record(Record::Agent(*agent));
        Ok(())
    }

    pub(super) fn skill_loaded(
        &mut self,
        agent: &AgentId,
        skill: &SkillRef,
        version: &SkillVersion,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let skills = &mut self.agent_mut(*agent)?.skills;
        let loaded = LoadedSkill {
            skill: skill.clone(),
            version: *version,
        };
        match skills.iter_mut().find(|l| l.skill == *skill) {
            Some(l) => *l = loaded,
            None => skills.push(loaded),
        }
        ch.part(ProjectPart::Team).record(Record::Agent(*agent));
        Ok(())
    }

    pub(super) fn trial_proposed(&mut self, s: Stamp, t: &Trial, ch: &mut Ch) -> Result<(), Fail> {
        if self.trials.contains_key(&t.id) {
            return Err((Some(Record::Trial(t.id)), Corrupt::Duplicate));
        }
        self.trials.insert(
            t.id,
            TrialRecord {
                trial: t.clone(),
                state: TrialState::INITIAL,
                proposed: s.at,
                runs: Vec::new(),
                commit: None,
                why: None,
            },
        );
        ch.part(ProjectPart::Team).record(Record::Trial(t.id));
        Ok(())
    }

    pub(super) fn trial_event(
        &mut self,
        trial: &TrialId,
        event: &TrialEvent,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let id = Record::Trial(*trial);
        let rec = self.trials.get_mut(trial).ok_or(unknown(id))?;
        rec.state = trial::next(&rec.state, event).map_err(on(id))?;
        match event {
            TrialEvent::RunFinished(score) => rec.runs.push(score.clone()),
            TrialEvent::Committed { commit } => rec.commit = Some(commit.clone()),
            TrialEvent::Discarded { why } | TrialEvent::Stopped { why } => {
                rec.why = Some(why.clone())
            }
            _ => {}
        }
        ch.part(ProjectPart::Team).record(id);
        Ok(())
    }

    pub(super) fn skill_committed(
        &mut self,
        skill: &SkillRef,
        version: &SkillVersion,
        commit: &CommitId,
        trial: &Option<TrialId>,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        if let Some(trial) = trial {
            self.committed_trial(*trial)?;
        }
        let record = SkillRecord {
            skill: skill.clone(),
            version: *version,
            commit: commit.clone(),
            trial: *trial,
        };
        if let SkillScope::Agent(owner) = skill.scope {
            self.agent_mut(owner)?;
        }
        match self.skills.binary_search_by(|r| r.skill.cmp(skill)) {
            Ok(i) => self.skills[i] = record,
            Err(i) => self.skills.insert(i, record),
        }
        let part = ch.part(ProjectPart::Team);
        if let Some(trial) = trial {
            part.record(Record::Trial(*trial));
        }
        if let SkillScope::Agent(owner) = skill.scope {
            part.record(Record::Agent(owner));
        }
        Ok(())
    }

    pub(super) fn memory_compacted(
        &mut self,
        agent: &AgentId,
        trial: &Option<TrialId>,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        if let Some(trial) = trial {
            self.committed_trial(*trial)?;
        }
        self.agent_mut(*agent)?;
        let part = ch.part(ProjectPart::Team);
        if let Some(trial) = trial {
            part.record(Record::Trial(*trial));
        }
        part.record(Record::Agent(*agent));
        Ok(())
    }

    /// Reading a note changes nothing in the state; the event is the record, for reflection.
    pub(super) fn note_read(&mut self, agent: &AgentId) -> Result<(), Fail> {
        self.agent_mut(*agent).map(drop)
    }

    /// An agent's scratchpad is its own to write and update: nobody else's event does.
    fn own_scratchpad(&mut self, s: Stamp, agent: &AgentId) -> Result<&mut Scratchpad, Fail> {
        if s.by != Actor::Agent(*agent) {
            return Err((Some(Record::Agent(*agent)), Corrupt::NotYourScratchpad));
        }
        Ok(&mut self.agent_mut(*agent)?.scratchpad)
    }

    pub(super) fn scratch_written(
        &mut self,
        s: Stamp,
        agent: &AgentId,
        entry: &ScratchId,
        text: &str,
        expires: &Option<Timestamp>,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        self.own_scratchpad(s, agent)?
            .write(*entry, text, s.at, *expires, s.seq)
            .map_err(on(Record::Agent(*agent)))?;
        ch.part(ProjectPart::Team).record(Record::Agent(*agent));
        Ok(())
    }

    pub(super) fn scratch_updated(
        &mut self,
        s: Stamp,
        agent: &AgentId,
        entry: &ScratchId,
        text: &str,
        expires: &Option<Timestamp>,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        self.own_scratchpad(s, agent)?
            .update(*entry, text, s.at, *expires, s.seq)
            .map_err(on(Record::Agent(*agent)))?;
        ch.part(ProjectPart::Team).record(Record::Agent(*agent));
        Ok(())
    }

    pub(super) fn scratch_pruned(
        &mut self,
        agent: &AgentId,
        entries: &[ScratchId],
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        self.agent_mut(*agent)?
            .scratchpad
            .prune(entries)
            .map_err(on(Record::Agent(*agent)))?;
        ch.part(ProjectPart::Team).record(Record::Agent(*agent));
        Ok(())
    }

    #[expect(clippy::too_many_arguments, reason = "the event's own fields")]
    pub(super) fn scratch_promoted(
        &mut self,
        agent: &AgentId,
        entry: &ScratchId,
        into: &AgentId,
        note: &NoteName,
        commit: &CommitId,
        pruned: bool,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let owner = self.agent_mut(*agent)?;
        if owner.scratchpad.entry(*entry).is_none() {
            return Err((
                Some(Record::Agent(*agent)),
                ScratchError::NoSuchEntry(*entry).into(),
            ));
        }
        if pruned {
            owner
                .scratchpad
                .prune(&[*entry])
                .map_err(on(Record::Agent(*agent)))?;
        }
        self.memory_written(into, note, commit, ch)?;
        ch.part(ProjectPart::Team).record(Record::Agent(*agent));
        Ok(())
    }

    pub(super) fn task_opened(
        &mut self,
        s: Stamp,
        task: &Task,
        opening: &Opening,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let record = Record::Task(task.id);
        if self.tasks.contains_key(&task.id) {
            return Err((Some(record), Corrupt::Duplicate));
        }
        // Only work the chief opens answers the builder: a round's task the daemon opens for the
        // builder's objective says nothing to a message.
        if Some(task.raised_by) == self.project.as_ref().map(|p| Party::Agent(p.ceo)) {
            self.builder_answered(ch);
        }
        if let Some(parent) = task.parent {
            let whole = self
                .tasks
                .get_mut(&parent)
                .ok_or(unknown(Record::Task(parent)))?;
            whole.children.push(task.id);
            ch.record(Record::Task(parent));
        }
        let state = TaskState::initial(opening);
        if let Some(a) = state.assignment() {
            self.gate.assigned(a.assignee);
        }
        if let Some(agent) = state.worked_by() {
            self.agent_mut(agent)?.open_tasks.push(task.id);
            ch.part(ProjectPart::Team).record(Record::Agent(agent));
        }
        let queued = queued_with(&state);
        if let Some(a) = queued {
            self.agent_mut(a)?.queued.push(task.id);
            ch.part(ProjectPart::Team).record(Record::Agent(a));
        }
        self.tasks.insert(
            task.id,
            TaskRecord {
                revision: s.seq.0,
                builder_request_id: None,
                milestone: None,
                assigned_to_builder: false,
                task: task.clone(),
                state,
                opened: s.at,
                queued: queued.map(|_| Queueing {
                    seq: s.seq,
                    at: s.at,
                }),
                scheduled: None,
                reassigned_from: None,
                // Tasks are never removed, so this counts every task opened before it.
                seq: self.tasks.len(),
                progress: None,
                handed_notes: BTreeMap::new(),
                priority: Priority::Normal,
                size: None,
                sizes: Vec::new(),
                turns: 0,
                send_backs: 0,
                done_at: None,
                sent_back: None,
                conflict: None,
                merged: None,
                children: Vec::new(),
                thread: Vec::new(),
                returns: 0,
                stated: state_effort(opening),
                spent: Money::ZERO,
                merge: None,
                candidate: None,
                merges: Vec::new(),
                approved: None,
                spec_links_override: None,
                discarded: None,
                spec_ids_override: None,
            },
        );
        ch.part(ProjectPart::Tasks).record(record);
        Ok(())
    }

    pub(super) fn task_event(
        &mut self,
        s: Stamp,
        id: TaskId,
        event: &TaskEvent,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let record = Record::Task(id);
        let rec = self.tasks.get(&id).ok_or(unknown(record))?;
        if matches!(
            event,
            TaskEvent::BuilderReopened | TaskEvent::BuilderCompleted { .. }
        ) && (s.by != Actor::Builder
            || matches!(event, TaskEvent::BuilderCompleted { .. }) && !rec.assigned_to_builder)
        {
            return Err((
                Some(record),
                crate::fold::Corrupt::InvalidBuilderEdit("builder authority required".into()),
            ));
        }
        if rec.assigned_to_builder
            && (matches!(s.by, Actor::Agent(_))
                && matches!(
                    event,
                    TaskEvent::Cancelled { .. } | TaskEvent::SizeSet { .. }
                )
                || matches!(
                    event,
                    TaskEvent::Delegated(_) | TaskEvent::Reassigned { .. }
                ))
        {
            return Err((
                Some(record),
                crate::fold::Corrupt::InvalidBuilderEdit(
                    "this task is assigned to the builder".into(),
                ),
            ));
        }
        let next = task::next(&rec.state, event).map_err(on(record))?;
        // A new delegation to the same worker reuses its task worktree.
        if matches!(rec.state, TaskState::Open)
            && let TaskEvent::Delegated(a) = event
        {
            for branch in self.branches.values_mut().filter(|b| {
                b.task == id
                    && b.worker == a.assignee
                    && b.status == crate::codebase::BranchStatus::Discarded
            }) {
                branch.status = crate::codebase::BranchStatus::Active;
                ch.record(Record::Branch(branch.id));
            }
        }

        // A note from an agent the task was handed on from is that agent's, not the task's.
        let noted_above = match (s.by, rec.state.assignment()) {
            (Actor::Agent(by), Some(a)) if a.assignee != by && a.handed_on_by(by) => Some(by),
            _ => None,
        };
        // Handed on, the note it had is its hander's; back with an agent, that agent's is its own.
        let (handed_by, back_with) = match (rec.state.assignment(), next.assignment()) {
            (Some(was), Some(now)) if now.handed_on_by(was.assignee) => (Some(was.assignee), None),
            (Some(was), Some(now)) if was.assignee != now.assignee => (None, Some(now.assignee)),
            _ => (None, None),
        };
        if let Some(a) = next.assignment() {
            self.gate.assigned(a.assignee);
        }
        let (was_queued, now_queued) = (queued_with(&rec.state), queued_with(&next));
        let scheduled = match event {
            TaskEvent::BuilderReopened => None,
            TaskEvent::Scheduled => next.assignment().map(|a| a.assignee),
            TaskEvent::Delegated(_) if matches!(next, TaskState::Pending(_)) => None,
            // Its new assignee has not been started on it: the scheduler tells it.
            TaskEvent::Reassigned { .. } => rec.state.assignment().map(|a| a.assignee),
            // Back with the agent that handed it on, which is told by what ended the hand-over.
            _ if next.assignment().map(|a| a.assignee)
                != rec.state.assignment().map(|a| a.assignee) =>
            {
                next.assignment().map(|a| a.assignee)
            }
            _ => rec.scheduled,
        };
        let before = held_by(&rec.state, rec.scheduled);
        let after = held_by(&next, scheduled);
        if was_queued != now_queued {
            if let Some(was) = was_queued {
                self.agent_mut(was)?.queued.retain(|t| *t != id);
                ch.part(ProjectPart::Team).record(Record::Agent(was));
            }
            if let Some(now) = now_queued {
                self.agent_mut(now)?.queued.push(id);
                ch.part(ProjectPart::Team).record(Record::Agent(now));
            }
        }
        // A task handed on, or back, moves from one agent's open tasks to another's.
        if before != after {
            if let Some(was) = before {
                self.agent_mut(was)?.open_tasks.retain(|t| *t != id);
                ch.part(ProjectPart::Team).record(Record::Agent(was));
            }
            if let Some(now) = after {
                self.agent_mut(now)?.open_tasks.push(id);
                ch.part(ProjectPart::Team).record(Record::Agent(now));
            }
        }
        let reflection = self
            .reflection_of(id)
            .map(|r| r.reflection.trigger.automatic());
        // A reflection's report is about the team, not an answer to anything the builder said.
        let to_builder = reflection.is_none()
            && next
                .assignment()
                .is_some_and(|a| a.delegator == Party::Builder);
        if to_builder && matches!(event, TaskEvent::Delegated(_) | TaskEvent::Reported(_)) {
            self.builder_answered(ch);
        }
        let automatic = reflection == Some(true);
        let rec = self.tasks.get_mut(&id).ok_or(unknown(record))?;
        rec.revision = s.seq.0;
        match event {
            TaskEvent::ProgressNoted(p) => match noted_above {
                Some(by) => {
                    rec.handed_notes.insert(by, p.clone());
                }
                None => rec.progress = Some(p.clone()),
            },
            TaskEvent::PrioritySet(p) => rec.priority = *p,
            TaskEvent::SizeSet { size, why } => {
                let change = SizeChange {
                    seq: s.seq,
                    at: s.at,
                    by: s.by,
                    from: rec.size,
                    to: *size,
                    why: why.clone(),
                };
                rec.size = Some(*size);
                rec.sizes.push(change.clone());
                rec.thread.push(ThreadEntry {
                    seq: s.seq,
                    at: s.at,
                    said: Said::Size(change),
                });
            }
            TaskEvent::SpecLinksSet(links) => rec.spec_links_override = Some(links.clone()),
            TaskEvent::SpecIdsSet(ids) => rec.spec_ids_override = Some(ids.clone()),
            TaskEvent::Delegated(a) => {
                rec.stated.get_or_insert(a.effort);
                if matches!(next, TaskState::Pending(_)) {
                    rec.queued = Some(Queueing {
                        seq: s.seq,
                        at: s.at,
                    });
                }
            }
            TaskEvent::Reassigned { .. } => {
                rec.reassigned_from = rec.state.assignment().map(|a| a.assignee);
            }

            TaskEvent::Reported(report) => {
                rec.sent_back = None;
                rec.conflict = None;
                if let Some(a) = next.assignment() {
                    rec.thread.push(ThreadEntry {
                        seq: s.seq,
                        at: s.at,
                        said: Said::Report {
                            by: a.assignee,
                            report: report.clone(),
                        },
                    });
                }
                // A reflection that started by itself shows in the Log, not in the chat.
                if !automatic
                    && next
                        .assignment()
                        .is_some_and(|a| a.delegator == Party::Builder)
                {
                    self.chat.push(ChatEntry {
                        seq: s.seq,
                        at: s.at,
                        item: ChatItem::Report {
                            task: id,
                            report: report.clone(),
                        },
                    });
                    ch.part(ProjectPart::Chat);
                }
            }
            TaskEvent::Reviewed(Verdict::SendBack { note, .. }) => {
                rec.sent_back = Some(note.clone());
                rec.returns += 1;
                rec.send_backs += 1;
            }
            // A handed task's cancel closes only the hand-over: the task goes on.
            TaskEvent::Reviewed(Verdict::Discard { reason }) | TaskEvent::Cancelled { reason }
                if matches!(next, TaskState::Cancelled(..)) =>
            {
                rec.discarded = Some(reason.clone());
            }
            TaskEvent::MergeFailed { conflict, .. } => {
                rec.conflict = Some(conflict.clone());
                rec.returns += 1;
            }
            TaskEvent::Merged { commit } => {
                rec.merged = Some(commit.clone());
                rec.merges.push(commit.clone());
            }
            TaskEvent::BuilderReopened => {
                rec.discarded = None;
                rec.done_at = None;
                rec.returns += 1;
            }
            TaskEvent::Reopened { note } => {
                rec.discarded = None;
                rec.sent_back = Some(note.clone());
                rec.returns += 1;
                rec.done_at = None;
            }
            _ => {}
        }
        if matches!(next, TaskState::PersonDone { .. } | TaskState::Done(..))
            && !matches!(
                rec.state,
                TaskState::PersonDone { .. } | TaskState::Done(..)
            )
        {
            rec.done_at = Some(s.at);
        }
        if !next.approved() {
            rec.candidate = None;
            rec.approved = None;
        }
        if let Some(hander) = handed_by
            && let Some(note) = rec.progress.take()
        {
            rec.handed_notes.insert(hander, note);
        }
        if let Some(note) = back_with.and_then(|agent| rec.handed_notes.remove(&agent)) {
            rec.progress = Some(note);
        }
        rec.scheduled = scheduled;
        rec.state = next;
        ch.part(ProjectPart::Tasks)
            .part(ProjectPart::Team)
            .record(record);
        Ok(())
    }

    pub(super) fn message_sent(
        &mut self,
        s: Stamp,
        m: &crate::message::Message,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let record = Record::Message(m.id);
        if self.messages.contains_key(&m.id) {
            return Err((Some(record), Corrupt::Duplicate));
        }
        if let Route::Between { from, to } = m.route {
            self.agent_mut(from)?;
            self.agent_mut(to)?;
        }
        if let Some(to) = m.in_reply_to {
            let original = self
                .messages
                .get_mut(&to)
                .ok_or(unknown(Record::Message(to)))?;
            original.reply.get_or_insert(m.id);
            ch.record(Record::Message(to));
        }
        self.messages.insert(
            m.id,
            MessageRecord {
                message: m.clone(),
                at: s.at,
                reply: None,
                answer: Answer::Unread,
            },
        );
        if m.route == Route::CeoToBuilder {
            self.builder_answered(ch);
        }
        if !matches!(m.route, Route::Between { .. }) {
            self.chat.push(ChatEntry {
                seq: s.seq,
                at: s.at,
                item: ChatItem::Message(m.id),
            });
            ch.part(ProjectPart::Chat);
        }
        ch.record(record);
        Ok(())
    }

    pub(super) fn action_event(
        &mut self,
        at: Timestamp,
        id: ActionId,
        event: &ActionEvent,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let record = Record::Action(id);
        let rec = self.actions.get_mut(&id).ok_or(unknown(record))?;
        let before = rec.state;
        rec.state = action::next(&rec.state, event).map_err(on(record))?;
        if before == action::ActionState::Approved {
            self.gate.left_approved(&rec.action);
        }
        if matches!(event, ActionEvent::Approved) {
            self.gate.approved(&rec.action);
        }
        match event {
            ActionEvent::Classified(c) => rec.classification = Some(c.clone()),
            ActionEvent::Held => {
                ch.part(ProjectPart::HeldActions);
            }
            ActionEvent::Approved | ActionEvent::Denied => {
                rec.decided = Some(at);
                ch.part(ProjectPart::HeldActions);
            }
            ActionEvent::Failed { error } => rec.error = Some(error.clone()),
            _ => {}
        }
        ch.record(record);
        Ok(())
    }

    /// One event for the whole of a routine request out, folded as its proposal and steps would
    /// be, so it makes the same record and the action machine checks it the same way.
    pub(super) fn routine_egress(
        &mut self,
        s: Stamp,
        r: &RoutineEgress,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        self.action_proposed(s, &r.proposed(), ch)?;
        for step in r.steps() {
            self.action_event(s.at, r.action, &step, ch)?;
        }
        Ok(())
    }

    /// The chief answered the builder, or opened or took up work: every message of the builder's
    /// it had read by then is handled.
    fn builder_answered(&mut self, ch: &mut Ch) {
        for (id, m) in &mut self.messages {
            if m.answer == Answer::Read {
                m.answer = Answer::Handled;
                ch.record(Record::Message(*id));
            }
        }
    }

    /// A turn of the chief's was given these items: the builder's messages among them are read,
    /// and one that says it needs no reply is handled by being read.
    pub(super) fn builder_read(&mut self, messages: &[MessageId], ch: &mut Ch) {
        for id in messages {
            if let Some(m) = self.messages.get_mut(id)
                && m.message.route == Route::BuilderToCeo
                && m.answer == Answer::Unread
            {
                m.answer = if crate::message::asks_nothing(&m.message.body) {
                    Answer::Handled
                } else {
                    Answer::Read
                };
                ch.record(Record::Message(*id));
            }
        }
    }

    pub(super) fn committed_trial(&self, trial: TrialId) -> Result<(), Fail> {
        let record = Record::Trial(trial);
        match self.trials.get(&trial) {
            None => Err(unknown(record)),
            Some(t) if t.state == TrialState::Committed => Ok(()),
            Some(_) => Err((Some(record), Corrupt::TrialNotCommitted)),
        }
    }
}

/// The effort a task was delegated at when it opened delegated.
fn state_effort(opening: &Opening) -> Option<crate::effort::Effort> {
    match opening {
        Opening::Raised => None,
        Opening::Delegated(a) => Some(a.effort),
    }
}

/// The agent a task is open work of: its worker while the turn is its (In progress, or In review
/// with changes requested), and while x100 has started it on the task still Pending.
fn held_by(state: &TaskState, scheduled: Option<AgentId>) -> Option<AgentId> {
    match state {
        TaskState::Pending(a) if scheduled == Some(a.assignee) => Some(a.assignee),
        s => s.worked_by(),
    }
}

/// The assignee of a Pending task.
fn queued_with(state: &TaskState) -> Option<AgentId> {
    match state {
        TaskState::Pending(a) => Some(a.assignee),
        _ => None,
    }
}

/// An agent's jobs show in its view. The daemon's routines show only in the Log.
fn job_changed(does: &ProjectJob, id: JobId, ch: &mut Ch) {
    ch.record(Record::Job(id));
    match does {
        ProjectJob::Wake {
            scheduled_by,
            agent,
            ..
        } => {
            ch.part(ProjectPart::Team)
                .record(Record::Agent(*scheduled_by))
                .record(Record::Agent(*agent));
        }
        ProjectJob::Delegate {
            scheduled_by, to, ..
        } => {
            ch.part(ProjectPart::Team)
                .record(Record::Agent(*scheduled_by))
                .record(Record::Agent(*to));
        }
        ProjectJob::Routine(_) => {}
    }
}

fn file_changed(id: FileId, attached: bool, ch: &mut Ch) {
    ch.part(ProjectPart::Files).record(Record::File(id));
    if attached {
        ch.part(ProjectPart::Chat);
    }
}
