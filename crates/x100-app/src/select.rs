use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

use crate::zoom::px;
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, CursorStyle, DispatchPhase, Element, ElementId,
    EntityId, FocusHandle, Global, GlobalElementId, HighlightStyle, Hitbox, HitboxBehavior,
    InspectorElementId, IntoElement, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, StyledText, TextAlign, TextLayout,
    Window, WindowId, WrappedLineLayout, fill, point, size,
};

use crate::theme;

const DRAG_THRESHOLD: Pixels = gpui::px(3.);

pub(crate) fn word_range_at(text: &str, offset: usize) -> Range<usize> {
    if text.is_empty() {
        return 0..0;
    }
    let at = clamp_char_boundary(text, offset);
    let (pivot, ch) = if at < text.len() {
        let ch = text[at..].chars().next().unwrap();
        (at, ch)
    } else {
        let (idx, ch) = text.char_indices().next_back().unwrap();
        (idx, ch)
    };
    let kind = char_class(ch);
    let mut start = pivot;
    for (idx, c) in text[..pivot].char_indices().rev() {
        if char_class(c) != kind {
            break;
        }
        start = idx;
    }
    let mut end = pivot + ch.len_utf8();
    for (rel, c) in text[end..].char_indices() {
        if char_class(c) != kind {
            break;
        }
        end = pivot + ch.len_utf8() + rel + c.len_utf8();
    }
    start..end
}

pub(crate) fn line_range_at(text: &str, offset: usize) -> Range<usize> {
    let at = clamp_char_boundary(text, offset);
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    start..end
}

pub(crate) fn prev_word_boundary(text: &str, offset: usize) -> usize {
    let mut at = clamp_char_boundary(text, offset);
    while at > 0 {
        let (idx, ch) = text[..at].char_indices().next_back().unwrap();
        if !ch.is_whitespace() {
            break;
        }
        at = idx;
    }
    if at == 0 {
        return 0;
    }
    let (_, last) = text[..at].char_indices().next_back().unwrap();
    let kind = char_class(last);
    while at > 0 {
        let (idx, ch) = text[..at].char_indices().next_back().unwrap();
        if char_class(ch) != kind {
            break;
        }
        at = idx;
    }
    at
}

pub(crate) fn next_word_boundary(text: &str, offset: usize) -> usize {
    let mut at = clamp_char_boundary(text, offset);
    let len = text.len();
    while at < len {
        let ch = text[at..].chars().next().unwrap();
        if !ch.is_whitespace() {
            break;
        }
        at += ch.len_utf8();
    }
    if at >= len {
        return len;
    }
    let first = text[at..].chars().next().unwrap();
    let kind = char_class(first);
    while at < len {
        let ch = text[at..].chars().next().unwrap();
        if char_class(ch) != kind {
            break;
        }
        at += ch.len_utf8();
    }
    at
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Word,
    Space,
    Punct,
}

fn char_class(c: char) -> CharClass {
    if c.is_alphanumeric() || c == '_' {
        CharClass::Word
    } else if c.is_whitespace() {
        CharClass::Space
    } else {
        CharClass::Punct
    }
}

pub(crate) fn clamp_char_boundary(text: &str, offset: usize) -> usize {
    let mut at = offset.min(text.len());
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn align_offset(align: TextAlign, bounds_width: Pixels, line_width: Pixels) -> Pixels {
    match align {
        TextAlign::Left => px(0.),
        TextAlign::Center => ((bounds_width - line_width) / 2.).max(px(0.)),
        TextAlign::Right => (bounds_width - line_width).max(px(0.)),
    }
}

struct VisualLine {
    start_ix: usize,
    end_ix: usize,
    start_x: Pixels,
    end_x: Pixels,
    y: Pixels,
}

fn visual_lines(line: &WrappedLineLayout, hard_y: Pixels, line_height: Pixels) -> Vec<VisualLine> {
    let mut out = Vec::with_capacity(line.wrap_boundaries.len() + 1);
    let mut start_ix = 0usize;
    let mut start_x = px(0.);
    for (row, boundary) in line.wrap_boundaries.iter().enumerate() {
        let glyph = &line.unwrapped_layout.runs[boundary.run_ix].glyphs[boundary.glyph_ix];
        let end_ix = glyph.index;
        let end_x = glyph.position.x;
        out.push(VisualLine {
            start_ix,
            end_ix,
            start_x,
            end_x,
            y: hard_y + line_height * row as f32,
        });
        start_ix = end_ix;
        start_x = end_x;
    }
    out.push(VisualLine {
        start_ix,
        end_ix: line.len(),
        start_x,
        end_x: line.unwrapped_layout.width,
        y: hard_y + line_height * line.wrap_boundaries.len() as f32,
    });
    out
}

pub(crate) fn closest_index_for_position(
    layout: &TextLayout,
    pos: Point<Pixels>,
    text_align: TextAlign,
) -> usize {
    let bounds = layout.bounds();
    let total_len = layout.len();
    if total_len == 0 || pos.y < bounds.top() {
        return 0;
    }
    let line_height = layout.line_height();
    let lines = layout.line_layouts();
    let mut hard_y = bounds.origin.y;
    let mut line_start = 0usize;

    for line in &lines {
        let height = line.size(line_height).height;
        let hard_bottom = hard_y + height;
        if pos.y >= hard_bottom {
            hard_y = hard_bottom;
            line_start += line.len() + 1;
            continue;
        }
        let subs = visual_lines(line, hard_y, line_height);
        let row = (((pos.y - hard_y) / line_height).floor().max(0.) as usize)
            .min(subs.len().saturating_sub(1));
        let sub = &subs[row];
        let shift = align_offset(text_align, bounds.size.width, sub.end_x - sub.start_x);
        let local_x = pos.x - bounds.origin.x - shift;
        let idx = if local_x <= px(0.) {
            sub.start_ix
        } else if local_x >= sub.end_x - sub.start_x {
            sub.end_ix
        } else {
            line.unwrapped_layout
                .closest_index_for_x(local_x + sub.start_x)
                .clamp(sub.start_ix, sub.end_ix)
        };
        return (line_start + idx).min(total_len);
    }

    total_len
}

pub(crate) fn position_for_index(
    layout: &TextLayout,
    index: usize,
    text_align: TextAlign,
) -> Option<Point<Pixels>> {
    let bounds = layout.bounds();
    let line_height = layout.line_height();
    let lines = layout.line_layouts();
    let index = index.min(layout.len());
    let mut hard_y = bounds.origin.y;
    let mut line_start = 0usize;

    for line in &lines {
        let line_end = line_start + line.len();
        if index > line_end {
            hard_y += line.size(line_height).height;
            line_start = line_end + 1;
            continue;
        }
        let local = index - line_start;
        let subs = visual_lines(line, hard_y, line_height);
        for (i, sub) in subs.iter().enumerate() {
            let is_last = i + 1 == subs.len();
            if local < sub.end_ix || (local == sub.end_ix && is_last) {
                let shift = align_offset(text_align, bounds.size.width, sub.end_x - sub.start_x);
                let x = if local == sub.end_ix {
                    sub.end_x - sub.start_x
                } else {
                    line.unwrapped_layout.x_for_index(local) - sub.start_x
                };
                return Some(point(bounds.origin.x + shift + x, sub.y));
            }
        }
        if let Some(sub) = subs.iter().find(|s| s.start_ix == local) {
            let shift = align_offset(text_align, bounds.size.width, sub.end_x - sub.start_x);
            return Some(point(bounds.origin.x + shift, sub.y));
        }
        return Some(point(bounds.origin.x, hard_y));
    }

    Some(bounds.origin)
}

pub(crate) fn selection_rects(
    layout: &TextLayout,
    range: Range<usize>,
    text_align: TextAlign,
) -> Vec<Bounds<Pixels>> {
    let total_len = layout.len();
    let start = range.start.min(total_len);
    let end = range.end.min(total_len);
    if start >= end {
        return Vec::new();
    }
    let bounds = layout.bounds();
    let line_height = layout.line_height();
    let lines = layout.line_layouts();
    let mut rects = Vec::new();
    let mut hard_y = bounds.origin.y;
    let mut line_start = 0usize;

    for line in &lines {
        let line_end = line_start + line.len();
        let height = line.size(line_height).height;
        if end < line_start {
            break;
        }
        if start <= line_end {
            let subs = visual_lines(line, hard_y, line_height);
            let newline_selected = start <= line_end && end > line_end;
            let sel_start = start.max(line_start) - line_start;
            let sel_end = end.min(line_end) - line_start;

            for (i, sub) in subs.iter().enumerate() {
                let is_last = i + 1 == subs.len();
                let a = sel_start.max(sub.start_ix);
                let b = sel_end.min(sub.end_ix);
                let shift = align_offset(text_align, bounds.size.width, sub.end_x - sub.start_x);
                if a < b {
                    let x0 = line.unwrapped_layout.x_for_index(a) - sub.start_x;
                    let x1 = if b == sub.end_ix {
                        sub.end_x - sub.start_x
                    } else {
                        line.unwrapped_layout.x_for_index(b) - sub.start_x
                    };
                    let extra = if is_last && newline_selected {
                        px(6.)
                    } else {
                        px(0.)
                    };
                    rects.push(Bounds::new(
                        point(bounds.origin.x + shift + x0, sub.y),
                        size((x1 - x0 + extra).max(px(1.)), line_height),
                    ));
                } else if is_last && newline_selected && sel_start == line.len() {
                    let x = sub.end_x - sub.start_x;
                    rects.push(Bounds::new(
                        point(bounds.origin.x + shift + x, sub.y),
                        size(px(6.), line_height),
                    ));
                }
            }
        }
        hard_y += height;
        line_start = line_end + 1;
    }

    rects
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct RegionKey {
    view: EntityId,
    ordinal: usize,
    hash: u64,
}

fn hash_text(text: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

#[derive(Clone)]
struct RegionHit {
    key: RegionKey,
    text: SharedString,
    layout: TextLayout,
    bounds: Bounds<Pixels>,
    text_align: TextAlign,
    hovered: bool,
}

#[derive(Clone)]
pub(crate) enum DragMode {
    Char,
    Word { anchor_word: Range<usize> },
    Line { anchor_line: Range<usize> },
}

#[derive(Clone)]
struct DragState {
    anchor_key: RegionKey,
    anchor_index: usize,
    down_pos: Point<Pixels>,
    mode: DragMode,
    active: bool,
}

#[derive(Default)]
struct WindowSelection {
    focus: Option<FocusHandle>,
    ordinals: HashMap<EntityId, usize>,
    frame_regions: Vec<RegionHit>,
    drag: Option<DragState>,
    suppress_mouse_up: bool,
    anchor: Option<(RegionKey, usize)>,
    ranges: HashMap<RegionKey, Range<usize>>,
    selected_text: String,
}

impl WindowSelection {
    fn is_empty(&self) -> bool {
        self.selected_text.is_empty()
    }

    fn clear(&mut self) -> bool {
        let had = !self.ranges.is_empty() || !self.selected_text.is_empty();
        self.ranges.clear();
        self.selected_text.clear();
        self.anchor = None;
        self.drag = None;
        self.suppress_mouse_up = false;
        had
    }

    fn next_key(&mut self, view: EntityId, text: &str) -> RegionKey {
        let ordinal = self.ordinals.entry(view).or_insert(0);
        let current = *ordinal;
        *ordinal += 1;
        RegionKey {
            view,
            ordinal: current,
            hash: hash_text(text),
        }
    }
}

#[derive(Default)]
pub struct TextSelection {
    windows: HashMap<WindowId, WindowSelection>,
}

impl Global for TextSelection {}

impl TextSelection {
    fn window_mut(&mut self, id: WindowId) -> &mut WindowSelection {
        self.windows.entry(id).or_default()
    }

    fn window(&self, id: WindowId) -> Option<&WindowSelection> {
        self.windows.get(&id)
    }
}

pub fn clear(window: &mut Window, cx: &mut App) {
    let wid = window.window_handle().window_id();
    let had = cx
        .try_global::<TextSelection>()
        .is_some_and(|g| g.window(wid).is_some_and(|w| !w.is_empty()));
    if had {
        cx.global_mut::<TextSelection>().window_mut(wid).clear();
        window.refresh();
    }
}

pub fn selected_text(window: &Window, cx: &App) -> Option<String> {
    let wid = window.window_handle().window_id();
    let s = cx.try_global::<TextSelection>()?.window(wid)?;
    (!s.selected_text.is_empty()).then(|| s.selected_text.clone())
}

pub fn copy(window: &Window, cx: &mut App) -> bool {
    if let Some(text) = selected_text(window, cx) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    } else {
        false
    }
}

fn resolve_point(
    regions: &[RegionHit],
    pos: Point<Pixels>,
    anchor_idx: Option<usize>,
) -> Option<(usize, usize)> {
    if regions.is_empty() {
        return None;
    }

    if let Some((i, r)) = regions.iter().enumerate().rev().find(|(_, r)| r.hovered) {
        let byte = closest_index_for_position(&r.layout, pos, r.text_align);
        return Some((i, clamp_char_boundary(&r.text, byte)));
    }

    if let Some((i, r)) = regions
        .iter()
        .enumerate()
        .rev()
        .find(|(_, r)| r.bounds.contains(&pos))
    {
        let byte = closest_index_for_position(&r.layout, pos, r.text_align);
        return Some((i, clamp_char_boundary(&r.text, byte)));
    }

    let same_row: Vec<(usize, &RegionHit)> = regions
        .iter()
        .enumerate()
        .filter(|(_, r)| pos.y >= r.bounds.top() && pos.y <= r.bounds.bottom())
        .collect();
    if !same_row.is_empty() {
        let (i, r) = same_row
            .into_iter()
            .min_by(|(_, a), (_, b)| {
                let da = horizontal_distance(a.bounds, pos.x);
                let db = horizontal_distance(b.bounds, pos.x);
                da.total_cmp(&db)
            })
            .unwrap();
        let byte = if pos.x < r.bounds.left() {
            0
        } else if pos.x > r.bounds.right() {
            r.text.len()
        } else {
            closest_index_for_position(&r.layout, pos, r.text_align)
        };
        return Some((i, clamp_char_boundary(&r.text, byte)));
    }

    let anchor_x = anchor_idx
        .and_then(|i| regions.get(i))
        .map(|r| (r.bounds.left(), r.bounds.right()));
    let column: Vec<(usize, &RegionHit)> = regions
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            let over_pos =
                pos.x >= r.bounds.left() - px(48.) && pos.x <= r.bounds.right() + px(48.);
            let over_anchor = anchor_x.is_some_and(|(l, rt)| {
                r.bounds.right() >= l - px(48.) && r.bounds.left() <= rt + px(48.)
            });
            over_pos || over_anchor
        })
        .collect();
    let pool: Vec<(usize, &RegionHit)> = if column.is_empty() {
        regions.iter().enumerate().collect()
    } else {
        column
    };

    let above = pool
        .iter()
        .filter(|(_, r)| r.bounds.bottom() <= pos.y)
        .max_by(|(_, a), (_, b)| {
            f32::from(a.bounds.bottom()).total_cmp(&f32::from(b.bounds.bottom()))
        });
    let below = pool
        .iter()
        .filter(|(_, r)| r.bounds.top() >= pos.y)
        .min_by(|(_, a), (_, b)| f32::from(a.bounds.top()).total_cmp(&f32::from(b.bounds.top())));

    match (above, below) {
        (Some(&(ai, ar)), Some(&(bi, br))) => {
            let dist_a = f32::from(pos.y - ar.bounds.bottom()).abs();
            let dist_b = f32::from(br.bounds.top() - pos.y).abs();
            if dist_a <= dist_b {
                Some((ai, ar.text.len()))
            } else {
                Some((bi, 0))
            }
        }
        (Some(&(ai, ar)), None) => Some((ai, ar.text.len())),
        (None, Some(&(bi, _))) => Some((bi, 0)),
        (None, None) => None,
    }
}

fn horizontal_distance(bounds: Bounds<Pixels>, x: Pixels) -> f32 {
    if x < bounds.left() {
        f32::from(bounds.left() - x)
    } else if x > bounds.right() {
        f32::from(x - bounds.right())
    } else {
        0.
    }
}

fn apply_selection(
    state: &mut WindowSelection,
    regions: &[RegionHit],
    a: (usize, usize),
    b: (usize, usize),
) {
    state.ranges.clear();
    state.selected_text.clear();

    let (start, end) = if a <= b { (a, b) } else { (b, a) };
    if start == end {
        return;
    }

    let mut prev_bounds: Option<(Bounds<Pixels>, Pixels)> = None;
    for (idx, r) in regions.iter().enumerate().take(end.0 + 1).skip(start.0) {
        let lo = if idx == start.0 {
            clamp_char_boundary(&r.text, start.1)
        } else {
            0
        };
        let hi = if idx == end.0 {
            clamp_char_boundary(&r.text, end.1)
        } else {
            r.text.len()
        };
        if lo < hi {
            let slice = &r.text[lo..hi];
            if !state.selected_text.is_empty()
                && let Some((pb, plh)) = prev_bounds
            {
                let same_line = (f32::from(r.bounds.top() - pb.top())).abs() < f32::from(plh) * 0.6
                    && r.bounds.left() >= pb.left();
                if same_line {
                    if !state.selected_text.ends_with(char::is_whitespace)
                        && !slice.starts_with(char::is_whitespace)
                    {
                        state.selected_text.push(' ');
                    }
                } else {
                    state.selected_text.push('\n');
                }
            }
            state.selected_text.push_str(slice);
            state.ranges.insert(r.key, lo..hi);
            prev_bounds = Some((r.bounds, r.layout.line_height()));
        }
    }
}

pub fn scope(child: impl IntoElement) -> SelectionScope {
    SelectionScope {
        child: child.into_any_element(),
    }
}

pub struct SelectionScope {
    child: AnyElement,
}

fn scope_focus(wid: WindowId, cx: &mut App) -> FocusHandle {
    if let Some(handle) = cx
        .default_global::<TextSelection>()
        .window_mut(wid)
        .focus
        .clone()
    {
        return handle;
    }
    let handle = cx.focus_handle();
    cx.default_global::<TextSelection>().window_mut(wid).focus = Some(handle.clone());
    handle
}

impl Element for SelectionScope {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let wid = window.window_handle().window_id();
        let focus = scope_focus(wid, cx);
        window.set_focus_handle(&focus, cx);
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let wid = window.window_handle().window_id();
        cx.default_global::<TextSelection>()
            .window_mut(wid)
            .ordinals
            .clear();

        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if event.button != MouseButton::Left {
                return;
            }
            match phase {
                DispatchPhase::Capture => {
                    let state = cx.default_global::<TextSelection>().window_mut(wid);
                    state.frame_regions.clear();
                    state.suppress_mouse_up = false;
                }
                DispatchPhase::Bubble => {
                    let (should_blur, should_refresh) = {
                        let state = cx.default_global::<TextSelection>().window_mut(wid);
                        let regions = std::mem::take(&mut state.frame_regions);
                        if let Some((idx, region)) =
                            regions.iter().enumerate().rev().find(|(_, r)| r.hovered)
                        {
                            let byte = clamp_char_boundary(
                                &region.text,
                                closest_index_for_position(
                                    &region.layout,
                                    event.position,
                                    region.text_align,
                                ),
                            );
                            if event.modifiers.shift
                                && let Some((anchor_key, anchor_byte)) = state.anchor
                                && let Some(anchor_idx) =
                                    regions.iter().position(|r| r.key == anchor_key)
                            {
                                apply_selection(
                                    state,
                                    &regions,
                                    (anchor_idx, anchor_byte),
                                    (idx, byte),
                                );
                                state.drag = Some(DragState {
                                    anchor_key,
                                    anchor_index: anchor_byte,
                                    down_pos: event.position,
                                    mode: DragMode::Char,
                                    active: true,
                                });
                                state.suppress_mouse_up = true;
                                (true, true)
                            } else {
                                match event.click_count {
                                    2 => {
                                        let word = word_range_at(&region.text, byte);
                                        apply_selection(
                                            state,
                                            &regions,
                                            (idx, word.start),
                                            (idx, word.end),
                                        );
                                        state.anchor = Some((region.key, word.start));
                                        state.drag = Some(DragState {
                                            anchor_key: region.key,
                                            anchor_index: word.start,
                                            down_pos: event.position,
                                            mode: DragMode::Word { anchor_word: word },
                                            active: true,
                                        });
                                        state.suppress_mouse_up = true;
                                        (true, true)
                                    }
                                    n if n >= 3 => {
                                        let line = line_range_at(&region.text, byte);
                                        apply_selection(
                                            state,
                                            &regions,
                                            (idx, line.start),
                                            (idx, line.end),
                                        );
                                        state.anchor = Some((region.key, line.start));
                                        state.drag = Some(DragState {
                                            anchor_key: region.key,
                                            anchor_index: line.start,
                                            down_pos: event.position,
                                            mode: DragMode::Line { anchor_line: line },
                                            active: true,
                                        });
                                        state.suppress_mouse_up = true;
                                        (true, true)
                                    }
                                    _ => {
                                        let had = state.clear();
                                        state.anchor = Some((region.key, byte));
                                        state.drag = Some(DragState {
                                            anchor_key: region.key,
                                            anchor_index: byte,
                                            down_pos: event.position,
                                            mode: DragMode::Char,
                                            active: false,
                                        });
                                        (false, had)
                                    }
                                }
                            }
                        } else {
                            let had = state.clear();
                            (false, had)
                        }
                    };
                    if should_blur {
                        let focus = scope_focus(wid, cx);
                        window.focus(&focus, cx);
                    }
                    if should_refresh {
                        window.refresh();
                    }
                }
            }
        });

        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            let has_drag = cx
                .default_global::<TextSelection>()
                .window_mut(wid)
                .drag
                .is_some();
            if !has_drag {
                return;
            }
            if event.pressed_button != Some(MouseButton::Left) {
                cx.default_global::<TextSelection>().window_mut(wid).drag = None;
                return;
            }
            match phase {
                DispatchPhase::Capture => {
                    cx.default_global::<TextSelection>()
                        .window_mut(wid)
                        .frame_regions
                        .clear();
                }
                DispatchPhase::Bubble => {
                    let (should_blur, should_refresh) = {
                        let state = cx.default_global::<TextSelection>().window_mut(wid);
                        let Some(drag) = state.drag.as_mut() else {
                            return;
                        };
                        let mut started_now = false;
                        if !drag.active {
                            let dx = (event.position.x - drag.down_pos.x).abs();
                            let dy = (event.position.y - drag.down_pos.y).abs();
                            if dx.max(dy) < DRAG_THRESHOLD {
                                return;
                            }
                            drag.active = true;
                            state.suppress_mouse_up = true;
                            started_now = true;
                        }
                        let drag = drag.clone();
                        let regions = std::mem::take(&mut state.frame_regions);
                        let Some(anchor_idx) =
                            regions.iter().position(|r| r.key == drag.anchor_key)
                        else {
                            return;
                        };
                        let Some((target_idx, target_byte)) =
                            resolve_point(&regions, event.position, Some(anchor_idx))
                        else {
                            return;
                        };
                        match drag.mode {
                            DragMode::Char => {
                                apply_selection(
                                    state,
                                    &regions,
                                    (anchor_idx, drag.anchor_index),
                                    (target_idx, target_byte),
                                );
                            }
                            DragMode::Word { anchor_word } => {
                                let target_word =
                                    word_range_at(&regions[target_idx].text, target_byte);
                                let (a, b) = if (target_idx, target_word.start)
                                    < (anchor_idx, anchor_word.start)
                                {
                                    (
                                        (target_idx, target_word.start),
                                        (anchor_idx, anchor_word.end),
                                    )
                                } else {
                                    (
                                        (anchor_idx, anchor_word.start),
                                        (target_idx, target_word.end),
                                    )
                                };
                                apply_selection(state, &regions, a, b);
                            }
                            DragMode::Line { anchor_line } => {
                                let target_line =
                                    line_range_at(&regions[target_idx].text, target_byte);
                                let (a, b) = if (target_idx, target_line.start)
                                    < (anchor_idx, anchor_line.start)
                                {
                                    (
                                        (target_idx, target_line.start),
                                        (anchor_idx, anchor_line.end),
                                    )
                                } else {
                                    (
                                        (anchor_idx, anchor_line.start),
                                        (target_idx, target_line.end),
                                    )
                                };
                                apply_selection(state, &regions, a, b);
                            }
                        }
                        (started_now, true)
                    };
                    if should_blur {
                        let focus = scope_focus(wid, cx);
                        window.focus(&focus, cx);
                    }
                    if should_refresh {
                        window.refresh();
                    }
                }
            }
        });

        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if event.button != MouseButton::Left || phase != DispatchPhase::Capture {
                return;
            }
            let state = cx.default_global::<TextSelection>().window_mut(wid);
            let swallow = state.suppress_mouse_up || state.drag.as_ref().is_some_and(|d| d.active);
            state.drag = None;
            state.suppress_mouse_up = false;
            if swallow {
                cx.stop_propagation();
            }
        });

        window.on_key_event(move |event: &KeyDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let m = event.keystroke.modifiers;
            let is_copy = event.keystroke.key == "c"
                && (m.secondary(cx) || (m.control && m.shift) || m.control || m.platform)
                && !m.alt;
            if is_copy && copy(window, cx) {
                cx.stop_propagation();
                return;
            }
            if event.keystroke.key == "escape" {
                let state = cx.default_global::<TextSelection>().window_mut(wid);
                if state.clear() {
                    window.refresh();
                    cx.stop_propagation();
                }
            }
        });

        self.child.paint(window, cx);
    }
}

type LinkClick = Box<dyn Fn(usize, &mut Window, &mut App)>;

pub struct SelectableText {
    element_id: Option<ElementId>,
    raw_text: SharedString,
    styled: StyledText,
    inherit_cursor: bool,
    clickable_ranges: Vec<Range<usize>>,
    click_listener: Option<LinkClick>,
}

pub fn text(text: impl Into<SharedString>) -> SelectableText {
    let raw: SharedString = text.into();
    SelectableText {
        element_id: None,
        styled: StyledText::new(raw.clone()),
        raw_text: raw,
        inherit_cursor: false,
        clickable_ranges: Vec::new(),
        click_listener: None,
    }
}

pub fn label(text: impl Into<SharedString>) -> SelectableText {
    self::text(text).inherit_cursor()
}

pub fn styled(
    text: impl Into<SharedString>,
    highlights: impl IntoIterator<Item = (Range<usize>, HighlightStyle)>,
) -> SelectableText {
    let raw: SharedString = text.into();
    SelectableText {
        element_id: None,
        styled: StyledText::new(raw.clone()).with_highlights(highlights),
        raw_text: raw,
        inherit_cursor: false,
        clickable_ranges: Vec::new(),
        click_listener: None,
    }
}

impl SelectableText {
    pub fn inherit_cursor(mut self) -> Self {
        self.inherit_cursor = true;
        self
    }

    pub fn on_click(
        mut self,
        id: impl Into<ElementId>,
        ranges: Vec<Range<usize>>,
        listener: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.element_id = Some(id.into());
        self.clickable_ranges = ranges;
        self.click_listener = Some(Box::new(listener));
        self
    }
}

#[derive(Default)]
struct LinkState {
    mouse_down_index: Rc<Cell<Option<usize>>>,
}

impl Element for SelectableText {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        self.element_id.clone()
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.styled.request_layout(None, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.styled
            .prepaint(None, inspector_id, bounds, state, window, cx);
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _layout: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let wid = window.window_handle().window_id();
        let view = window.current_view();
        let text_align = window.text_style().text_align;
        let text_layout = self.styled.layout().clone();

        let (key, selected_range) = {
            let state = cx.default_global::<TextSelection>().window_mut(wid);
            let key = state.next_key(view, &self.raw_text);
            let range = state.ranges.get(&key).cloned();
            (key, range)
        };

        let _ = text_layout.paint_background(window, cx);
        if let Some(range) = selected_range {
            let bg = theme::selection();
            for rect in selection_rects(&text_layout, range, text_align) {
                window.paint_quad(fill(rect, bg));
            }
        }
        let _ = text_layout.paint_foreground(window, cx);

        let over_link = !self.clickable_ranges.is_empty()
            && text_layout
                .index_for_position(window.mouse_position())
                .ok()
                .is_some_and(|ix| self.clickable_ranges.iter().any(|r| r.contains(&ix)));
        if over_link {
            window.set_cursor_style(CursorStyle::PointingHand, hitbox);
        } else if !self.inherit_cursor {
            window.set_cursor_style(CursorStyle::IBeam, hitbox);
        }

        let hit_template = RegionHit {
            key,
            text: self.raw_text.clone(),
            layout: text_layout.clone(),
            bounds,
            text_align,
            hovered: false,
        };
        {
            let hitbox = hitbox.clone();
            let hit = hit_template.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if event.button != MouseButton::Left || phase != DispatchPhase::Capture {
                    return;
                }
                let mut h = hit.clone();
                h.hovered = hitbox.is_hovered(window);
                cx.default_global::<TextSelection>()
                    .window_mut(wid)
                    .frame_regions
                    .push(h);
            });
        }
        {
            let hitbox = hitbox.clone();
            let hit = hit_template;
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if event.pressed_button != Some(MouseButton::Left)
                    || phase != DispatchPhase::Capture
                {
                    return;
                }
                let state = cx.default_global::<TextSelection>().window_mut(wid);
                if state.drag.is_none() {
                    return;
                }
                let mut h = hit.clone();
                h.hovered = hitbox.is_hovered(window);
                state.frame_regions.push(h);
            });
        }

        if let (Some(global_id), Some(click_listener)) = (global_id, self.click_listener.take()) {
            let ranges = std::mem::take(&mut self.clickable_ranges);
            let click_listener = Rc::new(RefCell::new(Some(click_listener)));
            window.with_element_state::<LinkState, _>(global_id, |state, window| {
                let state = state.unwrap_or_default();
                let down = state.mouse_down_index.clone();
                {
                    let hitbox = hitbox.clone();
                    let layout = text_layout.clone();
                    let down = down.clone();
                    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, _| {
                        if event.button == MouseButton::Left
                            && phase == DispatchPhase::Bubble
                            && hitbox.is_hovered(window)
                        {
                            down.set(layout.index_for_position(event.position).ok());
                        }
                    });
                }
                {
                    let hitbox = hitbox.clone();
                    let layout = text_layout.clone();
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                        if event.button != MouseButton::Left || phase != DispatchPhase::Bubble {
                            return;
                        }
                        if let Some(down_ix) = down.take()
                            && hitbox.is_hovered(window)
                            && let Ok(up_ix) = layout.index_for_position(event.position)
                            && let Some((ix, _)) = ranges
                                .iter()
                                .enumerate()
                                .find(|(_, r)| r.contains(&down_ix) && r.contains(&up_ix))
                            && let Some(cb) = click_listener.borrow().as_ref()
                        {
                            cb(ix, window, cx);
                        }
                    });
                }
                ((), state)
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_and_line_ranges() {
        let s = "hello world_two, foo\nsecond line";
        assert_eq!(&s[word_range_at(s, 2)], "hello");
        assert_eq!(&s[word_range_at(s, 8)], "world_two");
        assert_eq!(&s[word_range_at(s, 15)], ",");
        assert_eq!(&s[line_range_at(s, 5)], "hello world_two, foo");
        assert_eq!(&s[line_range_at(s, 25)], "second line");
        assert_eq!(prev_word_boundary(s, 15), 6);
        assert_eq!(next_word_boundary(s, 0), 5);
        assert_eq!(next_word_boundary(s, 5), 15);
    }
}
