use gpui::{KeyUpEvent, Keystroke, Modifiers, TestAppContext, VisualTestContext};

use super::*;

#[derive(Default)]
struct Menu {
    is_open: bool,
    chosen: Vec<usize>,
}

impl Render for Menu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let items = (0..2)
            .map(|i| {
                dropdown_option(
                    ("way", i),
                    format!("way-{i}"),
                    format!("Way {i}"),
                    false,
                    cx.listener(move |this, _, _, cx| {
                        this.chosen.push(i);
                        this.is_open = false;
                        cx.notify();
                    }),
                )
            })
            .collect();
        dropdown(
            "ways",
            "ways".into(),
            "Not connected",
            135.,
            self.is_open,
            cx.listener(|this, open: &bool, _, cx| {
                this.is_open = *open;
                cx.notify();
            }),
            items,
        )
    }
}

fn press(vcx: &mut VisualTestContext, key: &'static str) {
    vcx.simulate_keystrokes(key);
    vcx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse(key).unwrap(),
    });
    vcx.run_until_parked();
}

#[test]
fn a_dropdown_opens_moves_chooses_and_closes_from_the_keyboard() {
    let mut cx = TestAppContext::single();
    cx.update(crate::init);
    let window = cx.add_window(|_, _| Menu::default());
    let menu = window.root(&mut cx).unwrap();
    let mut vcx = VisualTestContext::from_window(window.into(), &cx);
    let is_open = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        let drawn = vcx.debug_bounds("way-0").is_some();
        assert_eq!(menu.read_with(vcx, |m, _| m.is_open), drawn);
        drawn
    };
    assert!(!is_open(&mut vcx));
    vcx.update(|window, cx| window.focus_next(cx));

    press(&mut vcx, "enter");
    assert!(is_open(&mut vcx));
    press(&mut vcx, "enter");
    assert!(!is_open(&mut vcx));
    assert_eq!(menu.read_with(&vcx, |m, _| m.chosen.clone()), [0]);

    press(&mut vcx, "space");
    assert!(is_open(&mut vcx), "choosing gives the focus back");
    press(&mut vcx, "down");
    press(&mut vcx, "enter");
    assert!(!is_open(&mut vcx));
    assert_eq!(menu.read_with(&vcx, |m, _| m.chosen.clone()), [0, 1]);

    press(&mut vcx, "enter");
    assert!(is_open(&mut vcx));
    press(&mut vcx, "escape");
    assert!(!is_open(&mut vcx));
    press(&mut vcx, "enter");
    assert!(is_open(&mut vcx), "Escape gives the focus back");
    press(&mut vcx, "escape");
    vcx.update(|window, cx| window.blur(cx));

    let trigger = vcx.debug_bounds("ways").unwrap().center();
    vcx.simulate_click(trigger, Modifiers::default());
    assert!(is_open(&mut vcx));
    press(&mut vcx, "down");
    press(&mut vcx, "enter");
    assert!(!is_open(&mut vcx));
    assert_eq!(menu.read_with(&vcx, |m, _| m.chosen.clone()), [0, 1, 1]);
    vcx.simulate_click(trigger, Modifiers::default());
    assert!(is_open(&mut vcx));
    press(&mut vcx, "escape");
    assert!(!is_open(&mut vcx), "Escape closes a menu opened by a click");
}
