//! Browser-style app zoom is global, including while a text input owns focus.

use gpui::{
    Context, Entity, Modifiers, Render, TestAppContext, VisualTestContext, Window, div, prelude::*,
};
use x100_app::input::TextInput;

struct Harness {
    input: Entity<TextInput>,
}

impl Render for Harness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        x100_app::select::scope(
            div().size_full().p(x100_app::theme::px(20.)).child(
                div()
                    .debug_selector(|| "zoom-input".into())
                    .w(x100_app::theme::px(400.))
                    .child(self.input.clone()),
            ),
        )
    }
}

fn primary_key(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("cmd-{key}")
    } else {
        format!("ctrl-{key}")
    }
}

fn percent(cx: &mut VisualTestContext) -> u16 {
    cx.read(|cx| cx.global::<x100_app::zoom::State>().level().percent())
}

#[test]
fn shortcuts_are_global_consumed_and_persist_across_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("zoom");
    let mut cx = TestAppContext::single();
    cx.update(|cx| {
        x100_app::input::bind_keys(cx);
        x100_app::zoom::install_at(cx, path.clone());
    });
    let (harness, vcx) = cx.add_window_view(|_, cx| {
        let input = cx.new(|cx| TextInput::new("Type here", false, cx));
        Harness { input }
    });
    let input = vcx.read(|cx| harness.read(cx).input.clone());
    vcx.run_until_parked();

    let bounds = vcx.debug_bounds("zoom-input").expect("zoom input drawn");
    let base_width = f32::from(bounds.size.width);
    vcx.simulate_click(bounds.center(), Modifiers::none());
    vcx.simulate_input("a");
    assert_eq!(vcx.read(|cx| input.read(cx).text().to_owned()), "a");

    // All three ordinary forms are global. The focused input keeps only the actual typed letter.
    vcx.simulate_keystrokes(&primary_key("="));
    assert_eq!(percent(vcx), 110);
    assert!(
        f32::from(vcx.debug_bounds("zoom-input").unwrap().size.width) > base_width,
        "layout lengths scale with the zoom level"
    );
    vcx.simulate_keystrokes(&primary_key("shift-="));
    assert_eq!(percent(vcx), 120);
    vcx.simulate_keystrokes(&primary_key("add"));
    assert_eq!(percent(vcx), 130);
    assert_eq!(vcx.read(|cx| input.read(cx).text().to_owned()), "a");

    // Keypad minus and zero are handled before the input too.
    vcx.simulate_keystrokes(&primary_key("subtract"));
    assert_eq!(percent(vcx), 120);
    vcx.simulate_keystrokes(&primary_key("0"));
    assert_eq!(percent(vcx), 100);

    // Repeated actions clamp at the product limits, then reset.
    for _ in 0..8 {
        vcx.simulate_keystrokes(&primary_key("-"));
    }
    assert_eq!(percent(vcx), 70);
    for _ in 0..14 {
        vcx.simulate_keystrokes(&primary_key("+"));
    }
    assert_eq!(percent(vcx), 200);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "200");

    // Reinstalling the app controller is the same load path used by a reopened app.
    vcx.update(|_, cx| x100_app::zoom::install_at(cx, path));
    assert_eq!(percent(vcx), 200);
}

#[test]
fn level_math_clamps_and_reset_is_exact() {
    use x100_app::zoom::{Action, Level, MAX_PERCENT, MIN_PERCENT};

    assert_eq!(
        Level::new(MIN_PERCENT).apply(Action::Out).percent(),
        MIN_PERCENT
    );
    assert_eq!(
        Level::new(MAX_PERCENT).apply(Action::In).percent(),
        MAX_PERCENT
    );
    assert_eq!(Level::new(170).apply(Action::Reset).percent(), 100);
}
