use super::*;
use x100_core::id::{AgentId, RunId};

fn at(ms: u64) -> Timestamp {
    Timestamp::from_millis(ms)
}

fn row(key: &str, item: Item) -> Shown {
    Shown {
        after: Seq(0),
        key: key.into(),
        item,
    }
}

fn message(key: &str) -> Shown {
    row(
        key,
        Item::Message {
            from: FileFrom::Main,
            at: at(1),
            text: key.into(),
        },
    )
}

fn input(key: &str) -> Shown {
    row(
        key,
        Item::Input {
            kind: x100_core::thread::InputKind::Delivery,
            at: at(1),
            text: "A message from the builder.".into(),
        },
    )
}

#[test]
fn changing_context_and_in_session_messages_have_distinct_labels() {
    let text = "A message from the builder.\nPlease use blue.";
    assert_eq!(
        input_words(InputKind::InitialContext, text),
        "Initial context"
    );
    assert_eq!(
        input_words(InputKind::Builder, text),
        "Input · A message from the builder."
    );
    assert_eq!(
        input_words(InputKind::Steer, text),
        "Steering · A message from the builder."
    );
}

fn woke(key: &str) -> Shown {
    row(
        key,
        Item::RunBoundary {
            at: Some(at(1)),
            title: "Woken by its inbox · 10:04".into(),
            start: RunStart::Woken,
        },
    )
}

fn started(key: &str, start: RunStart) -> Shown {
    row(
        key,
        Item::RunBoundary {
            at: Some(at(1)),
            title: key.into(),
            start,
        },
    )
}

fn stamp() -> x100_core::thread::Stamp {
    x100_core::thread::Stamp {
        at: at(1),
        turn: None,
    }
}

fn separator(key: &str, sep: Separator) -> Shown {
    row(key, Item::Separator(stamp(), sep))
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
    row(
        key,
        Item::Group(Group {
            parts,
            from: x100_proto::FileFrom::Main,
        }),
    )
}

fn call(call: &str, name: &str) -> Part {
    Part::Call {
        tool: tool(call, name),
        outcome: None,
    }
}

#[test]
fn a_preview_ends_the_block_after_consecutive_reads_and_before_the_next_command() {
    let read = |path: &str| {
        let mut tool = tool(path, "Read");
        tool.input = serde_json::json!({"file_path": path});
        Part::Call {
            tool,
            outcome: None,
        }
    };
    let rows = vec![
        input("one"),
        work(
            "files",
            vec![read("a.png"), read("b.txt"), call("build", "Bash")],
        ),
        input("two"),
        work("check", vec![call("check", "Bash")]),
    ];
    let picture = |file| matches!(file, FileRead::Path { path, .. } if path == "a.png");
    let closed = folded_with_media(rows.clone(), true, |_| false, picture);
    assert_eq!(closed.len(), 2);
    let (Item::Fold(first), Item::Fold(last)) = (&closed[0].item, &closed[1].item) else {
        panic!()
    };
    assert_eq!((first.commands, first.file_reads.len()), (2, 2));
    assert_eq!((last.commands, last.file_reads.len()), (2, 0));
    let open = folded_with_media(
        rows,
        true,
        |key| last.flip.iter().any(|k| k == key),
        picture,
    );
    assert_eq!(open.len(), 5);
    assert_eq!(open[0], closed[0]);
    assert!(matches!(&open[2].item, Item::Group(g) if g.parts == [call("build", "Bash")]));
    assert!(matches!(&open[3].item, Item::Input { .. }));
    assert_eq!(open[4].key, "check");
}

#[test]
fn a_fold_keeps_each_file_reads_run_even_when_both_runs_name_the_same_path() {
    use crate::fixtures::run_item;
    use x100_core::thread::ItemBody;
    use x100_proto::FileFrom;

    let agent = AgentId::from_u128(1);
    let keys = [RunId::from_u128(2), RunId::from_u128(3)].map(|run| ThreadKey::run(agent, run));
    let mut view = View::default();
    view.push(run_item(
        1,
        1_000,
        "call".into(),
        ItemBody::ToolCall {
            call: "read".into(),
            name: "Read".into(),
            input: serde_json::json!({"file_path": "shot.png"}),
        },
    ));
    view.push(run_item(
        2,
        1_001,
        "result".into(),
        ItemBody::ToolResult {
            call: "read".into(),
            output: String::new(),
            is_error: false,
        },
    ));
    let rows = keys
        .iter()
        .flat_map(|key| items_for_run(&view, key))
        .collect();
    let folded = folded(rows, false, |_| false);
    let expected = keys.map(|key| FileRead::Path {
        path: "shot.png".into(),
        image: false,
        from: FileFrom::Run {
            agent,
            run: key.run,
        },
    });
    assert_eq!(fold_of(&folded).file_reads, expected);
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
            from: FileFrom::Main,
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

fn fold_of(rows: &[Shown]) -> &Fold {
    rows.iter()
        .find_map(|r| match &r.item {
            Item::Fold(f) => Some(f),
            _ => None,
        })
        .expect("a fold")
}

#[derive(Default)]
struct Open(std::collections::HashSet<String>);

impl Open {
    fn with(keys: &[&str]) -> Self {
        Open(keys.iter().map(|k| (*k).to_owned()).collect())
    }

    fn has(&self) -> impl Fn(&str) -> bool + '_ {
        |k| self.0.contains(k)
    }

    fn flip(&mut self, fold: &Fold) {
        for k in &fold.flip {
            if !self.0.remove(k) {
                self.0.insert(k.clone());
            }
        }
    }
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
    let shown = folded(rows, false, |_| false);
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
fn a_fold_is_collapsed_until_opened_and_then_shows_its_rows_as_they_were() {
    let rows = vec![woke("woke"), input("in-1"), message("said")];
    let mut open = Open::default();
    let closed = folded(rows.clone(), false, open.has());
    assert_eq!(shape(&closed), ["fold of 2", "said"]);
    open.flip(fold_of(&closed));
    let shown = folded(rows.clone(), false, open.has());
    assert_eq!(shape(&shown), ["fold of 2", "woke", "in-1", "said"]);
    assert!(fold_of(&shown).open);
    open.flip(fold_of(&shown));
    assert_eq!(
        shape(&folded(rows, false, open.has())),
        ["fold of 2", "said"]
    );
}

fn action_numbered(key: &str, id: u128, steps: Vec<Step>) -> Shown {
    row(
        key,
        Item::Action(ActionBlock {
            at: at(6),
            action: x100_core::id::ActionId::from_u128(id),
            brief: x100_core::thread::ActionBrief {
                kind: "tool".into(),
                text: "ask".into(),
            },
            steps: steps.into_iter().map(|s| (at(6), s)).collect(),
        }),
    )
}

fn action(key: &str, steps: Vec<Step>) -> Shown {
    action_numbered(key, 7, steps)
}

#[test]
fn a_held_action_stays_outside_until_it_is_settled_and_then_folds_with_its_neighbours() {
    let around = |held: Shown| vec![input("in-1"), input("in-2"), held, input("in-3")];
    assert_eq!(
        shape(&folded(
            around(action("held", vec![Step::Held])),
            false,
            |_| false
        )),
        ["fold of 2", "held", "in-3"]
    );
    assert_eq!(
        shape(&folded(
            around(action("held", vec![Step::Held, Step::Approved])),
            false,
            |_| false
        )),
        ["fold of 4"]
    );
}

#[test]
fn cards_questions_unsettled_holds_and_agent_runs_stay_outside() {
    let rows = vec![
        input("in-1"),
        input("in-2"),
        need("card"),
        input("in-3"),
        input("in-4"),
        question("asks"),
        input("in-5"),
        delegated("delegated"),
        input("in-6"),
        subagent("subagent"),
        input("in-7"),
        action("held", vec![Step::Held]),
        input("in-8"),
    ];
    assert_eq!(
        shape(&folded(rows, false, |_| false)),
        [
            "fold of 2",
            "card",
            "fold of 2",
            "asks",
            "in-5",
            "delegated",
            "in-6",
            "subagent",
            "in-7",
            "held",
            "in-8"
        ]
    );
}

#[test]
fn the_summary_says_what_the_fold_holds_in_the_order_it_came() {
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
    assert_eq!(summary(&rows, false), "Ran 5 commands");
    assert_eq!(
        summary(
            &[
                separator(
                    "sep",
                    Separator::ConnectionStarted {
                        first: true,
                        model: "fake-one".into()
                    }
                ),
                row("pack", Item::Pack(at(1), 1200)),
            ],
            false
        ),
        "A new connection, a system prompt"
    );
    assert_eq!(
        summary(
            &[
                started("handoff", RunStart::Handoff),
                started("resumed", RunStart::Resumed),
                input("in-1"),
                started("new", RunStart::New),
            ],
            false
        ),
        "A connection handoff, resumed its session, an input, a new run",
        "a handoff and a resumed session are named as what they are, in the order they came"
    );
    assert_eq!(
        summary(
            &[work("work", vec![call("a", "Custom")]), input("in")],
            false
        ),
        "Ran 1 command",
        "the work came first, so it is named first"
    );
}

#[test]
fn delegations_and_subagents_are_counted_and_a_working_subagent_is_said() {
    let rows = [delegated("delegated"), subagent("subagent"), input("in")];
    assert_eq!(
        summary(&rows, true),
        "A delegation, a subagent, an input \u{b7} 1 subagent working"
    );
    assert_eq!(
        summary(&rows, false),
        "A delegation, a subagent, an input",
        "once its parent has ended a subagent is not working"
    );
}

#[test]
fn x100_actions_in_a_work_group_and_beside_it_count_together() {
    let inside = match action_numbered("inside", 7, vec![Step::Approved]).item {
        Item::Action(a) => Part::Outcome(a),
        _ => unreachable!(),
    };
    assert_eq!(
        summary(
            &[
                input("in-1"),
                work("work-1", vec![call("a", "Custom"), inside]),
                action_numbered("beside", 8, vec![Step::Approved]),
            ],
            false
        ),
        "Ran 3 commands"
    );
}

#[test]
fn failures_errors_denials_and_running_work_show_on_a_closed_fold() {
    let mut failing = tool("bad", "Bash");
    failing.result = Some(("exit 1".into(), true));
    let rows = vec![
        work(
            "work",
            vec![Part::Call {
                tool: failing,
                outcome: None,
            }],
        ),
        input("in"),
    ];
    let shown = folded(rows, false, |_| false);
    assert_eq!(fold_of(&shown).summary, "Ran 1 command");
    assert!(
        !fold_of(&shown).failed,
        "a command failure alone is not a blocker"
    );

    for (key, sep) in [
        ("turn", Separator::TurnFailed("crashed".into())),
        ("error", Separator::Error("no route".into())),
    ] {
        let shown = folded(vec![input("in"), separator(key, sep)], false, |_| false);
        assert!(fold_of(&shown).failed, "{key} marks the fold as failed");
    }
    let calm = folded(vec![input("a"), input("b")], false, |_| false);
    assert!(!fold_of(&calm).failed);

    assert_eq!(
        summary(
            &[
                input("in"),
                action_numbered("denied", 9, vec![Step::Held, Step::Denied]),
            ],
            false
        ),
        "Ran 1 command",
        "attempts count once without tinting the group"
    );

    let mut going = tool("going", "Bash");
    going.result = None;
    assert_eq!(
        summary(
            &[
                input("in"),
                work(
                    "work",
                    vec![Part::Call {
                        tool: going,
                        outcome: None
                    }]
                )
            ],
            true
        ),
        "Ran 1 command"
    );
}

#[test]
fn a_fold_opens_when_a_member_was_open_and_stays_shut_once_closed() {
    let mut open = Open::with(&["work"]);
    let lone = vec![work("work", vec![call("a", "Bash")])];
    assert_eq!(shape(&folded(lone, false, open.has())), ["work"]);
    let grown = vec![work("work", vec![call("a", "Bash")]), input("in")];
    let shown = folded(grown.clone(), false, open.has());
    assert!(
        fold_of(&shown).open,
        "the reader had the work open, so the fold it joins opens"
    );
    open.flip(fold_of(&shown));
    let shown = folded(grown.clone(), false, open.has());
    assert!(
        !fold_of(&shown).open,
        "closing it holds though the work stays open"
    );
    let more: Vec<Shown> = grown.into_iter().chain([input("in-2")]).collect();
    assert!(
        !fold_of(&folded(more, false, open.has())).open,
        "a row arriving later does not reopen it"
    );
}

#[test]
fn two_folds_that_merge_open_when_either_was_open() {
    let rows = |held: Shown| {
        vec![
            input("in-1"),
            input("in-2"),
            held,
            input("in-3"),
            input("in-4"),
        ]
    };
    let mut open = Open::default();
    let split = folded(rows(action("held", vec![Step::Held])), false, open.has());
    assert_eq!(shape(&split), ["fold of 2", "held", "fold of 2"]);
    let Item::Fold(second) = &split[2].item else {
        unreachable!()
    };
    open.flip(second);
    let merged = folded(
        rows(action("held", vec![Step::Held, Step::Approved])),
        false,
        open.has(),
    );
    assert_eq!(shape(&merged)[0], "fold of 5");
    assert!(
        fold_of(&merged).open,
        "the second half was open, so the merged fold is"
    );
}

fn pack(key: &str, chars: usize) -> Shown {
    row(key, Item::Pack(at(1), chars))
}

fn took_over(key: &str, model: &str) -> Shown {
    separator(
        key,
        Separator::ConnectionStarted {
            first: false,
            model: model.into(),
        },
    )
}

fn outcome(id: u128) -> Part {
    match action_numbered("o", id, vec![Step::Approved]).item {
        Item::Action(a) => Part::Outcome(a),
        _ => unreachable!(),
    }
}

fn notice(key: &str) -> Shown {
    row(
        key,
        Item::Posted(Posted {
            from: FileFrom::Main,
            by: By::X100,
            at: at(5),
            text: "The project has reached its usage limit.".into(),
            files: vec![],
            question: None,
            answered: None,
        }),
    )
}

#[test]
fn the_owners_run_of_dividers_inputs_warnings_errors_and_work_is_one_fold() {
    let work_parts: Vec<Part> = [call("bash", "Bash")]
        .into_iter()
        .chain((0..15).map(|n| call(&format!("t{n}"), "Custom")))
        .chain((0..7).map(|n| outcome(100 + n)))
        .collect();
    let rows = vec![
        message("before"),
        pack("pack-1", 25024),
        took_over("luna", "gpt-5.6-luna"),
        input("preview"),
        input("builder"),
        separator("warning", Separator::Warning("last stderr: ERROR".into())),
        separator("error", Separator::Error("unexpected status 402".into())),
        separator(
            "failed",
            Separator::TurnFailed("402 Payment Required".into()),
        ),
        pack("pack-2", 26014),
        took_over("haiku", "claude-haiku-5-5"),
        input("in-3"),
        input("in-4"),
        work("work", work_parts),
        message("after"),
    ];
    let shown = folded(rows, false, |_| false);
    assert_eq!(shape(&shown), ["before", "fold of 12", "after"]);
    let fold = fold_of(&shown);
    assert_eq!(fold.summary, "Ran 23 commands");
    assert!(
        fold.failed,
        "it holds an error, so it is drawn in the failure colour"
    );
}

#[test]
fn x100s_own_notices_fold_while_the_agents_and_builders_words_stand_alone() {
    let rows = vec![
        input("in-1"),
        notice("budget"),
        input("in-2"),
        question("asks"),
    ];
    let shown = folded(rows, false, |_| false);
    assert_eq!(shape(&shown), ["fold of 3", "asks"]);
    assert_eq!(
        fold_of(&shown).summary,
        "2 inputs, an x100 notice",
        "counts gather in the place of their first appearance"
    );
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % sides
    }
}

fn any_row(dice: &mut Dice, n: usize) -> Shown {
    let key = format!("row-{n}");
    match dice.roll(17) {
        0 => message(&key),
        1 => question(&key),
        2 => need(&key),
        3 => action(&key, vec![Step::Held]),
        4 => action(&key, vec![Step::Held, Step::Denied]),
        5 => input(&key),
        6 => woke(&key),
        7 => started(&key, RunStart::Handoff),
        8 => pack(&key, 100),
        9 => took_over(&key, "fake"),
        10 => separator(&key, Separator::Warning("w".into())),
        11 => separator(&key, Separator::Error("e".into())),
        12 => separator(&key, Separator::TurnFailed("f".into())),
        13 => work(&key, vec![call(&key, "Bash")]),
        14 => delegated(&key),
        15 => subagent(&key),
        _ => notice(&key),
    }
}

fn stands_between(item: &Item) -> bool {
    match item {
        Item::Delegated(_, Some(_)) | Item::Subagent(_) | Item::Message { .. } | Item::Need(_) => {
            true
        }
        Item::Posted(p) => p.by != By::X100,
        Item::Action(a) => matches!(a.standing(), Step::Held),
        _ => false,
    }
}

#[test]
fn over_a_long_mixed_thread_no_two_event_blocks_are_ever_adjacent() {
    for seed in 1..=40 {
        let mut dice = Dice(seed);
        let rows: Vec<Shown> = (0..400).map(|n| any_row(&mut dice, n)).collect();
        let shown = folded(rows.clone(), seed % 2 == 0, |_| false);
        let blocks: Vec<bool> = shown.iter().map(|r| !stands_between(&r.item)).collect();
        assert!(
            blocks.windows(2).all(|w| !(w[0] && w[1])),
            "seed {seed}: two event blocks touch in {:?}",
            shape(&shown)
        );
        let inside: usize = shown
            .iter()
            .map(|r| match &r.item {
                Item::Fold(f) => f.rows,
                _ => 1,
            })
            .sum();
        assert_eq!(
            inside,
            rows.len(),
            "seed {seed}: every row is shown or folded once"
        );
    }
}

const FIRST: &str = "gpt-6.3-astra";

fn first_connection(key: &str) -> Shown {
    separator(
        key,
        Separator::ConnectionStarted {
            first: true,
            model: FIRST.into(),
        },
    )
}

fn notices_of(rows: &[Shown]) -> Vec<&Notices> {
    rows.iter()
        .filter_map(|r| match &r.item {
            Item::Notices(n) => Some(n),
            _ => None,
        })
        .collect()
}

#[test]
fn a_runs_start_is_one_line_in_order_that_keeps_every_exact_detail() {
    let shown = coalesced(vec![
        woke("woke"),
        pack("pack", 22_739),
        first_connection("first"),
        input("in-1"),
        input("in-2"),
    ]);
    assert_eq!(shape(&shown), ["woke", "in-1", "in-2"]);
    let [start] = notices_of(&shown)[..] else {
        panic!("{shown:#?}");
    };
    assert_eq!(
        start.line(),
        "Woken by its inbox · 10:04 · system prompt · first connection on gpt-6.3-astra"
    );
    assert_eq!(
        start.words(),
        [
            "Woken by its inbox · 10:04",
            "System prompt · 22739 characters",
            "The agent's first connection, on gpt-6.3-astra",
        ]
    );

    let changed = coalesced(vec![
        pack("pack", 9),
        took_over("new", "fake"),
        separator(
            "model",
            Separator::ModelChanged {
                model: "fake-two".into(),
                effort: Some(Effort::High),
            },
        ),
    ]);
    let [change] = notices_of(&changed)[..] else {
        panic!("{changed:#?}");
    };
    assert_eq!(
        change.line(),
        "System prompt · new connection on fake · model changed to fake-two"
    );
    assert_eq!(
        change.words()[2],
        "The model changed to fake-two at High effort"
    );
}

#[test]
fn runs_that_start_one_after_the_other_never_share_a_line() {
    let shown = coalesced(vec![
        started("one", RunStart::New),
        pack("pack-1", 10),
        first_connection("first-1"),
        started("two", RunStart::Resumed),
        took_over("new-2", "fake"),
        started("three", RunStart::Handoff),
        started("four", RunStart::New),
    ]);
    assert_eq!(shape(&shown), ["one", "two", "three", "four"]);
    let lines: Vec<String> = notices_of(&shown).iter().map(|n| n.line()).collect();
    assert_eq!(
        lines,
        [
            "One · system prompt · first connection on gpt-6.3-astra",
            "Two · new connection on fake",
        ],
        "a run that says nothing but its start stays a lone row"
    );
}

#[test]
fn any_other_row_splits_the_notices_around_it_and_is_left_as_it_was() {
    let others = [
        message("other"),
        input("other"),
        question("other"),
        notice("other"),
        need("other"),
        action("other", vec![Step::Held]),
        action("other", vec![Step::Held, Step::Denied]),
        work("other", vec![call("a", "Bash")]),
        delegated("other"),
        subagent("other"),
        separator("other", Separator::Warning("w".into())),
        separator("other", Separator::Error("e".into())),
        separator("other", Separator::TurnFailed("f".into())),
        separator("other", Separator::TurnInterrupted),
        separator("other", Separator::Compaction(Some("c".into()))),
        separator("other", Separator::CaptureGap(Partial::SummaryOnly)),
    ];
    for other in others {
        let shown = coalesced(vec![
            woke("woke"),
            pack("pack-1", 10),
            other.clone(),
            pack("pack-2", 20),
            took_over("new", "fake"),
        ]);
        assert_eq!(shape(&shown), ["woke", "other", "pack-2"], "{other:?}");
        assert_eq!(shown[1], other);
        assert_eq!(notices_of(&shown).len(), 2, "{other:?}");
    }
}

#[test]
fn a_fold_counts_the_notices_inside_a_line_and_opens_on_the_line() {
    let rows = vec![
        woke("woke"),
        pack("pack", 10),
        first_connection("first"),
        input("in-1"),
        message("said"),
    ];
    let mut open = Open::default();
    let closed = folded(coalesced(rows.clone()), false, open.has());
    assert_eq!(shape(&closed), ["fold of 2", "said"]);
    assert_eq!(
        fold_of(&closed).summary,
        "Woke, a system prompt, a new connection, an input"
    );
    open.flip(fold_of(&closed));
    let shown = folded(coalesced(rows), false, open.has());
    assert_eq!(shape(&shown), ["fold of 2", "woke", "in-1", "said"]);
    assert_eq!(notices_of(&shown).len(), 1);
}

#[test]
fn a_start_with_nothing_else_is_its_line_and_stays_open_as_rows_arrive() {
    let mut rows = vec![woke("woke"), pack("pack", 10)];
    let open = Open::with(&["woke"]);
    let alone = folded(coalesced(rows.clone()), true, open.has());
    assert_eq!(shape(&alone), ["woke"], "a line is not wrapped in a fold");
    assert_eq!(notices_of(&alone).len(), 1);

    rows.push(first_connection("first"));
    let grown = folded(coalesced(rows.clone()), true, open.has());
    assert_eq!(
        shape(&grown),
        ["woke"],
        "the line keeps its key as it grows"
    );
    assert_eq!(notices_of(&grown)[0].words().len(), 3);

    rows.push(input("in-1"));
    let joined = folded(coalesced(rows), true, open.has());
    assert!(
        fold_of(&joined).open,
        "the reader had the line open, so the fold it joins opens"
    );
}

#[test]
fn over_a_long_mixed_thread_no_row_is_lost_moved_or_joined_to_another_run() {
    for seed in 1..=40 {
        let mut dice = Dice(seed);
        let rows: Vec<Shown> = (0..400).map(|n| any_row(&mut dice, n)).collect();
        let shown = coalesced(rows.clone());
        let blocks = notices_of(&shown);
        assert!(!blocks.is_empty(), "seed {seed} joins something");
        for block in blocks {
            assert!(block.rows().len() > 1, "seed {seed}");
            assert!(
                block.rows()[1..]
                    .iter()
                    .all(|r| !matches!(r.item, Item::RunBoundary { .. })),
                "seed {seed}: a run starts inside another's line"
            );
        }
        let flat: Vec<Shown> = shown
            .into_iter()
            .flat_map(|row| match row.item {
                Item::Notices(n) => n.rows().to_vec(),
                _ => vec![row],
            })
            .collect();
        assert_eq!(flat, rows, "seed {seed}");
    }
}

#[test]
fn a_merge_by_x100_is_folded_but_is_not_a_command_the_agent_ran() {
    let mut merge = action("merge", vec![Step::CarriedOut]);
    if let Item::Action(a) = &mut merge.item {
        a.brief.kind = "merge".into();
    }
    let ran = work("work", vec![call("write", "Write")]);
    let shown = folded(vec![input("in"), ran, merge.clone()], false, |_| false);
    let fold = fold_of(&shown);
    assert_eq!((fold.commands, fold.rows), (1, 3));
    assert_eq!(fold.summary, "Ran 1 command");
    let shown = folded(vec![input("in"), merge], false, |_| false);
    assert_eq!(fold_of(&shown).summary, "An input, a merge");
}
