//! The ids a message or a comment names, as every view of the app draws and opens them: chat,
//! task, file and spec threads, and a merge's line comments. The stored text keeps the ids, so
//! agents and the builder's MCP server read them unchanged; this is only how the window shows
//! them. An id the project does not know stays as it was written.

use std::rc::Rc;

use gpui::{App, Entity, WeakEntity, Window};
use x100_core::comment::{Comment, Said, Target};
use x100_core::fold::ProjectState;
use x100_core::id::CommentId;
use x100_core::message::Route;
use x100_core::party::Party;

use crate::markdown::{Markdown, Named, OnRef, Ref};
use crate::session::Session;
use crate::tabs::{MainPanel, Tab};
use crate::theme;

/// `body` parsed with each id the project knows drawn by its name.
pub fn parse(
    session: &Entity<Session>,
    project: x100_core::id::ProjectId,
    body: &str,
    cx: &App,
) -> Markdown {
    session
        .read(cx)
        .project(project, |p, _| {
            Markdown::parse_naming(body, &|r| named(p, r))
        })
        .unwrap_or_else(|| Markdown::parse(body))
}

/// How `found` is drawn in place of its id: an agent by its role in its own colour, a task by its
/// number and title, and a comment, message, spec, file or evidence item by a short label.
pub fn named(p: &ProjectState, found: Ref) -> Option<Named> {
    let link = |name: String| Named {
        name,
        color: theme::link().into(),
    };
    match found {
        Ref::Agent(agent) => p.agent(agent).map(|a| Named {
            name: a.role.clone(),
            color: theme::hue(a.appearance.hue).into(),
        }),
        Ref::Task(task) => {
            let t = p.task(task)?;
            let number = x100_client::roadmap::task_numbers(p).get(&task).copied()?;
            Some(link(format!(
                "{} {}",
                x100_client::roadmap::task_code(number),
                t.task.title
            )))
        }
        Ref::Comment(id) => {
            let c = comment(p, id)?;
            Some(link(format!("comment by {}", party(p, c.by))))
        }
        Ref::Message(id) => {
            let m = p.message(id)?;
            Some(link(match m.message.route {
                Route::BuilderToCeo => "your message".to_owned(),
                Route::CeoToBuilder => "the chief's message".to_owned(),
                Route::DaemonToBuilder => "x100's notice".to_owned(),
                Route::Between { from, .. } => format!("message from {}", role(p, from)),
            }))
        }
        Ref::Spec(id) => {
            let s = &p.spec_entity(id)?.spec;
            Some(link(match &s.code {
                Some(code) => format!("{code} {}", s.title),
                None => s.title.clone(),
            }))
        }
        Ref::File(id) => p.file(id).map(|f| link(f.file.name.clone())),
        Ref::Evidence(id) => {
            let e = p.evidence(id)?;
            let (kind, _) = x100_client::roadmap::evidence_kind(&e.item.kind);
            Some(link(format!("{kind} evidence")))
        }
    }
}

/// What clicking a named id does in `main`'s window: it opens what the id names.
pub fn on_ref(main: WeakEntity<MainPanel>) -> OnRef {
    Rc::new(move |found, _: &mut Window, cx: &mut App| {
        if let Some(main) = main.upgrade() {
            main.update(cx, |main, cx| main.open_ref(found, cx));
        }
    })
}

/// Where `found` is opened: its thread, its page, or the chat it was said in.
pub enum Place {
    Task(x100_core::id::TaskId),
    Thread(Target),
    Agent(x100_core::id::AgentId),
    Chat,
}

/// Where clicking `found` goes, or `None` for an id the project no longer holds.
pub fn place(p: &ProjectState, found: Ref) -> Option<Place> {
    Some(match found {
        Ref::Task(task) => Place::Task(task),
        Ref::Agent(agent) => Place::Agent(agent),
        Ref::Comment(id) => match comment(p, id)?.on.clone() {
            Target::Task(task) => Place::Task(task),
            on => Place::Thread(on),
        },
        Ref::Message(id) => match p.message(id)?.message.route {
            Route::Between { from, .. } => Place::Agent(from),
            _ => Place::Chat,
        },
        Ref::Spec(id) => Place::Thread(Target::Spec(id)),
        Ref::File(id) => Place::Thread(Target::File(id)),
        Ref::Evidence(id) => Place::Task(p.evidence(id)?.item.task),
    })
}

/// Opens `place` in `main`.
pub fn open(main: &mut MainPanel, place: Place, cx: &mut gpui::Context<MainPanel>) {
    match place {
        Place::Task(task) => main.open_task(task, cx),
        Place::Agent(agent) => {
            main.open(Tab::Team, cx);
            main.team().update(cx, |t, cx| t.open(Some(agent), cx));
        }
        Place::Thread(on) => main.open_thread(on, cx),
        // The chat is beside every tab already.
        Place::Chat => {}
    }
}

/// The comment `id`, wherever it was left: on a task, a file, a spec or a spec item.
pub fn comment(p: &ProjectState, id: CommentId) -> Option<&Comment> {
    p.tasks()
        .find_map(|t| find(&t.thread, id))
        .or_else(|| p.files().find_map(|f| find(&f.thread, id)))
        .or_else(|| p.spec_entities().find_map(|s| find(&s.thread, id)))
        .or_else(|| {
            [
                x100_core::spec::SpecKind::Brd,
                x100_core::spec::SpecKind::Prd,
                x100_core::spec::SpecKind::Add,
            ]
            .into_iter()
            .filter_map(|kind| p.spec(kind))
            .find_map(|s| s.threads.values().find_map(|t| find(t, id)))
        })
}

fn party(p: &ProjectState, by: Party) -> String {
    match by {
        Party::Builder => "you".into(),
        Party::Agent(a) => role(p, a),
    }
}

fn role(p: &ProjectState, a: x100_core::id::AgentId) -> String {
    p.agent(a)
        .map_or_else(|| "an agent".into(), |r| r.role.clone())
}

fn find(thread: &[x100_core::comment::ThreadEntry], id: CommentId) -> Option<&Comment> {
    thread.iter().find_map(|e| match &e.said {
        Said::Comment(c) if c.id == id => Some(c),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use x100_core::fold::ProjectState;
    use x100_core::id::{AgentId, TaskId};

    use super::*;

    #[test]
    fn each_id_fernleaf_holds_is_named_and_placed_and_an_unknown_one_is_not() {
        let f = x100_core::testing::fernleaf();
        let p = ProjectState::fold(&f.log).expect("folds");
        let name = |r: Ref| named(&p, r).map(|n| n.name);

        assert_eq!(name(Ref::Agent(f.tech)).as_deref(), Some("Tech"));
        let number = x100_client::roadmap::task_numbers(&p)[&f.site];
        assert_eq!(
            name(Ref::Task(f.site)),
            Some(format!(
                "{} {}",
                x100_client::roadmap::task_code(number),
                p.task(f.site).unwrap().task.title
            ))
        );
        assert_eq!(
            name(Ref::Message(f.question)).as_deref(),
            Some("the chief's message")
        );
        assert_eq!(
            name(Ref::File(f.sketch)),
            Some(p.file(f.sketch).unwrap().file.name.clone())
        );
        let unknown_task: TaskId = "tsk_01JC6Q4ZB0Q1V7XK4N5W1D8M3Z".parse().unwrap();
        let unknown_agent: AgentId = "agt_01JC6Q4ZB0Q1V7XK4N5W1D8M3Z".parse().unwrap();
        assert_eq!(name(Ref::Task(unknown_task)), None);
        assert_eq!(name(Ref::Agent(unknown_agent)), None);

        // A comment is named by who left it and opens the thread it is in: its task's, or a
        // file's.
        let mut b = x100_core::testing::LogBuilder::after(f.log.clone());
        let mut said = |on: Target, by: Party| {
            let id = b.id(CommentId::new);
            let c = Comment {
                id,
                on,
                by,
                body: "Looks right.".into(),
                in_reply_to: None,
                at: None,
                mentions: Vec::new(),
                evidence: Vec::new(),
                stop: false,
            };
            b.push(by.into(), x100_core::event::ProjectEvent::Commented(c));
            id
        };
        let on_task = said(Target::Task(f.site), Party::Agent(f.tech));
        let on_file = said(Target::File(f.sketch), Party::Builder);
        let p = b.state();
        let name = |r: Ref| named(p, r).map(|n| n.name);
        assert_eq!(
            name(Ref::Comment(on_task)).as_deref(),
            Some("comment by Tech")
        );
        assert_eq!(
            name(Ref::Comment(on_file)).as_deref(),
            Some("comment by you")
        );
        assert!(matches!(place(p, Ref::Comment(on_task)), Some(Place::Task(t)) if t == f.site));
        assert!(matches!(
            place(p, Ref::Comment(on_file)),
            Some(Place::Thread(Target::File(x))) if x == f.sketch
        ));
        assert!(matches!(
            place(p, Ref::File(f.sketch)),
            Some(Place::Thread(Target::File(x))) if x == f.sketch
        ));
    }
}
