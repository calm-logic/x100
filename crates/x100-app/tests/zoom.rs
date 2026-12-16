mod common;

use common::*;
use x100_app::zoom::{self, Zoom};

fn keys(what: &str) -> String {
    let held = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    format!("{held}-{what}")
}

#[test]
fn zoom_steps_within_its_bounds_scales_the_layout_and_is_remembered() {
    let mut run = Run::start();
    let client = run.client();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("x100").join("zoom");
    run.cx
        .update(|cx| zoom::remember(cx, Zoom::at(file.clone())));
    let (_window, mut vcx) = run.open(client.clone());
    let row = "project-source-New project";
    pump_until(&mut vcx, "the picker is drawn", |vcx| {
        bounds(vcx, row).is_some()
    });
    assert_eq!(zoom::level(), 1.1);
    let at_default = bounds(&mut vcx, row).unwrap().size;
    vcx.simulate_keystrokes(&keys("-"));
    pump(&mut vcx);
    assert_eq!(zoom::level(), 1.0);
    let at_one = bounds(&mut vcx, row).unwrap().size;
    let saved = || std::fs::read_to_string(&file).unwrap().trim().to_owned();

    vcx.simulate_keystrokes(&keys("="));
    pump(&mut vcx);
    assert_eq!(zoom::level(), 1.1);
    assert_eq!(saved(), "1.1");
    assert_eq!(bounds(&mut vcx, row).unwrap().size, at_default);
    assert!(at_default.height > at_one.height);
    for _ in 0..3 {
        vcx.simulate_keystrokes(&keys("+"));
    }
    pump(&mut vcx);
    assert_eq!(zoom::level(), 1.75);
    vcx.simulate_keystrokes(&keys("-"));
    pump(&mut vcx);
    assert_eq!(zoom::level(), 1.5);
    let at_half_again = bounds(&mut vcx, row).unwrap().size;
    let ratio = at_half_again.height / at_one.height;
    assert!(
        (1.4..=1.6).contains(&ratio),
        "{at_one:?} at 100% and {at_half_again:?} at 150%"
    );
    assert!(at_half_again.width >= at_one.width);

    for _ in 0..12 {
        vcx.simulate_keystrokes(&keys("="));
    }
    pump(&mut vcx);
    assert_eq!(zoom::level(), 2.0);
    for _ in 0..20 {
        vcx.simulate_keystrokes(&keys("-"));
    }
    pump(&mut vcx);
    assert_eq!(zoom::level(), 0.5);
    assert_eq!(saved(), "0.5");
    vcx.simulate_keystrokes(&keys("0"));
    pump(&mut vcx);
    assert_eq!(zoom::level(), 1.1);
    assert_eq!(saved(), "1.1");
    assert_eq!(bounds(&mut vcx, row).unwrap().size, at_default);

    std::fs::write(&file, "1.5\n").unwrap();
    vcx.update(|_, cx| zoom::remember(cx, Zoom::at(file.clone())));
    pump(&mut vcx);
    assert_eq!(zoom::level(), 1.5);
    assert_eq!(bounds(&mut vcx, row).unwrap().size, at_half_again);
}
