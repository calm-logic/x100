mod common;

use common::open::{Open, settled};
use common::*;
use gpui::Entity;
use x100_app::agents::{ItemShown, RunView};
use x100_app::chat::ProviderGroup;
use x100_app::face::Face;
use x100_app::tabs::saved::TabsFolder;
use x100_app::tabs::{self, Item, Tab, TabId};
use x100_app::theme;
use x100_core::id::AgentId;
use x100_core::run::Lease;
use x100_core::thread::{ItemBody, NewThreadItem, SubEnd, ThreadKey};

fn workers(o: &Open) -> Vec<ThreadKey> {
    let p = o.state();
    p.run_rows()
        .iter()
        .filter(|r| !p.is_lead(r.run.agent))
        .map(|r| ThreadKey::run(r.run.agent, r.run.id))
        .collect()
}

fn open_run(o: &mut Open, key: &ThreadKey) -> Entity<RunView> {
    o.follow(tabs::Open::Run(key.clone()));
    pump_until(&mut o.vcx, "the run is drawn in its tab", |vcx| {
        bounds(vcx, "thread-list-run").is_some() && bounds(vcx, "thread-input").is_some()
    });
    assert_eq!(o.item(), Some(Item::Run(key.clone())));
    o.view()
}

fn write(o: &mut Open, text: &str) {
    click(&mut o.vcx, "thread-input");
    o.vcx.simulate_input(text);
    pump(&mut o.vcx);
}

fn draft(o: &Open, view: &Entity<RunView>) -> String {
    view.read_with(&o.vcx, |run, cx| run.draft(cx))
}

fn items(o: &Open, view: &Entity<RunView>) -> Vec<ItemShown> {
    let pane = view.read_with(&o.vcx, |run, _| run.pane().clone());
    pane.read_with(&o.vcx, |pane, cx| pane.items_shown(cx))
}

fn runs(keys: &[ThreadKey]) -> Vec<Item> {
    keys.iter().cloned().map(Item::Run).collect()
}

fn close_shown(o: &mut Open) {
    let main = o.main();
    let Some(TabId::Item(n)) = o.vcx.read(|cx| main.read(cx).strip().shown()) else {
        panic!("a run's tab is shown");
    };
    click(&mut o.vcx, leak(format!("tab-item-{n}-close")));
}

#[test]
fn any_number_of_runs_stay_open_each_as_it_was_left() {
    let mut o = settled();
    let keys = workers(&o);
    assert!(keys.len() >= 3, "{keys:?}");
    let keys = &keys[..3];
    let mut left = Vec::new();
    for (n, key) in keys.iter().enumerate() {
        let view = open_run(&mut o, key);
        let panel = bounds(&mut o.vcx, "main-panel").unwrap();
        let header = bounds(&mut o.vcx, "thread-header").unwrap();
        assert_eq!(
            (header.left(), header.size.width),
            (panel.left(), panel.size.width),
            "the run has the whole panel"
        );
        let pane = view.read_with(&o.vcx, |run, _| run.pane().clone());
        pump_until(&mut o.vcx, "the run's thread has arrived", |vcx| {
            vcx.read(|cx| !pane.read(cx).items_shown(cx).is_empty())
        });
        open_folds(&mut o.vcx, &pane);
        write(&mut o, &format!("Draft {n}"));
        left.push((view.entity_id(), items(&o, &view)));
    }
    assert_eq!(o.items(), runs(keys));

    for (n, key) in keys.iter().enumerate() {
        let view = open_run(&mut o, key);
        assert_eq!(
            (view.entity_id(), items(&o, &view)),
            left[n],
            "its folds are as they were"
        );
        assert_eq!(draft(&o, &view), format!("Draft {n}"));
    }
    assert_eq!(o.items(), runs(keys), "each run has one tab");
}

#[test]
fn closing_a_run_shows_the_one_beside_it_and_keeps_the_unsent_message() {
    let mut o = settled();
    let keys = workers(&o);
    let (first, second) = (&keys[0], &keys[1]);
    open_run(&mut o, first);
    open_run(&mut o, second);
    write(&mut o, "Half a thought");
    close_shown(&mut o);
    assert_eq!(o.items(), runs(&keys[..1]));
    assert_eq!(o.item(), Some(Item::Run(first.clone())));
    assert_eq!(draft(&o, &o.view()), "", "the message is the other run's");

    let again = open_run(&mut o, second);
    assert_eq!(draft(&o, &again), "Half a thought");
}

#[test]
fn escape_leaves_a_run_open_and_its_message_unsent() {
    let mut o = settled();
    let key = workers(&o).remove(0);
    let view = open_run(&mut o, &key);
    for (focus, typed) in [
        (None, ""),
        (Some("thread-input"), "x"),
        (Some("composer-input"), "x"),
    ] {
        match focus {
            Some("thread-input") => write(&mut o, typed),
            Some(other) => click(&mut o.vcx, other),
            None => {
                o.vcx.update(|window, cx| window.blur(cx));
            }
        }
        o.vcx.simulate_keystrokes("escape");
        pump(&mut o.vcx);
        assert_eq!(o.item(), Some(Item::Run(key.clone())), "{focus:?}");
        assert_eq!(draft(&o, &view), typed, "{focus:?}");
    }
}

#[test]
fn the_leads_run_is_one_press_away_whatever_tab_is_shown() {
    let mut o = settled();
    let p = o.state();
    let lead = p.project().unwrap().lead;
    let key = ThreadKey::run(lead, p.latest_run(lead).unwrap().run.id);
    let button = bounds(&mut o.vcx, "lead-run").expect("the lead has a run");
    let pause = bounds(&mut o.vcx, "pause").unwrap();
    let strip = bounds(&mut o.vcx, "tab-strip").unwrap();
    assert!(strip.right() <= button.left() && button.right() <= pause.left());
    icon_with_tip(&mut o.vcx, "lead-run", "Lead's run and raw terminal");
    for tab in ["tab-Tasks", "tab-Usage"] {
        click(&mut o.vcx, tab);
        click(&mut o.vcx, "lead-run");
        assert_eq!(o.item(), Some(Item::Run(key.clone())), "from {tab}");
        pump_until(&mut o.vcx, "the lead's run is drawn", |vcx| {
            bounds(vcx, "thread-list-run").is_some()
        });
    }
    assert_eq!(o.items(), [Item::Run(key)], "in one tab");
}

#[test]
fn an_agent_with_no_run_leads_to_the_tasks() {
    let mut o = settled();
    o.follow(tabs::Open::Tab(Tab::Budget));
    o.follow(tabs::Open::Agent(AgentId::from_u128(7)));
    assert_eq!(o.tab(), Some(Tab::Tasks));
    assert_eq!(o.items(), []);

    let key = workers(&o).remove(0);
    let latest = o.state().latest_run(key.agent).unwrap().run.id;
    o.follow(tabs::Open::Agent(key.agent));
    assert_eq!(o.item(), Some(Item::Run(ThreadKey::run(key.agent, latest))));
}

#[test]
fn open_runs_and_subagents_come_back_after_a_restart() {
    let mut o = settled();
    let kept = tempfile::tempdir().unwrap();
    o.vcx
        .update(|_, cx| cx.set_global(TabsFolder::at(kept.path().to_owned())));
    let keys = workers(&o);
    let want = [keys[0].clone(), keys[0].child("toolu_x"), keys[1].clone()];
    for key in &want {
        o.follow(tabs::Open::Run(key.clone()));
    }
    o.follow(tabs::Open::Run(want[1].clone()));
    pump(&mut o.vcx);
    assert_eq!(o.items(), runs(&want), "a subagent is not its run");
    o.follow(tabs::Open::Run(keys[0].child("gone")));
    o.follow(tabs::Open::Run(want[1].clone()));
    o.vcx.update(|window, _| window.remove_window());
    let at = START + std::time::Duration::from_secs(3600);
    let row = x100_core::thread::NewThreadItem::for_run(
        &want[1],
        x100_core::run::Lease::first(want[1].run),
        want[1].run,
        "saved reply",
        at,
        x100_core::thread::ItemBody::Text {
            text: "Found the brief".into(),
        },
    );
    o.run.seed_thread(o.project, at, vec![row]);
    o.client = o.run.client();
    (o.window, o.vcx) = o.run.open(o.client.clone());
    pump_until(&mut o.vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-strip").is_some()
    });
    let main = o.main();
    pump_until(
        &mut o.vcx,
        "the recorded child returns and the missing one is dropped",
        |vcx| {
            vcx.read(|cx| {
                let main = main.read(cx);
                main.strip().items().count() == want.len()
                    && main.shown_view::<RunView>().is_some_and(|view| {
                        view.read(cx)
                            .pane()
                            .read(cx)
                            .items_shown(cx)
                            .iter()
                            .any(|i| i.text == "Found the brief")
                    })
            })
        },
    );
    assert_eq!(o.items(), runs(&want));
    assert_eq!(o.item(), Some(Item::Run(want[1].clone())));
}

#[test]
fn a_restored_subagent_tab_shows_its_own_state_before_it_is_opened() {
    let mut o = settled();
    let kept = tempfile::tempdir().unwrap();
    o.vcx
        .update(|_, cx| cx.set_global(TabsFolder::at(kept.path().to_owned())));
    let run = workers(&o).remove(0);
    let child = run.child("toolu_x");
    o.follow(tabs::Open::Run(child.clone()));
    o.follow(tabs::Open::Run(run.clone()));
    pump(&mut o.vcx);
    o.vcx.update(|window, _| window.remove_window());
    let at = START + std::time::Duration::from_secs(3600);
    let row = |key: &ThreadKey, entry: &str, body: ItemBody| {
        NewThreadItem::for_run(key, Lease::first(key.run), key.run, entry, at, body)
    };
    let rows = vec![
        row(
            &run,
            "child starts",
            ItemBody::SubagentStart {
                call: "toolu_x".into(),
                child_run: None,
                kind: None,
                description: Some("Check the brief".into()),
                model: Some("gpt-6-luna".into()),
                agent: None,
            },
        ),
        row(
            &child,
            "child writes",
            ItemBody::Text {
                text: "Found the brief".into(),
            },
        ),
        row(
            &run,
            "child fails",
            ItemBody::SubagentEnd {
                call: "toolu_x".into(),
                how: SubEnd::Failed {
                    detail: "no answer".into(),
                },
            },
        ),
    ];
    o.run.seed_thread(o.project, at, rows);
    o.client = o.run.client();
    (o.window, o.vcx) = o.run.open(o.client.clone());
    pump_until(&mut o.vcx, "the main panel opens", |vcx| {
        bounds(vcx, "tab-strip").is_some()
    });
    let main = o.main();
    let want = Face::agent(Some(ProviderGroup::Codex), theme::error());
    pump_until(&mut o.vcx, "the failed subagent's tab says so", |vcx| {
        vcx.read(|cx| {
            let main = main.read(cx);
            let mut items = main.strip().items();
            items.any(|(id, item)| {
                *item == Item::Run(child.clone())
                    && main
                        .title(id)
                        .is_some_and(|t| t.face.as_ref() == Some(&want))
            })
        })
    });
    assert_eq!(o.item(), Some(Item::Run(run)), "its tab was never opened");
}
