use std::collections::BTreeMap;

use super::{Ch, ProjectPart, ProjectState, Stamp};
use crate::action::{self, Action, ActionEvent, RoutineEgress};
use crate::capacity::Priority;
use crate::comment::{Said, ThreadEntry};
use crate::event::Seq;
use crate::file::FileRef;
use crate::fold::records::{
    ActionRecord, Answer, ChatEntry, ChatItem, FileRecord, JobRecord, LoadedSkill, MessageRecord,
    Queueing, SkillRecord, TaskRecord,
};
use crate::fold::{Corrupt, Fail, Record, on, unknown};
use crate::git::CommitId;
use crate::id::{ActionId, AgentId, FileId, JobId, MessageId, TaskId};
use crate::job::{self, Job, JobEvent, ProjectJob};
use crate::message::Route;
use crate::money::Money;
use crate::party::{Actor, Party};
use crate::size::SizeChange;
use crate::skill::{SkillName, SkillOrigin, SkillScope, SkillVersion};
use crate::task::{self, Opening, Task, TaskEvent, TaskState, Verdict};
use crate::time::Timestamp;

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
        self.remember_action(a);
        self.lead_proposed(s.seq, a);
        let reflects = self.is_of_a_reflection(a);
        let proposal = matches!(
            &a.request,
            action::Request::Tool {
                call: crate::tool::ToolCall::ProposeChange(_),
                ..
            }
        );
        if proposal
            && self.project.as_ref().is_some_and(|p| p.lead == a.agent)
            && let Some(open) = self.open_reflection_mut()
        {
            open.proposals.push(a.id);
        }
        if let action::Request::Merge {
            task: Some(task), ..
        } = &a.request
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
                reflects,
            },
        );
        ch.record(Record::Action(a.id));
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

    pub(super) fn skill_loaded(
        &mut self,
        agent: &AgentId,
        skill: &SkillName,
        origin: SkillOrigin,
        version: SkillVersion,
        revision: Option<&CommitId>,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let skills = &mut self.agent_mut(*agent)?.skills;
        let loaded = LoadedSkill {
            skill: skill.clone(),
            origin,
            version,
            revision: revision.cloned(),
        };
        match skills.iter_mut().find(|l| l.skill == *skill) {
            Some(l) => *l = loaded,
            None => skills.push(loaded),
        }
        ch.part(ProjectPart::Team).record(Record::Agent(*agent));
        Ok(())
    }

    pub(super) fn skill_committed(
        &mut self,
        scope: SkillScope,
        skill: &SkillName,
        version: SkillVersion,
        commit: &CommitId,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let record = SkillRecord {
            scope,
            skill: skill.clone(),
            version,
            commit: commit.clone(),
        };
        match self
            .skills
            .binary_search_by(|r| (r.scope, &r.skill).cmp(&(scope, skill)))
        {
            Ok(i) => self.skills[i] = record,
            Err(i) => self.skills.insert(i, record),
        }
        ch.part(ProjectPart::Team);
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
        if Some(task.raised_by) == self.project.as_ref().map(|p| Party::Agent(p.lead)) {
            self.builder_answered(s.seq, task.conversation.into(), ch);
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
        if let Some(agent) = held_by(&state) {
            self.agent_mut(agent)?.open_tasks.insert(0, task.id);
            ch.part(ProjectPart::Team).record(Record::Agent(agent));
        }
        let pending = matches!(state, TaskState::Pending(_));
        self.tasks.insert(
            task.id,
            TaskRecord {
                transitions: Vec::new(),
                revision: s.seq.0,
                builder_request_id: None,
                milestone: None,
                assigned_to_builder: false,
                task: task.clone(),
                reviews: opening.reviews(),
                state,
                opened: s.at,
                queued: pending.then_some(Queueing {
                    seq: s.seq,
                    at: s.at,
                }),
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
                last_note: None,
                verdict_by: None,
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
                discarded: None,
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
                || matches!(event, TaskEvent::Delegated(_)))
        {
            return Err((
                Some(record),
                crate::fold::Corrupt::InvalidBuilderEdit(
                    "this task is assigned to the builder".into(),
                ),
            ));
        }
        let next = task::next(&rec.state, event).map_err(on(record))?;
        if matches!(rec.state, TaskState::Open)
            && let TaskEvent::Delegated(a) = event
        {
            for branch in self.branches.values_mut().filter(|b| {
                b.task == Some(id)
                    && b.worker == a.assignee
                    && b.status == crate::codebase::BranchStatus::Discarded
            }) {
                branch.status = crate::codebase::BranchStatus::Active;
                ch.record(Record::Branch(branch.id));
            }
        }

        let noted_above = match (s.by, rec.state.assignment()) {
            (Actor::Agent(by), Some(a)) if a.assignee != by && a.handed_on_by(by) => Some(by),
            _ => None,
        };
        let (handed_by, back_with) = match (rec.state.assignment(), next.assignment()) {
            (Some(was), Some(now)) if now.handed_on_by(was.assignee) => (Some(was.assignee), None),
            (Some(was), Some(now)) if was.assignee != now.assignee => (None, Some(now.assignee)),
            _ => (None, None),
        };
        if let Some(a) = next.assignment() {
            self.gate.assigned(a.assignee);
        }
        let before = held_by(&rec.state);
        let after = held_by(&next);
        if before != after {
            if let Some(was) = before {
                self.agent_mut(was)?.open_tasks.retain(|t| *t != id);
                ch.part(ProjectPart::Team).record(Record::Agent(was));
            }
            if let Some(now) = after {
                let held = &mut self.agent_mut(now)?.open_tasks;
                match next {
                    TaskState::Pending(_) => held.insert(0, id),
                    _ => held.push(id),
                }
                ch.part(ProjectPart::Team).record(Record::Agent(now));
            }
        } else if let (Some(now), TaskEvent::Started) = (after, event) {
            let held = &mut self.agent_mut(now)?.open_tasks;
            held.retain(|t| *t != id);
            held.push(id);
            ch.part(ProjectPart::Team).record(Record::Agent(now));
        }
        let to_builder = self.reflection_of(id).is_none()
            && next
                .assignment()
                .is_some_and(|a| a.delegator == Party::Builder);
        if to_builder
            && matches!(event, TaskEvent::Reported(_))
            && self.task_target(id) == self.lead_thread_at(s.seq).into()
        {
            self.lead_reported_to_the_builder();
        }
        if to_builder && matches!(event, TaskEvent::Delegated(_) | TaskEvent::Reported(_)) {
            self.builder_answered(s.seq, self.task_target(id), ch);
        }
        let rec = self.tasks.get_mut(&id).ok_or(unknown(record))?;
        if let TaskEvent::Reviewed(verdict) = event {
            rec.verdict_by = match s.by {
                Actor::Agent(a) => Some(Party::Agent(a)),
                Actor::Builder => Some(Party::Builder),
                Actor::Daemon => None,
            };
            let by_its_assignee =
                rec.verdict_by == next.assignment().map(|a| Party::Agent(a.assignee));
            match verdict {
                Verdict::SendBack { note, .. } if !by_its_assignee => {
                    rec.last_note = Some(note.clone());
                }
                Verdict::SendBack { .. } => {}
                Verdict::Accept | Verdict::Discard { .. } => rec.last_note = None,
            }
        }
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
            TaskEvent::SpecsSet(links) => rec.task.specs = links.clone(),
            TaskEvent::Delegated(a) => {
                rec.stated.get_or_insert(a.effort);
                if matches!(next, TaskState::Pending(_)) {
                    rec.queued = Some(Queueing {
                        seq: s.seq,
                        at: s.at,
                    });
                }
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
                if to_builder {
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
        let before = crate::task_search::TaskStatus::from_state(&rec.state);
        let after = crate::task_search::TaskStatus::from_state(&next);
        if before != after {
            rec.transitions.push((s.seq, before, after));
        }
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
        if let Route::BuilderToAgent { to } = m.route {
            self.agent_mut(to)?;
        }
        if let Route::Between { from, to } = m.route {
            self.agent_mut(from)?;
            self.agent_mut(to)?;
        }
        if let Route::ToOutside { from: ours, .. } | Route::FromOutside { to: ours, .. } = m.route {
            self.agent_mut(ours)?;
        }
        if let Some(to) = m.in_reply_to {
            let original = self
                .messages
                .get_mut(&to)
                .ok_or(unknown(Record::Message(to)))?;
            if m.replies_to(&original.message) {
                original.reply.get_or_insert(m.id);
                ch.record(Record::Message(to));
            }
        }
        let at = m.written.as_ref().map_or(s.at, |w| w.at);
        self.conversations.sent(m);
        self.messages.insert(
            m.id,
            MessageRecord {
                delivered: None,
                message: m.clone(),
                at,
                seq: s.seq,
                reply: None,
                answer: Answer::Unread,
            },
        );
        if m.route == Route::LeadToBuilder {
            self.builder_answered(
                m.written.as_ref().map_or(s.seq, |w| w.after),
                m.thread.into(),
                ch,
            );
        }
        if let Some(written) = &m.written {
            self.lead_turn.answered(written.after, m.id);
        }
        if !matches!(
            m.route,
            Route::Between { .. }
                | Route::BuilderToAgent { .. }
                | Route::ToOutside { .. }
                | Route::FromOutside { .. }
        ) {
            self.chat.push(ChatEntry {
                seq: s.seq,
                at,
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
            ActionEvent::CarriedOut => self.lead_wait_carried_out(id),
            ActionEvent::Failed { error } => rec.error = Some(error.clone()),
            ActionEvent::NotSent { why } => rec.error = Some(format!("not sent: {why}")),
            ActionEvent::Refused { error } => {
                rec.error = Some(error.clone());
                ch.part(ProjectPart::HeldActions);
            }
            _ => {}
        }
        ch.record(record);
        Ok(())
    }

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

    fn builder_answered(&mut self, written: Seq, target: crate::message::ChatTarget, ch: &mut Ch) {
        let unread = self.lead_turn.unread_at(written);
        for (id, m) in &mut self.messages {
            if target == m.message.thread.into() && m.answer == Answer::Read && !unread.contains(id)
            {
                m.answer = Answer::Handled;
                ch.record(Record::Message(*id));
            }
        }
    }

    pub(super) fn builder_read(
        &mut self,
        messages: &[MessageId],
        run: crate::id::RunId,
        seq: Seq,
        ch: &mut Ch,
    ) {
        for id in messages {
            let Some(m) = self.messages.get_mut(id) else {
                continue;
            };
            if matches!(m.message.route, Route::BuilderToAgent { .. }) && m.delivered.is_none() {
                m.delivered = Some((run, seq));
                ch.record(Record::Message(*id));
            }
            if m.message.route == Route::BuilderToLead && m.answer == Answer::Unread {
                m.answer = if crate::message::asks_nothing(&m.message.body) {
                    Answer::Handled
                } else {
                    Answer::Read
                };
                ch.record(Record::Message(*id));
            }
        }
    }
}

fn state_effort(opening: &Opening) -> Option<crate::effort::Effort> {
    opening.given().map(|a| a.effort)
}

fn held_by(state: &TaskState) -> Option<AgentId> {
    match state {
        TaskState::Pending(a) => Some(a.assignee),
        s => s.worked_by(),
    }
}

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
        ProjectJob::Delegate { scheduled_by, .. } => {
            ch.part(ProjectPart::Team)
                .record(Record::Agent(*scheduled_by));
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
