mod common;

use std::collections::BTreeSet;

use common::open::{Open, settled};
use common::*;
use x100_client::team_view::{RunNode, tree};

fn worker(o: &Open) -> RunNode {
    tree(&o.state(), &BTreeSet::new())
        .into_iter()
        .rev()
        .find(|n| n.depth >= 2)
        .expect("a worker")
}

fn select(o: &mut Open, node: &RunNode) {
    click(&mut o.vcx, leak(format!("run-{}", node.run)));
    pump_until(&mut o.vcx, "the run is open beside the tree", |vcx| {
        bounds(vcx, "thread-input").is_some() && bounds(vcx, "run-dismiss").is_some()
    });
}

fn selected(o: &Open) -> bool {
    let agents = o.agents();
    o.vcx.read(|cx| agents.read(cx).opened(cx).is_some())
}

#[test]
fn the_x_on_an_open_run_shows_every_run_at_full_width_and_keeps_the_unsent_message() {
    let mut o = settled();
    let node = worker(&o);
    let label = leak(format!("node-{}", node.run));
    let panel = bounds(&mut o.vcx, "main-panel").unwrap();
    let whole = bounds(&mut o.vcx, "agents-tree").unwrap();
    assert_eq!(whole.size.width, panel.size.width);
    assert!(bounds(&mut o.vcx, "agents-hint").is_none());
    let room = bounds(&mut o.vcx, label).unwrap().size.width;

    select(&mut o, &node);
    let beside = bounds(&mut o.vcx, "agents-tree").unwrap();
    assert!(beside.size.width < whole.size.width / 2.);
    assert!(bounds(&mut o.vcx, label).unwrap().size.width < room);
    let header = bounds(&mut o.vcx, "thread-header").unwrap();
    let close = bounds(&mut o.vcx, "run-dismiss").unwrap();
    assert!(header.contains(&close.center()), "{header:?} {close:?}");
    icon_with_tip(&mut o.vcx, "run-dismiss", "Back to every run");

    click(&mut o.vcx, "thread-input");
    o.vcx.simulate_input("Half a thought");
    click(&mut o.vcx, "run-dismiss");
    assert!(!selected(&o));
    assert_eq!(bounds(&mut o.vcx, "agents-tree").unwrap(), whole);

    select(&mut o, &node);
    let agents = o.agents();
    let draft = o
        .vcx
        .read(|cx| agents.read(cx).run().unwrap().read(cx).draft(cx));
    assert_eq!(draft, "Half a thought");
}

#[test]
fn escape_unselects_the_run_unless_a_message_is_being_written() {
    let mut o = settled();
    let node = worker(&o);
    select(&mut o, &node);
    o.vcx.simulate_keystrokes("escape");
    pump(&mut o.vcx);
    assert!(!selected(&o), "nothing has the focus");

    select(&mut o, &node);
    click(&mut o.vcx, "thread-input");
    o.vcx.simulate_input("x");
    o.vcx.simulate_keystrokes("escape");
    pump(&mut o.vcx);
    assert!(selected(&o), "a message is being written");
    o.vcx.simulate_keystrokes("backspace escape");
    pump(&mut o.vcx);
    assert!(!selected(&o), "the message box is empty");

    select(&mut o, &node);
    click(&mut o.vcx, "composer-input");
    o.vcx.simulate_keystrokes("escape");
    pump(&mut o.vcx);
    assert!(selected(&o), "the lead's message box has the focus");
}
