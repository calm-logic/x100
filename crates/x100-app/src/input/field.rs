use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, Bounds, DispatchPhase, Element, ElementId, ElementInputHandler, Entity, FocusHandle,
    GlobalElementId, InspectorElementId, LayoutId, MouseButton, MouseMoveEvent, MouseUpEvent,
    Pixels, ScrollHandle, Size, StyledText, Window, fill, size,
};

use super::{PaintedLayout, TextInput};
use crate::select;
use crate::theme;
use crate::zoom::px;

#[derive(Clone)]
pub(super) struct CaretScroll {
    handle: ScrollHandle,
    previous: Rc<Cell<Option<CaretPosition>>>,
}

#[derive(Clone, Copy, PartialEq)]
struct CaretPosition {
    cursor: usize,
    line_offset: Pixels,
    viewport: Size<Pixels>,
}

impl CaretScroll {
    pub(super) fn new(handle: ScrollHandle) -> Self {
        Self {
            handle,
            previous: Rc::default(),
        }
    }

    fn reveal(
        &self,
        cursor: usize,
        caret: Option<Bounds<Pixels>>,
        field: Bounds<Pixels>,
        window: &Window,
        cx: &mut App,
    ) {
        let Some(caret) = caret else {
            self.previous.set(None);
            return;
        };
        let viewport = self.handle.bounds();
        let position = CaretPosition {
            cursor,
            line_offset: caret.top() - field.top(),
            viewport: viewport.size,
        };
        if self.previous.replace(Some(position)).is_some_and(|last| {
            last.cursor == position.cursor
                && last.viewport == position.viewport
                && f32::from(last.line_offset - position.line_offset).abs() < 1.
        }) {
            return;
        }
        let dy = if caret.top() < viewport.top() {
            viewport.top() - caret.top()
        } else if caret.bottom() > viewport.bottom() {
            viewport.bottom() - caret.bottom()
        } else {
            return;
        };
        let mut offset = self.handle.offset();
        let y = (offset.y + dy).clamp(-self.handle.max_offset().y, px(0.));
        if y != offset.y {
            offset.y = y;
            self.handle.set_offset(offset);
            window.defer(cx, |window, _| window.refresh());
        }
    }
}

pub(super) struct TextFieldElement {
    pub(super) entity: Entity<TextInput>,
    pub(super) focus: FocusHandle,
    pub(super) styled: StyledText,
    pub(super) painted: Rc<RefCell<PaintedLayout>>,
    pub(super) focused: bool,
    pub(super) empty: bool,
    pub(super) selecting: bool,
    pub(super) display_selection: Range<usize>,
    pub(super) display_cursor: usize,
    pub(super) caret_scroll: Option<CaretScroll>,
}

impl Element for TextFieldElement {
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
    ) {
        self.styled
            .prepaint(None, inspector_id, bounds, state, window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let text_layout = self.styled.layout().clone();
        let line_height = text_layout.line_height();
        let text_align = window.text_style().text_align;
        let caret = self.focused.then(|| {
            let origin = if self.empty {
                bounds.origin
            } else {
                select::position_for_index(&text_layout, self.display_cursor, text_align)
                    .unwrap_or(bounds.origin)
            };
            Bounds::new(origin, size(px(1.5), line_height))
        });

        *self.painted.borrow_mut() = PaintedLayout {
            layout: Some(text_layout.clone()),
            bounds,
            line_height,
            text_align,
            empty: self.empty,
            caret,
        };

        window.handle_input(
            &self.focus,
            ElementInputHandler::new(bounds, self.entity.clone()),
            cx,
        );

        let _ = text_layout.paint_background(window, cx);

        if !self.empty && !self.display_selection.is_empty() {
            let bg = theme::selection();
            for rect in
                select::selection_rects(&text_layout, self.display_selection.clone(), text_align)
            {
                window.paint_quad(fill(rect, bg));
            }
        }

        let _ = text_layout.paint_foreground(window, cx);

        if self.display_selection.is_empty()
            && let Some(caret) = caret
        {
            window.paint_quad(fill(caret, theme::text()));
        }
        if let Some(scroll) = &self.caret_scroll {
            scroll.reveal(self.display_cursor, caret, bounds, window, cx);
        }

        if self.selecting {
            let entity = self.entity.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                if event.pressed_button == Some(MouseButton::Left) {
                    entity.update(cx, |this, cx| this.drag_to(event.position, cx));
                } else {
                    entity.update(cx, |this, _| this.selecting = false);
                }
            });
            let entity = self.entity.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                    entity.update(cx, |this, _| this.selecting = false);
                }
            });
        }
    }
}
