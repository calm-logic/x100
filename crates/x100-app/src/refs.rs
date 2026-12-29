use gpui::{App, Entity};
use x100_core::comment::{Comment, Said};
use x100_core::event::Seq;
use x100_core::fold::ProjectState;
use x100_core::id::CommentId;
use x100_core::message::Route;
use x100_core::party::Party;

use crate::found::{At, FileTarget};
use crate::git::GitPlace;
use crate::markdown::{Markdown, Named, Ref};
use crate::session::Session;
use crate::tabs::{Open, Tab};
use crate::theme;
use x100_client::file_links::{self, FileLink};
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
    let file = |link: &FileLink| {
        let is_path = !link.path.is_empty();
        is_path.then(|| s.file_ref(project, from, link)).flatten()
    };
    s.project(project, |p, _| {
        Markdown::parse_linking(body, &|r| named(p, r), &file, &|name| {
            (knows_skill(p, name) || s.shelf_holds(project, name)).then(|| s.skill_ref(name))
        })
    })
    .unwrap_or_else(|| Markdown::parse(body))
}

pub fn parse_document(
    session: &Entity<Session>,
    document: &FileTarget,
    body: &str,
    cx: &App,
) -> Markdown {
    let FileTarget::Repo {
        project,
        found,
        picked,
        ..
    } = document
    else {
        return parse(
            session,
            document.project(),
            x100_proto::FileFrom::Main,
            body,
            cx,
        );
    };
    let s = session.read(cx);
    let file = |link: &FileLink| {
        if link.path.is_empty() {
            let here = FileTarget::Repo {
                project: *project,
                found: found.clone(),
                at: link.heading.clone().map(At::Heading),
                picked: *picked,
            };
            return Some(s.target_ref(here));
        }
        let beside = file_links::beside(&found.path, &link.path).and_then(|path| {
            let link = FileLink {
                path,
                ..link.clone()
            };
            s.file_ref(*project, found.from, &link)
        });
        let is_relative = link.path.starts_with("./") || link.path.starts_with("../");
        beside.or_else(|| {
            s.file_ref(*project, found.from, link)
                .filter(|_| !is_relative)
        })
    };
    s.project(*project, |p, _| {
        Markdown::parse_linking(body, &|r| named(p, r), &file, &|name| {
            (knows_skill(p, name) || s.shelf_holds(*project, name)).then(|| s.skill_ref(name))
        })
    })
    .unwrap_or_else(|| Markdown::parse(body))
}

pub fn named(p: &ProjectState, found: Ref) -> Option<Named> {
    let link = |name: String| Named {
        name,
        color: theme::link().into(),
        link: true,
    };
    let plain = |name: String| Named {
        name,
        color: theme::text().into(),
        link: false,
    };
    match found {
        Ref::Agent(agent) if p.latest_run(agent).is_none() => {
            p.agent(agent).map(|a| plain(a.name.clone()))
        }
        Ref::Agent(agent) => p.agent(agent).map(|a| link(a.name.clone())),
        Ref::Run(run) => x100_client::team_view::run_label(p, run).map(link),
        Ref::Preview => Some(link("Preview".into())),
        Ref::Task(task) => x100_client::references::task_name(p, task).map(link),
        Ref::Comment(id) => {
            let c = comment(p, id)?;
            Some(link(format!("comment by {}", party(p, c.by))))
        }
        Ref::Message(id) => {
            let m = p.message(id)?;
            let name = match m.message.route {
                Route::BuilderToLead | Route::BuilderToAgent { .. } => "your message".to_owned(),
                Route::LeadToBuilder => "the reply".to_owned(),
                Route::DaemonToBuilder => "x100's notice".to_owned(),
                Route::Between { from, .. } => format!("message from {}", p.name_of(from)),
                Route::ToOutside { .. } => format!("message to {}", m.message.outsider()),
                Route::FromOutside { .. } => format!("message from {}", m.message.outsider()),
            };
            Some(if place(p, found).is_some() {
                link(name)
            } else {
                plain(name)
            })
        }
        Ref::File(id) => p.file(id).map(|f| link(f.file.name.clone())),
        Ref::Evidence(id) => {
            let e = p.evidence(id)?;
            let (kind, _) = x100_client::roadmap::evidence_kind(&e.item.kind);
            Some(link(format!("{kind} evidence")))
        }
        Ref::Event(seq) => is_event(p, seq).then(|| link(format!("#{}", seq.0))),
        Ref::Path(_) | Ref::Commit(_) | Ref::Skill(_) => None,
    }
}

const SMALLEST_PLAIN_EVENT: u64 = 100;

fn is_event(p: &ProjectState, seq: Seq) -> bool {
    let is_held = p.seq().is_some_and(|last| seq <= last);
    is_held && (seq.0 >= SMALLEST_PLAIN_EVENT || p.signals().iter().any(|s| s.seq == seq))
}

fn knows_skill(p: &ProjectState, name: &str) -> bool {
    p.skills().iter().any(|r| r.skill.0 == name)
        || p.agents()
            .any(|a| a.skills.iter().any(|l| l.skill.0 == name))
}

pub fn resolve(
    session: &Entity<Session>,
    project: x100_core::id::ProjectId,
    found: Ref,
    cx: &App,
) -> Option<Open> {
    let s = session.read(cx);
    if let Ref::Path(id) = found {
        return s.file_target(id).map(Open::File);
    }
    if let Ref::Commit(id) = found {
        return s.commit_target(id).map(|c| Open::Git(GitPlace::Commit(c)));
    }
    if let Ref::Skill(id) = found {
        return s.skill_target(id).map(Open::Skill);
    }
    s.project(project, |p, _| place(p, found)).flatten()
}

fn run_of(p: &ProjectState, agent: AgentId) -> Option<Open> {
    let run = p.latest_run(agent)?;
    Some(Open::Run(ThreadKey::run(agent, run.run.id)))
}

pub fn place(p: &ProjectState, found: Ref) -> Option<Open> {
    Some(match found {
        Ref::Preview => Open::Tab(Tab::Preview),
        Ref::Task(task) => Open::Task(task),
        Ref::Agent(agent) => run_of(p, agent)?,
        Ref::Run(run) => Open::Run(ThreadKey::run(p.run(run)?.run.agent, run)),
        Ref::Comment(id) => Open::from(comment(p, id)?.on.clone()),
        Ref::Message(id) => match p.message(id)?.message.route {
            Route::BuilderToAgent { to } => run_of(p, to)?,
            Route::Between { from, .. } | Route::ToOutside { from, .. } => run_of(p, from)?,
            Route::FromOutside { to, .. } => run_of(p, to)?,
            _ => return None,
        },
        Ref::File(id) => Open::Discussion(id),
        Ref::Evidence(id) => Open::Task(p.evidence(id)?.item.task),
        Ref::Event(seq) => Open::Event(seq),
        Ref::Path(_) | Ref::Commit(_) | Ref::Skill(_) => return None,
    })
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
    use x100_core::comment::Target;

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
        assert_eq!(name(Ref::Message(f.question)).as_deref(), Some("the reply"));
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
        assert!(matches!(place(p, Ref::Comment(on_task)), Some(Open::Task(t)) if t == f.site));
        assert!(matches!(
            place(p, Ref::Comment(on_file)),
            Some(Open::Discussion(x)) if x == f.sketch
        ));
        assert!(matches!(
            place(p, Ref::File(f.sketch)),
            Some(Open::Discussion(x)) if x == f.sketch
        ));
        let latest = p.latest_run(f.tech).unwrap().run.id;
        assert!(matches!(
            place(p, Ref::Agent(f.tech)),
            Some(Open::Run(k)) if k == ThreadKey::run(f.tech, latest)
        ));
        let row = p.run_rows().into_iter().last().unwrap();
        assert!(matches!(
            place(p, Ref::Run(row.run.id)),
            Some(Open::Run(k)) if k == ThreadKey::run(row.run.agent, row.run.id)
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
