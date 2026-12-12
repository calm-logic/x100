use gpui::{App, Entity};
use x100_core::comment::{Comment, Said, Target};
use x100_core::fold::ProjectState;
use x100_core::id::CommentId;
use x100_core::message::Route;
use x100_core::party::Party;

use crate::markdown::{Markdown, Named, Ref};
use crate::session::Session;
use crate::tabs::MainPanel;
use crate::theme;
use x100_core::id::AgentId;
use x100_core::thread::ThreadKey;

pub fn parse(
    session: &Entity<Session>,
    project: x100_core::id::ProjectId,
    from: x100_proto::FileFrom,
    body: &str,
    cx: &App,
) -> Markdown {
    let s = session.read(cx);
    let file = |link: &x100_client::file_links::FileLink| s.file_ref(project, from, link);
    s.project(project, |p, _| {
        Markdown::parse_linking(body, &|r| named(p, r), &file)
    })
    .unwrap_or_else(|| Markdown::parse(body))
}

pub fn from_key(key: Option<&ThreadKey>) -> x100_proto::FileFrom {
    match key {
        Some(key) => x100_proto::FileFrom::Worktree { agent: key.agent },
        None => x100_proto::FileFrom::Main,
    }
}

pub fn named(p: &ProjectState, found: Ref) -> Option<Named> {
    let link = |name: String| Named {
        name,
        color: theme::link().into(),
        link: true,
    };
    match found {
        Ref::Agent(agent) if p.latest_run(agent).is_none() => p.agent(agent).map(|a| Named {
            name: a.name.clone(),
            color: theme::text().into(),
            link: false,
        }),
        Ref::Agent(agent) => p.agent(agent).map(|a| link(a.name.clone())),
        Ref::Run(run) => x100_client::team_view::run_label(p, run).map(link),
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
                Route::BuilderToLead | Route::BuilderToAgent { .. } => "your message".to_owned(),
                Route::LeadToBuilder => "the project lead's message".to_owned(),
                Route::DaemonToBuilder => "x100's notice".to_owned(),
                Route::Between { from, .. } => format!("message from {}", p.name_of(from)),
            }))
        }
        Ref::File(id) => p.file(id).map(|f| link(f.file.name.clone())),
        Ref::Evidence(id) => {
            let e = p.evidence(id)?;
            let (kind, _) = x100_client::roadmap::evidence_kind(&e.item.kind);
            Some(link(format!("{kind} evidence")))
        }
        Ref::Path(_) => None,
    }
}

pub fn resolve(
    session: &Entity<Session>,
    project: x100_core::id::ProjectId,
    found: Ref,
    cx: &App,
) -> Option<Place> {
    let s = session.read(cx);
    if let Ref::Path(id) = found {
        return s.file_target(id).map(Place::File);
    }
    s.project(project, |p, _| place(p, found)).flatten()
}

pub enum Place {
    Task(x100_core::id::TaskId),
    Thread(Target),
    Run(ThreadKey),
    File(crate::found::FileTarget),
    Chat,
}

fn run_of(p: &ProjectState, agent: AgentId) -> Option<Place> {
    let run = p.latest_run(agent)?;
    Some(Place::Run(ThreadKey::run(agent, run.run.id)))
}

pub fn place(p: &ProjectState, found: Ref) -> Option<Place> {
    Some(match found {
        Ref::Task(task) => Place::Task(task),
        Ref::Agent(agent) => run_of(p, agent)?,
        Ref::Run(run) => Place::Run(ThreadKey::run(p.run(run)?.run.agent, run)),
        Ref::Comment(id) => match comment(p, id)?.on.clone() {
            Target::Task(task) => Place::Task(task),
            on => Place::Thread(on),
        },
        Ref::Message(id) => match p.message(id)?.message.route {
            Route::BuilderToAgent { to } => run_of(p, to)?,
            Route::Between { from, .. } => run_of(p, from)?,
            _ => Place::Chat,
        },
        Ref::File(id) => Place::Thread(Target::File(id)),
        Ref::Evidence(id) => Place::Task(p.evidence(id)?.item.task),
        Ref::Path(_) => return None,
    })
}

pub fn open(main: &mut MainPanel, place: Place, cx: &mut gpui::Context<MainPanel>) {
    match place {
        Place::Task(task) => main.open_task(task, cx),
        Place::Run(key) => main.open_run(key, cx),
        Place::Thread(on) => main.open_thread(on, cx),
        Place::File(target) => main.show_file(target, cx),
        Place::Chat => {}
    }
}

pub fn comment(p: &ProjectState, id: CommentId) -> Option<&Comment> {
    p.tasks()
        .find_map(|t| find(&t.thread, id))
        .or_else(|| p.files().find_map(|f| find(&f.thread, id)))
}

fn party(p: &ProjectState, by: Party) -> String {
    match by {
        Party::Builder => "you".into(),
        Party::Agent(a) => p.name_of(a),
    }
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
            Some("the project lead's message")
        );
        assert_eq!(
            name(Ref::File(f.sketch)),
            Some(p.file(f.sketch).unwrap().file.name.clone())
        );
        let unknown_task: TaskId = "tsk_01JC6Q4ZB0Q1V7XK4N5W1D8M3Z".parse().unwrap();
        let unknown_agent: AgentId = "agt_01JC6Q4ZB0Q1V7XK4N5W1D8M3Z".parse().unwrap();
        assert_eq!(name(Ref::Task(unknown_task)), None);
        assert_eq!(name(Ref::Agent(unknown_agent)), None);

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
                attachments: Vec::new(),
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
        let latest = p.latest_run(f.tech).unwrap().run.id;
        assert!(matches!(
            place(p, Ref::Agent(f.tech)),
            Some(Place::Run(k)) if k == ThreadKey::run(f.tech, latest)
        ));
        let row = p.run_rows().into_iter().last().unwrap();
        assert!(matches!(
            place(p, Ref::Run(row.run.id)),
            Some(Place::Run(k)) if k == ThreadKey::run(row.run.agent, row.run.id)
        ));
        assert_eq!(
            name(Ref::Run(row.run.id)),
            x100_client::team_view::run_label(p, row.run.id)
        );
        let unknown: x100_core::id::RunId = "run_01JC6Q4ZB0Q1V7XK4N5W1D8M3Z".parse().unwrap();
        assert!(place(p, Ref::Run(unknown)).is_none());
        assert_eq!(name(Ref::Run(unknown)), None);
    }
}
