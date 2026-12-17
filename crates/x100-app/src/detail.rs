use gpui::{
    Context, Entity, EventEmitter, FontWeight, SharedString, Task, Window, div, prelude::*,
};
use x100_client::loglines::{LogLines, Row};
use x100_client::{ClientError, roadmap, words};
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::id::ProjectId;
use x100_core::signal::Signal;
use x100_core::skill::SkillName;
use x100_proto::{FileFrom, ReadSkill, SkillInfo};

use crate::log::{self, Names};
use crate::markdown::Markdown;
use crate::notice::{self, Outcome};
use crate::session::{Session, SessionEvent};
use crate::tabs::{Open, opens_refs};
use crate::zoom::px;
use crate::{refs, select, theme, widgets};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subject {
    Skill(SkillName),
    Event(Seq),
}

#[derive(Debug, Clone)]
enum Read {
    Skill(Box<SkillInfo>),
    Event(Box<Envelope<ProjectEvent>>),
}

struct Page {
    title: String,
    facts: Vec<String>,
    by: Option<(String, Option<Open>)>,
    links: Vec<(String, Open)>,
    body: String,
}

pub struct DetailView {
    session: Entity<Session>,
    project: ProjectId,
    subject: Subject,
    read: Option<Read>,
    failed: Option<Outcome>,
    body: Option<Markdown>,
    _reading: Task<()>,
    _subscription: gpui::Subscription,
}

impl EventEmitter<Open> for DetailView {}

impl DetailView {
    pub fn new(
        session: Entity<Session>,
        project: ProjectId,
        subject: Subject,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            if matches!(event, SessionEvent::FilesMoved(moved) if moved.reaches(this.project)) {
                this.body = None;
                cx.notify();
            }
        });
        let client = session.read(cx).client().clone();
        let asked = subject.clone();
        let reading = cx.spawn(async move |this, cx| {
            let read = read(&client, project, asked).await;
            let _ = this.update(cx, |view, cx| {
                match read {
                    Ok(read) => view.read = Some(read),
                    Err(e) => view.failed = Some(Outcome::of(&e)),
                }
                cx.notify();
            });
        });
        Self {
            session,
            project,
            subject,
            read: None,
            failed: None,
            body: None,
            _reading: reading,
            _subscription: subscription,
        }
    }

    pub fn subject(&self) -> &Subject {
        &self.subject
    }

    pub fn is_read(&self) -> bool {
        self.read.is_some()
    }

    fn page(&self, cx: &gpui::App) -> Option<Page> {
        match self.read.as_ref()? {
            Read::Skill(skill) => Some(skill_page(skill)),
            Read::Event(event) => self.event_page(event, cx),
        }
    }

    fn event_page(&self, event: &Envelope<ProjectEvent>, cx: &gpui::App) -> Option<Page> {
        let session = self.session.read(cx);
        session
            .project(self.project, |p, daemon| {
                let names = Names {
                    project: p,
                    daemon,
                    files: session.file_names(),
                };
                let mut lines = LogLines::default();
                lines.add_newer(std::slice::from_ref(event), &names);
                let row = lines.raw_iter().next()?;
                let numbers = roadmap::task_numbers(p);
                let signal = p.signals().iter().find(|s| s.seq == event.seq);
                let about = row.about.and_then(|about| log::subject(p, &numbers, about));
                let task = signal.and_then(|s| s.task).and_then(|task| {
                    log::subject(p, &numbers, x100_client::loglines::About::Task(task))
                });
                let mut links: Vec<_> = about.or(task).into_iter().collect();
                links.extend(
                    signal
                        .iter()
                        .flat_map(|s| &s.skills)
                        .map(|name| (name.0.clone(), Open::Skill(name.clone()))),
                );
                Some(event_page(event, row, signal, links))
            })
            .flatten()
    }
}

async fn read(
    client: &x100_client::Client,
    project: ProjectId,
    subject: Subject,
) -> Result<Read, ClientError> {
    match subject {
        Subject::Skill(name) => {
            let asked = ReadSkill {
                project: Some(project),
                scope: None,
                name,
            };
            Ok(Read::Skill(Box::new(client.request(asked).await?)))
        }
        Subject::Event(seq) => {
            let next = Some(Seq(seq.0.saturating_add(1)));
            let found = client.read_events_before(project, next, 1).await?;
            found
                .into_iter()
                .find(|e| e.seq == seq)
                .map(|e| Read::Event(Box::new(e)))
                .ok_or_else(|| {
                    ClientError::Rpc(x100_proto::RpcError::new(
                        x100_proto::ErrorCode::NotFound,
                        format!("the project has no event #{}", seq.0),
                    ))
                })
        }
    }
}

fn skill_page(skill: &SkillInfo) -> Page {
    let commit = skill.revision.as_ref().map(|commit| {
        let place = crate::git::GitPlace::Commit(commit.clone());
        (crate::git::short(commit).to_owned(), Open::Git(place))
    });
    Page {
        title: skill.name.0.clone(),
        facts: vec![
            format!("{} skill", skill.origin.as_str()),
            format!("version {}", skill.version.0),
        ],
        by: None,
        links: commit.into_iter().collect(),
        body: format!(
            "{}\n\n---\n\n{}",
            skill.description,
            instructions(&skill.body)
        ),
    }
}

fn instructions(text: &str) -> &str {
    text.strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
        .map_or(text, |(_, body)| body.trim_start())
}

fn event_page(
    event: &Envelope<ProjectEvent>,
    row: &Row,
    signal: Option<&Signal>,
    links: Vec<(String, Open)>,
) -> Page {
    let mut facts = vec![words::when_full(event.at, &words::local_zone())];
    facts.extend(signal.map(|s| format!("{} signal", words::strength(s.strength))));
    let said = x100_client::wording::full_text(&event.event);
    let body = match (said, signal) {
        (Some(said), _) if !row.text.contains(said.trim()) => {
            format!("{}\n\n---\n\n{said}", row.text)
        }
        (_, Some(s)) if !s.words.is_empty() && !row.text.contains(&s.words) => {
            format!("{}\n\n---\n\n{}", row.text, s.words)
        }
        _ => row.text.clone(),
    };
    Page {
        title: match signal {
            Some(s) => format!("#{} {}", event.seq.0, s.kind.words()),
            None => format!("#{}", event.seq.0),
        },
        facts,
        by: Some((row.who.clone(), row.by.map(Open::Agent))),
        links,
        body,
    }
}

fn opener(n: usize, name: String, to: Open, cx: &Context<DetailView>) -> impl IntoElement + use<> {
    widgets::reachable(widgets::clickable(("detail-link", n)))
        .debug_selector(move || format!("detail-link-{n}"))
        .text_color(theme::link())
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(to.clone())))
        .child(select::label(name))
}

impl Render for DetailView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = div()
            .id("detail")
            .debug_selector(|| "detail".into())
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(16.))
            .py(px(14.));
        if let Some(failed) = &self.failed {
            return frame.child(notice::line(failed));
        }
        let Some(page) = self.page(cx) else {
            return frame;
        };
        let body = self.body.get_or_insert_with(|| {
            refs::parse(&self.session, self.project, FileFrom::Main, &page.body, cx)
        });
        let id: SharedString = "detail-body".into();
        let body = body.render_with_refs(&id, opens_refs(cx));
        let by = page.by.map(|(name, to)| match to {
            Some(to) => opener(0, name, to, cx).into_any_element(),
            None => div().child(select::text(name)).into_any_element(),
        });
        let links = page.links.into_iter().enumerate();
        let links: Vec<_> = links
            .map(|(n, (name, to))| opener(n + 1, name, to, cx))
            .collect();
        frame
            .child(
                div()
                    .debug_selector(|| "detail-title".into())
                    .text_size(px(theme::TEXT))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text())
                    .child(select::text(page.title)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(10.))
                    .text_size(px(theme::SMALL))
                    .text_color(theme::muted())
                    .children(by)
                    .children(page.facts.into_iter().map(select::text))
                    .children(links),
            )
            .child(div().text_size(px(theme::TEXT)).child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::instructions;

    #[test]
    fn a_skills_page_shows_its_instructions_without_the_front_matter() {
        let text = "---\nname: a\nversion: 1\n---\n\n# Play\n\n---\n\nEnd.\n";
        assert_eq!(instructions(text), "# Play\n\n---\n\nEnd.\n");
        assert_eq!(instructions("# Play\n"), "# Play\n");
    }
}
