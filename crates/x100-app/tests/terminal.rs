//! The terminal widget against real recordings, on GPUI's test platform with no display.
//!
//! `tests/data` holds two terminals recorded by M3T's research: the real `claude` (`claude.raw`)
//! and `codex` (`codex.raw`) programs at 120x40, run against a fake provider with dummy logins
//! inside a scratch directory, each with its timing (`seconds bytes` per read). Set
//! `X100_RECORDINGS` to a directory of such runs (`*/term.raw` with `term.raw.timing`) to replay
//! more of them too.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::Processor;
use gpui::{
    Entity, Modifiers, MouseButton, ScrollDelta, ScrollEvent, StyleRefinement, TestAppContext,
    VisualTestContext, Window, div, point, prelude::*, px, size,
};
use x100_app::term::{FONT, PaneCells, SETTLE, Size, Sizing, TerminalView, screen_text};

const DATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data");

struct Recording {
    name: String,
    bytes: Vec<u8>,
    /// The sizes of the reads the program's output arrived in.
    reads: Vec<usize>,
}

fn load(raw: &Path, timing: &Path, name: String) -> Recording {
    let bytes = std::fs::read(raw).expect("a recording");
    let reads = std::fs::read_to_string(timing)
        .expect("its timing")
        .lines()
        .filter_map(|l| l.split_whitespace().nth(1)?.parse().ok())
        .collect::<Vec<usize>>();
    assert_eq!(reads.iter().sum::<usize>(), bytes.len(), "{name}");
    Recording { name, bytes, reads }
}

fn recordings() -> Vec<Recording> {
    let mut all: Vec<Recording> = ["claude", "codex"]
        .map(|n| {
            let dir = Path::new(DATA);
            load(
                &dir.join(format!("{n}.raw")),
                &dir.join(format!("{n}.timing")),
                n.into(),
            )
        })
        .into();
    if let Some(dir) = std::env::var_os("X100_RECORDINGS") {
        let mut runs: Vec<PathBuf> = std::fs::read_dir(dir)
            .expect("X100_RECORDINGS is a directory")
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| p.join("term.raw.timing").exists())
            .collect();
        runs.sort();
        all.extend(runs.iter().map(|run| {
            let name = run.file_name().unwrap().to_string_lossy().into_owned();
            load(&run.join("term.raw"), &run.join("term.raw.timing"), name)
        }));
    }
    all
}

/// Counts what a terminal would write back to the program.
#[derive(Clone, Default)]
struct Replies(std::rc::Rc<std::cell::Cell<usize>>);

impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        if matches!(
            event,
            Event::PtyWrite(_)
                | Event::ColorRequest(..)
                | Event::TextAreaSizeRequest(_)
                | Event::ClipboardLoad(..)
                | Event::ClipboardStore(..)
        ) {
            self.0.set(self.0.get() + 1);
        }
    }
}

/// The recording replayed into a bare emulator, with nothing between: what the widget must show.
fn bare(bytes: &[u8]) -> (Term<Replies>, usize) {
    let replies = Replies::default();
    let mut term = Term::new(
        Config::default(),
        &Size {
            cols: 120,
            rows: 40,
        },
        replies.clone(),
    );
    let mut parser: Processor = Processor::new();
    parser.advance(&mut term, bytes);
    if parser.sync_timeout().sync_timeout().is_some() {
        parser.stop_sync(&mut term);
    }
    let n = replies.0.get();
    (term, n)
}

/// Every cell of the screen with its colours and attributes.
fn cells<T>(term: &Term<T>) -> Vec<String> {
    (0..term.screen_lines() as i32)
        .flat_map(|l| {
            let row = &term.grid()[Line(l)];
            (0..term.columns())
                .map(|c| {
                    let cell = &row[Column(c)];
                    format!("{:?}{:?}{:?}{:?}", cell.c, cell.fg, cell.bg, cell.flags)
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

fn window(cx: &mut TestAppContext, sizing: Sizing) -> (Entity<TerminalView>, VisualTestContext) {
    let (view, vcx) = cx.add_window_view(|_, cx| TerminalView::new(sizing, 120, 40, cx));
    let vcx = vcx.clone();
    (view, vcx)
}

/// Feeds `bytes` in pieces of the given sizes, then lets any held update show.
fn replay(
    view: &Entity<TerminalView>,
    vcx: &mut VisualTestContext,
    bytes: &[u8],
    pieces: &[usize],
) {
    let mut at = 0;
    for n in pieces.iter().copied().cycle() {
        if at >= bytes.len() {
            break;
        }
        let end = (at + n).min(bytes.len());
        vcx.update(|_, cx| view.update(cx, |v, cx| v.feed(&bytes[at..end], cx)));
        at = end;
    }
    vcx.run_until_parked();
    vcx.executor().advance_clock(Duration::from_secs(1));
    vcx.run_until_parked();
}

#[gpui::test]
fn real_recordings_replay_as_a_bare_terminal_shows_them(cx: &mut TestAppContext) {
    for rec in recordings() {
        let (view, mut vcx) = window(cx, Sizing::Recorded(None));
        replay(&view, &mut vcx, &rec.bytes, &rec.reads);
        let (want, replies) = bare(&rec.bytes);
        vcx.read(|cx| {
            let grid = view.read(cx).grid();
            assert_eq!(grid.screen_text(), screen_text(&want), "{}", rec.name);
            assert_eq!(cells(grid.term()), cells(&want), "{}", rec.name);
            // Each reply the program asked for was raised and dropped: none can leave the view.
            assert_eq!(grid.swallowed(), replies, "{}", rec.name);
        });
        let text = vcx.read(|cx| view.read(cx).grid().screen_text().join("\n"));
        assert!(!text.trim().is_empty(), "{} replayed to nothing", rec.name);
    }
    // Both programs ask their terminal questions, which a bare replay would answer.
    let claude = recordings().remove(0);
    assert!(bare(&claude.bytes).1 > 0);
}

#[gpui::test]
fn the_same_bytes_in_other_pieces_give_the_same_grid(cx: &mut TestAppContext) {
    for rec in recordings().into_iter().take(2) {
        let mut seen = Vec::new();
        for pieces in [vec![1], vec![3, 7], vec![64], vec![4096], rec.reads.clone()] {
            let (view, mut vcx) = window(cx, Sizing::Recorded(None));
            replay(&view, &mut vcx, &rec.bytes, &pieces);
            seen.push(vcx.read(|cx| cells(view.read(cx).grid().term())));
        }
        assert!(seen.windows(2).all(|w| w[0] == w[1]), "{}", rec.name);
    }
}

#[gpui::test]
fn a_change_rebuilds_only_its_lines(cx: &mut TestAppContext) {
    let rec = recordings().remove(0);
    let (view, mut vcx) = window(cx, Sizing::Recorded(None));
    replay(&view, &mut vcx, &rec.bytes, &rec.reads);
    let before = vcx.read(|cx| view.read(cx).stats());
    assert!(before.frames > 0 && before.rows_built >= 40, "{before:?}");
    // One line written somewhere on the screen.
    replay(&view, &mut vcx, b"\x1b[12;3Hone line", &[64]);
    let after = vcx.read(|cx| view.read(cx).stats());
    assert_eq!(after.renders, before.renders + 1, "{before:?} {after:?}");
    // The line written, and the cursor's line before and after.
    assert!(
        after.rows_built - before.rows_built <= 3,
        "{before:?} {after:?}"
    );
    // Nothing fed, nothing drawn.
    vcx.run_until_parked();
    assert_eq!(vcx.read(|cx| view.read(cx).stats()), after);
}

/// Two terminals side by side, each a cached view.
struct Two {
    a: Entity<TerminalView>,
    b: Entity<TerminalView>,
}

impl Render for Two {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let style = || StyleRefinement::default().w(px(500.)).h(px(400.));
        div()
            .flex()
            .child(self.a.clone().cached(style()))
            .child(self.b.clone().cached(style()))
    }
}

#[gpui::test]
fn output_in_one_terminal_leaves_another_alone(cx: &mut TestAppContext) {
    let (two, vcx) = cx.add_window_view(|_, cx| Two {
        a: cx.new(|cx| TerminalView::new(Sizing::Fit, 80, 24, cx)),
        b: cx.new(|cx| TerminalView::new(Sizing::Fit, 80, 24, cx)),
    });
    let mut vcx = vcx.clone();
    let (a, b) = vcx.read(|cx| (two.read(cx).a.clone(), two.read(cx).b.clone()));
    vcx.run_until_parked();
    let quiet = vcx.read(|cx| b.read(cx).stats());
    for i in 0..20 {
        replay(&a, &mut vcx, format!("line {i}\r\n").as_bytes(), &[64]);
    }
    assert_eq!(vcx.read(|cx| b.read(cx).stats()), quiet);
    assert!(vcx.read(|cx| a.read(cx).stats().renders) > 20);
}

/// Each pane size the view announces, in order.
fn announced(
    view: &Entity<TerminalView>,
    vcx: &mut VisualTestContext,
) -> (Rc<RefCell<Vec<PaneCells>>>, gpui::Subscription) {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let keep = Rc::clone(&seen);
    let subscription = vcx.update(|_, cx| {
        cx.subscribe(view, move |_, cells: &PaneCells, _| {
            keep.borrow_mut().push(*cells)
        })
    });
    (seen, subscription)
}

/// Lets a pane size settle: past [`SETTLE`] on the test clock.
fn settle(vcx: &mut VisualTestContext) {
    vcx.run_until_parked();
    vcx.executor()
        .advance_clock(SETTLE + Duration::from_millis(10));
    vcx.run_until_parked();
}

#[gpui::test]
fn the_view_asks_for_its_panes_size_in_cells_once_and_again_only_when_it_changes(
    cx: &mut TestAppContext,
) {
    let (view, mut vcx) = window(cx, Sizing::Recorded(None));
    let (seen, _keep) = announced(&view, &mut vcx);
    vcx.simulate_resize(size(px(1000.), px(600.)));
    vcx.run_until_parked();
    assert!(seen.borrow().is_empty(), "announced before the size held");
    settle(&mut vcx);
    let first = vcx.read(|cx| view.read(cx).pane()).unwrap();
    assert_eq!(*seen.borrow(), [first]);
    // The cells the pane holds at the normal font: as many as fit, inside the padding.
    let cell = vcx
        .read(|cx| {
            view.read(cx)
                .cell_center(0, 1)
                .zip(view.read(cx).cell_center(1, 0))
        })
        .map(|(right, below)| {
            let origin = vcx.read(|cx| view.read(cx).cell_center(0, 0)).unwrap();
            (right.x - origin.x, below.y - origin.y)
        })
        .unwrap();
    let fits = |room: f32, cell: gpui::Pixels| (px(room - 16.) / cell).floor() as u16;
    assert_eq!(first.cols, fits(1000., cell.0), "{first:?}");
    assert_eq!(first.rows, fits(600., cell.1), "{first:?}");
    assert_eq!(vcx.read(|cx| view.read(cx).font_size()), Some(FONT));

    // Frames and time without a change announce nothing more.
    for _ in 0..3 {
        vcx.update(|window, _| window.refresh());
        settle(&mut vcx);
    }
    assert_eq!(seen.borrow().len(), 1);

    // A window edge dragged through several sizes announces only where it stops.
    for width in [950., 900., 850., 800.] {
        vcx.simulate_resize(size(px(width), px(500.)));
        vcx.run_until_parked();
    }
    settle(&mut vcx);
    let stopped = vcx.read(|cx| view.read(cx).pane()).unwrap();
    assert_eq!(*seen.borrow(), [first, stopped]);
    assert!(stopped.cols < first.cols && stopped.rows < first.rows);

    // A pixel less that is not a cell less announces nothing.
    vcx.simulate_resize(size(px(799.), px(499.)));
    settle(&mut vcx);
    assert_eq!(vcx.read(|cx| view.read(cx).pane()), Some(stopped));
    assert_eq!(seen.borrow().len(), 2, "{:?} cell {cell:?}", seen.borrow());
    // Changed and changed back before it held: nothing either.
    vcx.simulate_resize(size(px(600.), px(400.)));
    vcx.run_until_parked();
    vcx.simulate_resize(size(px(800.), px(500.)));
    settle(&mut vcx);
    assert_eq!(seen.borrow().len(), 2);
}

#[gpui::test]
fn a_recorded_screen_is_shown_whole_and_moved_sideways_when_wider_than_the_room(
    cx: &mut TestAppContext,
) {
    // A driver that has ended cannot redraw at the room's size: its screen stays as recorded.
    let (view, mut vcx) = window(cx, Sizing::Recorded(None));
    let rec = recordings().remove(0);
    replay(&view, &mut vcx, &rec.bytes, &rec.reads);
    vcx.simulate_resize(size(px(500.), px(300.)));
    vcx.run_until_parked();
    assert_eq!(vcx.read(|cx| view.read(cx).font_size()), Some(FONT));
    assert_eq!(
        vcx.read(|cx| view.read(cx).grid().size()),
        Size {
            cols: 120,
            rows: 40
        }
    );
    // Unshrunk and uncut: the view is as tall as its scrollback and screen, from its top, and
    // the stream around it scrolls over what the room does not hold.
    let lines = vcx.read(|cx| view.read(cx).lines());
    let history = vcx.read(|cx| view.read(cx).grid().history());
    assert_eq!(lines, history + 40);
    let first = vcx.read(|cx| view.read(cx).cell_center(0, 0)).unwrap();
    let second = vcx.read(|cx| view.read(cx).cell_center(1, 0)).unwrap();
    let cell = second.y - first.y;
    assert_eq!(first.y, px(8.) + cell / 2.);
    let height = vcx.update(|window, cx| view.update(cx, |v, _| v.height(window)));
    assert_eq!(height, cell * lines as f32 + px(16.));
    assert_eq!(vcx.read(|cx| view.read(cx).panned()), Some(px(0.)));

    // The wheel up and down is the stream's: the screen does not move under it.
    vcx.simulate_event(ScrollEvent {
        position: first,
        delta: ScrollDelta::Lines(point(0., 5.)),
        ..Default::default()
    });
    vcx.run_until_parked();
    assert_eq!(vcx.read(|cx| view.read(cx).cell_center(0, 0)), Some(first));

    // Sideways it moves the room over the screen, no further than its right edge.
    vcx.simulate_event(ScrollEvent {
        position: first,
        delta: ScrollDelta::Pixels(point(px(-10_000.), px(0.))),
        ..Default::default()
    });
    vcx.run_until_parked();
    let moved = vcx.read(|cx| view.read(cx).panned()).unwrap();
    assert!(moved > px(0.), "{moved:?}");
    let pane = vcx.update(|window, _| window.viewport_size());
    let right = vcx.read(|cx| view.read(cx).cell_center(0, 119)).unwrap();
    assert!(
        right.x < pane.width && right.x > pane.width - px(20.),
        "the last column is in view: {right:?}"
    );
}

#[gpui::test]
fn every_line_of_a_log_is_shown_and_one_in_its_scrollback_is_copied(cx: &mut TestAppContext) {
    let (view, mut vcx) = window(cx, Sizing::Fit);
    let text: String = (0..200)
        .map(|i| format!("line {i} of the log\r\n"))
        .collect();
    replay(&view, &mut vcx, text.as_bytes(), &[512]);
    let rows = vcx.read(|cx| view.read(cx).grid().size().rows);
    let last = vcx.read(|cx| view.read(cx).grid().screen_text());
    assert_eq!(last[rows - 2], "line 199 of the log");
    // The scrollback and the screen down to the last line written, and nothing under it.
    assert_eq!(vcx.read(|cx| view.read(cx).lines()), 200);

    // "line 12" is in the scrollback: select "12 of" and copy it.
    // A press on a cell's left half starts the selection with that cell.
    let from = vcx.read(|cx| view.read(cx).cell_center(12, 5)).unwrap() - point(px(2.), px(0.));
    let to = vcx.read(|cx| view.read(cx).cell_center(12, 9)).unwrap();
    vcx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    vcx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    // The platform's own copy key: Cmd on macOS, Ctrl elsewhere.
    vcx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    });
    let copied = vcx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(copied.as_deref(), Some("12 of"));
}

#[gpui::test]
fn only_the_lines_the_room_shows_are_built(cx: &mut TestAppContext) {
    let (view, mut vcx) = window(cx, Sizing::Fit);
    vcx.simulate_resize(size(px(800.), px(300.)));
    let text: String = (0..2_000).map(|i| format!("line {i}\r\n")).collect();
    replay(&view, &mut vcx, text.as_bytes(), &[4096]);
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    let cell = vcx.read(|cx| {
        let v = view.read(cx);
        v.cell_center(1, 0).unwrap().y - v.cell_center(0, 0).unwrap().y
    });
    let room = (px(300.) / cell).ceil() as usize + 1;
    let before = vcx.read(|cx| view.read(cx).stats());
    assert_eq!(vcx.read(|cx| view.read(cx).lines()), 2_000);
    // A frame after the log was written builds what is on view, not the two thousand lines.
    replay(&view, &mut vcx, b"one more\r\n", &[64]);
    let after = vcx.read(|cx| view.read(cx).stats());
    assert!(after.rows_built > before.rows_built, "{before:?} {after:?}");
    assert!(
        after.rows_built - before.rows_built <= room,
        "{before:?} {after:?} room {room}"
    );
}

#[gpui::test]
fn a_log_rewraps_to_the_pane_and_keeps_its_top(cx: &mut TestAppContext) {
    let (view, mut vcx) = window(cx, Sizing::Fit);
    let long = "word ".repeat(40);
    let text = format!("first line\r\n{long}\r\nshort\r\n{long}\r\nlast\r\n");
    replay(&view, &mut vcx, text.as_bytes(), &[4096]);
    for width in [700., 400., 900.] {
        vcx.simulate_resize(size(px(width), px(500.)));
        vcx.run_until_parked();
        let shown = vcx.read(|cx| view.read(cx).grid().screen_text());
        assert_eq!(shown[0], "first line", "at {width}px: {shown:?}");
        assert_eq!(vcx.read(|cx| view.read(cx).grid().history()), 0);
        let all = vcx.read(|cx| view.read(cx).grid().all_text());
        assert!(
            all.contains(long.trim_end()) && all.contains("last"),
            "{all}"
        );
    }
}

/// A real program's terminal as the daemon recorded it, each resize included: Claude Code 2.1.325
/// or Codex 0.167.1 on the fake provider, over three turns at several sizes, ending at 70x20 with
/// its box at the bottom. The client's rule is checked on the same programs' screens.
fn recorded_terminal(program: &str) -> Vec<x100_core::terminal::Chunk> {
    let path = format!(
        "{}/../x100-client/tests/data/screens/{program}-ended-70x20.jsonl",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path)
        .expect("a recorded terminal")
        .lines()
        .map(|l| serde_json::from_str(l).expect("a chunk"))
        .collect()
}

#[gpui::test]
fn a_programs_input_box_is_not_drawn_and_its_rows_are_asked_for_on_top_of_the_pane(
    cx: &mut TestAppContext,
) {
    use x100_client::chrome::Chrome;
    use x100_core::terminal::ChunkKind;
    for (program, chrome, hint) in [
        ("claude", Chrome::ClaudeCode, "paste again to expand"),
        ("codex", Chrome::Codex, "for shortcuts"),
    ] {
        let (view, vcx) = cx.add_window_view(|_, cx| {
            TerminalView::new(Sizing::Recorded(Some(chrome)), 100, 40, cx)
        });
        let mut vcx = vcx.clone();
        let (seen, _keep) = announced(&view, &mut vcx);
        for chunk in recorded_terminal(program) {
            vcx.update(|_, cx| {
                view.update(cx, |v, cx| match chunk.what {
                    ChunkKind::Resize { cols, rows } => v.resize(cols.into(), rows.into(), cx),
                    ChunkKind::Output { bytes } => v.feed(&bytes.0, cx),
                })
            });
        }
        vcx.simulate_resize(size(px(800.), px(500.)));
        vcx.executor().advance_clock(Duration::from_secs(1));
        settle(&mut vcx);

        // The screen holds the box; the pane draws the 15 rows above it.
        let screen = vcx.read(|cx| view.read(cx).grid().screen_text());
        assert_eq!(screen.len(), 20, "{program}");
        assert!(screen.iter().any(|r| r.contains(hint)), "{program}");
        let shown = vcx.read(|cx| view.read(cx).shown_text());
        assert_eq!(vcx.read(|cx| view.read(cx).chrome_rows()), 5, "{program}");
        assert_eq!(shown, screen[..15], "{program}");
        assert!(!shown.iter().any(|r| r.contains(hint)), "{program}");

        // The program is asked for the rows the pane holds and its box's rows under them.
        let cell = vcx.read(|cx| {
            let v = view.read(cx);
            v.cell_center(1, 0).unwrap().y - v.cell_center(0, 0).unwrap().y
        });
        let pane = vcx.read(|cx| view.read(cx).pane()).unwrap();
        assert_eq!(pane.rows, (px(500. - 16.) / cell).floor() as u16 + 5);
        assert_eq!(*seen.borrow(), [pane], "{program}");

        // The view ends under the row above the box, its scrollback above the screen.
        let history = vcx.read(|cx| view.read(cx).grid().history());
        assert_eq!(
            vcx.read(|cx| view.read(cx).lines()),
            history + 15,
            "{program}"
        );
        let height = vcx.update(|window, cx| view.update(cx, |v, _| v.height(window)));
        vcx.simulate_resize(size(px(800.), height + px(40.)));
        vcx.run_until_parked();
        let last = vcx
            .read(|cx| view.read(cx).cell_center(history + 14, 0))
            .unwrap();
        assert!(
            last.y < height && last.y > height - px(8.) - cell,
            "{program}: {last:?} in {height:?}"
        );

        // A selection dragged into the padding under the last row, where the box's first row
        // would be, stops at that row: the box is never copied.
        let from = vcx
            .read(|cx| view.read(cx).cell_center(history + 13, 0))
            .unwrap()
            - point(px(2.), px(0.));
        let below = point(px(400.), height - px(1.));
        assert!(
            below.y > last.y + cell / 2.,
            "{program}: below the last row"
        );
        vcx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        vcx.simulate_mouse_move(below, Some(MouseButton::Left), Modifiers::none());
        vcx.simulate_mouse_up(below, MouseButton::Left, Modifiers::none());
        let selected = vcx
            .read(|cx| view.read(cx).selected_text())
            .unwrap_or_default();
        let expected = screen[13..15]
            .iter()
            .map(|r| r.trim_end())
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(selected.trim_end(), expected.trim_end(), "{program}");
    }
}

#[gpui::test]
fn a_screen_whose_bottom_is_not_the_box_is_drawn_whole(cx: &mut TestAppContext) {
    use x100_client::chrome::Chrome;
    let (view, vcx) = cx.add_window_view(|_, cx| {
        TerminalView::new(Sizing::Recorded(Some(Chrome::ClaudeCode)), 60, 8, cx)
    });
    let mut vcx = vcx.clone();
    let rule = "─".repeat(60);
    let text = format!(
        "{rule}\r\n❯ quoted\r\n{rule}\r\n\r\n● output\r\n  more\r\n  and more\r\n  the end"
    );
    replay(&view, &mut vcx, text.as_bytes(), &[4096]);
    let screen = vcx.read(|cx| view.read(cx).grid().screen_text());
    assert_eq!(vcx.read(|cx| view.read(cx).chrome_rows()), 0);
    assert_eq!(vcx.read(|cx| view.read(cx).shown_text()), screen);
}
