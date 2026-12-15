mod common;

use common::{bounds, real_text};
use gpui::{
    FontStyle, FontWeight, Modifiers, MouseButton, TextRun, VisualTestContext, Window, div, font,
    point, prelude::*, px,
};
use x100_app::term::{Sizing, TerminalView};
use x100_app::theme::{FONT, MONO};
use x100_app::{select, zoom};

const CODE: &str = "let a = b -> c != d == e => f >= g <= h && i || office::ffi // ok";

struct Line(&'static str, &'static str);

impl Render for Line {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        select::scope(
            div().size_full().p(px(20.)).flex().items_start().child(
                div()
                    .debug_selector(|| "line".into())
                    .font_family(self.1)
                    .text_size(px(13.))
                    .child(select::text(self.0)),
            ),
        )
    }
}

fn layout(
    window: &Window,
    text: &'static str,
    face: gpui::Font,
) -> std::sync::Arc<gpui::LineLayout> {
    let run = TextRun {
        len: text.len(),
        font: face,
        color: gpui::Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .layout_line(text, px(13.), &[run], None)
}

fn drag(
    vcx: &mut VisualTestContext,
    from: gpui::Point<gpui::Pixels>,
    to: gpui::Point<gpui::Pixels>,
) {
    vcx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    vcx.run_until_parked();
}

#[test]
fn every_face_the_app_names_is_its_own_and_code_keeps_one_column_a_character() {
    let mut cx = real_text();
    let (_, vcx) = cx.add_window_view(|_, _| Line("", FONT));
    vcx.update(|window, _| {
        let names = window.text_system().all_font_names();
        for family in [FONT, MONO] {
            assert!(names.iter().any(|n| n == family), "{family} is registered");
        }
        let face = |family: &'static str, weight, style| gpui::Font {
            weight,
            style,
            ..font(family)
        };
        let (upright, italic) = (FontStyle::Normal, FontStyle::Italic);
        let (normal, bold) = (FontWeight::NORMAL, FontWeight::BOLD);
        let interface = [
            face(FONT, normal, upright),
            face(FONT, FontWeight::MEDIUM, upright),
            face(FONT, FontWeight::SEMIBOLD, upright),
            face(FONT, bold, upright),
            face(FONT, normal, italic),
            face(FONT, bold, italic),
        ];
        let code = [
            face(MONO, normal, upright),
            face(MONO, bold, upright),
            face(MONO, normal, italic),
            face(MONO, bold, italic),
        ];
        let ids: std::collections::HashSet<_> = interface
            .iter()
            .chain(&code)
            .map(|f| window.text_system().resolve_font(f))
            .collect();
        assert_eq!(ids.len(), 10, "each weight and slant has its own file");

        let column = px(13.) * 0.6;
        for face in code {
            let line = layout(window, CODE, face.clone());
            let glyphs: Vec<_> = line.runs.iter().flat_map(|r| &r.glyphs).collect();
            assert_eq!(glyphs.len(), CODE.chars().count(), "{face:?}");
            for (i, g) in glyphs.iter().enumerate() {
                assert_eq!(g.index, i, "{face:?}");
                let off = (g.position.x - column * i as f32).abs();
                assert!(
                    off < px(0.2),
                    "{face:?} puts glyph {i} {off:?} off its column"
                );
            }
        }
    });
}

#[test]
fn a_line_in_each_font_is_selected_whole_and_by_part_at_every_zoom() {
    for family in [FONT, MONO] {
        for level in [1.0, 1.5] {
            let mut cx = real_text();
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("zoom");
            cx.update(|cx| {
                zoom::remember(cx, zoom::Zoom::at(file));
                zoom::set(cx, level);
            });
            let (_, vcx) = cx.add_window_view(|_, _| Line(CODE, family));
            vcx.run_until_parked();
            let line = bounds(vcx, "line").expect("the line");
            let y = line.center().y;
            drag(
                vcx,
                point(line.left() + px(1.), y),
                point(line.right() - px(1.), y),
            );
            let whole = vcx.update(|window, cx| select::selected_text(window, cx));
            assert_eq!(whole.as_deref(), Some(CODE), "{family} at {level}");
            if family == FONT {
                continue;
            }
            let column = line.size.width / CODE.len() as f32;
            drag(
                vcx,
                point(line.left() + column * 10.1, y),
                point(line.left() + column * 11.9, y),
            );
            let arrow = vcx.update(|window, cx| select::selected_text(window, cx));
            assert_eq!(arrow.as_deref(), Some("->"), "at {level}");
        }
    }
}

#[test]
fn the_terminals_cells_follow_geist_mono_and_a_drag_copies_what_it_covers() {
    for level in [1.0, 1.5] {
        let mut cx = real_text();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("zoom");
        cx.update(|cx| {
            zoom::remember(cx, zoom::Zoom::at(file));
            zoom::set(cx, level);
        });
        let (view, vcx) = cx.add_window_view(|_, cx| TerminalView::new(Sizing::Fit, 80, 24, cx));
        vcx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.feed("a -> b != c \u{2502} \u{2713} done\r\n".as_bytes(), cx)
            })
        });
        vcx.run_until_parked();
        let at = |vcx: &VisualTestContext, row, col| {
            vcx.read(|cx| view.read(cx).cell_center(row, col))
                .expect("the cell is placed")
        };
        let (origin, next) = (at(vcx, 0, 0), at(vcx, 1, 1));
        let size = x100_app::term::FONT * level;
        let (wide, high) = (f32::from(next.x - origin.x), f32::from(next.y - origin.y));
        assert!(
            (wide - size * 0.6).abs() < 0.05,
            "a cell is {wide} wide at {level}"
        );
        assert_eq!(
            high,
            (size * 1.3).ceil(),
            "a row holds the whole font at {level}"
        );

        let half = gpui::px(wide / 2. - 0.5);
        let (from, to) = (at(vcx, 0, 2), at(vcx, 0, 18));
        drag(vcx, point(from.x - half, from.y), point(to.x + half, to.y));
        assert_eq!(
            vcx.read(|cx| view.read(cx).selected_text()).as_deref(),
            Some("-> b != c \u{2502} \u{2713} don"),
            "at {level}"
        );
    }
}
