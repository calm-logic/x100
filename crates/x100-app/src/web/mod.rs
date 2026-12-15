mod browser;
mod helper;

use std::sync::{Arc, mpsc::Sender};
use std::time::Duration;

use gpui::{
    AnyElement, App, Bounds, Context, DispatchPhase, Entity, EntityId, EventEmitter, Global,
    MouseDownEvent, Pixels, SharedString, Subscription, Task, WeakEntity, Window, canvas, div,
    prelude::*,
};
use tokio::sync::Semaphore;
use x100_preview::{Command, Event, Page, Pages, Rect, Refusal};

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

struct Placed {
    slots: Arc<Semaphore>,
    live: Vec<WeakEntity<PageView>>,
    drawn: Vec<EntityId>,
    covered: bool,
}

impl Default for Placed {
    fn default() -> Self {
        Self {
            slots: Arc::new(Semaphore::new(LIVE)),
            live: Vec::new(),
            drawn: Vec::new(),
            covered: false,
        }
    }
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
        let live: Vec<_> = placed
            .live
            .iter()
            .map(|page| (page.clone(), placed.drawn.contains(&page.entity_id())))
            .collect();
        for (page, drawn) in live {
            let _ = page.update(cx, |p, cx| {
                if !drawn {
                    p.hide();
                } else if let Shown::On(live) = &mut p.shown
                    && let Some(url) = live.opens.take()
                {
                    cx.emit(PageEvent::Opens(url));
                }
            });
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
    commands: Sender<Command>,
    focused: bool,
    placed: Option<Rect>,
    opens: Option<String>,
    _events: Task<()>,
}

impl Live {
    fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    fn blur(&mut self) {
        if std::mem::take(&mut self.focused) {
            self.send(Command::Blur);
        }
    }

    fn hide(&mut self) {
        self.opens = None;
        if self.placed.take().is_some() {
            self.blur();
            self.send(Command::Hide);
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.hide();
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
    waiting: Option<Task<()>>,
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
            waiting: None,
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
            Shown::On(live) => {
                live.opens = None;
                live.send(Command::Load { url });
            }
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
        if let Shown::On(live) = &mut self.shown {
            live.hide();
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
        if self.waiting.is_some() || (cx.default_global::<Placed>().covered && !self.is_above) {
            return;
        }
        let (program, parent) = match embedder(window, cx) {
            Ok(found) => found,
            Err(why) => return self.shown = Shown::Unable(why),
        };
        let slots = cx.global::<Placed>().slots.clone();
        let Ok(slot) = slots.clone().try_acquire_owned() else {
            retire_oldest(cx);
            self.waiting = Some(cx.spawn(async move |this, cx| {
                drop(slots.acquire_owned().await);
                let _ = this.update(cx, |p, cx| {
                    p.waiting = None;
                    cx.notify();
                });
            }));
            return;
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let commands = match helper::run(program, parent, self.pages, slot, tx) {
            Ok(commands) => commands,
            Err(e) => {
                log::warn!("the preview helper's command thread did not start: {e}");
                return self.shown = Shown::Ended;
            }
        };
        let window = window.window_handle();
        let events = cx.spawn(async move |this, cx| {
            while let Some(event) = rx.recv().await {
                let is_over = event.is_none();
                let Ok(opens) = this.update(cx, |v, cx| v.heard(event, cx)) else {
                    return;
                };
                if opens {
                    let _ = window.update(cx, |_, window, _| window.refresh());
                }
                if is_over {
                    break;
                }
            }
        });
        let live = Live {
            commands,
            focused: false,
            placed: None,
            opens: None,
            _events: events,
        };
        live.send(Command::Load {
            url: self.address.clone(),
        });
        self.shown = Shown::On(live);
        let this = cx.entity().downgrade();
        let placed = cx.global_mut::<Placed>();
        placed.live.retain(|p| p.upgrade().is_some());
        placed.live.push(this);
    }

    fn heard(&mut self, event: Option<Event>, cx: &mut Context<Self>) -> bool {
        let Shown::On(live) = &mut self.shown else {
            return false;
        };
        match event {
            Some(Event::Page(page)) => {
                self.page = Some(page);
                cx.emit(PageEvent::Moved);
            }
            Some(Event::Focused) => live.focused = live.placed.is_some(),
            Some(Event::Open { url }) => {
                if live.placed.is_none() {
                    return false;
                }
                live.opens.get_or_insert(url);
                return true;
            }
            Some(Event::Refused { what }) => self.say(what, cx),
            None => {
                self.shown = Shown::Ended;
                let this = cx.entity().downgrade();
                cx.global_mut::<Placed>().live.retain(|page| *page != this);
            }
        }
        cx.notify();
        false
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
        if v.is_live() && placed.live.last() != Some(this) {
            placed.live.retain(|page| page != this);
            placed.live.push(this.clone());
        }
    });
}

fn retire_oldest(cx: &mut App) {
    let placed = cx.global_mut::<Placed>();
    placed.live.retain(|p| p.upgrade().is_some());
    if placed.live.len() == LIVE {
        let oldest = placed.live.remove(0);
        let _ = oldest.update(cx, |p, cx| {
            p.rest();
            cx.notify();
        });
    }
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
