use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use crate::zoom::px;
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, HighlightStyle, IntoElement, KeyBinding, MouseButton, MouseDownEvent,
    Pixels, Point, ScrollHandle, SharedString, StyledText, Subscription, TextAlign, TextLayout,
    UTF16Selection, UnderlineStyle, Window, actions, div, point, prelude::*, size,
};

use crate::select::{self, DragMode};
use crate::theme;
use crate::widgets::CONTROL;

mod field;

use field::{CaretScroll, TextFieldElement};

actions!(
    text_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        Up,
        Down,
        Home,
        End,
        WordLeft,
        WordRight,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        SelectHome,
        SelectEnd,
        SelectWordLeft,
        SelectWordRight,
        SelectAll,
        Copy,
        Cut,
        Paste,
        Submit,
        Newline,
        NextControl,
        PreviousControl,
    ]
);

const CONTEXT: &str = "TextInput";

pub(crate) fn takes_text(context: &gpui::KeyContext) -> bool {
    context.contains(CONTEXT)
}

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, Some(CONTEXT)),
        KeyBinding::new("delete", Delete, Some(CONTEXT)),
        KeyBinding::new("left", Left, Some(CONTEXT)),
        KeyBinding::new("right", Right, Some(CONTEXT)),
        KeyBinding::new("up", Up, Some(CONTEXT)),
        KeyBinding::new("down", Down, Some(CONTEXT)),
        KeyBinding::new("home", Home, Some(CONTEXT)),
        KeyBinding::new("end", End, Some(CONTEXT)),
        KeyBinding::new("cmd-left", Home, Some(CONTEXT)),
        KeyBinding::new("cmd-right", End, Some(CONTEXT)),
        KeyBinding::new("ctrl-left", WordLeft, Some(CONTEXT)),
        KeyBinding::new("ctrl-right", WordRight, Some(CONTEXT)),
        KeyBinding::new("alt-left", WordLeft, Some(CONTEXT)),
        KeyBinding::new("alt-right", WordRight, Some(CONTEXT)),
        KeyBinding::new("shift-left", SelectLeft, Some(CONTEXT)),
        KeyBinding::new("shift-right", SelectRight, Some(CONTEXT)),
        KeyBinding::new("shift-up", SelectUp, Some(CONTEXT)),
        KeyBinding::new("shift-down", SelectDown, Some(CONTEXT)),
        KeyBinding::new("shift-home", SelectHome, Some(CONTEXT)),
        KeyBinding::new("shift-end", SelectEnd, Some(CONTEXT)),
        KeyBinding::new("cmd-shift-left", SelectHome, Some(CONTEXT)),
        KeyBinding::new("cmd-shift-right", SelectEnd, Some(CONTEXT)),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, Some(CONTEXT)),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, Some(CONTEXT)),
        KeyBinding::new("alt-shift-left", SelectWordLeft, Some(CONTEXT)),
        KeyBinding::new("alt-shift-right", SelectWordRight, Some(CONTEXT)),
        KeyBinding::new("ctrl-a", SelectAll, Some(CONTEXT)),
        KeyBinding::new("cmd-a", SelectAll, Some(CONTEXT)),
        KeyBinding::new("ctrl-c", Copy, Some(CONTEXT)),
        KeyBinding::new("cmd-c", Copy, Some(CONTEXT)),
        KeyBinding::new("ctrl-x", Cut, Some(CONTEXT)),
        KeyBinding::new("cmd-x", Cut, Some(CONTEXT)),
        KeyBinding::new("ctrl-v", Paste, Some(CONTEXT)),
        KeyBinding::new("cmd-v", Paste, Some(CONTEXT)),
        KeyBinding::new("enter", Submit, Some(CONTEXT)),
        KeyBinding::new("shift-enter", Newline, Some(CONTEXT)),
        KeyBinding::new("tab", NextControl, Some(CONTEXT)),
        KeyBinding::new("shift-tab", PreviousControl, Some(CONTEXT)),
        KeyBinding::new("tab", NextControl, Some(CONTROL)),
        KeyBinding::new("shift-tab", PreviousControl, Some(CONTROL)),
    ]);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputEvent {
    Submit,
    Changed,
    Blur,
}

#[derive(Default)]
struct PaintedLayout {
    layout: Option<TextLayout>,
    bounds: Bounds<Pixels>,
    line_height: Pixels,
    text_align: TextAlign,
    empty: bool,
    caret: Option<Bounds<Pixels>>,
}

pub(crate) struct PastedImage(pub gpui::Image);
impl EventEmitter<PastedImage> for TextInput {}

pub struct TextInput {
    paste_menu: Option<Point<Pixels>>,
    accepts_images: bool,
    focus: FocusHandle,
    text: String,
    revision: u64,
    selection: Range<usize>,
    selection_reversed: bool,
    marked: Option<Range<usize>>,
    placeholder: SharedString,
    multiline: bool,
    masked: bool,
    was_focused: bool,
    selecting: bool,
    drag_mode: DragMode,
    painted: Rc<RefCell<PaintedLayout>>,
    caret_scroll: Option<CaretScroll>,
    _blur: Option<Subscription>,
}

impl EventEmitter<InputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextInput {
    pub fn new(
        placeholder: impl Into<SharedString>,
        multiline: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            paste_menu: None,
            accepts_images: false,
            focus: cx.focus_handle().tab_stop(true),
            text: String::new(),
            revision: 0,
            selection: 0..0,
            selection_reversed: false,
            marked: None,
            placeholder: placeholder.into(),
            multiline,
            masked: false,
            was_focused: false,
            selecting: false,
            drag_mode: DragMode::Char,
            painted: Rc::new(RefCell::new(PaintedLayout::default())),
            caret_scroll: None,
            _blur: None,
        }
    }

    pub fn masked(mut self) -> Self {
        self.masked = true;
        self
    }

    pub(crate) fn with_caret_scroll(mut self, scroll: ScrollHandle) -> Self {
        self.caret_scroll = Some(CaretScroll::new(scroll));
        self
    }

    pub(crate) fn painted_caret(&self) -> Option<Bounds<Pixels>> {
        self.painted.borrow().caret
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        if self.selection_reversed {
            self.selection.start
        } else {
            self.selection.end
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_composing(&self) -> bool {
        self.marked.is_some()
    }

    pub fn selection(&self) -> Range<usize> {
        self.selection.clone()
    }

    pub fn set_placeholder(&mut self, value: impl Into<SharedString>, cx: &mut Context<Self>) {
        let value = value.into();
        if self.placeholder != value {
            self.placeholder = value;
            cx.notify();
        }
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection.clone()]
    }

    fn anchor(&self) -> usize {
        if self.selection_reversed {
            self.selection.end
        } else {
            self.selection.start
        }
    }

    fn set_cursor(&mut self, offset: usize) {
        let at = select::clamp_char_boundary(&self.text, offset);
        self.selection = at..at;
        self.selection_reversed = false;
    }

    fn select_to(&mut self, offset: usize) {
        let at = select::clamp_char_boundary(&self.text, offset);
        let anchor = self.anchor();
        if at < anchor {
            self.selection = at..anchor;
            self.selection_reversed = true;
        } else {
            self.selection = anchor..at;
            self.selection_reversed = false;
        }
    }

    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.text = text.into();
        self.revision += 1;
        let end = self.text.len();
        self.selection = end..end;
        self.selection_reversed = false;
        self.marked = None;
        self.selecting = false;
        cx.notify();
    }

    fn insert(&mut self, range: Range<usize>, new: &str) {
        let start = select::clamp_char_boundary(&self.text, range.start);
        let end = select::clamp_char_boundary(&self.text, range.end);
        self.text.replace_range(start..end, new);
        self.revision += 1;
        let at = start + new.len();
        self.selection = at..at;
        self.selection_reversed = false;
    }

    fn previous(&self, at: usize) -> usize {
        self.text[..at].char_indices().last().map_or(0, |(i, _)| i)
    }

    fn next(&self, at: usize) -> usize {
        self.text[at..]
            .chars()
            .next()
            .map_or(at, |c| at + c.len_utf8())
    }

    fn display_offset(&self, text_offset: usize) -> usize {
        let offset = select::clamp_char_boundary(&self.text, text_offset);
        if self.masked {
            self.text[..offset].chars().count() * '\u{2022}'.len_utf8()
        } else {
            offset
        }
    }

    fn text_offset_from_display(&self, display_offset: usize) -> usize {
        if self.masked {
            let chars = display_offset / '\u{2022}'.len_utf8();
            self.text
                .char_indices()
                .nth(chars)
                .map_or(self.text.len(), |(i, _)| i)
        } else {
            select::clamp_char_boundary(&self.text, display_offset)
        }
    }

    fn index_for_point(&self, pos: Point<Pixels>) -> usize {
        let painted = self.painted.borrow();
        if painted.empty {
            return 0;
        }
        let Some(layout) = &painted.layout else {
            return self.text.len();
        };
        let display_ix = select::closest_index_for_position(layout, pos, painted.text_align);
        self.text_offset_from_display(display_ix)
    }

    fn vertical_move(&self, delta_lines: isize) -> usize {
        let painted = self.painted.borrow();
        if painted.empty {
            return 0;
        }
        let Some(layout) = &painted.layout else {
            return if delta_lines < 0 { 0 } else { self.text.len() };
        };
        let display_cursor = self.display_offset(self.cursor());
        let Some(pos) = select::position_for_index(layout, display_cursor, painted.text_align)
        else {
            return self.cursor();
        };
        let target_y = pos.y + painted.line_height * (delta_lines as f32 + 0.5);
        let bounds = layout.bounds();
        if target_y < bounds.top() {
            return 0;
        }
        if target_y >= bounds.bottom() {
            return self.text.len();
        }
        let display_ix =
            select::closest_index_for_position(layout, point(pos.x, target_y), painted.text_align);
        self.text_offset_from_display(display_ix)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        select::clear(window, cx);
        self.was_focused = true;
        window.focus(&self.focus, cx);
        cx.stop_propagation();

        let idx = self.index_for_point(event.position);
        if event.modifiers.shift {
            self.select_to(idx);
            self.selecting = true;
            self.drag_mode = DragMode::Char;
        } else {
            match event.click_count {
                2 => {
                    let word = if self.masked {
                        0..self.text.len()
                    } else {
                        select::word_range_at(&self.text, idx)
                    };
                    self.selection = word.clone();
                    self.selection_reversed = false;
                    self.selecting = true;
                    self.drag_mode = DragMode::Word { anchor_word: word };
                }
                n if n >= 3 => {
                    let line = if self.multiline && !self.masked {
                        select::line_range_at(&self.text, idx)
                    } else {
                        0..self.text.len()
                    };
                    self.selection = line.clone();
                    self.selection_reversed = false;
                    self.selecting = true;
                    self.drag_mode = DragMode::Line { anchor_line: line };
                }
                _ => {
                    self.set_cursor(idx);
                    self.selecting = true;
                    self.drag_mode = DragMode::Char;
                }
            }
        }
        cx.notify();
    }

    fn drag_to(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        let idx = self.index_for_point(pos);
        match self.drag_mode.clone() {
            DragMode::Char => self.select_to(idx),
            DragMode::Word { anchor_word } => {
                let target = if self.masked {
                    0..self.text.len()
                } else {
                    select::word_range_at(&self.text, idx)
                };
                if target.start < anchor_word.start {
                    self.selection = target.start..anchor_word.end;
                    self.selection_reversed = true;
                } else {
                    self.selection = anchor_word.start..target.end;
                    self.selection_reversed = false;
                }
            }
            DragMode::Line { anchor_line } => {
                let target = if self.multiline && !self.masked {
                    select::line_range_at(&self.text, idx)
                } else {
                    0..self.text.len()
                };
                if target.start < anchor_line.start {
                    self.selection = target.start..anchor_line.end;
                    self.selection_reversed = true;
                } else {
                    self.selection = anchor_line.start..target.end;
                    self.selection_reversed = false;
                }
            }
        }
        cx.notify();
    }

    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selection.is_empty() {
            self.insert(self.selection.clone(), "");
            cx.emit(InputEvent::Changed);
            cx.notify();
        } else if self.selection.start > 0 {
            let start = self.previous(self.selection.start);
            self.insert(start..self.selection.start, "");
            cx.emit(InputEvent::Changed);
            cx.notify();
        }
    }

    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selection.is_empty() {
            self.insert(self.selection.clone(), "");
            cx.emit(InputEvent::Changed);
            cx.notify();
        } else if self.selection.end < self.text.len() {
            let end = self.next(self.selection.end);
            self.insert(self.selection.end..end, "");
            cx.emit(InputEvent::Changed);
            cx.notify();
        }
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selection.is_empty() {
            self.set_cursor(self.selection.start);
        } else {
            let prev = self.previous(self.selection.start);
            self.set_cursor(prev);
        }
        cx.notify();
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selection.is_empty() {
            self.set_cursor(self.selection.end);
        } else {
            let next = self.next(self.selection.end);
            self.set_cursor(next);
        }
        cx.notify();
    }

    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        if !self.multiline {
            return;
        }
        let target = self.vertical_move(-1);
        self.set_cursor(target);
        cx.notify();
    }

    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        if !self.multiline {
            return;
        }
        let target = self.vertical_move(1);
        self.set_cursor(target);
        cx.notify();
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        let cur = self.cursor();
        let start = self.text[..cur].rfind('\n').map_or(0, |i| i + 1);
        self.set_cursor(start);
        cx.notify();
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        let cur = self.cursor();
        let end = self.text[cur..]
            .find('\n')
            .map_or(self.text.len(), |i| cur + i);
        self.set_cursor(end);
        cx.notify();
    }

    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        let target = if self.masked {
            0
        } else {
            select::prev_word_boundary(&self.text, self.cursor())
        };
        self.set_cursor(target);
        cx.notify();
    }

    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        let target = if self.masked {
            self.text.len()
        } else {
            select::next_word_boundary(&self.text, self.cursor())
        };
        self.set_cursor(target);
        cx.notify();
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        let prev = self.previous(self.cursor());
        self.select_to(prev);
        cx.notify();
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        let next = self.next(self.cursor());
        self.select_to(next);
        cx.notify();
    }

    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        if !self.multiline {
            return;
        }
        let target = self.vertical_move(-1);
        self.select_to(target);
        cx.notify();
    }

    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        if !self.multiline {
            return;
        }
        let target = self.vertical_move(1);
        self.select_to(target);
        cx.notify();
    }

    fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        let cur = self.cursor();
        let start = self.text[..cur].rfind('\n').map_or(0, |i| i + 1);
        self.select_to(start);
        cx.notify();
    }

    fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        let cur = self.cursor();
        let end = self.text[cur..]
            .find('\n')
            .map_or(self.text.len(), |i| cur + i);
        self.select_to(end);
        cx.notify();
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        let target = if self.masked {
            0
        } else {
            select::prev_word_boundary(&self.text, self.cursor())
        };
        self.select_to(target);
        cx.notify();
    }

    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        let target = if self.masked {
            self.text.len()
        } else {
            select::next_word_boundary(&self.text, self.cursor())
        };
        self.select_to(target);
        cx.notify();
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.selection = 0..self.text.len();
        self.selection_reversed = false;
        cx.notify();
    }

    fn copy(&mut self, _: &Copy, window: &mut Window, cx: &mut Context<Self>) {
        if !self.masked && !self.selection.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.text[self.selection.clone()].to_owned(),
            ));
            return;
        }
        let _ = select::copy(window, cx);
    }

    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        if self.masked || self.selection.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(
            self.text[self.selection.clone()].to_owned(),
        ));
        self.insert(self.selection.clone(), "");
        cx.emit(InputEvent::Changed);
        cx.notify();
    }

    pub(crate) fn with_images(mut self) -> Self {
        self.accepts_images = true;
        self
    }

    pub(crate) fn insert_marker(&mut self, name: &str, cx: &mut Context<Self>) {
        self.insert(self.selection.clone(), &format!("<{name}>"));
        cx.emit(InputEvent::Changed);
        cx.notify();
    }

    pub(crate) fn remove_marker(&mut self, name: &str, cx: &mut Context<Self>) {
        let marker = format!("<{name}>");
        let Some(at) = self.text.find(&marker) else {
            return;
        };
        let adjust = |n: usize| n.min(at) + n.saturating_sub(at + marker.len());
        let old = self.selection.clone();
        self.insert(at..at + marker.len(), "");
        self.selection = adjust(old.start)..adjust(old.end);
        self.marked = None;
        cx.emit(InputEvent::Changed);
        cx.notify();
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        self.paste_menu = None;
        window.focus(&self.focus, cx);
        cx.notify();
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        if self.accepts_images
            && let Some(image) = item.entries().iter().find_map(|entry| match entry {
                gpui::ClipboardEntry::Image(image) => Some(image.clone()),
                _ => None,
            })
        {
            cx.emit(PastedImage(image));
            return;
        }
        if let Some(pasted) = item.text() {
            let pasted = if self.multiline {
                pasted
            } else {
                pasted.replace('\n', " ")
            };
            self.insert(self.selection.clone(), &pasted);
            cx.emit(InputEvent::Changed);
            cx.notify();
        }
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        if !self.is_composing() {
            cx.emit(InputEvent::Submit);
        }
    }

    fn finish_composition(&mut self, cx: &mut Context<Self>) {
        if self.marked.take().is_some() {
            cx.emit(InputEvent::Changed);
            cx.notify();
        }
    }

    fn newline(&mut self, _: &Newline, _: &mut Window, cx: &mut Context<Self>) {
        if self.multiline {
            self.insert(self.selection.clone(), "\n");
            cx.emit(InputEvent::Changed);
            cx.notify();
        }
    }

    fn utf16_of(&self, offset: usize) -> usize {
        self.text[..select::clamp_char_boundary(&self.text, offset)]
            .encode_utf16()
            .count()
    }

    fn offset_of_utf16(&self, offset: usize) -> usize {
        let mut units = 0;
        for (i, c) in self.text.char_indices() {
            if units >= offset {
                return i;
            }
            units += c.len_utf16();
        }
        self.text.len()
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_of_utf16(range.start)..self.offset_of_utf16(range.end)
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range);
        adjusted.replace(self.utf16_of(range.start)..self.utf16_of(range.end));
        Some(self.text[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.utf16_of(self.selection.start)..self.utf16_of(self.selection.end),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked
            .as_ref()
            .map(|r| self.utf16_of(r.start)..self.utf16_of(r.end))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.finish_composition(cx);
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|r| self.range_from_utf16(&r))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection.clone());
        let new = if self.multiline {
            new.to_owned()
        } else {
            new.replace('\n', " ")
        };
        self.insert(range, &new);
        self.marked = None;
        cx.emit(InputEvent::Changed);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        new_selected_range: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|r| self.range_from_utf16(&r))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection.clone());
        let start = select::clamp_char_boundary(&self.text, range.start);
        self.insert(range, new);
        self.marked = (!new.is_empty()).then(|| start..start + new.len());
        if let Some(sel) = new_selected_range {
            let base = self.utf16_of(start);
            let mapped = self.range_from_utf16(&(base + sel.start..base + sel.end));
            self.selection = mapped;
            self.selection_reversed = false;
        }
        if !self.is_composing() {
            cx.emit(InputEvent::Changed);
        }
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let painted = self.painted.borrow();
        let Some(layout) = &painted.layout else {
            return Some(bounds);
        };
        if painted.empty {
            return Some(Bounds::new(
                painted.bounds.origin,
                size(px(2.), painted.line_height),
            ));
        }
        let range = self.range_from_utf16(&range_utf16);
        let d_start = self.display_offset(range.start);
        let d_end = self.display_offset(range.end);
        if d_start < d_end
            && let Some(first) = select::selection_rects(layout, d_start..d_end, painted.text_align)
                .into_iter()
                .next()
        {
            return Some(first);
        }
        let pos = select::position_for_index(layout, d_start, painted.text_align)
            .unwrap_or(painted.bounds.origin);
        Some(Bounds::new(pos, size(px(2.), painted.line_height)))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let idx = self.index_for_point(point);
        Some(self.utf16_of(idx))
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self._blur.is_none() {
            self._blur = Some(cx.on_blur(&self.focus, window, |this, _, cx| {
                this.selecting = false;
                if this.is_composing() {
                    cx.notify();
                }
                if this.was_focused {
                    this.was_focused = false;
                    cx.emit(InputEvent::Blur);
                }
            }));
        }
        let focused = self.focus.is_focused(window);
        if self.was_focused && !focused {
            self.was_focused = false;
            self.selecting = false;
            cx.emit(InputEvent::Blur);
        } else if focused {
            self.was_focused = true;
        }

        let empty = self.text.is_empty();
        let display_text: SharedString = if empty {
            self.placeholder.clone()
        } else if self.masked {
            "\u{2022}".repeat(self.text.chars().count()).into()
        } else {
            self.text.clone().into()
        };

        let mut highlights = Vec::new();
        if !empty
            && let Some(marked) = &self.marked
            && !marked.is_empty()
        {
            let range = self.display_offset(marked.start)..self.display_offset(marked.end);
            highlights.push((
                range,
                HighlightStyle {
                    underline: Some(UnderlineStyle {
                        thickness: px(1.),
                        color: Some(theme::muted().into()),
                        wavy: false,
                    }),
                    ..Default::default()
                },
            ));
        }

        let display_selection = if empty {
            0..0
        } else {
            self.display_offset(self.selection.start)..self.display_offset(self.selection.end)
        };
        let display_cursor = if empty {
            0
        } else {
            self.display_offset(self.cursor())
        };

        let styled = if highlights.is_empty() {
            StyledText::new(display_text)
        } else {
            StyledText::new(display_text).with_highlights(highlights)
        };

        let field = TextFieldElement {
            entity: cx.entity(),
            focus: self.focus.clone(),
            styled,
            painted: self.painted.clone(),
            focused,
            empty,
            selecting: self.selecting,
            display_selection,
            display_cursor,
            caret_scroll: self.caret_scroll.clone(),
        };

        let editor = div()
            .id("text-input")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::newline))
            .on_action(|_: &NextControl, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousControl, window, cx| window.focus_prev(cx))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    this.paste_menu = Some(event.position);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                this.selecting = false;
                if this.focus.is_focused(window) {
                    this.was_focused = false;
                    window.blur(cx);
                    cx.emit(InputEvent::Blur);
                }
            }))
            .relative()
            .w_full()
            .min_h(px(22.))
            .text_size(px(theme::TEXT))
            .line_height(px(22.))
            .text_color(if empty { theme::dim() } else { theme::text() })
            .when(!self.multiline, |d| d.whitespace_nowrap().overflow_hidden())
            .child(field);
        div()
            .w_full()
            .child(editor)
            .when_some(self.paste_menu, |d, point| {
                d.child(
                    gpui::deferred(
                        gpui::anchored()
                            .position(point)
                            .snap_to_window_with_margin(px(6.))
                            .child(
                                crate::widgets::button("paste-menu", "Paste")
                                    .debug_selector(|| "paste-menu".into())
                                    .occlude()
                                    .bg(theme::raised())
                                    .border_1()
                                    .border_color(theme::line())
                                    .px(px(18.))
                                    .py(px(6.))
                                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                        this.paste_menu = None;
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.paste(&Paste, window, cx)
                                    })),
                            ),
                    )
                    .with_priority(5),
                )
            })
            .when(!focused && self.is_composing(), |d| {
                d.child(
                    crate::widgets::reachable(crate::widgets::button(
                        "finish-composition",
                        "Finish composition",
                    ))
                    .debug_selector(|| "finish-composition".into())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.finish_composition(cx);
                        window.focus(&this.focus, cx);
                    })),
                )
            })
    }
}
