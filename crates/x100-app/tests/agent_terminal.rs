#[path = "../../x100d/tests/common/runtime.rs"]
mod test_runtime;
#[path = "agent_terminal_world/mod.rs"]
mod world;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::Processor;
use gpui::{Entity, TestAppContext, VisualTestContext};
use x100_app::agents::{RawState, RunView, ThreadPane};
use x100_app::tabs::{self, MainPanel};
use x100_app::term::{FONT, SETTLE, Size, screen_text};
use x100_core::effort::Effort;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::harness::HarnessKind;
use x100_core::id::RunId;
use x100_core::party::Actor;
use x100_core::run::{Run, RunPurpose};
use x100_core::terminal::ChunkKind;
use x100_core::testing::FERNLEAF;
use x100_core::thread::{InputKind, ItemBody as Item, ThreadKey, ThreadState};

use world::*;

#[test]
fn a_run_opens_on_its_own_thread_with_none_of_its_agents_other_runs() {
    let mut cx = TestAppContext::single();
    let (w, middle) = middle_run();
    let w = Arc::new(w);
    let mut p = open(&mut cx, &w, middle.clone());
    p.until("the middle run has arrived", |p| {
        p.has("message", "Middle run report")
    });
    assert_eq!(p.shown_key(), Some(middle));
    assert!(!p.has("message", "Shown in the thread"), "{:#?}", p.texts());
    assert!(!p.has("message", "Two of three price per seat."));
    let dividers = p.texts().iter().filter(|(k, _)| k == "divider").count();
    assert_eq!(dividers, 1, "{:#?}", p.texts());
}

#[test]
fn raw_terminal_is_offered_only_for_a_run_with_a_terminal() {
    let mut cx = TestAppContext::single();
    let (w, middle) = middle_run();
    let w = Arc::new(w);
    let mut p = open(&mut cx, &w, middle);
    p.until("the middle run's header is drawn", |p| {
        p.has("message", "Middle run report") && bounds(&mut p.vcx, "thread-header").is_some()
    });
    assert!(bounds(&mut p.vcx, "raw-terminal").is_none());
    let mut q = open(&mut cx, &w, key(&w, 0));
    q.until("run 1's header is drawn", |q| {
        q.has("message", "Shown in the thread") && bounds(&mut q.vcx, "thread-header").is_some()
    });
    let header = bounds(&mut q.vcx, "thread-header").unwrap();
    let raw = bounds(&mut q.vcx, "raw-terminal").expect("the raw terminal is offered");
    assert!(header.contains(&raw.center()), "{header:?} {raw:?}");
    let status = bounds(&mut q.vcx, "thread-face").expect("the run's state is in its header");
    assert!(header.contains(&status.center()), "{header:?} {status:?}");
    for gone in [
        "thread-bar",
        "drill-name",
        "pane-Skills",
        "pane-Events",
        "thread-foot",
        "thread-count",
        "thread-waiting",
    ] {
        assert!(bounds(&mut q.vcx, gone).is_none(), "{gone}");
    }
}

#[test]
fn a_runs_raw_terminal_replays_and_one_the_daemon_will_not_show_says_so() {
    let mut cx = TestAppContext::single();
    let w = Arc::new(world());

    let mut want = Term::new(
        Config::default(),
        &Size {
            cols: 120,
            rows: 40,
        },
        VoidListener,
    );
    let mut parser: Processor = Processor::new();
    parser.advance(&mut want, CLAUDE);
    let want = screen_text(&want);

    let mut p = open(&mut cx, &w, key(&w, 1));
    p.until("run 2's thread is shown", |p| {
        p.has("message", "Two of three price per seat.")
    });
    assert_eq!(p.shown_key(), Some(key(&w, 1)));
    assert!(p.raw().is_none());
    assert!(!p.asked.methods().contains(&"terminal.subscribe".to_owned()));
    p.set_raw(true);
    p.until("run 2's refusal is shown", |p| {
        p.raw().is_some_and(
            |r| matches!(&r.state, RawState::Refused(why) if why.contains("no terminal")),
        )
    });

    let mut q = open(&mut cx, &w, key(&w, 0));
    q.until("run 1's thread is shown", |q| {
        q.has("message", "Shown in the thread, not on the screen.")
    });
    q.set_raw(true);
    q.until("run 1's screen is replayed", |q| {
        q.raw().is_some_and(|r| r.screen == want)
    });
    let raw = q.raw().unwrap();
    assert_eq!(raw.lease, w.leases[0]);
    assert!(!raw.text.contains("Shown in the thread"));

    for pane in [&mut p, &mut q] {
        pane.vcx.executor().advance_clock(SETTLE * 4);
        pane.vcx.run_until_parked();
        std::thread::sleep(Duration::from_millis(50));
        pane.vcx.run_until_parked();
        assert_eq!(pane.asked.resized(), []);
        let asked = pane.asked.methods();
        for method in &asked {
            assert!(
                [
                    "hello",
                    "events.subscribe",
                    "threads.list",
                    "threads.read",
                    "threads.subscribe",
                    "terminal.subscribe",
                    "unsubscribe",
                ]
                .contains(&method.as_str()),
                "{asked:?}"
            );
        }
        assert_eq!(
            asked.iter().filter(|m| *m == "terminal.subscribe").count(),
            1
        );
    }
}

#[test]
fn a_subagents_card_opens_its_thread_whose_crumb_is_the_run_it_came_from() {
    let mut cx = TestAppContext::single();
    let w = Arc::new(world());
    let (run1, run2) = (key(&w, 0), key(&w, 1));
    let mut p = open(&mut cx, &w, run2.clone());
    p.until("run 2's card is shown", |p| {
        p.has("subagent", "look around · Done")
    });
    assert_eq!(p.shown_key().as_ref(), Some(&run2));
    assert!(bounds(&mut p.vcx, "thread-crumb-0").is_none());
    assert!(
        p.texts().iter().all(|(k, _)| k != "work"),
        "{:#?}",
        p.texts()
    );
    let opened = p.opens();
    p.open_card("look around");
    let child = run2.child("toolu_a");
    assert_eq!(*opened.borrow(), [tabs::Open::Run(child.clone())]);
    assert_eq!(p.shown_key().as_ref(), Some(&run2), "the run stays");

    let mut p = open(&mut cx, &w, child.clone());
    p.until("the subagent's thread is shown", |p| {
        p.has("message", "The prices are in prices.csv.")
    });
    assert_eq!(p.shown_key(), Some(child));
    assert!(bounds(&mut p.vcx, "thread-crumb-0").is_some());
    assert!(!p.has("message", "Two of three price per seat."));
    assert!(p.has("work", "Ran 1 command"), "{:#?}", p.texts());
    let opened = p.opens();
    click(&mut p.vcx, "thread-crumb-0");
    assert_eq!(*opened.borrow(), [tabs::Open::Run(run2)]);

    let mut q = open(&mut cx, &w, run1.clone());
    q.until("run 1's thread is shown", |q| {
        q.has("message", "Shown in the thread, not on the screen.")
    });
    assert!(
        q.has("subagent", "list the shops · Unfinished"),
        "{:#?}",
        q.texts()
    );
    let opened = q.opens();
    q.open_card("list the shops");
    assert_eq!(
        *opened.borrow(),
        [tabs::Open::Run(run1.child("toolu_b"))],
        "a card names the subagent of its own run"
    );
    assert_eq!(q.pinned(), Some(run1), "the pane keeps its run");
}

#[test]
fn a_run_pane_follows_only_its_run_while_its_agent_runs_another() {
    let mut cx = TestAppContext::single();
    let mut w = world();
    for i in &mut w.infos {
        if i.key.agent == w.research && !i.key.is_child() {
            i.state = ThreadState::Running;
            i.ended = None;
        }
    }
    let w = Arc::new(w);
    let (run1, run2) = (key(&w, 0), key(&w, 1));
    let mut p = open(&mut cx, &w, run1.clone());

    p.until("run 1 is shown", |p| {
        p.has("message", "Shown in the thread, not on the screen.")
    });
    assert!(!p.has("message", "Two of three price per seat."));
    assert_eq!(
        p.pane.read_with(&p.vcx, |t, cx| t.run_keys(cx)),
        [(run1, true)]
    );
    assert!(
        !p.pane
            .read_with(&p.vcx, |t, cx| t.run_keys(cx))
            .iter()
            .any(|(k, _)| *k == run2)
    );
}

#[test]
fn a_prompt_only_the_terminal_shows_is_reached_through_the_raw_terminal() {
    let mut cx = TestAppContext::single();
    let w = Arc::new(world());
    let mut p = open(&mut cx, &w, key(&w, 0));
    p.until("the run is known", |p| {
        bounds(&mut p.vcx, "raw-terminal").is_some() && p.shown_key().is_some()
    });
    p.until("run 1's thread is shown", |p| {
        p.has("message", "Shown in the thread, not on the screen.")
    });

    let prompt = "Resume this session with:";
    for (kind, text) in p.texts() {
        assert!(!text.contains(prompt), "{kind}: {text}");
    }

    let raw = bounds(&mut p.vcx, "raw-terminal").expect("the raw terminal is offered");
    assert_eq!(raw.size.width, raw.size.height, "an icon: {raw:?}");
    p.vcx
        .simulate_mouse_move(raw.center(), None, gpui::Modifiers::none());
    p.vcx.executor().advance_clock(Duration::from_millis(400));
    p.vcx.run_until_parked();
    assert!(
        bounds(&mut p.vcx, "hover-tip: Raw terminal").is_some(),
        "its old words are its tooltip"
    );
    click(&mut p.vcx, "raw-terminal");
    p.until("the screen shows the prompt", |p| {
        p.raw()
            .is_some_and(|r| r.screen.iter().any(|l| l.contains(prompt)))
    });
    assert!(bounds(&mut p.vcx, "raw-screen").is_some());
    assert!(bounds(&mut p.vcx, "thread-list").is_none());
    click(&mut p.vcx, "raw-terminal");
    assert!(bounds(&mut p.vcx, "thread-list").is_some());
    assert!(bounds(&mut p.vcx, "raw-screen").is_none());
}

impl Pane {
    fn until_ticking(&mut self, what: &str, mut done: impl FnMut(&mut Pane) -> bool) {
        self.until(what, |p| {
            p.vcx.executor().advance_clock(Duration::from_secs(1));
            done(p)
        });
    }

    fn notice(&self) -> Option<String> {
        self.pane.read_with(&self.vcx, |t, _| t.follow_notice())
    }

    fn plan(w: &mut World, key: &ThreadKey, plans: &[Plan]) {
        w.plans
            .get_mut()
            .unwrap()
            .insert(key.clone(), VecDeque::from(plans.to_vec()));
    }
}

#[test]
fn a_thread_the_daemon_refuses_is_said_to_be_so_and_opened_again() {
    let mut cx = TestAppContext::single();
    let mut w = world();
    let run2 = key(&w, 1);
    Pane::plan(&mut w, &run2, &[Plan::Refuse]);
    let w = Arc::new(w);
    let mut p = open(&mut cx, &w, key(&w, 1));
    p.until("the refusal is said", |p| {
        p.notice().is_some() && bounds(&mut p.vcx, "thread-retry").is_some()
    });
    assert!(!p.has("message", "Two of three price per seat."));
    p.until_ticking("the thread is read", |p| {
        p.has("message", "Two of three price per seat.")
    });
    p.until("the notice is gone", |p| {
        p.notice().is_none() && bounds(&mut p.vcx, "thread-retry").is_none()
    });
}

#[test]
fn a_thread_whose_stream_ends_while_it_is_read_goes_on_from_where_it_reached() {
    let mut cx = TestAppContext::single();
    let mut w = world();
    let run2 = key(&w, 1);
    Pane::plan(&mut w, &run2, &[Plan::Cut(2), Plan::Refuse]);
    let w = Arc::new(w);
    let mut p = open(&mut cx, &w, key(&w, 1));
    p.until("the first rows are read", |p| {
        p.has("message", "Two of three price per seat.")
    });
    p.until_ticking("the rest is read", |p| {
        p.has("message", "Back with the prices.")
    });
    let said: Vec<_> = p
        .texts()
        .into_iter()
        .filter(|(k, t)| k == "message" && t.contains("Two of three"))
        .collect();
    assert_eq!(said.len(), 1, "{:#?}", p.texts());
    p.until("the notice is gone", |p| p.notice().is_none());
}

#[test]
fn two_runs_with_a_message_at_the_same_place_each_draw_their_own_text() {
    let mut cx = TestAppContext::single();
    let mut w = world();
    let (run1, run2) = (key(&w, 0), key(&w, 1));
    let (a, b) = ("Alpha alpha alpha alpha.", "Bravo bravo bravo bravo.");
    w.rows
        .insert(run1.clone(), vec![row(1, 5, Item::Text { text: a.into() })]);
    w.rows
        .insert(run2.clone(), vec![row(1, 5, Item::Text { text: b.into() })]);
    let w = Arc::new(w);
    for (run, text, other) in [(run1, a, b), (run2, b, a)] {
        let mut p = open(&mut cx, &w, run);
        p.until("the message is parsed from its own text", |p| {
            p.pane.read_with(&p.vcx, |t, _| {
                let parsed: Vec<_> = t
                    .item_keys()
                    .iter()
                    .filter_map(|k| t.markdown_of(k))
                    .collect();
                parsed.contains(&x100_app::markdown::Markdown::parse(text))
                    && !parsed.contains(&x100_app::markdown::Markdown::parse(other))
            })
        });
    }
}

#[test]
fn what_is_opened_in_one_runs_thread_stays_closed_in_another() {
    let mut cx = TestAppContext::single();
    let mut w = world();
    let (run1, run2) = (key(&w, 0), key(&w, 1));
    for (run, text) in [(&run1, "Weighing A"), (&run2, "Weighing B")] {
        w.rows
            .get_mut(run)
            .unwrap()
            .push(row(9, 9, Item::Thinking { text: text.into() }));
    }
    let w = Arc::new(w);
    let thought = |p: &Pane| {
        p.texts()
            .iter()
            .position(|(k, t)| k == "work" && t == "Thought")
    };
    let mut p = open(&mut cx, &w, run2);
    p.until("run 2 has its thinking group", |p| {
        p.open_folds();
        thought(p).is_some()
    });
    let b = thought(&p).unwrap();
    let key = p.pane.read_with(&p.vcx, |t, _| t.item_keys()[b].clone());
    p.pane.update(&mut p.vcx, |t, cx| t.toggle(&key, cx));
    let shown = p.pane.read_with(&p.vcx, |t, cx| t.items_shown(cx));
    assert_eq!(shown[b].open, ["thinking: Weighing B"]);
    let mut q = open(&mut cx, &w, run1);
    q.until("run 1 has its thinking group", |q| {
        q.open_folds();
        thought(q).is_some()
    });
    let a = thought(&q).unwrap();
    let shown = q.pane.read_with(&q.vcx, |t, cx| t.items_shown(cx));
    assert!(shown[a].open.is_empty());
}

#[test]
fn a_runs_events_between_messages_are_one_collapsed_fold_that_opens_on_a_click() {
    let mut cx = TestAppContext::single();
    let mut w = world();
    let run = key(&w, 0);
    let rows = w.rows.get_mut(&run).unwrap();
    rows.push(row(
        8,
        8,
        Item::Input {
            kind: InputKind::Delivery,
            text: "A message from the builder.".into(),
            inbox: vec![],
        },
    ));
    rows.push(row(
        9,
        9,
        Item::Thinking {
            text: "Weighing A".into(),
        },
    ));
    let w = Arc::new(w);
    let mut p = open(&mut cx, &w, run);
    let fold = |p: &Pane| p.texts().iter().rposition(|(k, _)| k == "fold");
    p.until("the newest events are folded", |p| {
        fold(p).is_some_and(|f| f + 1 == p.texts().len())
    });
    let f = fold(&p).unwrap();
    let (_, summary) = p.texts()[f].clone();
    assert!(
        summary.to_lowercase().contains("an input") && summary.contains("thought"),
        "{summary}"
    );
    assert!(
        p.texts().iter().all(|(k, _)| k != "work" && k != "input"),
        "collapsed by default: {:#?}",
        p.texts()
    );
    click(&mut p.vcx, leak(format!("fold-{f}")));
    p.until("the fold opens on its rows", |p| {
        p.texts().iter().any(|(k, t)| k == "work" && t == "Thought")
    });
    let work = p.place("work", "Thought");
    assert!(bounds(&mut p.vcx, leak(format!("work-{work}"))).is_none());
    assert_eq!(
        p.pane.read_with(&p.vcx, |t, cx| t.items_shown(cx))[work].open,
        ["thinking: Weighing A"]
    );
    click(&mut p.vcx, leak(format!("thinking-{work}-0")));
    p.until("the thought itself opens directly", |p| {
        p.pane.read_with(&p.vcx, |t, cx| t.items_shown(cx))[work].open
            == ["thinking: Weighing A", "Weighing A"]
    });
    click(&mut p.vcx, leak(format!("fold-{f}")));
    p.until("and the fold closes again", |p| {
        p.texts().iter().all(|(k, _)| k != "work")
    });
}

#[test]
fn a_workers_menu_includes_inactive_children_from_earlier_runs_but_no_siblings_in_a_child() {
    let mut cx = TestAppContext::single();
    let mut w = world();
    let earlier = key(&w, 0).child("toolu_b");
    let later = key(&w, 1);
    w.infos
        .retain(|i| i.key.run != later.run || !i.key.is_child());
    w.rows.insert(
        later.clone(),
        vec![row(
            1,
            1,
            Item::Text {
                text: "Another job".into(),
            },
        )],
    );
    let w = Arc::new(w);
    let mut p = open(&mut cx, &w, later);
    p.until("the previous run's children are available", |p| {
        p.has("message", "Another job") && bounds(&mut p.vcx, "subagents-run").is_some()
    });
    let opened = p.opens();
    click(&mut p.vcx, "subagents-run");
    let selector = leak(format!("open-subagent-{earlier}"));
    assert!(bounds(&mut p.vcx, selector).is_none());
    click(&mut p.vcx, "subagents-more");
    click(&mut p.vcx, selector);
    assert_eq!(*opened.borrow(), [tabs::Open::Run(earlier.clone())]);
    let mut child = open(&mut cx, &w, earlier);
    child.until("the child loads", |p| !p.texts().is_empty());
    assert!(bounds(&mut child.vcx, "subagents-run").is_none());
}

#[test]
fn ten_commands_and_an_input_expand_flat_and_long_details_close_at_the_same_point() {
    let mut cx = TestAppContext::single();
    let mut w = world();
    let run = key(&w, 0);
    let mut bodies = vec![Item::Text {
        text: "Before the work.\n".repeat(80),
    }];
    for i in 0..10 {
        if i == 6 {
            bodies.push(Item::Input {
                kind: InputKind::Delivery,
                text: "Review received.\n".repeat(150),
                inbox: vec![],
            });
        }
        bodies.push(Item::ToolCall {
            call: format!("call{i}"),
            name: "Bash".into(),
            input: serde_json::json!({"command": format!("echo {i}")}),
        });
        bodies.push(Item::ToolResult {
            call: format!("call{i}"),
            output: format!("result {i}\n").repeat(150),
            is_error: false,
        });
    }
    bodies.push(Item::Text {
        text: "Finished.".into(),
    });
    w.rows.insert(
        run.clone(),
        (1..).zip(bodies).map(|(n, body)| row(n, n, body)).collect(),
    );
    let mut p = open(&mut cx, &Arc::new(w), run);
    p.until("the summary arrives", |p| p.has("message", "Finished."));
    let f = p.place("fold", "Ran 10 commands");
    let fold = leak(format!("fold-{f}"));
    let start = drawn(&mut p, fold);
    click(&mut p.vcx, fold);
    assert!(drawn(&mut p, fold).contains(&start.center()));
    let mut rows = vec![];
    for i in [f + 1, f + 3] {
        assert!(bounds(&mut p.vcx, leak(format!("work-{i}"))).is_none());
        if i == f + 3 {
            rows.push(leak(format!("input-{}", f + 2)));
        }
        for n in 0..if i == f + 1 { 6 } else { 4 } {
            rows.push(leak(format!("call-{i}-{n}")));
        }
    }
    let list = drawn(&mut p, "thread-list-run");
    p.vcx.simulate_event(gpui::ScrollEvent {
        position: list.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-350.))),
        ..Default::default()
    });
    p.vcx.run_until_parked();
    let rects: Vec<_> = rows.iter().map(|r| drawn(&mut p, r)).collect();
    assert!(
        rects
            .windows(2)
            .all(|pair| pair[0].left() == pair[1].left() && pair[0].bottom() <= pair[1].top()),
        "{rects:?}"
    );
    for n in [4, 6, 8] {
        let at = drawn(&mut p, rows[n]).center();
        assert!(list.contains(&at));
        let read = |p: &Pane| p.pane.read_with(&p.vcx, |t, cx| t.items_shown(cx));
        let before = read(&p);
        click(&mut p.vcx, rows[n]);
        assert_eq!(drawn(&mut p, rows[n]).center(), at);
        assert!(
            read(&p)
                .iter()
                .flat_map(|s| &s.open)
                .any(|s| s.lines().count() >= 150)
        );
        p.vcx.simulate_click(at, gpui::Modifiers::none());
        p.vcx.run_until_parked();
        assert_eq!(
            read(&p).iter().map(|s| &s.open).collect::<Vec<_>>(),
            before.iter().map(|s| &s.open).collect::<Vec<_>>()
        );
    }
}

#[test]
fn a_long_thought_in_a_partly_scrolled_group_keeps_its_header_under_the_pointer() {
    let mut cx = TestAppContext::single();
    let mut w = world();
    let run = key(&w, 0);
    let mut bodies = vec![Item::Text {
        text: "Earlier work.".into(),
    }];
    for i in 0..40 {
        bodies.push(Item::ToolCall {
            call: format!("call{i}"),
            name: "Bash".into(),
            input: serde_json::json!({"command": format!("echo {i}")}),
        });
        bodies.push(Item::ToolResult {
            call: format!("call{i}"),
            output: format!("result {i}"),
            is_error: false,
        });
    }
    let thought = "A long thought.\n".repeat(200);
    bodies.push(Item::Thinking {
        text: thought.clone(),
    });
    bodies.push(Item::Text {
        text: "Afterwards.".into(),
    });
    w.rows.insert(
        run.clone(),
        (1..).zip(bodies).map(|(n, body)| row(n, n, body)).collect(),
    );
    let mut p = open(&mut cx, &Arc::new(w), run);
    p.until("the whole run arrives", |p| p.has("message", "Afterwards."));
    let work = p.place("work", "40 commands");
    click(&mut p.vcx, leak(format!("work-{work}")));
    click(&mut p.vcx, "latest-output");
    let header = leak(format!("thinking-{work}-40"));
    let at = drawn(&mut p, header).center();
    assert!(drawn(&mut p, "thread-list-run").contains(&at));
    let expanded = |p: &Pane| {
        p.pane.read_with(&p.vcx, |t, cx| t.items_shown(cx))[work]
            .open
            .contains(&thought)
    };
    assert!(!expanded(&p));
    click(&mut p.vcx, header);
    assert!(expanded(&p));
    assert!(drawn(&mut p, header).contains(&at));
    p.vcx.simulate_click(at, gpui::Modifiers::none());
    p.vcx.run_until_parked();
    assert!(!expanded(&p));
}

fn starting_run(cx: &mut TestAppContext, width: f32) -> Pane {
    let mut w = world();
    let run = key(&w, 0);
    let input = |kind, text: String| Item::Input {
        kind,
        text,
        inbox: vec![],
    };
    let bodies = [
        input(InputKind::StartPack, "p".repeat(22_739)),
        Item::ConnectionStarted {
            from: None,
            model: "gpt-6.3-astra".into(),
            effort: Effort::High,
        },
        Item::Warning {
            text: "The disk is slow.".into(),
        },
        input(InputKind::Delivery, "PREVIEW: none yet.".into()),
        input(InputKind::Delivery, "A message from the builder.".into()),
        Item::Text {
            text: "Ready.".into(),
        },
    ];
    let rows = (1..).zip(bodies).map(|(n, body)| row(n, n, body)).collect();
    w.rows.insert(run.clone(), rows);
    let mut p = open(cx, &Arc::new(w), run);
    p.vcx
        .simulate_resize(gpui::size(gpui::px(width), gpui::px(1600.)));
    p.until("the run's words have arrived", |p| {
        p.has("message", "Ready.")
    });
    p.open_folds();
    let texts = p.texts();
    let kinds: Vec<&str> = texts.iter().map(|(kind, _)| kind.as_str()).collect();
    assert_eq!(
        kinds,
        ["fold", "notices", "separator", "input", "input", "message"],
        "{texts:#?}"
    );
    p.until("the start is drawn", |p| {
        bounds(&mut p.vcx, "notice-run-1").is_some()
    });
    p
}

fn drawn(p: &mut Pane, selector: &'static str) -> gpui::Bounds<gpui::Pixels> {
    bounds(&mut p.vcx, selector).unwrap_or_else(|| panic!("{selector} is not drawn"))
}

const DETAILS: [&str; 3] = [
    "notices-detail-run-1-0",
    "notices-detail-run-1-1",
    "notices-detail-run-1-2",
];

fn details(p: &Pane) -> Vec<String> {
    p.pane
        .read_with(&p.vcx, |t, cx| t.items_shown(cx))
        .swap_remove(1)
        .open
}

#[test]
fn a_runs_start_is_one_line_at_the_left_that_opens_on_its_exact_details() {
    let mut cx = TestAppContext::single();
    let mut p = starting_run(&mut cx, 2400.);
    let (_, line) = p.texts()[1].clone();
    let title = line
        .strip_suffix(" \u{b7} system prompt \u{b7} first connection on gpt-6.3-astra")
        .unwrap_or_else(|| panic!("{line}"))
        .to_owned();
    assert!(p.has("separator", "Warning: The disk is slow."));
    let list = drawn(&mut p, "thread-list-run");
    let block = drawn(&mut p, "notice-run-1");
    let warning = drawn(&mut p, "notice-run-2");
    assert!(
        block.left() - list.left() <= gpui::px(24.) && block.right() < list.center().x,
        "{block:?} hugs its words at the left of {list:?}"
    );
    assert_eq!(
        warning.left(),
        block.left(),
        "a lone notice lines up with it"
    );
    assert!(warning.right() < list.center().x, "{warning:?} in {list:?}");
    assert!(details(&p).is_empty());
    assert!(DETAILS.into_iter().all(|d| bounds(&mut p.vcx, d).is_none()));

    click(&mut p.vcx, "notices-head-run-1");
    assert_eq!(
        details(&p),
        [
            title.as_str(),
            "System prompt · 22739 characters",
            "The agent's first connection, on gpt-6.3-astra",
        ]
    );
    let block = drawn(&mut p, "notice-run-1");
    let mut above = drawn(&mut p, "notices-head-run-1");
    for selector in DETAILS {
        let detail = drawn(&mut p, selector);
        assert!(detail.top() >= above.bottom(), "{selector} is in order");
        assert!(detail.left() >= block.left() && detail.right() <= block.right());
        above = detail;
    }
    assert!(above.bottom() <= block.bottom());

    click(&mut p.vcx, "notices-head-run-1");
    assert!(details(&p).is_empty());
    assert!(bounds(&mut p.vcx, DETAILS[0]).is_none());
}

#[test]
fn a_runs_start_stays_one_line_inside_a_narrow_thread_at_200_percent() {
    let mut cx = TestAppContext::single();
    let mut p = starting_run(&mut cx, 2400.);
    let full = drawn(&mut p, "notices-line-run-1").size;
    for zoom in [1., 2.] {
        p.vcx
            .simulate_resize(gpui::size(gpui::px(420.), gpui::px(1600.)));
        p.vcx.update(|_, cx| x100_app::zoom::set(cx, zoom));
        p.vcx.run_until_parked();
        let list = drawn(&mut p, "thread-list-run");
        let block = drawn(&mut p, "notice-run-1");
        let head = drawn(&mut p, "notices-head-run-1");
        let line = drawn(&mut p, "notices-line-run-1");
        assert!(
            block.left() >= list.left() && block.right() <= list.right(),
            "at {zoom}: {block:?} in {list:?}"
        );
        assert!(line.size.width < full.width * zoom, "at {zoom}: {line:?}");
        assert!(
            line.size.height <= full.height * zoom + gpui::px(1.),
            "at {zoom}: {line:?} is one line, as {full:?}"
        );
        assert!(
            line.right() == head.right() && head.right() <= block.right(),
            "at {zoom}: the text uses the full row with no space reserved for an arrow"
        );
    }

    click(&mut p.vcx, "notices-head-run-1");
    let block = drawn(&mut p, "notice-run-1");
    let list = drawn(&mut p, "thread-list-run");
    assert!(block.right() <= list.right(), "{block:?} in {list:?}");
    for selector in DETAILS {
        let detail = drawn(&mut p, selector);
        assert!(
            detail.left() >= block.left() && detail.right() <= block.right(),
            "{selector}: {detail:?} in {block:?}"
        );
    }
    let pack = drawn(&mut p, DETAILS[1]);
    assert!(
        pack.size.height > full.height * 2. + gpui::px(1.),
        "a detail wraps rather than being cut: {pack:?}"
    );
}

fn working(cx: &mut TestAppContext, bodies: Vec<Item>) -> Pane {
    let mut w = world();
    let (agent, lease) = w.live;
    let project = w.snapshot.projects.get_mut(&FERNLEAF).unwrap();
    project
        .apply(&Envelope {
            seq: Seq(project.seq().unwrap().0 + 1),
            at: at(5_000),
            by: Actor::Daemon,
            event: ProjectEvent::Lease {
                lease,
                event: x100_core::run::LeaseEvent::TurnStarted { given: vec![] },
            },
        })
        .unwrap();
    let key = ThreadKey::run(agent, lease.run);
    w.rows.insert(
        key.clone(),
        (1..).zip(bodies).map(|(n, body)| row(n, n, body)).collect(),
    );
    let mut p = open(cx, &Arc::new(w), key);
    p.until("the live run's thread is shown", |p| {
        p.texts().iter().any(|(kind, _)| kind != "divider")
            && bounds(&mut p.vcx, "current-step").is_some()
    });
    p
}

#[test]
fn the_live_row_owns_only_the_commands_since_the_last_message_or_subagent_card() {
    let mut cx = TestAppContext::single();
    let command = |id: &str| Item::ToolCall {
        call: id.to_owned(),
        name: "Bash".into(),
        input: serde_json::json!({"command": format!("echo {id}")}),
    };
    let result = |id: &str| Item::ToolResult {
        call: id.to_owned(),
        output: "ok".into(),
        is_error: false,
    };
    let mut p = working(
        &mut cx,
        vec![
            command("a"),
            result("a"),
            Item::Text {
                text: "Next, a review.".into(),
            },
            command("b"),
            result("b"),
            Item::SubagentStart {
                call: "delegate".into(),
                child_run: None,
                kind: None,
                description: Some("Check results".into()),
                model: None,
                agent: None,
            },
            command("c"),
            result("c"),
            Item::Input {
                kind: InputKind::Delivery,
                text: "Review received.".into(),
                inbox: vec![],
            },
            Item::ToolCall {
                call: "message".into(),
                name: "mcp__x100__message".into(),
                input: serde_json::json!({}),
            },
        ],
    );
    let f = p.place("fold", "Ran 2 commands");
    let work = p.place("work", "Ran 1 command");
    let card = p.place("subagent", "Check results");
    assert!(work < card && card < f);
    assert!(bounds(&mut p.vcx, leak(format!("work-{work}"))).is_some());
    assert!(bounds(&mut p.vcx, leak(format!("subagent-{card}"))).is_some());
    let step = drawn(&mut p, "current-step");
    let time = drawn(&mut p, "working-time");
    let count = drawn(&mut p, "live-commands-2");
    assert!(
        step.contains(&time.center())
            && step.contains(&count.center())
            && count.right() < time.left()
    );
    let call = leak(format!("call-{}-0", f + 1));
    for open in [false, true, false] {
        assert_eq!(bounds(&mut p.vcx, call).is_some(), open);
        assert!(bounds(&mut p.vcx, leak(format!("fold-{f}"))).is_none());
        assert!(bounds(&mut p.vcx, "current-detail").is_none());
        assert_eq!(step, drawn(&mut p, "current-step"));
        click(&mut p.vcx, "current-step");
    }
}

#[test]
fn the_timer_sits_at_the_right_of_the_current_step_and_stays_there_with_details_open() {
    let mut cx = TestAppContext::single();
    let mut p = working(
        &mut cx,
        vec![Item::Text {
            text: "Working on the live screen.".into(),
        }],
    );
    for expanded in [false, true] {
        if expanded {
            click(&mut p.vcx, "current-step");
        }
        assert_eq!(bounds(&mut p.vcx, "current-detail").is_some(), expanded);
        let step = drawn(&mut p, "current-step");
        let time = drawn(&mut p, "working-time");
        assert!(
            step.contains(&time.center()) && time.left() > step.center().x,
            "{step:?} {time:?}"
        );
        assert!((step.right() - time.right()).abs() <= gpui::px(1.));
    }
}

#[test]
fn a_live_connections_terminal_is_asked_to_take_the_panes_size_once_and_again_when_it_changes() {
    let mut cx = TestAppContext::single();
    let w = Arc::new(world());
    let (agent, lease) = w.live;
    let mut p = open(&mut cx, &w, ThreadKey::run(agent, lease.run));
    p.until("the live run's thread is shown", |p| {
        p.has("message", "Working on the live screen.")
    });
    p.set_raw(true);

    p.until("the screen is drawn", |p| {
        p.raw()
            .is_some_and(|r| r.screen.iter().any(|l| !l.trim().is_empty()))
    });
    let screen = p.pane.read_with(&p.vcx, |t, _| t.raw_terminal()).unwrap();
    assert_eq!(
        p.vcx.read(|cx| screen.read(cx).font_size()),
        Some(FONT * x100_app::zoom::level())
    );
    assert_eq!(p.asked.resized(), []);

    let resized = |p: &mut Pane, n: usize| {
        let until = Instant::now() + WAIT;
        loop {
            p.vcx.executor().advance_clock(SETTLE);
            p.vcx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
            let got = p.asked.resized();
            if got.len() >= n {
                return got;
            }
            assert!(Instant::now() < until, "asked {got:?}");
        }
    };
    let first = resized(&mut p, 1);
    let pane = p.vcx.read(|cx| screen.read(cx).pane()).unwrap();
    assert_eq!(first, [(lease.run, pane.cols, pane.rows)]);
    for _ in 0..3 {
        p.vcx.update(|window, _| window.refresh());
        p.vcx.executor().advance_clock(SETTLE * 2);
        p.vcx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(p.asked.resized().len(), 1);

    p.vcx
        .simulate_resize(gpui::size(gpui::px(700.), gpui::px(500.)));
    let second = resized(&mut p, 2);
    let smaller = p.vcx.read(|cx| screen.read(cx).pane()).unwrap();
    assert_eq!(second[1], (lease.run, smaller.cols, smaller.rows));
    assert!(smaller.cols < pane.cols && smaller.rows < pane.rows);
    p.vcx.executor().advance_clock(SETTLE * 4);
    p.vcx.run_until_parked();
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(p.asked.resized().len(), 2);
}

#[test]
fn a_terminal_connections_pane_leaves_out_its_programs_input_box() {
    let unknown = HarnessKind::Custom {
        name: "my-harness".into(),
    };
    for (kind, program, hint, hidden) in [
        (
            HarnessKind::ClaudeCodeTerminal,
            "claude",
            "paste again to expand",
            5,
        ),
        (HarnessKind::CodexTerminal, "codex", "for shortcuts", 5),
        (unknown, "claude", "paste again to expand", 0),
    ] {
        let mut cx = TestAppContext::single();
        let w = Arc::new(live_on(&kind, program));
        let recorded_bytes: usize = w
            .recording
            .iter()
            .filter_map(|chunk| match &chunk.what {
                ChunkKind::Output { bytes } => Some(bytes.0.len()),
                ChunkKind::Resize { .. } => None,
            })
            .sum();
        let (agent, lease) = w.live;
        let mut p = open(&mut cx, &w, ThreadKey::run(agent, lease.run));
        p.until("the live run's thread is shown", |p| {
            p.has("message", "Working on the live screen.")
        });
        p.set_raw(true);
        let view = p.pane.read_with(&p.vcx, |t, _| t.raw_terminal()).unwrap();
        p.until("the full recording is drawn", |p| {
            view.read_with(&p.vcx, |v, _| v.stats().bytes) == recorded_bytes
        });
        let shown = p.raw().unwrap();
        assert_eq!(shown.screen.len(), 20, "{kind:?}");
        assert!(
            shown.screen.iter().any(|row| row.contains(hint)),
            "{kind:?}"
        );
        assert_eq!(
            shown.painted,
            shown.screen[..20 - hidden],
            "{kind:?}: the pane draws the screen down to the program's box"
        );
        let painted_hint = shown.painted.iter().any(|r| r.contains(hint));
        assert_eq!(painted_hint, hidden == 0, "{kind:?}");

        let until = Instant::now() + WAIT;
        let resized = loop {
            p.vcx.executor().advance_clock(SETTLE);
            p.vcx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
            if let Some(r) = p.asked.resized().first().copied() {
                break r;
            }
            assert!(Instant::now() < until, "{kind:?}: never asked");
        };
        let pane = p.vcx.read(|cx| view.read(cx).pane()).unwrap();
        assert_eq!(resized, (lease.run, pane.cols, pane.rows), "{kind:?}");
        assert_eq!(
            p.vcx.read(|cx| view.read(cx).chrome_rows()),
            hidden,
            "{kind:?}"
        );
    }
}

fn paragraphs(p: &Pane) -> Vec<String> {
    p.pane.read_with(&p.vcx, |t, _| {
        t.item_keys()
            .iter()
            .filter_map(|k| t.markdown_of(k))
            .flat_map(|m| {
                m.blocks()
                    .iter()
                    .filter_map(|b| match b {
                        x100_app::markdown::Block::Paragraph(i) => Some(i.text.clone()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    })
}

#[test]
fn a_run_named_before_the_client_knows_it_is_named_by_its_label_once_it_does() {
    let mut cx = TestAppContext::single();
    let mut w = world();
    let run1 = key(&w, 0);
    let project = &w.snapshot.projects[&FERNLEAF];
    let later = RunId::from_u128(0x5eed);
    let envelope = Envelope {
        seq: Seq(project.seq().unwrap().0 + 1),
        at: at(5_000),
        by: Actor::Daemon,
        event: ProjectEvent::RunOpened(Run {
            continues: None,
            id: later,
            agent: w.research,
            purpose: RunPurpose::Work,
            task: None,
            parent: None,
        }),
    };
    let mut known = project.clone();
    known.apply(&envelope).expect("the run opens");
    let label = x100_client::team_view::run_label(&known, later).expect("the run is named");
    assert!(x100_client::team_view::run_label(project, later).is_none());
    w.rows.insert(
        run1.clone(),
        vec![row(
            1,
            5,
            Item::Text {
                text: format!("Handed to {later}."),
            },
        )],
    );
    let w = Arc::new(w);
    let mut p = open(&mut cx, &w, run1);
    let raw = format!("Handed to {later}.");
    p.until("the id is drawn as written", |p| {
        paragraphs(p).contains(&raw)
    });
    w.push(envelope);
    let named = format!("Handed to {label}.");
    p.until("the id is drawn as the run's name", |p| {
        paragraphs(p).contains(&named)
    });
}

struct App {
    vcx: VisualTestContext,
    main: Entity<MainPanel>,
    chat: Entity<ThreadPane>,
    _cx: TestAppContext,
    _rt: tokio::runtime::Runtime,
    _dir: tempfile::TempDir,
}

impl App {
    fn open(w: World) -> Self {
        let cx = TestAppContext::single();
        cx.update(x100_app::init);
        let rt = test_runtime::runtime();
        let dir = tempfile::tempdir().unwrap();
        let client = connect(&rt, &dir, &Arc::new(w), &Asked::default());
        let window = cx
            .update(|cx| x100_app::open_window_with(cx, client, Arc::new(|_, _| {})))
            .expect("a window");
        let mut vcx = VisualTestContext::from_window(window.into(), &cx);
        vcx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(900.)));
        let mut views = None;
        until(&mut vcx, "the lead's chat opens", |vcx| {
            views = vcx.read(|cx| {
                let shell = window.read(cx).unwrap();
                let v = shell.project(FERNLEAF)?;
                Some((v.main.clone(), v.chat.read(cx).thread()?))
            });
            views.is_some()
        });
        let (main, chat) = views.unwrap();
        Self {
            vcx,
            main,
            chat,
            _cx: cx,
            _rt: rt,
            _dir: dir,
        }
    }

    fn shown(&self) -> Option<tabs::Item> {
        self.main
            .read_with(&self.vcx, |m, _| m.shown_item().cloned())
    }

    fn run_pane(&self) -> Entity<ThreadPane> {
        self.main
            .read_with(&self.vcx, |m, _| m.shown_view::<RunView>())
            .expect("the run's tab")
            .read_with(&self.vcx, |r, _| r.pane().clone())
    }

    fn click_card(&mut self, description: &str) {
        let chat = self.chat.clone();
        let mut card = None;
        until(&mut self.vcx, "the subagent's card is drawn", |vcx| {
            let at = chat.read_with(vcx, |t, cx| {
                t.items_shown(cx)
                    .iter()
                    .position(|i| i.kind == "subagent" && i.text.contains(description))
            });
            card = at
                .map(|i| leak(format!("subagent-{i}")))
                .filter(|&selector| bounds(vcx, selector).is_some());
            card.is_some()
        });
        click(&mut self.vcx, card.unwrap());
    }

    fn until_run_says(&mut self, text: &str) {
        let pane = self.run_pane();
        until(&mut self.vcx, text, |vcx| {
            pane.read_with(vcx, |t, cx| {
                t.items_shown(cx).iter().any(|i| i.text.contains(text))
            })
        });
    }

    fn titles(&self) -> Vec<(String, String)> {
        self.main.read_with(&self.vcx, |m, _| {
            m.strip()
                .items()
                .map(|(id, _)| m.title(id).expect("a title"))
                .map(|t| (t.text.clone(), t.tip.clone()))
                .collect()
        })
    }
}

fn until(
    vcx: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let end = Instant::now() + WAIT;
    loop {
        vcx.run_until_parked();
        if done(vcx) {
            return;
        }
        assert!(Instant::now() < end, "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn lead_run(w: &World) -> ThreadKey {
    let project = &w.snapshot.projects[&FERNLEAF];
    let lead = project.project().unwrap().lead;
    ThreadKey::run(lead, project.latest_run(lead).unwrap().run.id)
}

fn helpers(w: &mut World, lead: &ThreadKey, called: &[(&str, &str, &str)]) -> Vec<ThreadKey> {
    let project = w.snapshot.projects[&FERNLEAF].clone();
    w.infos.retain(|i| i.key != *lead);
    w.infos
        .push(info(lead.clone(), 0, ThreadState::Ended, false, &project));
    let mut said = Vec::new();
    let mut children = Vec::new();
    for (call, description, text) in called {
        let child = lead.child(*call);
        let mut helper = info(child.clone(), 2, ThreadState::Ended, false, &project);
        helper.kind = Some("Explore".into());
        helper.description = Some((*description).into());
        w.infos.push(helper);
        for mut r in second_run(call) {
            if let Item::SubagentStart { description: d, .. } = &mut r.body {
                *d = Some((*description).into());
            }
            if let Item::ToolCall { input, .. } = &mut r.body {
                *input = serde_json::json!({ "description": description });
            }
            let at = said.len() as u64 + 1;
            said.push(row(at, 10 * at, r.body));
        }
        let text = Item::Text {
            text: (*text).into(),
        };
        w.rows.insert(child.clone(), vec![row(1, 22, text)]);
        children.push(child);
    }
    w.rows.insert(lead.clone(), said);
    children
}

#[test]
fn each_native_subagent_in_the_lead_chat_opens_in_a_tab_named_by_its_work() {
    let mut w = world();
    let lead = lead_run(&w);
    let called = [
        (
            "toolu_l",
            "check the brief",
            "The brief asks for a waitlist.",
        ),
        ("toolu_m", "price the plants", "Ferns sell for nine pounds."),
    ];
    let children = helpers(&mut w, &lead, &called);
    let mut app = App::open(w);
    for ((_, description, text), child) in called.iter().zip(&children) {
        app.click_card(description);
        assert_eq!(app.shown(), Some(tabs::Item::Run(child.clone())));
        app.until_run_says(text);
        assert!(bounds(&mut app.vcx, "thread-list-run").is_some());
    }
    click(&mut app.vcx, "subagents-chat");
    let first = leak(format!("open-subagent-{}", children[0]));
    assert!(bounds(&mut app.vcx, first).is_none());
    click(&mut app.vcx, "subagents-more");
    let popup = bounds(&mut app.vcx, "subagents-menu").unwrap();
    let target = bounds(&mut app.vcx, first).unwrap();
    if !popup.contains(&target.center()) {
        app.vcx.simulate_event(gpui::ScrollEvent {
            position: popup.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), -popup.size.height)),
            ..Default::default()
        });
        app.vcx.run_until_parked();
    }
    assert!(popup.contains(&bounds(&mut app.vcx, first).unwrap().center()));
    click(&mut app.vcx, first);
    assert_eq!(app.shown(), Some(tabs::Item::Run(children[0].clone())));
    app.until_run_says(called[0].2);
    app.click_card(called[0].1);
    assert_eq!(app.shown(), Some(tabs::Item::Run(children[0].clone())));
    let titles = app.titles();
    assert_eq!(titles.len(), called.len(), "one tab each: {titles:?}");
    for ((_, description, _), (text, tip)) in called.iter().zip(&titles) {
        assert_eq!(text, description);
        assert_eq!(*tip, format!("Subagent of Lead: {description}"));
    }
}

#[test]
fn the_tab_bar_opens_the_leads_run_whose_raw_terminal_is_shown() {
    let mut w = world();
    let lead = lead_run(&w);
    let project = w.snapshot.projects[&FERNLEAF].clone();
    let lease = project.run(lead.run).unwrap().latest().unwrap();
    w.live = (lead.agent, lease);
    w.infos.retain(|i| i.key != lead);
    w.infos
        .push(info(lead.clone(), 0, ThreadState::Ended, true, &project));
    let mut app = App::open(w);
    until(&mut app.vcx, "the lead's button is drawn", |vcx| {
        bounds(vcx, "lead-run").is_some()
    });
    click(&mut app.vcx, "lead-run");
    assert_eq!(app.shown(), Some(tabs::Item::Run(lead)));
    until(&mut app.vcx, "its raw terminal is offered", |vcx| {
        bounds(vcx, "raw-terminal").is_some()
    });
    click(&mut app.vcx, "raw-terminal");
    let pane = app.run_pane();
    until(&mut app.vcx, "its screen is drawn", |vcx| {
        let raw = pane.read_with(vcx, |t, cx| t.raw_shown(cx));
        raw.is_some_and(|raw| raw.lease == lease && !raw.screen.is_empty())
            && bounds(vcx, "raw-terminal-pane").is_some()
    });
}
