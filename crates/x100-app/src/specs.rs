//! The Specs tab: the BRD, PRD and ADD, each with its author, revision and status, as Markdown.
//! The chief maintains the specs; the builder clicks any spec item directly inside the document to
//! open its comments and linked active tasks. Items with unread comments display a green dot on
//! their bullet.

use std::collections::HashMap;

use gpui::{
    Context, Entity, EventEmitter, FontWeight, SharedString, Subscription, Window, div, prelude::*,
};
use x100_client::Change;
use x100_client::roadmap::{self, SpecItemRow};
use x100_core::appearance::Appearance;
use x100_core::comment::Target;
use x100_core::fold::{ProjectPart, ProjectState};
use x100_core::id::{ProjectId, SpecDocId, SpecId, TaskId};
use x100_core::party::Party;
use x100_core::spec::{SpecKind, SpecStatus};

use crate::markdown::Markdown;
use crate::select;
use crate::session::{Session, SessionEvent};
use crate::thread::{ThreadEvent, ThreadView};
use crate::{face, theme, widgets, words};

const KINDS: [SpecKind; 3] = [SpecKind::Brd, SpecKind::Prd, SpecKind::Add];

/// Events the Specs tab emits to [`crate::tabs::MainPanel`].
pub enum SpecsEvent {
    OpenTask(TaskId),
    /// An id a comment names was clicked.
    OpenRef(crate::markdown::Ref),
}

/// What the tab shows of one spec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecModel {
    pub kind: SpecKind,
    pub author: String,
    pub look: Appearance,
    pub revision: u32,
    pub status: SpecStatus,
    pub body: String,
    pub items: Vec<SpecItemRow>,
}

impl SpecModel {
    pub fn read(p: &ProjectState, kind: SpecKind) -> Option<SpecModel> {
        let s = &p.spec(kind)?.spec;
        Some(SpecModel {
            kind,
            author: p
                .agent(s.author)
                .map_or_else(|| "an agent".into(), |a| a.role.clone()),
            look: p.agent(s.author).map(|a| a.appearance).unwrap_or_default(),
            revision: s.revision,
            status: s.status,
            body: s.body.clone(),
            items: roadmap::spec_items(p, kind),
        })
    }
}

/// One first-class specification inside a [`SpecDocModel`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecEntityModel {
    pub id: SpecId,
    pub code: Option<String>,
    pub title: String,
    pub body: String,
    pub category: String,
    pub subcategory: Option<String>,
    pub status: SpecStatus,
    pub comments: usize,
    pub latest_comment_from_agent: bool,
}

/// One first-class specification document (free-form, chief-owned).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecDocModel {
    pub id: SpecDocId,
    pub title: String,
    pub description: String,
    pub author: String,
    pub revision: u32,
    pub status: SpecStatus,
    pub specs: Vec<SpecEntityModel>,
}

impl SpecDocModel {
    pub fn read_all(p: &ProjectState) -> Vec<SpecDocModel> {
        let legacy = [
            SpecDocId::legacy(SpecKind::Brd),
            SpecDocId::legacy(SpecKind::Prd),
            SpecDocId::legacy(SpecKind::Add),
        ];
        p.spec_docs()
            .filter(|rec| !legacy.contains(&rec.doc.id))
            .map(|rec| {
                let specs = p
                    .specs_in_doc(rec.doc.id)
                    .into_iter()
                    .map(|s| {
                        let mut comments = 0usize;
                        let mut latest_comment_from_agent = false;
                        for c in s.thread.iter().filter_map(|e| e.comment()) {
                            comments += 1;
                            latest_comment_from_agent = !matches!(c.by, Party::Builder);
                        }
                        SpecEntityModel {
                            id: s.spec.id,
                            code: s.spec.code.clone(),
                            title: s.spec.title.clone(),
                            body: s.spec.body.clone(),
                            category: s.spec.category.clone(),
                            subcategory: s.spec.subcategory.clone(),
                            status: s.spec.status,
                            comments,
                            latest_comment_from_agent,
                        }
                    })
                    .collect();
                SpecDocModel {
                    id: rec.doc.id,
                    title: rec.doc.title.clone(),
                    description: rec.doc.description.clone(),
                    author: p
                        .agent(rec.doc.author)
                        .map_or_else(|| "chief".into(), |a| a.role.clone()),
                    revision: rec.doc.revision,
                    status: rec.doc.status,
                    specs,
                }
            })
            .collect()
    }
}

pub struct SpecsView {
    session: Entity<Session>,
    project: ProjectId,
    open: SpecKind,
    model: Option<SpecModel>,
    docs: Vec<SpecDocModel>,
    /// The open spec's body, parsed once for each revision drawn.
    parsed: Option<(u32, SpecKind, Markdown)>,
    /// Comment counts the builder has already opened and read, per spec target.
    seen_comments: HashMap<Target, usize>,
    /// The spec-item thread open beside the document.
    thread: Option<(Entity<ThreadView>, Subscription)>,
    _subscription: Subscription,
}

impl EventEmitter<SpecsEvent> for SpecsView {}

impl SpecsView {
    pub fn new(session: Entity<Session>, project: ProjectId, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| {
            let ours = match event {
                SessionEvent::Changed(Change::Project { project, changes }) => {
                    *project == this.project
                        && (changes.parts.contains(&ProjectPart::Specs)
                            || changes.parts.contains(&ProjectPart::Tasks)
                            || changes.parts.contains(&ProjectPart::Looks))
                }
                SessionEvent::Changed(Change::Reset) => true,
                _ => false,
            };
            if ours {
                this.refresh(cx);
            }
        });
        let mut view = Self {
            session,
            project,
            open: SpecKind::Brd,
            model: None,
            docs: Vec::new(),
            parsed: None,
            seen_comments: HashMap::new(),
            thread: None,
            _subscription: subscription,
        };
        view.refresh(cx);
        view
    }

    /// The spec shown, or `None` while the open one is not written.
    pub fn shown(&self) -> Option<&SpecModel> {
        self.model.as_ref()
    }

    /// The spec-item thread open beside the spec, if any.
    pub fn thread(&self) -> Option<&Entity<ThreadView>> {
        self.thread.as_ref().map(|(t, _)| t)
    }

    /// Whether `target` has comments the builder has not yet opened and seen.
    pub fn is_unread(&self, target: &Target, comments: usize, latest_from_agent: bool) -> bool {
        if comments == 0 || !latest_from_agent {
            return false;
        }
        let seen = self.seen_comments.get(target).copied().unwrap_or(0);
        comments > seen
    }

    fn mark_seen(&mut self, target: &Target) {
        if let Some(count) = self.comment_count(target) {
            self.seen_comments.insert(target.clone(), count);
        }
    }

    fn comment_count(&self, target: &Target) -> Option<usize> {
        if let Some(m) = &self.model
            && let Some(item) = m.items.iter().find(|i| &i.target == target)
        {
            return Some(item.comments);
        }
        for doc in &self.docs {
            for spec in &doc.specs {
                if Target::Spec(spec.id) == *target {
                    return Some(spec.comments);
                }
            }
        }
        None
    }

    pub fn open(&mut self, kind: SpecKind, cx: &mut Context<Self>) {
        if self.open != kind {
            self.open = kind;
            if self.thread().is_some_and(
                |t| !matches!(t.read(cx).on(), Target::SpecItem { spec, .. } if spec == kind),
            ) {
                self.thread = None;
            }
            self.refresh(cx);
            cx.notify();
        }
    }

    /// Transitions to a spec (and opens a specific item's thread when linked from a task).
    pub fn open_spec_link(
        &mut self,
        kind: SpecKind,
        section: Option<String>,
        item: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.open(kind, cx);
        if let Some(raw_item) = item {
            let target = self
                .session
                .read(cx)
                .project(self.project, |p, _| {
                    p.spec(kind).and_then(|rec| {
                        rec.spec
                            .resolve_item(section.as_deref(), &raw_item)
                            .ok()
                            .or_else(|| rec.spec.find_item_by_key(&raw_item))
                            .map(|found| Target::SpecItem {
                                spec: kind,
                                item: found.key(),
                            })
                    })
                })
                .flatten()
                .unwrap_or(Target::SpecItem {
                    spec: kind,
                    item: raw_item,
                });
            if self.thread().is_none_or(|t| t.read(cx).on() != target) {
                self.open_thread(target, cx);
            }
        }
    }

    /// Ensures a spec's thread is open, leaving it open if it already is.
    pub fn show_thread(&mut self, target: Target, cx: &mut Context<Self>) {
        if self.thread().is_none_or(|t| t.read(cx).on() != target) {
            self.open_thread(target, cx);
        }
    }

    /// Opens a spec item's thread beside the spec, or closes it when it is already open.
    pub fn open_thread(&mut self, target: Target, cx: &mut Context<Self>) {
        if self.thread().is_some_and(|t| t.read(cx).on() == target) {
            self.thread = None;
        } else {
            self.mark_seen(&target);
            let (session, project) = (self.session.clone(), self.project);
            let view = cx.new(|cx| ThreadView::new(session, project, target, cx));
            let sub = cx.subscribe(&view, |this, _, event, cx| match event {
                ThreadEvent::Close => {
                    this.thread = None;
                    cx.notify();
                }
                ThreadEvent::Open(on) => this.open_thread(on.clone(), cx),
                ThreadEvent::OpenSpec {
                    spec,
                    section,
                    item,
                } => this.open_spec_link(*spec, section.clone(), item.clone(), cx),
                ThreadEvent::OpenTask(task) => cx.emit(SpecsEvent::OpenTask(*task)),
                ThreadEvent::Review(_) => {}
                ThreadEvent::OpenRef(found) => cx.emit(SpecsEvent::OpenRef(*found)),
            });
            self.thread = Some((view, sub));
        }
        cx.notify();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let kind = self.open;
        let (now, docs) = self
            .session
            .read(cx)
            .project(self.project, |p, _| {
                (SpecModel::read(p, kind), SpecDocModel::read_all(p))
            })
            .unwrap_or_default();
        let changed = now != self.model || docs != self.docs;
        if changed {
            self.model = now;
            self.docs = docs;
            if let Some(open_on) = self.thread().map(|t| t.read(cx).on()) {
                self.mark_seen(&open_on);
            }
            cx.notify();
        }
    }
}

fn status(status: SpecStatus) -> impl IntoElement {
    let label = x100_client::words::spec_status(status);
    let colour = match status {
        SpecStatus::Draft => theme::ask(),
        SpecStatus::Approved => theme::live(),
    };
    div()
        .flex_none()
        .px(crate::theme::px(9.))
        .py(crate::theme::px(3.))
        .rounded_full()
        .bg(theme::bg())
        .text_size(crate::theme::px(theme::TINY))
        .text_color(colour)
        .child(select::text(label))
}

fn normal_text(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

impl Render for SpecsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.open;
        let switch = widgets::segments(
            "spec-kinds",
            KINDS.iter().position(|k| *k == open),
            KINDS.map(|kind| {
                widgets::segment(
                    words::spec_abbreviation(kind),
                    words::spec_short(kind),
                    kind == open,
                )
                .debug_selector(move || format!("spec-{}", words::spec_abbreviation(kind)))
                .on_click(cx.listener(move |this, _, _, cx| this.open(kind, cx)))
                .into_any_element()
            }),
        );
        let open_target = self.thread().map(|t| t.read(cx).on());
        let doc = match self.model.clone() {
            None => div()
                .p(crate::theme::px(8.))
                .text_size(crate::theme::px(theme::TEXT))
                .text_color(theme::dim())
                .child(format!(
                    "The {} is not written yet. The chief writes and updates the project's specs, incorporating proposals from its leads.",
                    words::spec_name(open).to_lowercase()
                ))
                .into_any_element(),
            Some(m) => {
                if self
                    .parsed
                    .as_ref()
                    .is_none_or(|(rev, kind, _)| (*rev, *kind) != (m.revision, m.kind))
                {
                    self.parsed = Some((m.revision, m.kind, Markdown::parse(&m.body)));
                }
                let id: SharedString = format!("spec-{}", words::spec_abbreviation(m.kind)).into();
                let live_items: Vec<(usize, &SpecItemRow)> = m
                    .items
                    .iter()
                    .enumerate()
                    .filter(|(_, item)| !item.removed)
                    .collect();
                let removed_items: Vec<(usize, &SpecItemRow)> = m
                    .items
                    .iter()
                    .enumerate()
                    .filter(|(_, item)| item.removed)
                    .collect();
                let mut used = vec![false; live_items.len()];
                let body = self.parsed.as_ref().map(|(_, _, md)| {
                    md.render_with_items(&id, |item_idx, depth, marker, inline, inline_el| {
                        let first_line = inline.text.lines().next().unwrap_or(&inline.text);
                        let norm = normal_text(first_line);
                        let matched_pos = live_items
                            .iter()
                            .enumerate()
                            .find(|(pos, (_, row))| !used[*pos] && normal_text(&row.text) == norm)
                            .map(|(pos, _)| pos)
                            .or_else(|| {
                                (item_idx < live_items.len() && !used[item_idx]).then_some(item_idx)
                            });
                        let Some(pos) = matched_pos else {
                            return div()
                                .flex()
                                .pl(crate::theme::px(14. * depth as f32))
                                .gap(crate::theme::px(6.))
                                .child(
                                    div()
                                        .flex_none()
                                        .min_w(crate::theme::px(14.))
                                        .text_color(theme::muted())
                                        .child(select::text(marker.to_owned())),
                                )
                                .child(div().flex_1().min_w_0().child(inline_el))
                                .into_any_element();
                        };
                        used[pos] = true;
                        let (idx, item) = live_items[pos];
                        let target = item.target.clone();
                        let selected = open_target.as_ref() == Some(&target);
                        let unread =
                            self.is_unread(&target, item.comments, item.latest_comment_from_agent);
                        let bullet = if unread {
                            if marker == "\u{2022}" {
                                div()
                                    .flex_none()
                                    .min_w(crate::theme::px(14.))
                                    .pt(crate::theme::px(6.))
                                    .flex()
                                    .items_center()
                                    .debug_selector(move || format!("spec-item-unread-{idx}"))
                                    .child(widgets::dot(7., theme::live()))
                                    .into_any_element()
                            } else {
                                div()
                                    .flex_none()
                                    .min_w(crate::theme::px(14.))
                                    .flex()
                                    .items_center()
                                    .gap(crate::theme::px(4.))
                                    .text_color(theme::live())
                                    .debug_selector(move || format!("spec-item-unread-{idx}"))
                                    .child(widgets::dot(6., theme::live()))
                                    .child(select::label(marker.to_owned()))
                                    .into_any_element()
                            }
                        } else {
                            div()
                                .flex_none()
                                .min_w(crate::theme::px(14.))
                                .text_color(if item.comments > 0 {
                                    theme::body()
                                } else {
                                    theme::muted()
                                })
                                .child(select::label(marker.to_owned()))
                                .into_any_element()
                        };
                        widgets::clickable_active(("spec-item", idx), selected)
                            .debug_selector(move || format!("spec-item-{idx}"))
                            .flex()
                            .items_start()
                            .pl(crate::theme::px(14. * depth as f32 + 6.))
                            .pr(crate::theme::px(8.))
                            .py(crate::theme::px(4.))
                            .rounded(crate::theme::px(7.))
                            .gap(crate::theme::px(6.))
                            .when(selected, |d| d.bg(theme::selected()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_thread(target.clone(), cx);
                            }))
                            .child(bullet)
                            .child(div().flex_1().min_w_0().child(inline_el))
                            .when(item.comments > 0, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .px(crate::theme::px(6.))
                                        .py(crate::theme::px(1.))
                                        .rounded_full()
                                        .bg(theme::bg())
                                        .text_size(crate::theme::px(theme::TINY))
                                        .text_color(if unread {
                                            theme::live()
                                        } else {
                                            theme::muted()
                                        })
                                        .child(item.comments.to_string()),
                                )
                            })
                            .into_any_element()
                    })
                });
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(crate::theme::px(16.))
                    .p(crate::theme::px(20.))
                    .rounded(crate::theme::px(14.))
                    .bg(theme::raised())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(crate::theme::px(12.))
                            .pb(crate::theme::px(10.))
                            .child(face::face(32., m.look))
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(crate::theme::px(16.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(select::text(words::spec_name(m.kind))),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::theme::px(theme::SMALL))
                                            .text_color(theme::muted())
                                            .child(select::text(format!(
                                                "{} \u{b7} written by {} \u{b7} revision {}",
                                                words::spec_abbreviation(m.kind),
                                                m.author,
                                                m.revision
                                            ))),
                                    ),
                            )
                            .child(status(m.status)),
                    )
                    .child(
                        div()
                            .text_size(crate::theme::px(theme::TEXT))
                            .text_color(theme::body())
                            .children(body),
                    )
                    .when(!removed_items.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(crate::theme::px(4.))
                                .pt(crate::theme::px(10.))
                                .child(
                                    div()
                                        .text_size(crate::theme::px(theme::TINY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::dim())
                                        .child("REMOVED ITEMS WITH COMMENTS"),
                                )
                                .children(removed_items.into_iter().map(|(idx, item)| {
                                    let target = item.target.clone();
                                    let selected = open_target.as_ref() == Some(&target);
                                    let unread = self.is_unread(
                                        &target,
                                        item.comments,
                                        item.latest_comment_from_agent,
                                    );
                                    widgets::clickable_active(("spec-item", idx), selected)
                                        .debug_selector(move || format!("spec-item-{idx}"))
                                        .flex()
                                        .items_center()
                                        .gap(crate::theme::px(8.))
                                        .px(crate::theme::px(8.))
                                        .py(crate::theme::px(5.))
                                        .rounded(crate::theme::px(7.))
                                        .when(selected, |d| d.bg(theme::selected()))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_thread(target.clone(), cx);
                                        }))
                                        .when(unread, |d| d.child(widgets::dot(7., theme::live())))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(crate::theme::px(theme::SMALL))
                                                .text_color(theme::muted())
                                                .child(select::label(item.text.clone())),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .text_size(crate::theme::px(theme::TINY))
                                                .text_color(if unread {
                                                    theme::live()
                                                } else {
                                                    theme::dim()
                                                })
                                                .child(item.comments.to_string()),
                                        )
                                })),
                        )
                    })
                    .into_any_element()
            }
        };
        let first_class_docs = (!self.docs.is_empty()).then(|| {
            div().flex().flex_col().gap(crate::theme::px(12.)).children(
                self.docs.iter().enumerate().map(|(di, doc)| {
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(crate::theme::px(10.))
                        .p(crate::theme::px(16.))
                        .rounded(crate::theme::px(14.))
                        .bg(theme::raised())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(crate::theme::px(8.))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(crate::theme::px(2.))
                                        .child(
                                            div()
                                                .text_size(crate::theme::px(15.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::text())
                                                .child(select::text(doc.title.clone())),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::theme::px(theme::SMALL))
                                                .text_color(theme::muted())
                                                .child(select::text(format!(
                                                    "written by {} \u{b7} revision {}",
                                                    doc.author, doc.revision
                                                ))),
                                        ),
                                )
                                .child(status(doc.status)),
                        )
                        .when(!doc.description.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_size(crate::theme::px(theme::SMALL))
                                    .text_color(theme::body())
                                    .child(select::text(doc.description.clone())),
                            )
                        })
                        .children(doc.specs.iter().enumerate().map(|(si, spec)| {
                            let target = Target::Spec(spec.id);
                            let selected = open_target.as_ref() == Some(&target);
                            let unread = self.is_unread(
                                &target,
                                spec.comments,
                                spec.latest_comment_from_agent,
                            );
                            let taxonomy = match &spec.subcategory {
                                Some(sub) => format!("{} / {}", spec.category, sub),
                                None => spec.category.clone(),
                            };
                            widgets::clickable_active(("spec-entity", di * 1000 + si), selected)
                                .flex()
                                .items_start()
                                .gap(crate::theme::px(10.))
                                .px(crate::theme::px(10.))
                                .py(crate::theme::px(7.))
                                .rounded(crate::theme::px(8.))
                                .when(selected, |d| d.bg(theme::selected()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_thread(target.clone(), cx);
                                }))
                                .child(div().flex_none().pt(crate::theme::px(5.)).child(
                                    if unread {
                                        widgets::dot(7., theme::live()).into_any_element()
                                    } else {
                                        div()
                                            .text_size(crate::theme::px(theme::SMALL))
                                            .text_color(theme::muted())
                                            .child("\u{2022}")
                                            .into_any_element()
                                    },
                                ))
                                .children(spec.code.clone().map(|code| {
                                    div()
                                        .flex_none()
                                        .text_size(crate::theme::px(theme::SMALL))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::body())
                                        .child(select::label(code))
                                }))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(crate::theme::px(2.))
                                        .child(
                                            div()
                                                .text_size(crate::theme::px(theme::SMALL))
                                                .font_weight(FontWeight::MEDIUM)
                                                .child(select::label(spec.title.clone())),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::theme::px(theme::TINY))
                                                .text_color(theme::muted())
                                                .child(select::label(format!(
                                                    "{taxonomy} \u{b7} {}",
                                                    spec.body
                                                ))),
                                        ),
                                )
                                .when(spec.comments > 0, |d| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .text_size(crate::theme::px(theme::TINY))
                                            .text_color(if unread {
                                                theme::live()
                                            } else {
                                                theme::muted()
                                            })
                                            .child(spec.comments.to_string()),
                                    )
                                })
                        }))
                }),
            )
        });
        let content = div()
            .id("specs")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(crate::theme::px(16.))
            .p(crate::theme::px(16.))
            .child(div().flex().child(switch))
            .child(doc)
            .children(first_class_docs);
        div()
            .size_full()
            .flex()
            .child(content)
            .children(self.thread().map(|t| {
                div()
                    .flex_none()
                    .w(gpui::relative(0.42))
                    .min_w(crate::theme::px(340.))
                    .h_full()
                    .child(t.clone())
            }))
    }
}
