mod browser;
mod helper;

use std::time::Duration;

use gpui::{
    AnyElement, App, Bounds, Context, DispatchPhase, Entity, EntityId, EventEmitter, Global,
    MouseDownEvent, Pixels, SharedString, Subscription, Task, WeakEntity, Window, canvas, div,
    prelude::*,
};
use x100_preview::{Command, Event, Helper, Page, Pages, Rect, Refusal};

use crate::chat::icons;
use crate::tabs::Open;
use crate::zoom::px;
use crate::{theme, widgets};
pub use browser::{
    BrowserTab, address_link, follow_link, is_same_page, is_same_server, short_address,
};
pub use helper::{PageHelper, embedder};

pub const LIVE: usize = 4;
const SAID_FOR: Duration = Duration::from_secs(6);

#[derive(Default)]
struct Placed {
    live: Vec<WeakEntity<PageView>>,
    drawn: Vec<EntityId>,
    covered: bool,
}

impl Global for Placed {}

pub fn frame(covered: bool, cx: &mut App) {
    let placed = cx.default_global::<Placed>();
    placed.covered = covered;
    placed.drawn.clear();
    if placed.live.is_empty() {
        return;
    }
    cx.defer(|cx| {
        let placed = cx.global::<Placed>();
        let left: Vec<_> = (placed.live.iter())
            .filter(|page| !placed.drawn.contains(&page.entity_id()))
            .cloned()
            .collect();
        for page in left {
            let _ = page.update(cx, |p, _| p.hide());
        }
    });
}

pub fn live(cx: &App) -> usize {
    let placed = cx.try_global::<Placed>();
    placed.map_or(0, |p| {
        let is_live = |page: &&WeakEntity<PageView>| {
            page.upgrade()
                .is_some_and(|p| matches!(p.read(cx).shown, Shown::On(_)))
        };
        p.live.iter().filter(is_live).count()
    })
}

enum Shown {
    Off,
    On(Live),
    Ended,
    Unable(&'static str),
}

struct Live {
    helper: Helper,
    focused: bool,
    placed: Option<Rect>,
    _events: Task<()>,
}

impl Live {
    fn send(&mut self, command: Command) {
        if let Err(e) = self.helper.send(&command) {
            log::warn!("the preview helper did not take {command:?}: {e}");
        }
    }

    fn blur(&mut self) {
        if std::mem::take(&mut self.focused) {
            self.send(Command::Blur);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageEvent {
    Moved,
    Opens(String),
}

impl EventEmitter<PageEvent> for PageView {}

pub struct PageView {
    pages: Pages,
    is_above: bool,
    address: String,
    page: Option<Page>,
    shown: Shown,
    said: Option<(Refusal, Task<()>)>,
}

impl PageView {
    pub fn new(address: impl Into<String>, pages: Pages) -> Self {
        Self {
            pages,
            is_above: false,
            address: address.into(),
            page: None,
            shown: Shown::Off,
            said: None,
        }
    }

    pub fn above_all(self) -> Self {
        Self {
            is_above: true,
            ..self
        }
    }

    pub fn page(&self) -> Option<&Page> {
        self.page.as_ref()
    }

    pub fn address(&self) -> &str {
        match &self.page {
            Some(page) if !page.url.is_empty() => &page.url,
            _ => &self.address,
        }
    }

    pub fn title(&self) -> Option<&str> {
        let title = self.page.as_ref()?.title.trim();
        (!title.is_empty()).then_some(title)
    }

    pub fn has_focus(&self) -> bool {
        matches!(&self.shown, Shown::On(live) if live.focused)
    }

    pub fn is_live(&self) -> bool {
        matches!(self.shown, Shown::On(_))
    }

    pub fn is_unable(&self) -> bool {
        matches!(self.shown, Shown::Unable(_))
    }

    pub fn said(&self) -> Option<Refusal> {
        self.said.as_ref().map(|(what, _)| *what)
    }

    pub fn load(&mut self, address: String, cx: &mut Context<Self>) {
        self.page = None;
        self.address = address;
        let url = self.address.clone();
        match &mut self.shown {
            Shown::On(live) => live.send(Command::Load { url }),
            shown => *shown = Shown::Off,
        }
        cx.notify();
    }

    pub fn send(&mut self, command: Command) {
        if let Shown::On(live) = &mut self.shown {
            live.send(command);
        }
    }

    pub fn open_outside(&self, cx: &mut App) {
        cx.open_url(self.address());
    }

    fn hide(&mut self) {
        if let Shown::On(live) = &mut self.shown
            && live.placed.take().is_some()
        {
            live.blur();
            live.send(Command::Hide);
        }
    }

    fn rest(&mut self) {
        self.address = self.address().to_owned();
        self.shown = Shown::Off;
        if let Some(page) = &mut self.page {
            page.can_go_back = false;
        }
    }

    fn start(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (program, parent) = match embedder(window, cx) {
            Ok(found) => found,
            Err(why) => return self.shown = Shown::Unable(why),
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let helper = Helper::start(&program, parent, self.pages, move |event| {
            let _ = tx.send(event);
        });
        let helper = match helper {
            Ok(helper) => helper,
            Err(e) => {
                log::warn!(
                    "the preview helper {} did not start: {e}",
                    program.display()
                );
                return self.shown = Shown::Ended;
            }
        };
        let events = cx.spawn(async move |this, cx| {
            while let Some(event) = rx.recv().await {
                let is_over = event.is_none();
                if this.update(cx, |v, cx| v.heard(event, cx)).is_err() || is_over {
                    return;
                }
            }
        });
        let mut live = Live {
            helper,
            focused: false,
            placed: None,
            _events: events,
        };
        live.send(Command::Load {
            url: self.address.clone(),
        });
        self.shown = Shown::On(live);
        let this = cx.entity().downgrade();
        cx.defer(move |cx| keep_few(this, cx));
    }

    fn heard(&mut self, event: Option<Event>, cx: &mut Context<Self>) {
        let Shown::On(live) = &mut self.shown else {
            return;
        };
        match event {
            Some(Event::Page(page)) => {
                self.page = Some(page);
                cx.emit(PageEvent::Moved);
            }
            Some(Event::Focused) => live.focused = true,
            Some(Event::Open { url }) => cx.emit(PageEvent::Opens(url)),
            Some(Event::Refused { what }) => self.say(what, cx),
            None => self.shown = Shown::Ended,
        }
        cx.notify();
    }

    fn say(&mut self, what: Refusal, cx: &mut Context<Self>) {
        let quiet = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAID_FOR).await;
            let _ = this.update(cx, |v, cx| {
                v.said = None;
                cx.notify();
            });
        });
        self.said = Some((what, quiet));
    }

    fn place(&mut self, rect: Rect) {
        if let Shown::On(live) = &mut self.shown
            && live.placed != Some(rect)
        {
            live.send(Command::Place(rect));
            live.placed = Some(rect);
        }
    }

    fn blur(&mut self) {
        if let Shown::On(live) = &mut self.shown {
            live.blur();
        }
    }

    fn area(cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        let blurred = this.clone();
        div()
            .id("page")
            .debug_selector(|| "page".into())
            .flex_1()
            .min_h_0()
            .relative()
            .bg(theme::raised())
            .child(note("Loading the page\u{2026}"))
            .child(
                canvas(
                    move |bounds, window, cx| draw(&this, device_rect(bounds, window), cx),
                    move |_, _, window, _| {
                        let blurred = blurred.clone();
                        window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                let _ = blurred.update(cx, |v, _| v.blur());
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
            .into_any_element()
    }

    fn elsewhere(&self, why: &'static str, again: bool, cx: &mut Context<Self>) -> AnyElement {
        div()
            .debug_selector(|| "page-elsewhere".into())
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(24.))
            .child(
                div()
                    .text_size(px(theme::TEXT))
                    .text_color(theme::muted())
                    .child(why),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .when(again, |d| {
                        d.child(
                            widgets::button("page-again", "Show it here again")
                                .debug_selector(|| "page-again".into())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.rest();
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        widgets::button("page-outside", "Open in your browser")
                            .debug_selector(|| "page-outside".into())
                            .on_click(cx.listener(|this, _, _, cx| this.open_outside(cx))),
                    ),
            )
            .into_any_element()
    }
}

fn note(words: &'static str) -> gpui::Div {
    div()
        .p(px(24.))
        .text_size(px(theme::TEXT))
        .text_color(theme::dim())
        .child(words)
}

fn device_rect(bounds: Bounds<Pixels>, window: &Window) -> Rect {
    let scale = window.scale_factor();
    let device = |p: Pixels| (f32::from(p) * scale).round();
    Rect {
        x: device(bounds.origin.x) as i32,
        y: device(bounds.origin.y) as i32,
        width: device(bounds.size.width) as u32,
        height: device(bounds.size.height) as u32,
    }
}

fn draw(this: &WeakEntity<PageView>, rect: Rect, cx: &mut App) {
    let placed = cx.default_global::<Placed>();
    let is_covered = placed.covered;
    let _ = this.update(cx, |v, cx| {
        if is_covered && !v.is_above {
            return;
        }
        v.place(rect);
        let placed = cx.default_global::<Placed>();
        placed.drawn.push(this.entity_id());
        if placed.live.last() != Some(this) {
            placed.live.retain(|page| page != this);
            placed.live.push(this.clone());
        }
    });
}

fn keep_few(started: WeakEntity<PageView>, cx: &mut App) {
    let placed = cx.default_global::<Placed>();
    placed.live.retain(|page| *page != started);
    placed.live.push(started);
    let pages = std::mem::take(&mut placed.live);
    let is_live = |page: &WeakEntity<PageView>, cx: &App| {
        page.upgrade().is_some_and(|p| p.read(cx).is_live())
    };
    let mut pages: Vec<_> = pages.into_iter().filter(|p| is_live(p, cx)).collect();
    let extra = pages.len().saturating_sub(LIVE);
    for page in pages.drain(..extra) {
        let _ = page.update(cx, |p, _| p.rest());
    }
    cx.global_mut::<Placed>().live = pages;
}

pub fn passes_on<V: EventEmitter<Open>>(
    page: &Entity<PageView>,
    cx: &mut Context<V>,
) -> Subscription {
    cx.subscribe(page, |_, _, event, cx| {
        if let PageEvent::Opens(url) = event {
            cx.emit(Open::Page(url.clone()));
        }
        cx.notify();
    })
}

const BACK: &str = r#"<path d="M15 5l-7 7 7 7"/>"#;
const RELOAD: &str = r#"<path d="M19.5 12a7.5 7.5 0 1 1-2.3-5.4M19.5 4v4.5H15"/>"#;
pub const OUTSIDE: &str = r#"<path d="M9 5H5v14h14v-4M13 5h6v6M19 5l-9 9"/>"#;

pub fn tool(
    id: &'static str,
    tip: &'static str,
    drawing: &'static str,
) -> gpui::Stateful<gpui::Div> {
    widgets::reachable(widgets::icon_button(id, tip, false))
        .debug_selector(move || id.into())
        .size(px(22.))
        .child(icons::drawn(drawing, 13.))
}

pub fn toolbar(page: &Entity<PageView>, more: Option<AnyElement>, cx: &App) -> impl IntoElement {
    let view = page.read(cx);
    let address: SharedString = view.address().to_owned().into();
    let can_go_back = view.page().is_some_and(|p| p.can_go_back);
    let is_loading = view.is_live() && view.page().is_none_or(|p| p.loading);
    let tell = |command: Command| {
        let page = page.clone();
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            page.update(cx, |p, _| p.send(command.clone()))
        }
    };
    let outside = page.clone();
    div()
        .debug_selector(|| "page-toolbar".into())
        .flex_none()
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(8.))
        .pb(px(6.))
        .child(
            tool("page-back", "Back", BACK)
                .when(!can_go_back, |b| b.opacity(0.35).cursor_default())
                .when(can_go_back, |b| b.on_click(tell(Command::Back))),
        )
        .child(tool("page-reload", "Reload", RELOAD).on_click(tell(Command::Reload)))
        .children(more)
        .child(
            div()
                .id("page-address")
                .debug_selector(|| "page-address".into())
                .flex_1()
                .min_w_0()
                .px(px(8.))
                .py(px(3.))
                .rounded(px(6.))
                .bg(theme::raised())
                .text_size(px(theme::SMALL))
                .text_color(match is_loading {
                    true => theme::muted(),
                    false => theme::text(),
                })
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(address),
        )
        .child(
            tool("page-open", "Open in your browser", OUTSIDE)
                .on_click(move |_, _, cx| outside.update(cx, |p, cx| p.open_outside(cx))),
        )
}

impl Render for PageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if matches!(self.shown, Shown::Off) {
            self.start(window, cx);
        }
        let body = match &self.shown {
            Shown::On(_) | Shown::Off => Self::area(cx),
            Shown::Ended => self.elsewhere("The page view stopped.", true, cx),
            Shown::Unable(why) => self.elsewhere(why, false, cx),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .children(self.said().map(|what| {
                div()
                    .debug_selector(|| "page-said".into())
                    .flex_none()
                    .px(px(12.))
                    .pb(px(6.))
                    .text_size(px(theme::SMALL))
                    .text_color(theme::text())
                    .child(what.words())
            }))
            .child(body)
    }
}
