use x100_core::action::{ActionEvent, Request};
use x100_core::comment::Target;
use x100_core::event::{ProjectEvent, Seq};
use x100_core::id::{ActionId, AgentId, TaskId};
use x100_core::party::{Actor, Party};
use x100_core::task::{Progress, TaskEvent};
use x100_core::tool::ToolCall;
use x100_store::ProjectStore;

use crate::tools::{Tool, reply};

const PAGE: usize = 500;

pub(crate) struct Call {
    pub action: ActionId,
    pub call: ToolCall,
    pub result: Option<Result<String, String>>,
}

impl Call {
    pub fn line(&self, arg_max: usize, result_max: usize) -> String {
        let input = serde_json::to_string(&self.call).unwrap_or_default();
        let result = match &self.result {
            Some(Ok(r)) => format!("-> {}", clip(r, result_max)),
            Some(Err(e)) => format!("-> refused: {}", clip(e, result_max)),
            None => "-> still in flight when the last connection stopped".to_owned(),
        };
        format!("- {} {}\n  {result}", self.name(), clip(&input, arg_max))
    }

    pub fn name(&self) -> &'static str {
        Tool::of(&self.call).name()
    }
}

fn clip(s: &str, max: usize) -> String {
    let kept = super::cut(s, max);
    if kept.len() == s.len() {
        s.to_owned()
    } else {
        format!("{kept}...[{} more bytes]", s.len() - kept.len())
    }
}

#[derive(Default)]
pub(crate) struct History {
    pub calls: Vec<Call>,
    pub progress: Option<Progress>,
}

fn progress_of(
    agent: AgentId,
    task: TaskId,
    by: Actor,
    event: &ProjectEvent,
    last: Option<&Progress>,
) -> Option<Progress> {
    match event {
        ProjectEvent::Task {
            task: t,
            event: TaskEvent::ProgressNoted(p),
        } if *t == task && by == Actor::Agent(agent) => Some(p.clone()),
        ProjectEvent::Commented(c) if c.on == Target::Task(task) && c.by == Party::Agent(agent) => {
            Some(Progress {
                note: c.body.clone(),
                done: last.and_then(|p| p.done),
            })
        }
        _ => None,
    }
}

pub(crate) fn history(store: &ProjectStore, agent: AgentId, task: TaskId) -> History {
    let mut events = Vec::new();
    let mut before: Option<Seq> = None;
    'back: loop {
        let Ok(page) = store.log.read_before(before, PAGE) else {
            break;
        };
        let Some(last) = page.last().map(|e| e.seq) else {
            break;
        };
        before = Some(last);
        for e in page {
            let began = match &e.event {
                ProjectEvent::TaskOpened { task: t, .. } => t.id == task,
                ProjectEvent::Task {
                    task: t,
                    event: TaskEvent::Delegated(_),
                } => *t == task,
                _ => false,
            };
            events.push((e.by, e.event));
            if began {
                break 'back;
            }
        }
    }
    events.reverse();
    let mut history = History::default();
    let mut open: Option<(ActionId, usize, Vec<ProjectEvent>)> = None;
    for (by, event) in events {
        if let Some(p) = progress_of(agent, task, by, &event, history.progress.as_ref()) {
            history.progress = Some(p);
        }
        match &event {
            ProjectEvent::ActionProposed(a) if a.agent == agent => {
                if let Request::Tool { call, .. } = &a.request
                    && !Tool::of(call).reads_only()
                {
                    history.calls.push(Call {
                        action: a.id,
                        call: call.clone(),
                        result: None,
                    });
                    open = Some((a.id, history.calls.len() - 1, Vec::new()));
                }
            }
            ProjectEvent::Action { action, event: end }
                if open.as_ref().is_some_and(|o| o.0 == *action) =>
            {
                let result = match end {
                    ActionEvent::CarriedOut => {
                        let (_, i, effects) = open.take().expect("open");
                        Some((i, Ok(reply(&history.calls[i].call, &effects))))
                    }
                    ActionEvent::Failed { error } => {
                        let (_, i, _) = open.take().expect("open");
                        Some((i, Err(error.clone())))
                    }
                    _ => None,
                };
                if let Some((i, r)) = result {
                    history.calls[i].result = Some(r);
                }
            }
            _ => {
                if let Some((_, _, effects)) = &mut open {
                    effects.push(event.clone());
                }
            }
        }
    }
    history
}
