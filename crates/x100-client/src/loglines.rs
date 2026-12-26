use std::collections::hash_map::Entry;
use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use x100_core::action::{
    ActionEvent, ActionState, Classification, Ended, Request, Risk, egress_is_read,
};
use x100_core::comment::{Comment, Target};
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::ActionRecord;
use x100_core::id::{ActionId, AgentId, FileId, RunId, TaskId};
use x100_core::party::{Actor, Party};
use x100_core::run::RunEvent;
use x100_core::time::Timestamp;
use x100_core::tool::ToolCall;

use crate::wording::{self, Names};
use crate::words;

pub fn learn_file_names(events: &[Envelope<ProjectEvent>], files: &mut HashMap<FileId, String>) {
    for e in events {
        if let ProjectEvent::FileAdded(f) = &e.event {
            files.insert(f.id, f.name.clone());
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum About {
    Task(TaskId),
    File(FileId),
    Run(AgentId, RunId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub seq: Seq,
    pub through: Seq,
    pub housekeeping: bool,
    pub at: String,
    pub by: Option<AgentId>,
    pub about: Option<About>,
    pub who: String,
    pub text: String,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum View {
    #[default]
    Compact,
    Housekeeping,
    Audit,
}

impl LogLines {
    pub fn view(&self, view: View) -> Vec<&Row> {
        (0..self.view_len(view))
            .filter_map(|i| self.view_get(view, i))
            .collect()
    }

    pub fn view_len(&self, view: View) -> usize {
        match view {
            View::Compact => self.compact.len(),
            View::Housekeeping => self.shown.len(),
            View::Audit => self.made.len(),
        }
    }

    pub fn view_get(&self, view: View, index: usize) -> Option<&Row> {
        match view {
            View::Compact => self.compact.get(index).and_then(|&i| self.get(i)),
            View::Housekeeping => self.get(index),
            View::Audit => self.made.get(index).map(|m| &m.row),
        }
    }
}

fn housekeeping(event: &ProjectEvent, n: &Names) -> bool {
    use x100_core::job::{JobEvent, ProjectJob, ProjectRoutine};
    use x100_core::ledger::{Charge, ChargeSource};
    use x100_core::run::LeaseEvent;
    match event {
        ProjectEvent::JobScheduled(job) => matches!(
            job.does,
            ProjectJob::Routine(ProjectRoutine::EndWarmPeriod { .. } | ProjectRoutine::AfterMerge)
        ),
        ProjectEvent::Job { job, .. }
            if n.project
                .job(*job)
                .is_some_and(|j| j.job.does == ProjectJob::Routine(ProjectRoutine::AfterMerge)) =>
        {
            true
        }
        ProjectEvent::Job {
            job,
            event: JobEvent::Cancelled { .. },
        } => n.project.job(*job).is_some_and(|j| {
            matches!(
                j.job.does,
                ProjectJob::Routine(ProjectRoutine::EndWarmPeriod { .. })
            )
        }),
        ProjectEvent::Run {
            event: RunEvent::Checkpointed { .. },
            ..
        }
        | ProjectEvent::BuildOutputMeasured { .. }
        | ProjectEvent::BranchRefreshed { .. }
        | ProjectEvent::Lease {
            event: LeaseEvent::ContextReported(_),
            ..
        }
        | ProjectEvent::Charged(Charge {
            source: ChargeSource::Turn { .. },
            ..
        }) => true,
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    UnderWay,
    CarriedOut,
    NeverFolds,
}

#[derive(Debug)]
struct Made {
    row: Row,
    at: Timestamp,
    action: Option<(ActionId, Step)>,
    comment: Option<Comment>,
}

#[derive(Debug)]
enum Shown {
    Made(usize),
    Run(Row),
}

#[derive(Debug, Default)]
pub struct LogLines {
    made: VecDeque<Made>,
    shown: Vec<Shown>,
    compact: Vec<usize>,
}

impl LogLines {
    pub fn add_newer(&mut self, events: &[Envelope<ProjectEvent>], n: &Names) {
        for e in events {
            self.made.push_front(made(e, n));
        }
        self.refold(n);
    }

    pub fn add_older(&mut self, events: &[Envelope<ProjectEvent>], n: &Names) {
        for e in events.iter().rev() {
            self.made.push_back(made(e, n));
        }
        self.refold(n);
    }

    pub fn len(&self) -> usize {
        self.shown.len()
    }

    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }

    pub fn get(&self, i: usize) -> Option<&Row> {
        self.shown.get(i).map(|s| self.row(s))
    }

    pub fn front(&self) -> Option<&Row> {
        self.get(0)
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Row> + ExactSizeIterator {
        self.shown.iter().map(|s| self.row(s))
    }

    pub fn raw_iter(&self) -> impl DoubleEndedIterator<Item = &Row> + ExactSizeIterator {
        self.made.iter().map(|m| &m.row)
    }

    fn row<'a>(&'a self, s: &'a Shown) -> &'a Row {
        match s {
            Shown::Made(i) => &self.made[*i].row,
            Shown::Run(r) => r,
        }
    }

    fn refold(&mut self, n: &Names) {
        let mut seen: HashMap<ActionId, Step> = HashMap::new();
        let mut latest: HashMap<ActionId, Seq> = HashMap::new();
        for m in &self.made {
            if let Some((id, step)) = m.action {
                latest
                    .entry(id)
                    .and_modify(|seq| *seq = (*seq).max(m.row.seq))
                    .or_insert(m.row.seq);
                let s = seen.entry(id).or_insert(Step::UnderWay);
                if step == Step::NeverFolds || *s == Step::UnderWay {
                    *s = step;
                }
            }
        }

        let comments = comment_outcomes(&self.made, n, &seen);
        let mut runs: Vec<Run> = Vec::new();
        let mut run_of: HashMap<ActionId, usize> = HashMap::new();
        let mut open: HashMap<AgentId, usize> = HashMap::new();
        let mut reads: HashMap<AgentId, HashMap<&str, usize>> = HashMap::new();
        for m in self.made.iter().rev() {
            let id = m.action.map(|(id, _)| id);
            let action = id.and_then(|id| n.project.action(id));
            let routine = action.and_then(|a| routine(a, &seen));
            match routine {
                Some(rated) if !comments.contains_key(&rated.record.action.id) => {
                    let action = rated.record.action.id;
                    let Entry::Vacant(free) = run_of.entry(action) else {
                        continue;
                    };
                    let agent = rated.record.action.agent;
                    let request = &rated.record.action.request;
                    let read_host = match action_key(request) {
                        Some(ActionKey::EgressRead(host)) => Some(host),
                        _ => None,
                    };
                    let previous = match read_host {
                        Some(host) => reads.get(&agent).and_then(|hosts| hosts.get(host)),
                        None => open.get(&agent),
                    };
                    let i = match previous {
                        Some(&i) if runs[i].can_join(&rated, m.at) => i,
                        _ => {
                            runs.push(Run {
                                rated,
                                began: m.at,
                                count: 0,
                            });
                            runs.len() - 1
                        }
                    };
                    runs[i].count += 1;
                    if let Some(host) = read_host {
                        reads.entry(agent).or_default().insert(host, i);
                        open.remove(&agent);
                    } else {
                        open.insert(agent, i);
                        if !matches!(request, Request::Egress { .. }) {
                            reads.remove(&agent);
                        }
                    }
                    free.insert(i);
                }
                _ => {
                    if let Some(agent) = m.row.by.or_else(|| action.map(|a| a.action.agent)) {
                        open.remove(&agent);
                        reads.remove(&agent);
                    }
                }
            }
        }

        let comment_rows: HashMap<_, _> = comments
            .iter()
            .map(|(&action, &row)| (row, action))
            .collect();
        let task_numbers: HashMap<TaskId, usize> = if comments.is_empty() {
            HashMap::new()
        } else {
            n.project
                .opened_tasks()
                .into_iter()
                .enumerate()
                .map(|(i, task)| (task.task.id, i + 1))
                .collect()
        };
        let mut through = vec![Seq(0); runs.len()];
        for m in &self.made {
            if let Some(r) = m.action.and_then(|(id, _)| run_of.get(&id)) {
                through[*r] = through[*r].max(m.row.seq);
            }
        }
        let mut placed = vec![false; runs.len()];
        let mut shown = Vec::with_capacity(self.made.len());
        for (i, m) in self.made.iter().enumerate().rev() {
            if let Some(id) = comment_rows.get(&i)
                && let Some(comment) = &m.comment
                && let Target::Task(task) = comment.on
                && let Some(rated) = n
                    .project
                    .action(*id)
                    .and_then(|a| a.classification.as_ref())
            {
                shown.push(Shown::Run(Row {
                    through: latest.get(id).copied().unwrap_or(m.row.seq).max(m.row.seq),
                    text: wording::rated_task_comment(
                        n,
                        comment,
                        task,
                        task_numbers.get(&task).copied(),
                        rated,
                    ),
                    ..m.row.clone()
                }));
                continue;
            }
            let id = m.action.map(|(id, _)| id);
            if id.is_some_and(|id| comments.contains_key(&id)) {
                continue;
            }
            let run = id.and_then(|id| run_of.get(&id).copied());
            match run {
                None => shown.push(Shown::Made(i)),
                Some(r) if !placed[r] => {
                    placed[r] = true;
                    let run = &runs[r];
                    let line = run.line(n);
                    shown.push(Shown::Run(Row {
                        seq: m.row.seq,
                        through: through[r],
                        housekeeping: false,
                        at: m.row.at.clone(),
                        by: Some(run.rated.record.action.agent),
                        about: None,
                        who: line.who,
                        text: line.text,
                    }));
                }
                Some(_) => {}
            }
        }
        shown.reverse();
        self.shown = shown;
        self.compact = self
            .shown
            .iter()
            .enumerate()
            .filter_map(|(i, shown)| (!self.row(shown).housekeeping).then_some(i))
            .collect();
    }
}

const EGRESS_WINDOW: Duration = Duration::from_secs(30);

struct Run<'a> {
    rated: RoutineStep<'a>,
    began: Timestamp,
    count: usize,
}

struct RoutineStep<'a> {
    record: &'a ActionRecord,
    classification: &'a Classification,
}

#[derive(PartialEq, Eq)]
enum ActionKey<'a> {
    Tool(&'a ToolCall),
    LogPage,
    Command(&'a str),
    EgressRead(&'a str),
}

fn action_key(request: &Request) -> Option<ActionKey<'_>> {
    Some(match request {
        Request::Tool {
            call: ToolCall::ReadLog { .. },
            ..
        } => ActionKey::LogPage,
        Request::Tool {
            call: ToolCall::Comment { .. } | ToolCall::Ask { .. },
            ..
        } => return None,
        Request::Tool { call, .. } => ActionKey::Tool(call),
        Request::Command { command, .. } => ActionKey::Command(command),
        Request::Egress {
            method, host, git, ..
        } if egress_is_read(method, *git) => ActionKey::EgressRead(host),
        Request::Egress { .. }
        | Request::Merge { .. }
        | Request::EnvironmentHttp(_)
        | Request::Remote(_) => {
            return None;
        }
    })
}

impl Run<'_> {
    fn can_join(&self, rated: &RoutineStep<'_>, at: Timestamp) -> bool {
        let request = &rated.record.action.request;
        let Some(key) = action_key(request) else {
            return false;
        };
        if action_key(&self.rated.record.action.request).as_ref() != Some(&key) {
            return false;
        }
        let (first, current) = (self.rated.classification, rated.classification);
        match key {
            ActionKey::EgressRead(_) => {
                at.since(self.began) <= EGRESS_WINDOW && wording::same_egress_rating(first, current)
            }
            _ => first == current,
        }
    }

    fn line(&self, n: &Names<'_>) -> wording::Line {
        let action = &self.rated.record.action;
        wording::successful_action(n, action, self.rated.classification, self.count)
    }
}

fn routine<'a>(r: &'a ActionRecord, seen: &HashMap<ActionId, Step>) -> Option<RoutineStep<'a>> {
    let seen = seen.get(&r.action.id).copied().unwrap_or(Step::UnderWay);
    let unasked = r.decided.is_none()
        && !matches!(r.state, ActionState::Held | ActionState::Failed)
        && seen != Step::NeverFolds;
    let done = r.state == ActionState::CarriedOut || seen == Step::CarriedOut;
    let classification = r.classification.as_ref()?;
    (unasked && done && classification.risk == Risk::Low).then_some(RoutineStep {
        record: r,
        classification,
    })
}

fn comment_outcomes(
    made: &VecDeque<Made>,
    n: &Names<'_>,
    seen: &HashMap<ActionId, Step>,
) -> HashMap<ActionId, usize> {
    let mut pending = HashMap::new();
    let mut outcomes = HashMap::new();
    for (i, m) in made.iter().enumerate().rev() {
        if let Some(c) = &m.comment
            && let Party::Agent(agent) = c.by
        {
            pending.insert(agent, (i, c));
        }
        let Some((id, step)) = m.action else {
            continue;
        };
        let Some(record) = n.project.action(id) else {
            continue;
        };
        let Request::Tool {
            call:
                ToolCall::Comment {
                    on,
                    text,
                    in_reply_to,
                    ..
                },
            ..
        } = &record.action.request
        else {
            continue;
        };
        if let Some((index, comment)) = pending.remove(&record.action.agent)
            && step == Step::CarriedOut
            && routine(record, seen).is_some()
            && task_thread(n, on).as_ref() == Some(&comment.on)
            && comment.body == text.trim()
            && comment.in_reply_to == *in_reply_to
        {
            outcomes.insert(id, index);
        }
    }
    outcomes
}

fn task_thread(n: &Names<'_>, target: &Target) -> Option<Target> {
    match target {
        Target::Task(task) => Some(Target::Task(*task)),
        Target::File(file) => Some(Target::Task(
            n.project.file(*file)?.file.evidence.as_ref()?.task,
        )),
    }
}

fn about(event: &ProjectEvent, n: &Names) -> Option<About> {
    Some(match event {
        ProjectEvent::TaskOpened { task, .. } => About::Task(task.id),
        ProjectEvent::Task { task, .. }
        | ProjectEvent::BuilderTaskEdited { task, .. }
        | ProjectEvent::MergePrepared {
            task: Some(task), ..
        }
        | ProjectEvent::MergeApproved {
            task: Some(task), ..
        } => About::Task(*task),
        ProjectEvent::EvidenceRecorded(item) => About::Task(item.task),
        ProjectEvent::FileAdded(file) => About::File(file.id),
        ProjectEvent::Commented(comment) => match comment.on {
            Target::Task(task) => About::Task(task),
            Target::File(file) => About::File(file),
        },
        ProjectEvent::RunOpened(run) => About::Run(run.agent, run.id),
        ProjectEvent::Run { run, .. } => About::Run(n.project.run(*run)?.run.agent, *run),
        _ => return None,
    })
}

fn made(e: &Envelope<ProjectEvent>, n: &Names) -> Made {
    let l = wording::line(e, n);
    let action = match &e.event {
        ProjectEvent::ActionProposed(a) => Some((a.id, Step::UnderWay)),
        ProjectEvent::Action { action, event } => Some((
            *action,
            match event {
                ActionEvent::Classified(_) | ActionEvent::Allowed => Step::UnderWay,
                ActionEvent::CarriedOut => Step::CarriedOut,
                ActionEvent::Held
                | ActionEvent::Approved
                | ActionEvent::Denied
                | ActionEvent::Failed { .. }
                | ActionEvent::NotSent { .. }
                | ActionEvent::Refused { .. } => Step::NeverFolds,
            },
        )),
        ProjectEvent::RoutineEgress(r) => Some((
            r.action,
            match r.ended {
                Ended::CarriedOut => Step::CarriedOut,
                Ended::Failed { .. } | Ended::NotSent { .. } => Step::NeverFolds,
            },
        )),
        _ => None,
    };
    Made {
        at: e.at,
        comment: match &e.event {
            ProjectEvent::Commented(c) if matches!(c.on, Target::Task(_)) => Some(c.clone()),
            _ => None,
        },
        row: Row {
            seq: e.seq,
            through: e.seq,
            housekeeping: housekeeping(&e.event, n),
            at: words::moment(e.at),
            by: match e.by {
                Actor::Agent(a) => Some(a),
                Actor::Builder | Actor::Daemon => None,
            },
            about: about(&e.event, n),
            who: l.who,
            text: l.text,
        },
        action,
    }
}

#[cfg(test)]
mod tests;
