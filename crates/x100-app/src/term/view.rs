//! The terminal as a GPUI view: fed bytes and sizes, drawn when they change, selected with the
//! mouse and copied with the platform's copy keys. It sends nothing to the program: no key, click
//! or focus change reaches it.
//!
//! **It flows.** The view is as tall as the lines it holds, the scrollback's first, and has no
//! scroll of its own: an agent's sessions read as one stream that the view around them scrolls,
//! the way a chat does. Its owner sizes it by [`TerminalView::height`], and only the lines inside
//! what the window shows are built and painted, so a long log costs what is on view.
//!
//! **Always at [`FONT`], never scaled.** A program's screen shrunk to fit is unreadable, so a
//! recorded terminal is drawn cell for cell at the normal size, and the program is asked to draw
//! at the size of the room the stream shows instead: the view announces how many cells that room
//! holds ([`PaneCells`]) once that has held for [`SETTLE`], and whoever owns the view asks the
//! daemon to resize the program's terminal. A screen wider than the room is moved sideways with
//! the wheel. A log the app writes itself takes the room's width and rewraps.
//!
//! **The program's own input box is not drawn.** Nobody types into a driver's terminal from here,
//! so the rows at the bottom of a known program's screen that hold its box and the hints under it
//! ([`Chrome`]) are left out, and the screen is shown as if it ended above them: painting, the
//! cursor and selection all stop there. The program is asked to draw that many rows more than the
//! room holds, so the rows it shows fill the room.

use std::rc::Rc;
use std::time::{Duration, Instant};

use alacritty_terminal::index::Side;
use gpui::{
    Bounds, ClipboardItem, Context, EventEmitter, FocusHandle, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, Pixels, Point, Render, ScrollEvent, Task, Window, canvas, div,
    prelude::*,
};

use x100_client::chrome::Chrome;

use super::paint::{self, Fonts, Frame, Metrics, RowPaint, Shapes};
use super::palette;
use super::{Dirty, TermGrid};
use crate::theme;

/// The terminal's font size, the app's normal monospace size.
pub const FONT: f32 = 12.;
/// How long a pane's size in cells must hold before it is announced: long enough that dragging a
/// window's edge announces only where it stops.
pub const SETTLE: Duration = Duration::from_millis(250);
const PAD: f32 = 8.;
/// How much of a log is kept to write again at a new width: about the scrollback's worth.
const KEPT: usize = 2 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sizing {
    /// The grid takes the pane's size: a log the app writes, rewrapped when the pane changes.
    Fit,
    /// The grid keeps the size the program drew at, at [`FONT`], and the pane's size in cells is
    /// announced so the program can be asked to draw at it. With the program's [`Chrome`], its
    /// input box and hints are not drawn.
    Recorded(Option<Chrome>),
}

/// The size a [`Sizing::Recorded`] view's program is asked to draw at: the cells its pane holds,
/// with the rows of the program's own box added, since those are not shown. Announced when it
/// changes and has held for [`SETTLE`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneCells {
    pub cols: u16,
    pub rows: u16,
}

/// What the view has done, to show that it draws only what changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TerminalStats {
    /// Times the view was rendered.
    pub renders: usize,
    /// Times its grid was laid out for a frame.
    pub frames: usize,
    /// Screen lines turned into paint, summed over frames.
    pub rows_built: usize,
    pub bytes: usize,
}

/// Where the last frame put the grid, to turn a mouse position into a cell.
#[derive(Clone, Copy)]
struct Placed {
    origin: Point<Pixels>,
    metrics: Metrics,
    /// How far the grid can be moved sideways, when it is wider than the room.
    overflow: Pixels,
}

pub struct TerminalView {
    grid: TermGrid,
    sizing: Sizing,
    fonts: Fonts,
    shapes: Shapes,
    /// Each shown line's paint, the scrollback's first: `None` until it is on view after a change.
    rows: Vec<Option<Rc<RowPaint>>>,
    /// The scrollback's length when `rows` was kept, since each line's place counts from its top.
    history: usize,
    placed: Option<Placed>,
    /// The cell at [`FONT`], measured once.
    base: Option<Metrics>,
    /// How far a grid wider than the room is moved sideways, from its left.
    pan: Pixels,
    /// What the room asks for now, and what was last announced.
    pane: Option<PaneCells>,
    announced: Option<PaneCells>,
    announce: Option<Task<()>>,
    stats: TerminalStats,
    /// Rows at the bottom of the screen that are the program's box: worked out again whenever
    /// the screen changes, and never drawn.
    chrome: usize,
    selecting: bool,
    focus: FocusHandle,
    sync_timer: Option<Task<()>>,
    /// What a log was fed, to write again when the room's width changes.
    written: Vec<u8>,
}

impl TerminalView {
    pub fn new(sizing: Sizing, cols: usize, rows: usize, cx: &mut Context<Self>) -> Self {
        Self {
            grid: TermGrid::new(cols, rows),
            sizing,
            fonts: Fonts::new(theme::MONO),
            shapes: Shapes::default(),
            rows: Vec::new(),
            history: 0,
            placed: None,
            base: None,
            pan: crate::theme::px(0.),
            pane: None,
            announced: None,
            announce: None,
            stats: TerminalStats::default(),
            chrome: 0,
            selecting: false,
            focus: cx.focus_handle(),
            sync_timer: None,
            written: Vec::new(),
        }
    }

    pub fn grid(&self) -> &TermGrid {
        &self.grid
    }

    pub fn sizing(&self) -> Sizing {
        self.sizing
    }

    pub fn stats(&self) -> TerminalStats {
        self.stats
    }

    /// The font size the last frame drew at.
    pub fn font_size(&self) -> Option<f32> {
        self.placed.map(|p| f32::from(p.metrics.font_size))
    }

    pub fn feed(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        if bytes.is_empty() {
            return;
        }
        self.stats.bytes += bytes.len();
        if self.sizing == Sizing::Fit {
            self.keep(bytes);
        }
        self.grid.feed(bytes);
        self.arm_sync(cx);
        cx.notify();
    }

    /// Keeps what a log was fed, up to [`KEPT`], dropping whole lines from the front.
    fn keep(&mut self, bytes: &[u8]) {
        self.written.extend_from_slice(bytes);
        if self.written.len() > KEPT {
            let over = self.written.len() - KEPT / 2;
            let cut = self.written[over..]
                .windows(2)
                .position(|w| w == b"\r\n")
                .map_or(over, |i| over + i + 2);
            self.written.drain(..cut);
        }
    }

    /// The size the program's terminal has from here on.
    pub fn resize(&mut self, cols: usize, rows: usize, cx: &mut Context<Self>) {
        self.grid.resize(cols, rows);
        cx.notify();
    }

    /// A program that begins a synchronized update and never ends it would otherwise freeze the
    /// view: what it held back is drawn when the emulator's deadline passes.
    fn arm_sync(&mut self, cx: &mut Context<Self>) {
        let Some(deadline) = self.grid.sync_deadline() else {
            self.sync_timer = None;
            return;
        };
        if self.sync_timer.is_some() {
            return;
        }
        let wait = deadline.saturating_duration_since(Instant::now());
        self.sync_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |v, cx| {
                v.sync_timer = None;
                v.grid.end_sync();
                cx.notify();
            });
        }));
    }

    /// What the room asked for when the last frame was drawn, in cells, for a recorded grid.
    pub fn pane(&self) -> Option<PaneCells> {
        self.pane
    }

    /// How many rows at the bottom of the screen are the program's box, and not drawn.
    pub fn chrome_rows(&self) -> usize {
        self.chrome
    }

    /// The screen's rows above the program's box: all that is drawn of it.
    fn shown_rows(&self) -> usize {
        self.grid.size().rows.saturating_sub(self.chrome)
    }

    /// The screen's rows as the view draws them, without the program's box.
    pub fn shown_text(&self) -> Vec<String> {
        let mut rows = self.grid.screen_text();
        rows.truncate(self.shown_rows());
        rows
    }

    /// How many lines the view shows: the scrollback, then the screen down to the last line a
    /// log wrote on, or a program's screen down to its box.
    pub fn lines(&self) -> usize {
        let screen = match self.sizing {
            Sizing::Fit => {
                let (line, col) = self.grid.cursor();
                line + usize::from(col > 0)
            }
            Sizing::Recorded(_) => self.shown_rows(),
        };
        self.grid.history() + screen
    }

    /// How tall the view is: every line it shows, inside its padding.
    pub fn height(&mut self, window: &Window) -> Pixels {
        let m = self.metrics(window);
        m.line_height * self.lines() as f32 + crate::theme::px(2. * PAD)
    }

    fn metrics(&mut self, window: &Window) -> Metrics {
        *self
            .base
            .get_or_insert_with(|| Metrics::measure(&self.fonts, crate::theme::px(FONT), window))
    }

    /// How far the grid is moved sideways within a room narrower than it.
    pub fn panned(&self) -> Option<Pixels> {
        Some(self.pan.min(self.placed?.overflow))
    }

    /// Notes the cells `room` holds, with the program's box under them, and announces them once
    /// they have held for [`SETTLE`]. A size that changes and changes back before then is not
    /// announced at all.
    fn measure_pane(&mut self, room: gpui::Size<Pixels>, cell: Metrics, cx: &mut Context<Self>) {
        let fit = |room: Pixels, cell: Pixels| (room / cell).floor().clamp(0., f32::from(u16::MAX));
        let chrome = u16::try_from(self.chrome).unwrap_or(u16::MAX);
        let cells = PaneCells {
            cols: fit(room.width, cell.cell_width) as u16,
            rows: (fit(room.height, cell.line_height) as u16).saturating_add(chrome),
        };
        if self.pane == Some(cells) {
            return;
        }
        self.pane = Some(cells);
        self.announce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            let _ = this.update(cx, |v, cx| {
                v.announce = None;
                if v.pane != v.announced {
                    v.announced = v.pane;
                    cx.emit(cells);
                }
            });
        }));
    }

    /// Lays the grid out in `bounds` and builds the lines on view that changed since they were
    /// last built. The room is what the window shows of the stream around the view: its content
    /// mask.
    fn prepare(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Frame {
        self.stats.frames += 1;
        let inner = Bounds {
            origin: bounds.origin + gpui::point(crate::theme::px(PAD), crate::theme::px(PAD)),
            size: gpui::size(
                (bounds.size.width - crate::theme::px(2. * PAD)).max(crate::theme::px(0.)),
                (bounds.size.height - crate::theme::px(2. * PAD)).max(crate::theme::px(0.)),
            ),
        };
        let room = window.content_mask().bounds;
        let metrics = self.metrics(window);
        let lines_before = self.lines();
        if self.sizing == Sizing::Fit {
            let cols = ((inner.size.width / metrics.cell_width).floor() as usize).max(10);
            if self.grid.size().cols != cols {
                // Written again rather than resized: alacritty's rewrap pushes the lines it
                // adds into the scrollback, which would hide the top of a short log.
                let rows = self.grid.size().rows;
                self.grid = TermGrid::new(cols, rows);
                self.grid.feed(&self.written);
            }
        }
        let mut dirty = self.grid.take_dirty();
        if let Sizing::Recorded(chrome) = self.sizing {
            if !dirty.is_empty() {
                self.chrome = chrome.map_or(0, |c| c.rows(&self.grid.screen_text()));
            }
            let room = gpui::size(
                inner.size.width,
                (room.size.height - crate::theme::px(2. * PAD)).max(crate::theme::px(0.)),
            );
            self.measure_pane(room, metrics, cx);
        }
        let lines = self.lines();
        // Its owner sized it before the width or the program's box was known here.
        if lines != lines_before {
            cx.notify();
        }
        let overflow = (metrics.cell_width * self.grid.size().cols as f32 - inner.size.width)
            .max(crate::theme::px(0.));
        let origin = inner.origin - gpui::point(self.pan.min(overflow), crate::theme::px(0.));
        if self.placed.is_none_or(|p| p.metrics != metrics) {
            self.shapes.clear();
            dirty = Dirty::All;
        }
        let history = self.grid.history();
        if history != self.history {
            dirty = Dirty::All;
            self.history = history;
        }
        match dirty {
            Dirty::All => self.rows.clear(),
            Dirty::Lines(set) => {
                for line in set {
                    if let Some(row) = self.rows.get_mut(history + line) {
                        *row = None;
                    }
                }
            }
        }
        self.rows.resize(lines, None);
        let on_view = on_view(room, inner, origin.y, metrics.line_height, lines);
        let term = self.grid.term();
        let top = -(history as i32);
        let mut rows = Vec::with_capacity(on_view.len());
        for i in on_view.clone() {
            let row = self.rows[i].get_or_insert_with(|| {
                self.stats.rows_built += 1;
                Rc::new(paint::build_row(
                    term,
                    alacritty_terminal::index::Line(top + i as i32),
                    &metrics,
                    &self.fonts,
                    &mut self.shapes,
                    window,
                ))
            });
            rows.push((i, Rc::clone(row)));
        }
        self.placed = Some(Placed {
            origin,
            metrics,
            overflow,
        });
        Frame {
            origin,
            clip: bounds,
            content: inner,
            metrics,
            rows,
            background: palette::hex(palette::BACKGROUND),
            cursor: paint::cursor(term).filter(|c| c.row < lines),
            selected: paint::selection(term, term.renderable_content().selection, on_view),
        }
    }

    /// The cell under a window position, and which half of it, as a grid point.
    fn cell_at(&self, at: Point<Pixels>) -> Option<(alacritty_terminal::index::Point, Side)> {
        let p = self.placed?;
        let size = self.grid.size();
        let x = (at.x - p.origin.x) / p.metrics.cell_width;
        let y = (at.y - p.origin.y) / p.metrics.line_height;
        let col = (x.max(0.) as usize).min(size.cols - 1);
        let row = (y.max(0.) as usize).min(self.lines().max(1) - 1);
        let side = if x.fract() < 0.5 {
            Side::Left
        } else {
            Side::Right
        };
        let line = row as i32 - self.grid.history() as i32;
        Some((self.grid.point(line, col), side))
    }

    fn on_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        crate::select::clear(window, cx);
        cx.stop_propagation();
        self.focus.focus(window, cx);
        if let Some((point, side)) = self.cell_at(e.position) {
            self.grid.select_from(point, side);
            self.selecting = true;
            cx.notify();
        }
    }

    fn on_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting || e.pressed_button != Some(MouseButton::Left) {
            self.selecting = false;
            return;
        }
        if let Some((point, side)) = self.cell_at(e.position) {
            self.grid.select_to(point, side);
            cx.notify();
        }
    }

    /// A sideways wheel moves a screen wider than the room. Anything else is the stream's to
    /// scroll, so it goes on to the view around this one.
    fn on_scroll(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.placed else {
            return;
        };
        let delta = e.delta.pixel_delta(p.metrics.line_height);
        if p.overflow == crate::theme::px(0.) || delta.x.abs() <= delta.y.abs() {
            return;
        }
        let now = self.pan.min(p.overflow);
        let to = (now - delta.x).clamp(crate::theme::px(0.), p.overflow);
        if to != now {
            self.pan = to;
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn on_key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        let copy = e.keystroke.key == "c" && (m.secondary(cx) || (m.control && m.shift));
        if copy && let Some(text) = self.grid.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            cx.stop_propagation();
        }
    }

    /// Where the last frame drew the middle of a cell, in window coordinates, its line counted
    /// from the top of the scrollback.
    pub fn cell_center(&self, row: usize, col: usize) -> Option<Point<Pixels>> {
        let p = self.placed?;
        Some(gpui::point(
            p.origin.x + p.metrics.cell_width * (col as f32 + 0.5),
            p.origin.y + p.metrics.line_height * (row as f32 + 0.5),
        ))
    }

    /// The selected text, as copying it would give.
    pub fn selected_text(&self) -> Option<String> {
        self.grid.selected_text()
    }
}

/// The lines, of `lines` drawn from `top` down, that fall inside both the room and the view.
fn on_view(
    room: Bounds<Pixels>,
    inner: Bounds<Pixels>,
    top: Pixels,
    line: Pixels,
    lines: usize,
) -> std::ops::Range<usize> {
    let from = room.top().max(inner.top());
    let to = room.bottom().min(inner.bottom());
    if to <= from || line <= crate::theme::px(0.) {
        return 0..0;
    }
    let first = ((from - top) / line).floor().max(0.) as usize;
    let last = ((to - top) / line).ceil().max(0.) as usize;
    first.min(lines)..last.min(lines)
}

impl EventEmitter<PaneCells> for TerminalView {}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.stats.renders += 1;
        let this = cx.entity();
        div()
            .id("terminal")
            .debug_selector(|| "terminal".into())
            .track_focus(&self.focus)
            .w_full()
            .h(self.height(window))
            .bg(palette::hex(palette::BACKGROUND))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_down))
            .on_mouse_move(cx.listener(Self::on_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.selecting = false),
            )
            .on_scroll(cx.listener(Self::on_scroll))
            .on_key_down(cx.listener(Self::on_key))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        this.update(cx, |v, cx| v.prepare(bounds, window, cx))
                    },
                    |_, frame, window, _| paint::paint(&frame, window),
                )
                .size_full(),
            )
    }
}
