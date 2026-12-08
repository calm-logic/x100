use super::{Ch, ProjectPart, ProjectState, Stamp};
use crate::agent::AgentState;
use crate::comment::{Comment, Said, Target, ThreadEntry};
use crate::file::FileRef;
use crate::fold::records::TaskRecord;
use crate::fold::{Corrupt, Fail, Record, unknown};
use crate::id::{AgentId, FileId, TaskId};
use crate::party::{Actor, Party};
use crate::task::{Level, Outcome, Phase, TaskState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rollup {
    pub phase: Phase,
    pub below: usize,
    pub finished_below: usize,
    pub failed_below: usize,
    pub evidence_below: usize,
}

impl ProjectState {
    pub(super) fn evidence_recorded(&mut self, s: Stamp, task: TaskId, f: &FileRef, ch: &mut Ch) {
        if let Some(rec) = self.tasks.get_mut(&task) {
            rec.thread.push(ThreadEntry {
                seq: s.seq,
                at: s.at,
                said: Said::Evidence {
                    file: f.id,
                    by: f.added_by,
                },
            });
            ch.part(ProjectPart::Tasks).record(Record::Task(task));
        }
    }

    pub(super) fn evidence_removed(&mut self, task: TaskId, file: FileId, ch: &mut Ch) {
        if let Some(rec) = self.tasks.get_mut(&task) {
            rec.thread
                .retain(|e| !matches!(e.said, Said::Evidence { file: f, .. } if f == file));
            ch.part(ProjectPart::Tasks).record(Record::Task(task));
        }
    }

    pub(super) fn commented(&mut self, s: Stamp, c: &Comment, ch: &mut Ch) -> Result<(), Fail> {
        if let Party::Agent(a) = c.by {
            self.agent_mut(a)?;
        }
        let (thread, record, part) = match &c.on {
            Target::Task(t) => (
                self.tasks.get_mut(t).map(|r| &mut r.thread),
                Record::Task(*t),
                ProjectPart::Tasks,
            ),
            Target::File(f) => (
                self.files.get_mut(f).map(|r| &mut r.thread),
                Record::File(*f),
                ProjectPart::Files,
            ),
            Target::SpecItem { spec, item } => match self.spec_item_of(*spec, item) {
                Some(id) => (
                    self.spec_items.get_mut(&id).map(|r| &mut r.thread),
                    Record::SpecEntity(id),
                    ProjectPart::Specs,
                ),
                None => (None, Record::Spec(*spec), ProjectPart::Specs),
            },
            Target::Spec(spec) => (
                self.spec_items.get_mut(spec).map(|r| &mut r.thread),
                Record::SpecEntity(*spec),
                ProjectPart::Specs,
            ),
        };
        let thread = thread.ok_or(unknown(record))?;
        let has = |id| {
            thread
                .iter()
                .filter_map(ThreadEntry::comment)
                .any(|k| k.id == id)
        };
        if has(c.id) {
            return Err((Some(record), Corrupt::Duplicate));
        }
        if c.in_reply_to.is_some_and(|r| !has(r)) {
            return Err((Some(record), Corrupt::Unknown));
        }
        thread.push(ThreadEntry {
            seq: s.seq,
            at: s.at,
            said: Said::Comment(c.clone()),
        });
        ch.part(part).record(record);
        Ok(())
    }

    pub fn opened_tasks(&self) -> Vec<&TaskRecord> {
        let mut order: Vec<_> = self.tasks().collect();
        order.sort_by_key(|t| (t.seq, t.task.id));
        order
    }

    pub fn roots(&self) -> Vec<&TaskRecord> {
        let mut top: Vec<_> = self
            .tasks
            .values()
            .filter(|t| t.task.parent.is_none())
            .collect();
        top.sort_by_key(|t| t.seq);
        top
    }

    pub fn subtasks(&self, task: TaskId) -> impl Iterator<Item = &TaskRecord> {
        self.tasks
            .get(&task)
            .into_iter()
            .flat_map(|t| &t.children)
            .filter_map(|c| self.tasks.get(c))
    }

    pub fn ancestry(&self, task: TaskId) -> Vec<TaskId> {
        std::iter::successors(Some(task), |t| self.tasks.get(t)?.task.parent)
            .filter(|t| self.tasks.contains_key(t))
            .collect()
    }

    pub fn level(&self, task: TaskId) -> Option<Level> {
        self.tasks
            .contains_key(&task)
            .then(|| Level::at(self.ancestry(task).len() - 1))
    }

    pub fn rollup(&self, task: TaskId) -> Option<Rollup> {
        let rec = self.tasks.get(&task)?;
        let mut out = Rollup {
            phase: rec.state.phase(),
            below: 0,
            finished_below: 0,
            failed_below: 0,
            evidence_below: 0,
        };
        for c in &rec.children {
            let own = self.tasks.get(c).map(|t| &t.state);
            if matches!(own, Some(TaskState::Cancelled(..))) {
                continue;
            }
            let Some(child) = self.rollup(*c) else {
                continue;
            };
            out.phase = out.phase.max(child.phase);
            out.below += 1 + child.below;
            out.finished_below +=
                usize::from(own.is_some_and(|s| s.phase() == Phase::Done)) + child.finished_below;
            out.failed_below += usize::from(matches!(
                own,
                Some(TaskState::Done(_, r)) if matches!(r.outcome, Outcome::Failed(_))
            )) + child.failed_below;
            out.evidence_below += self.evidence_in(*c) + child.evidence_below;
        }
        Some(out)
    }

    fn evidence_in(&self, task: TaskId) -> usize {
        self.tasks.get(&task).map_or(0, |t| {
            t.thread
                .iter()
                .filter(|e| matches!(e.said, Said::Evidence { .. } | Said::EvidenceItem { .. }))
                .count()
        })
    }

    pub fn task_owner(&self, task: TaskId) -> Option<AgentId> {
        let rec = self.tasks.get(&task)?;
        match rec.state.assignment() {
            Some(a) => Some(a.assignee),
            None => self.hands_out(rec.task.parent),
        }
    }

    pub fn hands_out(&self, parent: Option<TaskId>) -> Option<AgentId> {
        let project_lead = self.project.as_ref()?.lead;
        let holder = parent
            .into_iter()
            .flat_map(|p| self.ancestry(p))
            .find_map(|t| {
                let state = &self.tasks.get(&t)?.state;
                (state.phase() == Phase::Active || matches!(state, TaskState::Pending(_)))
                    .then(|| state.assignment().map(|a| a.assignee))?
            });
        Some(holder.unwrap_or(project_lead))
    }

    pub fn comment_route(&self, on: Target) -> Option<AgentId> {
        let project = self.project.as_ref()?;
        let owner = match on {
            Target::Task(t) => {
                self.tasks.get(&t)?;
                self.task_owner(t)
            }
            Target::File(f) => {
                let file = &self.files.get(&f)?.file;
                if let Some(ev) = &file.evidence
                    && self.tasks.contains_key(&ev.task)
                {
                    self.task_owner(ev.task)
                } else {
                    match file.added_by {
                        Party::Agent(a) => Some(a),
                        Party::Builder => self
                            .tasks
                            .values()
                            .filter(|t| t.task.attachments.contains(&f))
                            .find_map(|t| self.task_owner(t.task.id)),
                    }
                }
            }
            Target::SpecItem { spec, .. } => {
                self.specs.get(&spec)?;
                Some(project.lead)
            }
            Target::Spec(spec) => {
                self.spec_items.get(&spec)?;
                Some(project.lead)
            }
        };
        let live = |a: AgentId| {
            self.agents
                .get(&a)
                .is_some_and(|r| r.state != AgentState::Retired)
        };
        let mut at = owner.unwrap_or(project.lead);
        while at != project.lead && !live(at) {
            at = project.team.parent(at).unwrap_or(project.lead);
        }
        Some(at)
    }

    pub fn thread(&self, on: Target) -> Option<&[ThreadEntry]> {
        match on {
            Target::Task(t) => self.tasks.get(&t).map(|r| r.thread.as_slice()),
            Target::File(f) => self.files.get(&f).map(|r| r.thread.as_slice()),
            Target::SpecItem { spec, item } => self
                .spec_item_of(spec, &item)
                .and_then(|id| self.spec_items.get(&id))
                .map(|r| r.thread.as_slice()),
            Target::Spec(spec) => self.spec_items.get(&spec).map(|r| r.thread.as_slice()),
        }
    }

    pub fn holds_branch(&self, agent: AgentId, task: TaskId) -> bool {
        self.ancestry(task).into_iter().any(|t| {
            self.tasks.get(&t).is_some_and(|r| match &r.state {
                TaskState::Pending(a) => a.assignee == agent,
                s => s.worked_by() == Some(agent),
            })
        })
    }

    pub fn size_authority(&self, task: TaskId, by: Actor) -> Result<(), String> {
        let rec = self
            .tasks
            .get(&task)
            .ok_or_else(|| format!("there is no task {task}"))?;
        match &rec.state {
            TaskState::PersonDone { .. } | TaskState::Done(..) => {
                return Err(format!(
                    "task {task} is Done: its size is the estimate it was worked to"
                ));
            }
            TaskState::Cancelled(..) => {
                return Err(format!(
                    "task {task} is Cancelled: it has no size to change"
                ));
            }
            _ => {}
        }
        if rec.assigned_to_builder && matches!(by, Actor::Agent(_)) {
            return Err("task is assigned to the builder".into());
        }
        let me = match by {
            Actor::Builder => return Ok(()),
            Actor::Daemon => return Err("the daemon does not size tasks".to_owned()),
            Actor::Agent(me) => me,
        };
        let may = match rec.state.assignment() {
            Some(a) => a.delegated_by(Party::Agent(me)),
            None => {
                rec.task.raised_by == Party::Agent(me)
                    || rec.task.parent.is_some_and(|p| self.holds_branch(me, p))
            }
        };
        if may {
            Ok(())
        } else {
            Err(format!(
                "you did not delegate task {task}: only its delegator or the builder changes its \
                 size. Say in a comment on the task what you think its size should be"
            ))
        }
    }

    pub fn outcomes(&self) -> Vec<crate::fold::records::TaskOutcome> {
        let mut all: Vec<_> = self.tasks.values().collect();
        all.sort_by_key(|t| t.seq);
        all.into_iter().map(|t| t.outcome()).collect()
    }
}
