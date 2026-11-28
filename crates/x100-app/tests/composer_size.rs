//! The box the builder writes in can be made taller: the button at its top right maximizes it and
//! brings it back, and dragging its top edge sizes it.

mod common;

use common::*;
use gpui::{Modifiers, MouseButton, VisualTestContext, point, px};

#[test]
fn the_composer_maximizes_restores_and_follows_a_drag_of_its_top_edge() {
    let mut run = Run::start();
    let client = run.client();
    let (_window, mut vcx) = run.open(client);
    pump_until(&mut vcx, "composer is drawn", |vcx| {
        bounds(vcx, "composer-input").is_some()
    });
    let height = |vcx: &mut VisualTestContext| {
        f32::from(bounds(vcx, "composer-input").expect("composer").size.height)
    };
    let fitted = height(&mut vcx);

    click(&mut vcx, "composer-maximize");
    let maximized = height(&mut vcx);
    assert!(
        maximized > fitted + 200.,
        "maximized is taller: {fitted} then {maximized}"
    );

    click(&mut vcx, "composer-maximize");
    assert_eq!(height(&mut vcx), fitted, "restored to the size of its text");

    let edge = bounds(&mut vcx, "composer-resize")
        .expect("top edge")
        .center();
    let up = point(edge.x, edge.y - px(150.));
    vcx.simulate_mouse_down(edge, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(up, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_up(up, MouseButton::Left, Modifiers::none());
    pump(&mut vcx);
    let dragged = height(&mut vcx);
    assert!(
        (dragged - (fitted + 150.)).abs() < 2.,
        "dragging the top edge up 150px makes it 150px taller: {fitted} then {dragged}"
    );
}
