//! `set_up_project`: the CEO names a new project once it knows what the project is. The first call
//! sets it up and opens the builder's task from the conversation; a later one renames it.

use x100_core::capacity::Priority;
use x100_core::event::ProjectEvent;
use x100_core::id::FileId;
use x100_core::message::Route;
use x100_core::party::Actor;
use x100_core::project::Identity;
use x100_core::spec::{SpecKind, SpecPart};
use x100_core::task::TaskEvent;

use super::{At, NewCodeDir, Plan, Refusal};
use crate::builder::{builder_task, title};
use crate::settle::deliver;

pub(super) fn set_up(
    at: &At,
    name: &str,
    intent: &str,
    brief: Option<&str>,
    priority: Priority,
) -> Result<Plan, Refusal> {
    let (name, intent) = (name.trim(), intent.trim());
    if name.is_empty() {
        return Err("`name` is empty: give the project a short name".into());
    }
    if intent.is_empty() {
        return Err("`intent` is empty: say in one line what the project is for".into());
    }
    let identity = Identity {
        name: name.to_owned(),
        intent: intent.to_owned(),
    };
    let me = Actor::Agent(at.id());
    if let Some(current) = &at.project.identity {
        if !priority.is_normal() {
            return Err(
                "`priority` sets the first task only; use `prioritize` to change an existing task"
                    .into(),
            );
        }
        if *current == identity {
            return Err("the project already has this name and intent".into());
        }
        return Ok(Plan {
            events: vec![(me, ProjectEvent::Renamed(identity))],
            ..Plan::default()
        });
    }
    let brief = brief.map(str::trim).filter(|b| !b.is_empty());
    if !priority.is_normal() && brief.is_none() {
        return Err("`priority` needs a `brief` that opens the first task".into());
    }
    let code_dir = match &at.project.code_dir {
        Some(_) => None,
        None => {
            if brief.is_none() {
                return Err(
                    "the first call sets the project up and opens your task, so it needs `brief`: \
                     what the builder asks for, as you understand it"
                        .into(),
                );
            }
            let root = at.ctx.settings.projects_root.clone().ok_or(
                "x100 has no projects root set, so the project has nowhere to keep its code",
            )?;
            Some(NewCodeDir {
                root,
                slug: slug(name),
            })
        }
    };
    let mut events = vec![(me, ProjectEvent::SetUp(identity.clone()))];
    // A new project, on an empty folder or none, needs nothing else to be initialized, so the
    // first call that sets it up initializes it: the chief cannot forget. An imported folder
    // waits for its specifications. A rename initializes nothing: a project stored before
    // initialization existed waits for its chief's `initialize_project`.
    if !at.project.imported && !at.project.is_set_up() && !at.project.is_initialized() {
        events.push((me, ProjectEvent::ProjectInitialized));
    }
    if let Some(brief) = brief {
        let ceo = at.id();
        let named = builders_words(at).unwrap_or_else(|| identity.name.clone());
        // The first task comes before any spec, so it names the BRD whole: the chief starts it by
        // writing the BRD, and later work names the BRD's sections or line items.
        let brd = SpecPart {
            spec: SpecKind::Brd,
            section: None,
            item: None,
        };
        let (task, opened) = builder_task(
            at.state,
            at.ctx.clock,
            ceo,
            named,
            brief,
            attachments(at),
            Some(brd),
        );
        events.push((me, opened.1));
        if !priority.is_normal() {
            events.push((
                me,
                ProjectEvent::Task {
                    task,
                    event: TaskEvent::PrioritySet(priority),
                },
            ));
        }
        events.push(deliver(
            at.ctx.clock,
            ceo,
            x100_core::inbox::InboxItem::Task { task },
        ));
    }
    Ok(Plan {
        events,
        code_dir,
        ..Plan::default()
    })
}

/// `initialize_project`: the chief initializes the project once its name and intent are set and,
/// for an imported folder, its BRD, PRD and ADD are written. Until then no lead or worker joins.
pub(super) fn initialize(at: &At) -> Result<Plan, Refusal> {
    if !at.is_ceo() {
        return Err("only the chief initializes the project".into());
    }
    // Initializing again records nothing: the answer says it is done.
    if at.project.is_initialized() {
        return Ok(Plan::default());
    }
    let missing = at.state.initialization_missing();
    if !missing.is_empty() {
        return Err(format!(
            "the project cannot be initialized yet: {}. Write what is missing, then call \
             `initialize_project` again",
            missing.join("; ")
        ));
    }
    Ok(Plan {
        events: vec![(Actor::Agent(at.id()), ProjectEvent::ProjectInitialized)],
        ..Plan::default()
    })
}

/// What the chief is told when the daemon starts on a project that has a team and was never
/// initialized.
pub(crate) const INITIALIZE_IT: &str = "This project was made before `initialize_project` \
     existed and was never initialized, so no lead or worker can join its team until it is. Call \
     `initialize_project` now. If it says something is missing, write that first, then call it \
     again.";

/// On the daemon's start: a project an earlier build made before `initialize_project` existed
/// has a team and is not initialized, so its leads and workers are held and nothing would bring
/// that up. Its chief is woken with a note to initialize it, as a job that fires at once, so the
/// note is an item like any wake; the builder's list of what needs them shows the project until
/// it is initialized. Nothing while such a note still waits in the chief's inbox.
pub(crate) fn remind_to_initialize(
    state: &x100_core::fold::ProjectState,
    clock: &dyn x100_core::time::Clock,
) -> crate::ctx::Events {
    use x100_core::id::JobId;
    use x100_core::inbox::InboxItem;
    use x100_core::job::{Job, JobEvent, ProjectJob, Schedule};
    let Some(project) = state.project() else {
        return Vec::new();
    };
    let ceo = project.ceo;
    let has_team = project.team.members().any(|(a, _)| a != ceo);
    if project.is_initialized() || !has_team || project.team.is_retired(ceo) {
        return Vec::new();
    }
    let told = state.agent(ceo).is_some_and(|a| {
        a.inbox.waiting().any(|i| {
            matches!(a.items.get(&i), Some(InboxItem::Job { note, .. }) if note == INITIALIZE_IT)
        })
    });
    if told {
        return Vec::new();
    }
    let now = clock.now();
    let job = crate::new_id(clock, JobId::new);
    vec![
        (
            Actor::Daemon,
            ProjectEvent::JobScheduled(Job {
                id: job,
                when: Schedule::Once { at: now },
                does: ProjectJob::Wake {
                    scheduled_by: ceo,
                    agent: ceo,
                    note: INITIALIZE_IT.to_owned(),
                },
            }),
        ),
        (
            Actor::Daemon,
            ProjectEvent::Job {
                job,
                event: JobEvent::Fired { at: now },
            },
        ),
        deliver(
            clock,
            ceo,
            InboxItem::Job {
                job,
                note: INITIALIZE_IT.to_owned(),
            },
        ),
    ]
}

/// The refusal for a team change before the project is initialized, naming what is missing.
pub(super) fn uninitialized(at: &At) -> Refusal {
    let missing = at.state.initialization_missing();
    if missing.is_empty() {
        "Initialize the project first: call `initialize_project`, the team waits for it".into()
    } else {
        format!(
            "Initialize the project first: {}. Then call `initialize_project`",
            missing.join("; ")
        )
    }
}

/// The task's title, from the builder's messages rather than the CEO's brief, which is the CEO's
/// wording and may wrap the request in its own. The longest message is taken as the request: a
/// greeting before it and a short answer after it are both shorter, so neither names the task.
fn builders_words(at: &At) -> Option<String> {
    let mut longest: Option<&str> = None;
    for m in at.state.messages() {
        let body = m.message.body.trim();
        if m.message.route == Route::BuilderToCeo
            && longest.is_none_or(|l| body.chars().count() > l.chars().count())
        {
            longest = Some(body);
        }
    }
    title(longest?)
}

/// Every file the builder attached to a message so far, once each, in the order sent.
fn attachments(at: &At) -> Vec<FileId> {
    let mut out: Vec<FileId> = Vec::new();
    for m in at.state.messages() {
        if m.message.route == Route::BuilderToCeo {
            for f in &m.message.attachments {
                if !out.contains(f) {
                    out.push(*f);
                }
            }
        }
    }
    out
}

/// A directory name from a project's name: lower case letters and digits, words joined by `-`.
pub(super) fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= 48 {
            break;
        }
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        "project".to_owned()
    } else {
        out.to_owned()
    }
}

#[cfg(test)]
mod tests;
