//! A task's or a file's thread, in a panel beside the Tasks tree or the Files grid: the ask, the
//! comments and the evidence in the order they happened, and a box to leave a comment, which
//! reaches the agent that owns what it is on. The entries are a list that lays out only what is
//! in view, so a thread of hundreds opens at once; it opens on the newest, as the chat does.

use std::collections::HashMap;

use gpui::{
    Context, Entity, EventEmitter, Focusable, FontWeight, ListAlignment, ListState, ObjectFit,
    SharedString, Subscription, Window, div, img, list, prelude::*, px,
};
use x100_client::Change;
use x100_client::roadmap::{AttachedEvidence, Entry, Thread, What, Who};
use x100_core::appearance::Appearance;
use x100_core::comment::Target;
use x100_core::fold::{ProjectPart, Record};
use x100_core::id::{AgentId, FileId, ProjectId, TaskId};
use x100_core::spec::SpecKind;

use crate::input::{InputEvent, TextInput};
use crate::markdown::Markdown;
use crate::notice::{self, Outcome};
use crate::select;
use crate::session::{Session, SessionEvent};
use crate::{face, glass, tasks, theme, widgets};

/// What the panel asks of the view it sits in.
pub enum ThreadEvent {
    Close,
    /// A recording's comments were asked for: its file's thread.
    Open(Target),
    /// A spec link pill in a task thread was clicked: transition to the Specs tab.
    OpenSpec {
        spec: SpecKind,
        section: Option<String>,
        item: Option<String>,
    },
    /// An active task pill in a spec thread was clicked: transition to the Tasks tab.
    OpenTask(TaskId),
    /// The task's merge waits for the builder: its review was asked for.
    Review(TaskId),
    /// An id a comment names was clicked: open what it names.
    OpenRef(crate::markdown::Ref),
    /// A run of the task was clicked: open its thread in the Team tab.
    OpenRun(x100_core::thread::ThreadKey),
}

pub struct ThreadView {
    session: Entity<Session>,
    project: ProjectId,
    on: Target,
    model: Option<Thread>,
    /// The runs that acted for the task, each with the words its link shows. Only a task has any.
    runs: Vec<(x100_core::thread::ThreadKey, String)>,
    /// A list of the task's runs is being asked for, and whether another is wanted when it comes.
    listing: Option<bool>,
    looks: HashMap<AgentId, Appearance>,
    list: ListState,
    parsed: HashMap<usize, Markdown>,
    input: Entity<TextInput>,
    sending: Option<Outcome>,
    /// Entries laid out in the last frame.
    laid: usize,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ThreadEvent> for ThreadView {}

impl ThreadView {
    pub fn new(
        session: Entity<Session>,
        project: ProjectId,
        on: Target,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| TextInput::new("Leave a comment", true, cx));
        let subscriptions = vec![
            cx.subscribe(&session, |this, _, event, cx| match event {
                SessionEvent::Changed(Change::Project { project, changes })
                    if *project == this.project =>
                {
                    let ours = changes.records.iter().any(|r| match (r, &this.on) {
                        (Record::Task(t), Target::Task(on)) => t == on,
                        (Record::File(f), Target::File(on)) => f == on,
                        (Record::Spec(s), Target::SpecItem { spec, .. }) => s == spec,
                        // A spec item's comments are in its first-class record, whichever way
                        // the item was named, so any change to one may be this thread's.
                        (Record::SpecEntity(_), Target::SpecItem { .. } | Target::Spec(_)) => true,
                        _ => false,
                    });
                    // A task's thread names files, agents, specs and other comments it does not hold.
                    if ours
                        || changes.parts.iter().any(|p| {
                            matches!(
                                p,
                                ProjectPart::Files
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
                    }
                }
                SessionEvent::Changed(Change::Reset) => {
                    this.refresh(cx);
                    this.relist_runs(cx);
                }
                SessionEvent::Preview => cx.notify(),
                _ => {}
            }),
            cx.subscribe(&input, |this, _, event, cx| {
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
            listing: None,
            looks: HashMap::new(),
            list: ListState::new(0, ListAlignment::Bottom, px(400.)),
            parsed: HashMap::new(),
            input,
            sending: None,
            laid: 0,
            _subscriptions: subscriptions,
        };
        view.refresh(cx);
        view.relist_runs(cx);
        view
    }

    /// The task's runs as the links show them, for tests.
    pub fn runs(&self) -> Vec<(x100_core::thread::ThreadKey, String)> {
        self.runs.clone()
    }

    /// Asks the daemon which runs acted for the task, one request at a time.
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
                            let own: Vec<_> = list
                                .threads
                                .iter()
                                .filter(|i| {
                                    !i.key.is_child()
                                        && x100_client::thread_view::is_work(p, &i.key)
                                })
                                .collect();
                            own.iter()
                                .map(|i| {
                                    let role = p
                                        .agent(i.key.agent)
                                        .map_or_else(|| "An agent".into(), |a| a.role.clone());
                                    let label = format!(
                                        "Run {} \u{b7} {role} \u{b7} {}",
                                        x100_client::thread_view::number(p, &i.key, &list.threads),
                                        x100_client::thread_view::run_state(i)
                                    );
                                    (i.key.clone(), label)
                                })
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
        let (now, looks) = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                let looks = p.agents().map(|a| (a.id, a.appearance)).collect();
                (Thread::read(p, on.clone()), looks)
            })
            .unwrap_or_default();
        self.looks = looks;
        if now == self.model {
            return;
        }
        let before = self.model.as_ref().map_or(0, |t| t.entries.len());
        let after = now.as_ref().map_or(0, |t| t.entries.len());
        if after >= before && before > 0 {
            // New entries are appended; the ones laid out keep their measured height.
            self.list.splice(before..before, after - before);
        } else {
            self.parsed.clear();
            self.list.reset(after);
        }
        self.model = now;
        cx.notify();
    }

    /// Leaves the comment typed in the box. It shows in the thread once the daemon has it.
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
        let this = cx.entity().downgrade();
        let (session, project) = (&self.session, self.project);
        self.parsed
            .entry(i)
            .or_insert_with(|| crate::refs::parse(session, project, body, cx))
            .render_with_refs(
                &id,
                std::rc::Rc::new(move |found, _, cx| {
                    let _ = this.update(cx, |_, cx| cx.emit(ThreadEvent::OpenRef(found)));
                }),
            )
    }

    fn entry(&mut self, i: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        self.laid += 1;
        let Some(e) = self.model.as_ref().and_then(|t| t.entries.get(i)).cloned() else {
            return div().into_any_element();
        };
        let body = match &e.what {
            What::Asked { body, .. } => {
                let text = self.markdown(i, body, cx);
                card(&e, "asked").child(text).into_any_element()
            }
            What::Comment {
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
                comment(&e, quote.as_deref(), text, ev_cards, &self.looks)
            }
            What::Check {
                passed,
                words,
                output,
            } => {
                let tail: Vec<&str> = output.lines().rev().take(12).collect();
                card(&e, "ran the check")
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
            What::Size { words } => card(&e, "sized the task")
                .child(
                    div()
                        .text_color(theme::text())
                        .child(select::text(words.clone())),
                )
                .into_any_element(),
            What::Remade { words } => card(&e, "made the approved merge again")
                .child(
                    div()
                        .text_color(theme::text())
                        .child(select::text(words.clone())),
                )
                .into_any_element(),
            What::Report {
                failed,
                summary,
                recordings,
            } => {
                let text = self.markdown(i, summary, cx);
                let head = if *failed {
                    "reported it could not be done"
                } else {
                    "reported it done"
                };
                card(&e, head)
                    .child(text)
                    .when(*recordings > 0, |d| {
                        d.child(
                            div()
                                .text_size(px(theme::TINY))
                                .text_color(theme::dim())
                                .child(select::text(match recordings {
                                    1 => "With 1 recording".to_owned(),
                                    n => format!("With {n} recordings"),
                                })),
                        )
                    })
                    .into_any_element()
            }
            What::Recording {
                file,
                name,
                media_type,
                how,
                ..
            } => {
                let file = *file;
                let shot = crate::files::recording(
                    &self.session,
                    self.project,
                    file,
                    media_type,
                    px(200.),
                    cx,
                );
                card(&e, "recorded the work")
                    .child(shot)
                    .child(
                        div()
                            .text_size(px(theme::TINY))
                            .text_color(theme::muted())
                            .child(select::text(format!("{name} \u{b7} {how}"))),
                    )
                    .into_any_element()
            }
        };
        div()
            .w_full()
            .px(px(14.))
            .py(px(5.))
            .child(body)
            .into_any_element()
    }
}

/// An entry that is not a comment: who did what, and when, over what it was.
fn card(e: &Entry, did: &str) -> gpui::Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(5.))
        .px(px(11.))
        .py(px(9.))
        .rounded(px(10.))
        .bg(theme::raised())
        .text_size(px(theme::TEXT))
        .text_color(theme::body())
        .child(byline(e, did))
}

fn byline(e: &Entry, did: &str) -> gpui::Div {
    div()
        .flex()
        .gap(px(6.))
        .text_size(px(theme::TINY))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text())
                .child(select::text(e.who.name().to_owned())),
        )
        .child(
            div()
                .text_color(theme::muted())
                .child(select::text(did.to_owned())),
        )
        .child(
            div()
                .text_color(theme::dim())
                .child(select::text(e.at.clone())),
        )
}

/// Renders one evidence item attached directly to a comment (including inline GIF/image previews).
fn render_evidence(
    session: &Entity<Session>,
    project: ProjectId,
    ev: &AttachedEvidence,
    cx: &mut Context<ThreadView>,
) -> gpui::AnyElement {
    let media = ev.file.as_ref().and_then(|f| {
        if f.media_type == "image/gif" {
            Some(crate::files::recording(
                session,
                project,
                f.id,
                &f.media_type,
                px(180.),
                cx,
            ))
        } else {
            session
                .update(cx, |s, cx| s.image(project, f.id, &f.media_type, cx))
                .map(|image| {
                    div()
                        .h(px(160.))
                        .w_full()
                        .rounded(px(6.))
                        .overflow_hidden()
                        .child(img(image).size_full().object_fit(ObjectFit::Contain))
                        .into_any_element()
                })
        }
    });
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
        .when_some(ev.file.as_ref(), |d, f| {
            d.child(
                div()
                    .text_size(px(theme::TINY))
                    .text_color(theme::dim())
                    .child(select::text(format!("{} \u{b7} {}", f.name, f.media_type))),
            )
        })
        .into_any_element()
}

/// The builder's comments sit on the right, as their messages do in the chat; an agent's on the
/// left, under its face.
fn comment(
    e: &Entry,
    answers: Option<&str>,
    text: Option<gpui::AnyElement>,
    evidence: Vec<gpui::AnyElement>,
    looks: &HashMap<AgentId, Appearance>,
) -> gpui::AnyElement {
    let quote = answers.map(|a| {
        div()
            .pl(px(8.))
            .text_size(px(theme::TINY))
            .text_color(theme::muted())
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            .child(select::text(a.to_owned()))
    });
    let bubble = div()
        .max_w(gpui::relative(0.88))
        .flex()
        .flex_col()
        .gap(px(6.))
        .px(px(11.))
        .py(px(8.))
        .rounded(px(14.))
        .text_size(px(theme::TEXT))
        .text_color(theme::text())
        .children(quote)
        .children(text)
        .children(evidence);
    match &e.who {
        Who::Builder => div()
            .w_full()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(3.))
            .child(
                div()
                    .text_size(px(theme::TINY))
                    .text_color(theme::dim())
                    .child(select::text(format!("You \u{b7} {}", e.at))),
            )
            .child(
                bubble
                    .debug_selector(|| "thread-mine".into())
                    .rounded_br(px(4.))
                    .bg(theme::mine()),
            )
            .into_any_element(),
        Who::Agent { .. } | Who::Daemon => div()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(3.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(theme::TINY))
                    .child(match &e.who {
                        Who::Agent { id, .. } => looks
                            .get(id)
                            .map_or_else(|| face::blank(16.), |l| face::face(16., *l)),
                        _ => face::blank(16.),
                    })
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child(select::text(e.who.name().to_owned())),
                    )
                    .child(
                        div()
                            .text_color(theme::dim())
                            .child(select::text(e.at.clone())),
                    ),
            )
            .child(
                bubble
                    .debug_selector(|| "thread-theirs".into())
                    .rounded_bl(px(4.))
                    .bg(theme::theirs()),
            )
            .into_any_element(),
    }
}

impl Render for ThreadView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.laid = 0;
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
                        p.file(file).map(|f| f.file.media_type.clone())
                    })
                    .flatten()
                    .map(|media| preview(&self.session, self.project, file, &media, cx))
            }
            Target::Task(_) | Target::SpecItem { .. } | Target::Spec(_) => None,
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
                            .when(!t.spec_links.is_empty(), |d| {
                                d.child(div().flex().flex_wrap().gap(px(5.)).pt(px(4.)).children(
                                    t.spec_links.iter().enumerate().map(|(idx, link)| {
                                        let label = if link.missing {
                                            format!("{} (removed from spec)", link.label)
                                        } else {
                                            link.label.clone()
                                        };
                                        let spec = link.spec;
                                        let section = link.section.clone();
                                        let item = link.item.clone();
                                        widgets::clickable(("task-spec-link", idx))
                                            .debug_selector(move || format!("task-spec-link-{idx}"))
                                            .px(px(7.))
                                            .py(px(2.))
                                            .rounded(px(6.))
                                            .bg(theme::raised())
                                            .text_size(px(theme::TINY))
                                            .text_color(if link.missing {
                                                theme::ask()
                                            } else {
                                                theme::text()
                                            })
                                            .on_click(cx.listener(move |_, _, _, cx| {
                                                cx.emit(ThreadEvent::OpenSpec {
                                                    spec,
                                                    section: section.clone(),
                                                    item: item.clone(),
                                                });
                                            }))
                                            .child(select::label(label))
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
                                        .child(div().flex().flex_wrap().gap(px(5.)).children(
                                            self.runs.iter().enumerate().map(
                                                |(idx, (key, label))| {
                                                    let key = key.clone();
                                                    widgets::clickable(("task-run", idx))
                                                        .debug_selector(move || {
                                                            format!("task-run-{idx}")
                                                        })
                                                        .px(px(7.))
                                                        .py(px(2.))
                                                        .rounded(px(6.))
                                                        .bg(theme::raised())
                                                        .text_size(px(theme::TINY))
                                                        .on_click(cx.listener(
                                                            move |_, _, _, cx| {
                                                                cx.emit(ThreadEvent::OpenRun(
                                                                    key.clone(),
                                                                ));
                                                            },
                                                        ))
                                                        .child(select::label(label.clone()))
                                                },
                                            ),
                                        )),
                                )
                            })
                            .when(!t.active_tasks.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.))
                                        .pt(px(6.))
                                        .child(
                                            div()
                                                .text_size(px(theme::TINY))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme::dim())
                                                .child("ACTIVE TASKS"),
                                        )
                                        .child(div().flex().flex_wrap().gap(px(5.)).children(
                                            t.active_tasks.iter().enumerate().map(|(idx, task)| {
                                                let task_id = task.id;
                                                let colour = tasks::status_colour(task.status);
                                                widgets::clickable(("spec-active-task", idx))
                                                    .debug_selector(move || {
                                                        format!("spec-active-task-{idx}")
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.))
                                                    .px(px(7.))
                                                    .py(px(3.))
                                                    .rounded(px(6.))
                                                    .bg(theme::raised())
                                                    .text_size(px(theme::TINY))
                                                    .on_click(cx.listener(move |_, _, _, cx| {
                                                        cx.emit(ThreadEvent::OpenTask(task_id));
                                                    }))
                                                    .child(widgets::dot(6., colour))
                                                    .child(
                                                        div().text_color(theme::muted()).child(
                                                            select::label(task.code.clone()),
                                                        ),
                                                    )
                                                    .child(
                                                        div().text_color(theme::text()).child(
                                                            select::label(task.title.clone()),
                                                        ),
                                                    )
                                            }),
                                        )),
                                )
                            }),
                    )
                    .child(
                        widgets::round_button("thread-close", "\u{d7}")
                            .debug_selector(|| "thread-close".into())
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ThreadEvent::Close))),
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
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.emit(ThreadEvent::Review(task))
                                    })),
                            ),
                    )
                }
                Target::File(_) | Target::SpecItem { .. } | Target::Spec(_) => None,
            }))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(
                        list(
                            self.list.clone(),
                            cx.processor(|this, i: usize, _, cx| this.entry(i, cx)),
                        )
                        .size_full(),
                    )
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
            .child(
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
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.focus(window, cx)),
                                    )
                                    .child(self.input.clone()),
                            )
                            .child(
                                glass::primary(
                                    "thread-send",
                                    if self.sending == Some(Outcome::Working) {
                                        "Sending\u{2026}"
                                    } else {
                                        "Comment"
                                    },
                                )
                                .selector("thread-send")
                                .on_click(cx.listener(|this, _, _, cx| this.send(cx))),
                            ),
                    )
                    .children(
                        self.sending
                            .as_ref()
                            .filter(|o| **o != Outcome::Working)
                            .map(notice::line),
                    ),
            )
            .into_any_element()
    }
}

/// The file a file's thread is about, small, above its comments.
fn preview(
    session: &Entity<Session>,
    project: ProjectId,
    file: FileId,
    media_type: &str,
    cx: &mut Context<ThreadView>,
) -> gpui::AnyElement {
    let image = session.update(cx, |s, cx| s.image(project, file, media_type, cx));
    match image {
        Some(_) if media_type == "image/gif" => div()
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
            .into_any_element(),
        Some(image) => div()
            .flex_none()
            .px(px(14.))
            .pt(px(10.))
            .h(px(170.))
            .child(img(image).size_full().object_fit(ObjectFit::Contain))
            .into_any_element(),
        None => div().into_any_element(),
    }
}
