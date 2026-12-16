use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, Bounds, CursorStyle, DispatchPhase, Element, ElementId, GlobalElementId, HighlightStyle,
    Hitbox, HitboxBehavior, InspectorElementId, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, SharedString, StyledText, Window, fill,
};

use super::{RegionHit, TextSelection, selection_rects};
use crate::theme;

type LinkClick = Box<dyn Fn(usize, &mut Window, &mut App)>;

pub struct SelectableText {
    element_id: Option<ElementId>,
    raw_text: SharedString,
    styled: StyledText,
    icons: Vec<(usize, &'static str)>,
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
        icons: Vec::new(),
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
        icons: Vec::new(),
        inherit_cursor: false,
        clickable_ranges: Vec::new(),
        click_listener: None,
    }
}

impl SelectableText {
    pub(crate) fn with_icons(mut self, icons: Vec<(usize, &'static str)>) -> Self {
        self.icons = icons;
        self
    }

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

        for &(index, paths) in &self.icons {
            let Some(mut origin) = text_layout.position_for_index(index) else {
                continue;
            };
            let side = text_layout.line_height() * 0.74;
            origin.y += (text_layout.line_height() - side) * 0.5;
            let icon = crate::chat::icons::image(paths);
            let _ = window.paint_svg(
                Bounds::new(origin, gpui::size(side, side)),
                paths.into(),
                Some(&icon.bytes),
                Default::default(),
                theme::link().into(),
                cx,
            );
        }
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
            {
                let layout = text_layout.clone();
                let hitbox = hitbox.clone();
                let links = ranges.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                        return;
                    }
                    let on_link = layout
                        .index_for_position(event.position)
                        .ok()
                        .is_some_and(|i| links.iter().any(|r| r.contains(&i)));
                    if on_link != over_link {
                        cx.notify(view);
                    }
                });
            }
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
