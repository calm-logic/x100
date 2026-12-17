use std::collections::HashMap;

use crate::zoom::px;
use gpui::{
    Context, Entity, EventEmitter, Focusable, FontWeight, ListAlignment, ListState, SharedString,
    Subscription, Task, Window, div, list, prelude::*,
};
use x100_client::Change;
use x100_client::roadmap::{AttachedEvidence, Entry, Thread, What, Who};
use x100_core::comment::Target;
use x100_core::fold::{ProjectPart, ProjectState, Record};
use x100_core::id::{FileId, ProjectId};
use x100_core::spec::{SpecLink, SpecList};
use x100_core::thread::ThreadKey;

use crate::agents::RunCard;
use crate::chat::icons;
use crate::input::{InputEvent, TextInput};
use crate::markdown::Markdown;
use crate::notice::{self, Outcome};
use crate::select;
use crate::session::{Session, SessionEvent};
use crate::tabs::Open;
use crate::{glass, theme, widgets};

pub struct ThreadView {
    session: Entity<Session>,
    project: ProjectId,
    on: Target,
    model: Option<Thread>,
    runs: Vec<ThreadKey>,
    specs: Option<SpecList>,
    unlisted: bool,
    listing: Option<bool>,
    list: ListState,
    parsed: HashMap<usize, Markdown>,
    input: Entity<TextInput>,
    sending: Option<Outcome>,
    laid: usize,
    copied: Entity<Copied>,
    _specs: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Open> for ThreadView {}

impl ThreadView {
    pub fn new(
        session: Entity<Session>,
        project: ProjectId,
        on: Target,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| TextInput::new("Leave a comment", true, cx));
        let copied = cx.new(|_| Copied::default());
        let subscriptions = vec![
            cx.observe(&copied, |_, _, cx| cx.notify()),
            cx.subscribe(&session, |this, _, event, cx| match event {
                SessionEvent::Changed(Change::Project { project, changes })
                    if *project == this.project =>
                {
                    let ours = changes.records.iter().any(|r| match (r, &this.on) {
                        (Record::Task(t), Target::Task(on)) => t == on,
                        (Record::File(f), Target::File(on)) => f == on,
                        _ => false,
                    });
                    if ours
                        || changes.parts.iter().any(|p| {
                            matches!(
                                p,
                                ProjectPart::Files
                                    | ProjectPart::Chat
                                    | ProjectPart::Team
                                    | ProjectPart::Looks
                                    | ProjectPart::Specs
                            )
                        })
                    {
                        this.refresh(cx);
                    }
                    if changes.parts.contains(&ProjectPart::Team) {
                        this.relist_runs(cx);
                        cx.notify();
                    }
                }
                SessionEvent::Changed(Change::Reset) => {
                    this.refresh(cx);
                    this.relist_runs(cx);
                }
                SessionEvent::Preview => cx.notify(),
                SessionEvent::FilesMoved(moved) if moved.reaches(this.project) => {
                    this.parsed.clear();
                    this.unlisted = true;
                    cx.notify();
                }
                _ => {}
            }),
            cx.subscribe(&input, |this, _, event: &crate::input::InputEvent, cx| {
                if *event == InputEvent::Submit {
                    this.send(cx);
                }
            }),
        ];
        let mut view = Self {
            session,
            project,
            on,
            model: None,
            runs: Vec::new(),
            specs: None,
            unlisted: false,
            listing: None,
            list: new_list(),
            parsed: HashMap::new(),
            input,
            sending: None,
            laid: 0,
            copied,
            _specs: None,
            _subscriptions: subscriptions,
        };
        view.refresh(cx);
        view.relist_runs(cx);
        view
    }

    pub fn runs(&self) -> Vec<ThreadKey> {
        self.runs.clone()
    }

    fn relist_runs(&mut self, cx: &mut Context<Self>) {
        let Target::Task(task) = self.on.clone() else {
            return;
        };
        if let Some(again) = &mut self.listing {
            *again = true;
            return;
        }
        self.listing = Some(false);
        let client = self.session.read(cx).client().clone();
        let project = self.project;
        cx.spawn(async move |this, cx| {
            let listed = client
                .request(x100_proto::ListThreads {
                    project,
                    agent: None,
                    task: Some(task),
                })
                .await;
            let _ = this.update(cx, |t, cx| {
                let again = t.listing.take().unwrap_or(false);
                if let Ok(list) = listed {
                    let runs = t
                        .session
                        .read(cx)
                        .project(t.project, |p, _| {
                            list.threads
                                .iter()
                                .map(|i| &i.key)
                                .filter(|k| {
                                    !k.is_child() && x100_client::thread_view::is_work(p, k)
                                })
                                .cloned()
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    if runs != t.runs {
                        t.runs = runs;
                        cx.notify();
                    }
                }
                if again {
                    t.relist_runs(cx);
                }
            });
        })
        .detach();
    }

    pub fn on(&self) -> Target {
        self.on.clone()
    }

    pub fn shown(&self) -> Option<&Thread> {
        self.model.as_ref()
    }

    pub fn laid_out(&self) -> usize {
        self.laid
    }

    pub fn input(&self) -> &Entity<TextInput> {
        &self.input
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.input.focus_handle(cx), cx);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let on = self.on.clone();
        let now = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                let mut thread = Thread::read(p, on)?;
                if let Target::Task(task) = thread.on {
                    let title = p
                        .conversations()
                        .into_iter()
                        .find(|c| c.target == p.task_target(task))
                        .map(|c| c.title)
                        .unwrap_or_else(|| "Project".into());
                    for entry in &mut thread.entries {
                        if let Who::Agent { id, name } = &mut entry.who
                            && p.is_lead(*id)
                        {
                            name.clone_from(&title);
                        }
                    }
                }
                Some(thread)
            })
            .flatten();
        if now == self.model {
            return;
        }
        let before = self.model.as_ref().map_or(0, |t| t.entries.len());
        let after = now.as_ref().map_or(0, |t| t.entries.len());
        if after >= before && before > 0 {
            for (i, (old, new)) in self
                .model
                .iter()
                .flat_map(|m| &m.entries)
                .zip(now.iter().flat_map(|m| &m.entries))
                .enumerate()
            {
                if old != new {
                    self.list.splice(i..i + 1, 1);
                    self.parsed.remove(&i);
                }
            }
            self.list.splice(before..before, after - before);
        } else {
            self.parsed.clear();
            self.list.reset(after);
        }
        self.model = now;
        self.list_specs(cx);
        cx.notify();
    }

    fn list_specs(&mut self, cx: &mut Context<Self>) {
        if self.model.as_ref().is_none_or(|t| t.specs.is_empty()) {
            self.specs = None;
            return;
        }
        let client = self.session.read(cx).client().clone();
        let project = self.project;
        self._specs = Some(cx.spawn(async move |this, cx| {
            let listed = client.request(x100_proto::ListSpecs { project }).await;
            let _ = this.update(cx, |t, cx| {
                t.specs = listed.ok();
                cx.notify();
            });
        }));
    }

    pub fn missing(&self, link: &SpecLink) -> bool {
        let Target::Task(task) = &self.on else {
            return false;
        };
        self.specs
            .as_ref()
            .is_some_and(|l| l.is_missing(*task, link))
    }

    pub fn send(&mut self, cx: &mut Context<Self>) {
        let body = self.input.read(cx).text().trim().to_owned();
        if body.is_empty() || self.sending == Some(Outcome::Working) {
            return;
        }
        let client = self.session.read(cx).client().clone();
        let (project, on) = (self.project, self.on.clone());
        self.sending = Some(Outcome::Working);
        cx.notify();
        notice::run(
            cx,
            async move { client.comment(project, on, body, None).await },
            |this, result, cx| {
                this.sending = result.err();
                if this.sending.is_none() {
                    this.input.update(cx, |i, cx| i.set_text("", cx));
                }
                cx.notify();
            },
        );
    }

    fn markdown(&mut self, i: usize, body: &str, cx: &mut Context<Self>) -> gpui::AnyElement {
        let id: SharedString = format!("thread-md-{i}").into();
        let (session, project) = (&self.session, self.project);
        self.parsed
            .entry(i)
            .or_insert_with(|| {
                crate::refs::parse(session, project, x100_proto::FileFrom::Main, body, cx)
            })
            .render_with_refs(&id, crate::tabs::opens_refs(cx))
    }

    fn dated_runs(&self, cx: &gpui::App) -> Vec<Option<RunCard>> {
        self.session
            .read(cx)
            .project(self.project, |p, d| {
                let cards = self.runs.iter().map(|key| RunCard::dated(p, d, key));
                cards.collect::<Vec<_>>()
            })
            .unwrap_or_default()
    }

    pub fn run_words(&self, cx: &gpui::App) -> Vec<[String; 3]> {
        let cards = self.dated_runs(cx).into_iter().flatten();
        cards.map(|c| [c.title, c.state.into(), c.time]).collect()
    }

    fn run_cards(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let cards = self.dated_runs(cx);
        self.runs
            .iter()
            .zip(cards)
            .enumerate()
            .filter_map(|(i, (key, card))| {
                let (key, card) = (key.clone(), card?);
                Some(
                    widgets::reachable(widgets::clickable(("task-run", i)))
                        .debug_selector(move || format!("task-run-{i}"))
                        .w_full()
                        .rounded(px(6.))
                        .child(card.draw(&format!("run-{i}"), cx))
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(Open::Run(key.clone()))))
                        .into_any_element(),
                )
            })
            .collect()
    }

    fn card(&self, i: usize, e: &Entry, did: &str, cx: &mut Context<Self>) -> gpui::Div {
        let name = select::text(e.who.name().to_owned());
        let author = match &e.who {
            Who::Agent { id, .. } => Some(*id).filter(|id| {
                let has_run = |p: &ProjectState| p.latest_run(*id).is_some();
                let session = self.session.read(cx);
                session.project(self.project, |p, _| has_run(p)) == Some(true)
            }),
            _ => None,
        };
        let name = match author {
            Some(agent) => widgets::reachable(widgets::clickable(("author", i)))
                .debug_selector(move || format!("author-{i}"))
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(Open::Agent(agent))))
                .child(select::label(e.who.name().to_owned()))
                .into_any_element(),
            None => name.into_any_element(),
        };
        message_block(matches!(e.who, Who::Builder)).child(byline(name, did))
    }

    fn entry(&mut self, i: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        self.laid += 1;
        let Some(e) = self.model.as_ref().and_then(|t| t.entries.get(i)).cloned() else {
            return div().into_any_element();
        };
        let body = match &e.what {
            What::Asked { body, .. } => {
                let text = self.markdown(i, body, cx);
                self.card(i, &e, "asked", cx).child(text).into_any_element()
            }
            What::Comment {
                attachments,
                queued_for,
                body,
                answers,
                line,
                evidence,
            } => {
                let text = if body.is_empty() {
                    None
                } else {
                    Some(self.markdown(i, body, cx))
                };
                let ev_cards: Vec<gpui::AnyElement> = evidence
                    .iter()
                    .map(|ev| render_evidence(&self.session, self.project, ev, cx))
                    .collect();
                let quote = line.as_ref().map(|l| format!("On {l}")).or(answers.clone());
                self.card(i, &e, "", cx)
                    .children(
                        quote.map(|text| div().text_color(theme::dim()).child(select::text(text))),
                    )
                    .children(text)
                    .children(attachments.iter().map(|file| {
                        let id = file.id;
                        div()
                            .child(preview(
                                &self.session,
                                self.project,
                                file.id,
                                &file.name,
                                &file.media_type,
                                cx,
                            ))
                            .child(
                                widgets::reachable(widgets::clickable(format!(
                                    "attachment-{i}-{id}"
                                )))
                                .text_color(theme::link())
                                .child(file.name.clone())
                                .on_click(
                                    cx.listener(move |_, _, _, cx| cx.emit(Open::Discussion(id))),
                                ),
                            )
                    }))
                    .children(ev_cards)
                    .when(
                        matches!(e.who, Who::Builder) && !queued_for.is_empty(),
                        |d| {
                            d.child(
                                div()
                                    .debug_selector(|| "comment-queued".into())
                                    .text_size(px(theme::TINY))
                                    .text_color(theme::muted())
                                    .child(format!("Queued for {}", queued_for.join(", "))),
                            )
                        },
                    )
                    .into_any_element()
            }
            What::Check {
                passed,
                words,
                output,
            } => {
                let tail: Vec<&str> = output.lines().rev().take(12).collect();
                self.card(i, &e, "ran the check", cx)
                    .child(
                        div()
                            .text_color(if *passed {
                                theme::text()
                            } else {
                                theme::error()
                            })
                            .child(select::text(words.clone())),
                    )
                    .when(!tail.is_empty(), |d| {
                        d.child(
                            div()
                                .px(px(8.))
                                .py(px(6.))
                                .rounded(px(6.))
                                .bg(gpui::rgb(0x111113))
                                .font_family(theme::MONO)
                                .text_size(px(theme::TINY))
                                .text_color(theme::muted())
                                .children(
                                    tail.into_iter()
                                        .rev()
                                        .map(|l| div().child(select::text(l.to_owned())))
                                        .collect::<Vec<_>>(),
                                ),
                        )
                    })
                    .into_any_element()
            }
            What::Size { words } => self
                .card(i, &e, "sized the task", cx)
                .child(
                    div()
                        .text_color(theme::text())
                        .child(select::text(words.clone())),
                )
                .into_any_element(),
            What::Remade { words } => self
                .card(i, &e, "made the approved merge again", cx)
                .child(
                    div()
                        .text_color(theme::text())
                        .child(select::text(words.clone())),
                )
                .into_any_element(),
            What::Report { summary, .. } => self
                .card(i, &e, "", cx)
                .child(self.markdown(i, summary, cx))
                .into_any_element(),
            What::Recording {
                file,
                name,
                media_type,
                how,
                evidence,
                ..
            } => {
                let file = *file;
                let shot = if media_type.starts_with("video/") {
                    crate::files::video_tile(&self.session, self.project, file, name, media_type)
                } else if media_type == "image/gif" {
                    crate::files::recording(
                        &self.session,
                        self.project,
                        file,
                        media_type,
                        px(200.),
                        cx,
                    )
                } else {
                    crate::files::inline_image(
                        &self.session,
                        self.project,
                        file,
                        media_type,
                        px(200.),
                        cx,
                    )
                    .unwrap_or_else(|| {
                        crate::files::recording(
                            &self.session,
                            self.project,
                            file,
                            media_type,
                            px(200.),
                            cx,
                        )
                    })
                };
                match evidence {
                    Some(ev) => self
                        .card(i, &e, "", cx)
                        .child(evidence_box(
                            ev,
                            Some(shot),
                            Some(format!("{name} \u{b7} {media_type}")),
                        ))
                        .into_any_element(),
                    None => self
                        .card(i, &e, "", cx)
                        .child(shot)
                        .child(
                            div()
                                .text_size(px(theme::TINY))
                                .text_color(theme::muted())
                                .child(select::text(format!("{name} \u{b7} {how}"))),
                        )
                        .into_any_element(),
                }
            }
        };
        let hover = Hover {
            id: format!("entry-{i}").into(),
            builder: matches!(e.who, Who::Builder),
            at: e.at,
            source: e.what.text().to_owned(),
            fork: None,
        };
        div()
            .w_full()
            .px(px(14.))
            .py(px(5.))
            .child(hovered(body, hover, &self.copied, cx))
            .children(e.transitions.iter().map(|line| {
                div()
                    .debug_selector(|| "task-transition".into())
                    .py(px(3.))
                    .text_color(theme::muted())
                    .text_size(px(theme::SMALL))
                    .child(select::text(line.clone()))
            }))
            .into_any_element()
    }

    pub fn copied(&self) -> &Entity<Copied> {
        &self.copied
    }
}

fn byline(name: gpui::AnyElement, did: &str) -> gpui::Div {
    div()
        .flex()
        .gap(px(6.))
        .text_size(px(theme::TINY))
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text())
                .child(name),
        )
        .child(
            div()
                .text_color(theme::muted())
                .child(select::text(did.to_owned())),
        )
}

fn evidence_box(
    ev: &AttachedEvidence,
    media: Option<gpui::AnyElement>,
    footer: Option<String>,
) -> gpui::AnyElement {
    div()
        .debug_selector(|| "comment-evidence".into())
        .flex()
        .flex_col()
        .gap(px(4.))
        .p(px(8.))
        .rounded(px(8.))
        .bg(theme::bg())
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(theme::TINY))
                .child(widgets::pill(ev.kind.clone()))
                .child(
                    div()
                        .text_color(theme::dim())
                        .child(select::text(ev.environment.clone())),
                ),
        )
        .child(
            div()
                .text_size(px(theme::SMALL))
                .text_color(theme::text())
                .child(select::text(ev.summary.clone())),
        )
        .when_some(ev.detail.clone(), |d, detail| {
            d.child(
                div()
                    .px(px(6.))
                    .py(px(3.))
                    .rounded(px(5.))
                    .bg(gpui::rgb(0x111113))
                    .font_family(theme::MONO)
                    .text_size(px(theme::TINY))
                    .text_color(theme::muted())
                    .child(select::text(detail)),
            )
        })
        .children(media)
        .when_some(footer, |d, line| {
            d.child(
                div()
                    .text_size(px(theme::TINY))
                    .text_color(theme::dim())
                    .child(select::text(line)),
            )
        })
        .into_any_element()
}

fn render_evidence(
    session: &Entity<Session>,
    project: ProjectId,
    ev: &AttachedEvidence,
    cx: &mut Context<ThreadView>,
) -> gpui::AnyElement {
    let media = ev.file.as_ref().and_then(|f| {
        if f.media_type.starts_with("video/") {
            Some(crate::files::video_tile(
                session,
                project,
                f.id,
                &f.name,
                &f.media_type,
            ))
        } else if f.media_type == "image/gif" {
            Some(crate::files::recording(
                session,
                project,
                f.id,
                &f.media_type,
                px(180.),
                cx,
            ))
        } else {
            crate::files::inline_image(session, project, f.id, &f.media_type, px(160.), cx)
        }
    });
    let footer = ev
        .file
        .as_ref()
        .map(|f| format!("{} \u{b7} {}", f.name, f.media_type));
    evidence_box(ev, media, footer)
}

impl Render for ThreadView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.laid = 0;
        if std::mem::take(&mut self.unlisted) {
            self.list_specs(cx);
        }
        let Some(t) = self.model.clone() else {
            return div()
                .p(px(16.))
                .text_size(px(theme::TEXT))
                .text_color(theme::dim())
                .child("This is gone from the project.")
                .into_any_element();
        };
        let preview = match &t.on {
            Target::File(file) => {
                let file = *file;
                self.session
                    .read(cx)
                    .project(self.project, |p, _| {
                        p.file(file)
                            .map(|f| (f.file.name.clone(), f.file.media_type.clone()))
                    })
                    .flatten()
                    .map(|(name, media)| {
                        preview(&self.session, self.project, file, &name, &media, cx)
                    })
            }
            Target::Task(_) => None,
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::bg())
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_start()
                    .gap(px(10.))
                    .px(px(14.))
                    .py(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .debug_selector(|| "thread-title".into())
                                    .text_size(px(theme::ROW_TEXT))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::text())
                                    .child(select::text(t.title.clone())),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::TINY))
                                    .text_color(theme::muted())
                                    .child(select::text(t.about.clone())),
                            )
                            .when(!t.specs.is_empty(), |d| {
                                d.child(div().flex().flex_wrap().gap(px(5.)).pt(px(4.)).children(
                                    t.specs.iter().enumerate().map(|(idx, link)| {
                                        let open = link.clone();
                                        let missing = self.missing(link);
                                        widgets::clickable(("task-spec-link", idx))
                                            .debug_selector(move || format!("task-spec-link-{idx}"))
                                            .px(px(7.))
                                            .py(px(2.))
                                            .rounded(px(6.))
                                            .bg(theme::raised())
                                            .text_size(px(theme::TINY))
                                            .text_color(theme::link())
                                            .on_click(cx.listener(move |_, _, _, cx| {
                                                cx.emit(Open::from(&open));
                                            }))
                                            .flex()
                                            .gap(px(5.))
                                            .child(select::label(link.to_string()))
                                            .when(missing, |d| {
                                                d.child(
                                                    div()
                                                        .debug_selector(move || {
                                                            format!("task-spec-missing-{idx}")
                                                        })
                                                        .text_color(theme::ask())
                                                        .child(select::label(
                                                            "main has no such heading",
                                                        )),
                                                )
                                            })
                                    }),
                                ))
                            })
                            .when(!self.runs.is_empty(), |d| {
                                d.child(
                                    div()
                                        .debug_selector(|| "task-runs".into())
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.))
                                        .pt(px(6.))
                                        .child(
                                            div()
                                                .text_size(px(theme::TINY))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme::dim())
                                                .child("RUNS"),
                                        )
                                        .child(
                                            div()
                                                .id("task-run-list")
                                                .max_h(px(RUNS_HEIGHT))
                                                .overflow_y_scroll()
                                                .children(self.run_cards(cx)),
                                        ),
                                )
                            }),
                    ),
            )
            .children(preview)
            .children(t.merge.clone().and_then(|words| match &t.on {
                Target::Task(task) => {
                    let task = *task;
                    Some(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .px(px(14.))
                            .py(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(theme::SMALL))
                                    .text_color(theme::ask())
                                    .child(words),
                            )
                            .child(
                                glass::primary("thread-review", "Review the change")
                                    .selector("thread-review")
                                    .on_click(
                                        cx.listener(move |_, _, _, cx| cx.emit(Open::Review(task))),
                                    ),
                            ),
                    )
                }
                Target::File(_) => None,
            }))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(thread_list(
                        "task",
                        self.list.clone(),
                        cx.processor(|this, i: usize, _, cx| this.entry(i, cx)),
                    ))
                    .when(t.entries.is_empty(), |d| {
                        d.child(
                            div()
                                .p(px(14.))
                                .text_size(px(theme::SMALL))
                                .text_color(theme::dim())
                                .child("No comments yet."),
                        )
                    }),
            )
            .child(composer(
                &self.input,
                self.sending.as_ref(),
                "Comment",
                cx.listener(|this, _, _, cx| this.send(cx)),
            ))
            .into_any_element()
    }
}

fn preview(
    session: &Entity<Session>,
    project: ProjectId,
    file: FileId,
    name: &str,
    media_type: &str,
    cx: &mut Context<ThreadView>,
) -> gpui::AnyElement {
    if media_type.starts_with("video/") {
        return div()
            .flex_none()
            .px(px(14.))
            .pt(px(10.))
            .child(crate::files::video_tile(
                session, project, file, name, media_type,
            ))
            .into_any_element();
    }
    if media_type == "image/gif" {
        return div()
            .flex_none()
            .px(px(14.))
            .pt(px(10.))
            .child(crate::files::recording(
                session,
                project,
                file,
                media_type,
                px(160.),
                cx,
            ))
            .into_any_element();
    }
    match crate::files::inline_image(session, project, file, media_type, px(170.), cx) {
        Some(el) => div()
            .flex_none()
            .px(px(14.))
            .pt(px(10.))
            .child(el)
            .into_any_element(),
        None => div().into_any_element(),
    }
}

pub(crate) fn composer(
    input: &Entity<TextInput>,
    sending: Option<&Outcome>,
    tip: &'static str,
    send: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Div {
    let focus = input.clone();
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(6.))
        .px(px(14.))
        .py(px(10.))
        .child(
            div()
                .flex()
                .items_end()
                .gap(px(8.))
                .child(
                    div()
                        .id("thread-input")
                        .debug_selector(|| "thread-input".into())
                        .flex_1()
                        .min_w_0()
                        .px(px(10.))
                        .py(px(7.))
                        .rounded(px(10.))
                        .bg(gpui::rgb(0x18181a))
                        .cursor_text()
                        .on_click(move |_, window, cx| window.focus(&focus.focus_handle(cx), cx))
                        .child(input.clone()),
                )
                .child(widgets::send_button(
                    "thread-send",
                    tip,
                    sending == Some(&Outcome::Working),
                    send,
                )),
        )
        .children(
            sending
                .filter(|o| **o != Outcome::Working)
                .map(notice::line),
        )
}

pub(crate) fn message_block(builder: bool) -> gpui::Div {
    div()
        .debug_selector(|| "thread-message".into())
        .flex()
        .flex_col()
        .gap(px(6.))
        .px(px(11.))
        .py(px(8.))
        .rounded(px(10.))
        .text_size(px(theme::TEXT))
        .text_color(theme::text())
        .when(builder, |d| d.bg(theme::mine()).self_end())
        .when(!builder, |d| d.self_start())
}

#[derive(Default)]
pub struct Copied {
    shown: Option<SharedString>,
    clear: Option<gpui::Task<()>>,
}

impl Copied {
    pub fn shows(&self, id: &str) -> bool {
        self.shown.as_deref() == Some(id)
    }

    fn mark(&mut self, id: SharedString, cx: &mut Context<Self>) {
        self.shown = Some(id);
        self.clear = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1_500))
                .await;
            let _ = this.update(cx, |copied, cx| {
                copied.shown = None;
                cx.notify();
            });
        }));
        cx.notify();
    }
}

const RUNS_HEIGHT: f32 = 180.;
const CHECK: &str = r#"<path d="M4 12.5l5 5L20 6.5"/>"#;

pub(crate) struct Hover {
    pub id: SharedString,
    pub builder: bool,
    pub at: x100_core::time::Timestamp,
    pub source: String,
    pub fork: Option<gpui::AnyElement>,
}

pub(crate) fn hovered(
    message: impl IntoElement,
    hover: Hover,
    copied: &Entity<Copied>,
    cx: &gpui::App,
) -> gpui::AnyElement {
    let zone = crate::words::local_zone();
    let when = crate::words::when(hover.at, crate::words::now(), &zone);
    let full: SharedString = crate::words::when_full(hover.at, &zone).into();
    let done = copied.read(cx).shows(&hover.id);
    let group: SharedString = format!("hover-{}", hover.id).into();
    let (id, source, copied) = (hover.id.clone(), hover.source, copied.clone());
    let row = div()
        .debug_selector({
            let id = id.clone();
            move || format!("hover-row-{id}")
        })
        .h(px(18.))
        .when(hover.builder, |d| d.self_end())
        .when(!hover.builder, |d| d.self_start())
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(11.))
        .text_size(px(theme::TINY))
        .text_color(theme::muted())
        .opacity(0.)
        .group_hover(group.clone(), |s| s.opacity(1.))
        .child(
            div()
                .id(SharedString::from(format!("hover-time-{id}")))
                .debug_selector({
                    let id = id.clone();
                    move || format!("hover-time-{id}")
                })
                .tooltip(move |_, cx| cx.new(|_| widgets::HoverTip(full.clone())).into())
                .child(when),
        )
        .child(
            widgets::icon_button(
                SharedString::from(format!("hover-copy-{id}")),
                if done { "Copied" } else { "Copy" },
                false,
            )
            .debug_selector({
                let id = id.clone();
                move || format!("hover-copy-{id}")
            })
            .size(px(18.))
            .when(done, |d| d.opacity(1.0))
            .on_click(move |_, _, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(source.clone()));
                copied.update(cx, |c, cx| c.mark(id.clone(), cx));
            })
            .child(icons::drawn(if done { CHECK } else { icons::COPY }, 12.)),
        )
        .children(hover.fork);
    div()
        .w_full()
        .flex()
        .flex_col()
        .group(group)
        .child(message)
        .child(row)
        .into_any_element()
}

pub(crate) fn new_list() -> ListState {
    let list = ListState::new(0, ListAlignment::Bottom, px(600.));
    list.set_follow_mode(gpui::FollowMode::Tail);
    list
}

pub(crate) fn thread_list(
    host: &'static str,
    state: ListState,
    item: impl FnMut(usize, &mut Window, &mut gpui::App) -> gpui::AnyElement + 'static,
) -> impl IntoElement {
    div()
        .debug_selector(move || format!("thread-list-{host}"))
        .size_full()
        .relative()
        .child(list(state.clone(), item).size_full())
        .child(crate::scroll::bar(state))
}
