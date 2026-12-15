use crate::zoom::px;
use gpui::{
    AnyElement, Context, Entity, EventEmitter, ScrollHandle, SharedString, Subscription, Task,
    Window, div, prelude::*,
};
use x100_client::Change;
use x100_core::fold::ProjectPart;
use x100_core::id::ProjectId;
use x100_core::spec::{self, SpecText};
use x100_proto::{FileFrom, ReadSpec};

use crate::markdown::Markdown;
use crate::session::{Session, SessionEvent};
use crate::specs::{note, short};
use crate::tabs::{self, Open};
use crate::{refs, select, theme};

pub struct SpecFile {
    session: Entity<Session>,
    project: ProjectId,
    path: String,
    at: Option<String>,
    heading: Option<usize>,
    unscrolled: bool,
    scroll: ScrollHandle,
    text: Option<Result<SpecText, String>>,
    parsed: Option<Markdown>,
    _read: Option<Task<()>>,
    _subscription: Subscription,
}

impl EventEmitter<Open> for SpecFile {}

impl SpecFile {
    pub fn new(
        session: Entity<Session>,
        project: ProjectId,
        path: String,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.subscribe(&session, |this, _, event, cx| match event {
            SessionEvent::Changed(Change::Project { project, changes })
                if *project == this.project
                    && changes
                        .parts
                        .iter()
                        .any(|p| matches!(p, ProjectPart::Specs | ProjectPart::Tasks)) =>
            {
                this.read(cx)
            }
            SessionEvent::Changed(Change::Reset) => this.read(cx),
            SessionEvent::FilesMoved(moved) if moved.reaches(this.project) => {
                this.parsed = None;
                cx.notify();
            }
            _ => {}
        });
        let mut view = Self {
            session,
            project,
            path,
            at: None,
            heading: None,
            unscrolled: false,
            scroll: ScrollHandle::new(),
            text: None,
            parsed: None,
            _read: None,
            _subscription: subscription,
        };
        view.read(cx);
        view
    }

    pub fn shown(&self) -> Option<&Result<SpecText, String>> {
        self.text.as_ref()
    }

    pub fn turn_to(&mut self, heading: String, cx: &mut Context<Self>) {
        self.at = Some(heading);
        self.heading = None;
        cx.notify();
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let client = self.session.read(cx).client().clone();
        let (project, path) = (self.project, self.path.clone());
        self._read = Some(cx.spawn(async move |this, cx| {
            let result = client.request(ReadSpec { project, path }).await;
            let _ = this.update(cx, |v, cx| {
                let text = Some(result.map_err(|e| e.to_string()));
                if v.text != text {
                    v.text = text;
                    v.parsed = None;
                    cx.notify();
                }
            });
        }));
    }

    fn markdown(&mut self, text: &SpecText, cx: &gpui::App) -> &Markdown {
        let (session, project) = (&self.session, self.project);
        self.parsed.get_or_insert_with(|| {
            refs::parse_document(session, project, FileFrom::Main, &text.path, &text.text, cx)
        })
    }

    fn scroll_to_heading(&mut self, cx: &mut Context<Self>) {
        let Some(block) = self.heading.filter(|_| self.unscrolled) else {
            return;
        };
        if self.scroll.bounds().size.height <= gpui::px(0.) {
            let view = cx.entity();
            return cx.defer(move |cx| view.update(cx, |_, cx| cx.notify()));
        }
        self.scroll.scroll_to_top_of_item(block + 1);
        self.unscrolled = false;
    }

    fn blocks(&mut self, cx: &mut Context<Self>) -> Result<Vec<AnyElement>, AnyElement> {
        let path = &self.path;
        let text = match &self.text {
            Some(Ok(text)) => text.clone(),
            Some(Err(e)) => return Err(note(format!("Could not read {path}: {e}"))),
            None => return Err(note(format!("Reading {path} on main\u{2026}"))),
        };
        let id: SharedString = format!("spec-file-{}", text.path).into();
        if let Some(anchor) = self.at.take() {
            let nth = spec::heading_index(&text.text, &anchor);
            self.heading = nth.and_then(|nth| self.markdown(&text, cx).heading_block(nth));
            self.unscrolled = self.heading.is_some();
        }
        let blocks = self
            .markdown(&text, cx)
            .render_blocks(&id, tabs::opens_refs(cx));
        let at = self.heading;
        let title = div()
            .debug_selector(|| "spec-file-title".into())
            .pb(px(6.))
            .text_size(px(theme::SMALL))
            .text_color(theme::muted())
            .child(select::text(format!(
                "{} \u{b7} main at {}",
                text.path,
                short(&text.commit.0)
            )))
            .into_any_element();
        let marked = blocks.into_iter().enumerate().map(|(i, b)| {
            if Some(i) != at {
                return b;
            }
            div()
                .debug_selector(|| "spec-file-at".into())
                .child(b)
                .into_any_element()
        });
        Ok(std::iter::once(title).chain(marked).collect())
    }
}

impl Render for SpecFile {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let blocks = match self.blocks(cx) {
            Ok(blocks) => blocks,
            Err(note) => return div().size_full().p(px(16.)).child(note).into_any_element(),
        };
        self.scroll_to_heading(cx);
        div()
            .id("spec-text")
            .debug_selector(|| "spec-text".into())
            .track_scroll(&self.scroll)
            .size_full()
            .overflow_y_scroll()
            .px(px(24.))
            .py(px(16.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .text_size(px(theme::TEXT))
            .text_color(theme::body())
            .children(blocks)
            .into_any_element()
    }
}
