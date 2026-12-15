use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::zoom::px;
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

pub const FONT: f32 = 12.;
pub const SETTLE: Duration = Duration::from_millis(250);
const PAD: f32 = 8.;
const KEPT: usize = 2 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sizing {
    Fit,
    Recorded(Option<Chrome>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneCells {
    pub cols: u16,
    pub rows: u16,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TerminalStats {
    pub renders: usize,
    pub frames: usize,
    pub rows_built: usize,
    pub bytes: usize,
}

#[derive(Clone, Copy)]
struct Placed {
    origin: Point<Pixels>,
    metrics: Metrics,
    overflow: Pixels,
}

pub struct TerminalView {
    grid: TermGrid,
    sizing: Sizing,
    fonts: Fonts,
    shapes: Shapes,
    rows: Vec<Option<Rc<RowPaint>>>,
    history: usize,
    placed: Option<Placed>,
    base: Option<Metrics>,
    pan: Pixels,
    pane: Option<PaneCells>,
    announced: Option<PaneCells>,
    announce: Option<Task<()>>,
    stats: TerminalStats,
    chrome: usize,
    selecting: bool,
    focus: FocusHandle,
    sync_timer: Option<Task<()>>,
    written: Vec<u8>,
}

pub(crate) const TERMINAL: &str = "Terminal";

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
            pan: px(0.),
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

    pub fn resize(&mut self, cols: usize, rows: usize, cx: &mut Context<Self>) {
        self.grid.resize(cols, rows);
        cx.notify();
    }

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

    pub fn pane(&self) -> Option<PaneCells> {
        self.pane
    }

    pub fn chrome_rows(&self) -> usize {
        self.chrome
    }

    fn shown_rows(&self) -> usize {
        self.grid.size().rows.saturating_sub(self.chrome)
    }

    pub fn shown_text(&self) -> Vec<String> {
        let mut rows = self.grid.screen_text();
        rows.truncate(self.shown_rows());
        rows
    }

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

    pub fn height(&mut self, window: &Window) -> Pixels {
        let m = self.metrics(window);
        m.line_height * self.lines() as f32 + px(2. * PAD)
    }

    fn metrics(&mut self, window: &Window) -> Metrics {
        *self
            .base
            .get_or_insert_with(|| Metrics::measure(&self.fonts, px(FONT), window))
    }

    pub fn panned(&self) -> Option<Pixels> {
        Some(self.pan.min(self.placed?.overflow))
    }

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

    fn prepare(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Frame {
        self.stats.frames += 1;
        let inner = Bounds {
            origin: bounds.origin + gpui::point(px(PAD), px(PAD)),
            size: gpui::size(
                (bounds.size.width - px(2. * PAD)).max(px(0.)),
                (bounds.size.height - px(2. * PAD)).max(px(0.)),
            ),
        };
        let room = window.content_mask().bounds;
        let metrics = self.metrics(window);
        let lines_before = self.lines();
        if self.sizing == Sizing::Fit {
            let cols = ((inner.size.width / metrics.cell_width).floor() as usize).max(10);
            if self.grid.size().cols != cols {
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
                (room.size.height - px(2. * PAD)).max(px(0.)),
            );
            self.measure_pane(room, metrics, cx);
        }
        let lines = self.lines();
        if lines != lines_before {
            cx.notify();
        }
        let overflow =
            (metrics.cell_width * self.grid.size().cols as f32 - inner.size.width).max(px(0.));
        let origin = inner.origin - gpui::point(self.pan.min(overflow), px(0.));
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

    fn on_scroll(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.placed else {
            return;
        };
        let delta = e.delta.pixel_delta(p.metrics.line_height);
        if p.overflow == px(0.) || delta.x.abs() <= delta.y.abs() {
            return;
        }
        let now = self.pan.min(p.overflow);
        let to = (now - delta.x).clamp(px(0.), p.overflow);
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

    pub fn cell_center(&self, row: usize, col: usize) -> Option<Point<Pixels>> {
        let p = self.placed?;
        Some(gpui::point(
            p.origin.x + p.metrics.cell_width * (col as f32 + 0.5),
            p.origin.y + p.metrics.line_height * (row as f32 + 0.5),
        ))
    }

    pub fn selected_text(&self) -> Option<String> {
        self.grid.selected_text()
    }
}

fn on_view(
    room: Bounds<Pixels>,
    inner: Bounds<Pixels>,
    top: Pixels,
    line: Pixels,
    lines: usize,
) -> std::ops::Range<usize> {
    let from = room.top().max(inner.top());
    let to = room.bottom().min(inner.bottom());
    if to <= from || line <= px(0.) {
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
            .key_context(TERMINAL)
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
