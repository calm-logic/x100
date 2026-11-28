//! Headless GPUI tests for TextInput cursor positioning / selection and web-like free text
//! selection across output text and labels.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AppContext, ClipboardItem, Context, Entity, Modifiers, MouseButton, TestAppContext, Window,
    div, point, prelude::*, px,
};
use x100_app::input::TextInput;
use x100_app::markdown::Markdown;
use x100_app::select;

struct InputHarness {
    single: Entity<TextInput>,
    multi: Entity<TextInput>,
    masked: Entity<TextInput>,
}

impl Render for InputHarness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        select::scope(
            div()
                .size_full()
                .p(px(20.))
                .flex()
                .flex_col()
                .gap(px(16.))
                .font_family(x100_app::theme::MONO)
                .child(
                    div()
                        .debug_selector(|| "single-box".into())
                        .w(px(400.))
                        .child(self.single.clone()),
                )
                .child(
                    div()
                        .debug_selector(|| "multi-box".into())
                        .w(px(400.))
                        .child(self.multi.clone()),
                )
                .child(
                    div()
                        .debug_selector(|| "masked-box".into())
                        .w(px(400.))
                        .child(self.masked.clone()),
                ),
        )
    }
}

struct SelectHarness {
    md: Markdown,
    row_clicks: Rc<Cell<usize>>,
}

impl Render for SelectHarness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let clicks = self.row_clicks.clone();
        let id: gpui::SharedString = "sel-md".into();
        select::scope(
            div()
                .size_full()
                .p(px(20.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .font_family(x100_app::theme::MONO)
                .text_size(px(13.))
                .child(
                    div()
                        .debug_selector(|| "label-one".into())
                        .child(select::text("Alpha beta gamma")),
                )
                .child(
                    div()
                        .debug_selector(|| "label-two".into())
                        .child(select::text("Delta epsilon zeta")),
                )
                .child(
                    div()
                        .id("clickable-row")
                        .debug_selector(|| "clickable-row".into())
                        .cursor_pointer()
                        .on_click(move |_, _, _| {
                            clicks.set(clicks.get() + 1);
                        })
                        .child(select::label("Clickable row label")),
                )
                .child(
                    div()
                        .debug_selector(|| "md-block".into())
                        .child(self.md.render(&id)),
                ),
        )
    }
}

#[test]
fn text_input_click_places_cursor_and_drag_selects_and_edits() {
    let mut cx = TestAppContext::single();
    cx.update(x100_app::init);
    let (view, vcx) = cx.add_window_view(|_, cx| InputHarness {
        single: cx.new(|cx| {
            let mut input = TextInput::new("Single", false, cx);
            input.set_text("hello world today", cx);
            input
        }),
        multi: cx.new(|cx| {
            let mut input = TextInput::new("Multi", true, cx);
            input.set_text("first line\nsecond line", cx);
            input
        }),
        masked: cx.new(|cx| {
            let mut input = TextInput::new("Secret", false, cx).masked();
            input.set_text("super-secret", cx);
            input
        }),
    });
    vcx.run_until_parked();
    let (single, multi, masked) = vcx.read(|cx| {
        let h = view.read(cx);
        (h.single.clone(), h.multi.clone(), h.masked.clone())
    });

    let box_bounds = vcx.debug_bounds("single-box").expect("single box drawn");
    let mid_y = box_bounds.origin.y + px(10.);

    // Click near the middle of "hello world today": cursor must land strictly inside the text,
    // not stuck at the end.
    let click_x = box_bounds.origin.x + px(48.);
    vcx.simulate_click(point(click_x, mid_y), Modifiers::none());
    vcx.run_until_parked();
    let pos = vcx.read(|cx| single.read(cx).cursor());
    assert!(
        pos > 0 && pos < "hello world today".len(),
        "cursor should move into the text on click, got {pos}"
    );

    // Typing inserts at the clicked position instead of appending to the end.
    vcx.simulate_input("!");
    vcx.run_until_parked();
    let after_insert = vcx.read(|cx| single.read(cx).text().to_owned());
    assert_eq!(&after_insert[pos..pos + 1], "!");
    assert!(after_insert.ends_with("today"), "{after_insert}");

    // Reset to clean text, then drag from left to right across the middle.
    vcx.update(|_, cx| single.update(cx, |i, cx| i.set_text("hello world today", cx)));
    vcx.run_until_parked();

    let drag_start = point(box_bounds.origin.x + px(2.), mid_y);
    let drag_end = point(box_bounds.origin.x + px(70.), mid_y);
    vcx.simulate_mouse_down(drag_start, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(drag_end, Some(MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_up(drag_end, MouseButton::Left, Modifiers::none());
    vcx.run_until_parked();

    let selected = vcx.read(|cx| single.read(cx).selected_text().to_owned());
    assert!(
        selected.starts_with("hello") && selected.len() < "hello world today".len(),
        "drag should select a prefix slice, got {selected:?}"
    );

    // Copy copies the selected text to the clipboard.
    vcx.simulate_keystrokes("ctrl-c");
    vcx.run_until_parked();
    let clip = vcx.read(|cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(clip.as_deref(), Some(selected.as_str()));

    // Typing replaces the selected range.
    vcx.simulate_input("hi");
    vcx.run_until_parked();
    let replaced = vcx.read(|cx| single.read(cx).text().to_owned());
    assert!(replaced.starts_with("hi"), "{replaced}");
    assert_eq!(
        replaced.len(),
        "hello world today".len() - selected.len() + 2
    );

    // Select all, cut, and paste.
    vcx.simulate_keystrokes("ctrl-a");
    vcx.run_until_parked();
    assert_eq!(
        vcx.read(|cx| single.read(cx).selected_text().to_owned()),
        replaced
    );
    vcx.simulate_keystrokes("ctrl-x");
    vcx.run_until_parked();
    assert_eq!(vcx.read(|cx| single.read(cx).text().to_owned()), "");
    vcx.simulate_keystrokes("ctrl-v");
    vcx.run_until_parked();
    assert_eq!(vcx.read(|cx| single.read(cx).text().to_owned()), replaced);

    // Shift+Left extends selection backwards and Backspace deletes the selection.
    vcx.simulate_keystrokes("shift-left shift-left");
    vcx.run_until_parked();
    assert_eq!(vcx.read(|cx| single.read(cx).selected_text().len()), 2);
    vcx.simulate_keystrokes("backspace");
    vcx.run_until_parked();
    assert_eq!(
        vcx.read(|cx| single.read(cx).text().len()),
        replaced.len() - 2
    );

    // Multiline click on the second line lands past the newline.
    let multi_bounds = vcx.debug_bounds("multi-box").expect("multi box drawn");
    let second_line_pt = point(
        multi_bounds.origin.x + px(24.),
        multi_bounds.origin.y + px(28.),
    );
    vcx.simulate_click(second_line_pt, Modifiers::none());
    vcx.run_until_parked();
    let multi_cur = vcx.read(|cx| multi.read(cx).cursor());
    assert!(
        multi_cur > "first line\n".len(),
        "clicking second line should place cursor on line 2, got {multi_cur}"
    );

    // Masked field refuses Copy and Cut so credential values never leak to the clipboard.
    vcx.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into())));
    let masked_bounds = vcx.debug_bounds("masked-box").expect("masked box drawn");
    vcx.simulate_click(masked_bounds.center(), Modifiers::none());
    vcx.run_until_parked();
    vcx.simulate_keystrokes("ctrl-a ctrl-c ctrl-x");
    vcx.run_until_parked();
    assert_eq!(
        vcx.read(|cx| cx.read_from_clipboard().and_then(|c| c.text()))
            .as_deref(),
        Some("sentinel"),
        "masked input must never write its secret to the clipboard"
    );
    assert_eq!(
        vcx.read(|cx| masked.read(cx).text().to_owned()),
        "super-secret",
        "cut on masked input must be a no-op"
    );
}

#[test]
fn free_selection_across_labels_and_markdown_copies_without_breaking_clicks() {
    let mut cx = TestAppContext::single();
    cx.update(x100_app::init);
    let row_clicks = Rc::new(Cell::new(0usize));
    let (_view, vcx) = cx.add_window_view({
        let row_clicks = row_clicks.clone();
        move |_, _| SelectHarness {
            md: Markdown::parse("First paragraph.\n\nSecond paragraph."),
            row_clicks,
        }
    });
    vcx.run_until_parked();

    let one = vcx.debug_bounds("label-one").expect("label one drawn");
    let two = vcx.debug_bounds("label-two").expect("label two drawn");

    // Drag across two separate labels and copy with Ctrl+C.
    let start = point(one.origin.x + px(2.), one.center().y);
    let end = point(two.origin.x + px(42.), two.center().y);
    vcx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    vcx.run_until_parked();

    let selected = vcx
        .update(|window, cx| select::selected_text(window, cx))
        .expect("cross-label selection active");
    assert!(
        selected.contains("Alpha beta gamma")
            && selected.contains('\n')
            && selected.contains("Del"),
        "expected cross-label selection, got {selected:?}"
    );

    vcx.simulate_keystrokes("ctrl-c");
    vcx.run_until_parked();
    assert_eq!(
        vcx.read(|cx| cx.read_from_clipboard().and_then(|c| c.text()))
            .as_deref(),
        Some(selected.as_str())
    );

    // A plain click on a clickable row still fires its on_click handler and clears the selection.
    let row = vcx.debug_bounds("clickable-row").expect("row drawn");
    vcx.simulate_click(row.center(), Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(row_clicks.get(), 1, "plain click fires row on_click");
    assert!(
        vcx.update(|window, cx| select::selected_text(window, cx))
            .is_none(),
        "plain click clears previous selection"
    );

    // Dragging across the clickable row selects its text WITHOUT firing on_click.
    let r_start = point(row.origin.x + px(2.), row.center().y);
    let r_end = point(row.origin.x + px(80.), row.center().y);
    vcx.simulate_mouse_down(r_start, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(r_end, Some(MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_up(r_end, MouseButton::Left, Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(
        row_clicks.get(),
        1,
        "drag selection over clickable row must not fire on_click"
    );
    let row_sel = vcx
        .update(|window, cx| select::selected_text(window, cx))
        .expect("row label selected");
    assert!(row_sel.starts_with("Click"), "{row_sel:?}");

    // Dragging across two Markdown paragraphs selects across both blocks.
    let md = vcx.debug_bounds("md-block").expect("markdown drawn");
    let m_start = point(md.origin.x + px(2.), md.origin.y + px(8.));
    let m_end = point(md.origin.x + px(60.), md.bottom() - px(6.));
    vcx.simulate_mouse_down(m_start, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(m_end, Some(MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_up(m_end, MouseButton::Left, Modifiers::none());
    vcx.run_until_parked();
    let md_sel = vcx
        .update(|window, cx| select::selected_text(window, cx))
        .expect("markdown selected");
    assert!(
        md_sel.contains("First paragraph.") && md_sel.contains("Second"),
        "expected cross-paragraph markdown selection, got {md_sel:?}"
    );

    // Double-click selects a single word, and Escape clears the selection.
    let word_pt = point(one.origin.x + px(14.), one.center().y);
    vcx.simulate_event(gpui::MouseDownEvent {
        position: word_pt,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    vcx.simulate_mouse_up(word_pt, MouseButton::Left, Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(
        vcx.update(|window, cx| select::selected_text(window, cx))
            .as_deref(),
        Some("Alpha"),
        "double-click selects the clicked word"
    );
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(
        vcx.update(|window, cx| select::selected_text(window, cx))
            .is_none(),
        "escape clears active output selection"
    );
}

#[test]
fn free_selection_works_inside_cached_views() {
    struct CachedBody;
    impl Render for CachedBody {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .p(px(16.))
                .font_family(x100_app::theme::MONO)
                .text_size(px(13.))
                .child(
                    div()
                        .debug_selector(|| "cached-text".into())
                        .child(select::text("Cached chat output line")),
                )
        }
    }
    struct Root {
        body: Entity<CachedBody>,
    }
    impl Render for Root {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            select::scope(
                div().size_full().child(
                    self.body
                        .clone()
                        .cached(gpui::StyleRefinement::default().size_full()),
                ),
            )
        }
    }

    let mut cx = TestAppContext::single();
    cx.update(x100_app::init);
    let (_view, vcx) = cx.add_window_view(|_, cx| Root {
        body: cx.new(|_| CachedBody),
    });
    vcx.run_until_parked();

    let b = vcx.debug_bounds("cached-text").expect("cached text drawn");
    let start = point(b.origin.x + px(2.), b.center().y);
    let end = point(b.origin.x + px(90.), b.center().y);
    vcx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    vcx.run_until_parked();

    let sel = vcx
        .update(|window, cx| select::selected_text(window, cx))
        .expect("cached view text selected");
    assert!(sel.starts_with("Cached"), "{sel:?}");

    vcx.simulate_keystrokes("ctrl-c");
    vcx.run_until_parked();
    assert_eq!(
        vcx.read(|cx| cx.read_from_clipboard().and_then(|c| c.text()))
            .as_deref(),
        Some(sel.as_str())
    );
}
