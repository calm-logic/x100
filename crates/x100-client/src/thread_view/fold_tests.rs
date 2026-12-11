use super::*;
use x100_core::id::{AgentId, RunId};

fn at(ms: u64) -> Timestamp {
    Timestamp::from_millis(ms)
}

fn row(key: &str, item: Item) -> Shown {
    Shown {
        key: key.into(),
        item,
    }
}

fn message(key: &str) -> Shown {
    row(
        key,
        Item::Message {
            at: at(1),
            text: key.into(),
        },
    )
}

fn input(key: &str) -> Shown {
    row(
        key,
        Item::Input {
            at: at(1),
            text: "A message from the builder.".into(),
        },
    )
}

fn woke(key: &str) -> Shown {
    row(
        key,
        Item::RunBoundary {
            at: Some(at(1)),
            title: "Woken by its inbox · 10:04".into(),
        },
    )
}

fn tool(call: &str, name: &str) -> Tool {
    Tool {
        at: at(2),
        turn: None,
        call: call.into(),
        name: name.into(),
        input: serde_json::json!({}),
        live: String::new(),
        result: Some(("done".into(), false)),
    }
}

fn work(key: &str, parts: Vec<Part>) -> Shown {
    row(key, Item::Group(Group { parts }))
}

fn call(call: &str, name: &str) -> Part {
    Part::Call {
        tool: tool(call, name),
        outcome: None,
    }
}

fn thought(n: usize) -> Part {
    Part::Thinking {
        at: at(3),
        n,
        text: "Hmm.".into(),
    }
}

fn delegated(key: &str) -> Shown {
    row(
        key,
        Item::Delegated(
            tool(key, "mcp__x100__delegate"),
            Some(ThreadKey::run(AgentId::from_u128(1), RunId::from_u128(2))),
        ),
    )
}

fn subagent(key: &str) -> Shown {
    row(
        key,
        Item::Subagent(Subagent {
            at: at(4),
            turn: None,
            call: key.into(),
            kind: Some("Explore".into()),
            description: None,
            model: None,
            agent: None,
            ended: None,
            partial: vec![],
        }),
    )
}

fn need(key: &str) -> Shown {
    row(
        key,
        Item::Need(x100_core::need::Need::open(x100_core::fold::Waiting {
            kind: x100_core::fold::WaitingKind::Paused,
            since: at(4),
        })),
    )
}

fn question(key: &str) -> Shown {
    row(
        key,
        Item::Posted(Posted {
            by: By::Thread,
            at: at(5),
            text: "Forest greens or ocean blues?".into(),
            files: vec![],
            question: Some(x100_core::id::MessageId::from_u128(9)),
            answered: None,
        }),
    )
}

fn shape(rows: &[Shown]) -> Vec<String> {
    rows.iter()
        .map(|r| match &r.item {
            Item::Fold(f) => format!("fold of {}", f.rows),
            _ => r.key.clone(),
        })
        .collect()
}

#[test]
fn each_run_of_events_between_messages_is_one_fold_and_folds_are_never_adjacent() {
    let rows = vec![
        woke("woke"),
        input("in-1"),
        work("work-1", vec![call("a", "Bash")]),
        message("said-1"),
        message("said-2"),
        input("in-2"),
        work("work-2", vec![thought(1)]),
        message("said-3"),
        work("work-3", vec![call("b", "Bash")]),
    ];
    let shown = folded(rows, |_| false);
    assert_eq!(
        shape(&shown),
        [
            "fold of 3",
            "said-1",
            "said-2",
            "fold of 2",
            "said-3",
            "work-3"
        ],
        "a lone row stays itself rather than a fold of one"
    );
    assert!(
        shown
            .windows(2)
            .all(|w| !(matches!(w[0].item, Item::Fold(_)) && matches!(w[1].item, Item::Fold(_)))),
        "no two folds touch"
    );
    assert_eq!(
        shown[0].key, "fold:woke",
        "a fold is named by its first row"
    );
}

#[test]
fn a_fold_is_collapsed_until_its_key_is_open_and_then_shows_its_rows_as_they_were() {
    let rows = vec![woke("woke"), input("in-1"), message("said")];
    let closed = folded(rows.clone(), |_| false);
    assert_eq!(shape(&closed), ["fold of 2", "said"]);
    let open = folded(rows, |k| k == "fold:woke");
    assert_eq!(shape(&open), ["fold of 2", "woke", "in-1", "said"]);
    assert!(matches!(&open[0].item, Item::Fold(f) if f.open));
}

fn action(key: &str, steps: Vec<Step>) -> Shown {
    row(
        key,
        Item::Action(ActionBlock {
            at: at(6),
            action: x100_core::id::ActionId::from_u128(7),
            brief: x100_core::thread::ActionBrief {
                kind: "tool".into(),
                text: "post to lead".into(),
            },
            steps: steps.into_iter().map(|s| (at(6), s)).collect(),
        }),
    )
}

#[test]
fn a_held_action_stays_outside_until_it_is_settled_and_then_folds_with_its_neighbours() {
    let around = |held: Shown| vec![input("in-1"), input("in-2"), held, input("in-3")];
    assert_eq!(
        shape(&folded(around(action("held", vec![Step::Held])), |_| false)),
        ["fold of 2", "held", "in-3"]
    );
    assert_eq!(
        shape(&folded(
            around(action("held", vec![Step::Held, Step::Approved])),
            |_| false
        )),
        ["fold of 4"]
    );
}

#[test]
fn cards_questions_delegated_runs_and_subagents_stay_outside_any_fold() {
    let rows = vec![
        input("in-1"),
        input("in-2"),
        need("card"),
        input("in-3"),
        input("in-4"),
        question("asks"),
        input("in-5"),
        input("in-6"),
        delegated("delegated"),
        input("in-7"),
        input("in-8"),
        subagent("subagent"),
        input("in-9"),
        input("in-10"),
    ];
    assert_eq!(
        shape(&folded(rows, |_| false)),
        [
            "fold of 2",
            "card",
            "fold of 2",
            "asks",
            "fold of 2",
            "delegated",
            "fold of 2",
            "subagent",
            "fold of 2"
        ]
    );
}

#[test]
fn the_summary_says_what_the_fold_holds_in_short_plain_words() {
    let rows = vec![
        woke("woke"),
        input("in-1"),
        input("in-2"),
        work(
            "work-1",
            vec![call("a", "Bash"), call("t", "Custom"), thought(1)],
        ),
        work(
            "work-2",
            vec![call("b", "Bash"), call("u", "Custom"), call("v", "Other")],
        ),
    ];
    assert_eq!(
        summary(&rows),
        "Woke, 2 inputs, ran 2 commands, used 3 tools and thought once"
    );
    assert_eq!(
        summary(&[
            row(
                "sep",
                Item::Separator(
                    x100_core::thread::Stamp {
                        at: at(1),
                        turn: None
                    },
                    Separator::ConnectionStarted {
                        first: true,
                        model: "fake-one".into()
                    }
                )
            ),
            row("pack", Item::Pack(at(1), 1200)),
        ]),
        "A new connection, a start pack"
    );
    let outcome = match action("done", vec![Step::Approved]).item {
        Item::Action(a) => Part::Outcome(a),
        _ => unreachable!(),
    };
    assert_eq!(
        summary(&[
            input("in-1"),
            work("work-1", vec![call("a", "Custom"), outcome]),
            action("done", vec![Step::Approved]),
        ]),
        "1 input, used 1 tool and took 2 x100 actions",
        "x100's actions in and out of a work group are counted once, together"
    );
}
