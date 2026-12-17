use super::*;
use crate::fixtures::{info, run_item};
use serde_json::json;
use x100_core::id::ActionId;
use x100_core::thread::{
    ActionStep, ItemBody, Pos, ThreadItem, ThreadKind, ThreadState, Visibility,
};

struct Thread {
    view: View,
    next: u64,
}

impl Thread {
    fn new() -> Thread {
        Thread {
            view: View::default(),
            next: 0,
        }
    }

    fn push(&mut self, body: ItemBody) -> &mut Thread {
        self.next += 1;
        self.view.push(run_item(
            self.next,
            1_000 + self.next,
            format!("i-{}", self.next),
            body,
        ));
        self
    }

    fn call(&mut self, id: &str, name: &str) -> &mut Thread {
        self.push(ItemBody::ToolCall {
            call: id.into(),
            name: name.into(),
            input: json!({ "command": format!("{name} {id}") }),
        })
    }

    fn result(&mut self, id: &str, output: &str, is_error: bool) -> &mut Thread {
        self.push(ItemBody::ToolResult {
            call: id.into(),
            output: output.into(),
            is_error,
        })
    }

    fn action(&mut self, n: u128, kind: &str, text: &str, steps: Vec<Step>) -> &mut Thread {
        let at = Timestamp::from_millis(1_000 + self.next);
        self.push(ItemBody::Action {
            action: ActionId::from_u128(n),
            brief: x100_core::thread::ActionBrief {
                kind: kind.into(),
                text: text.into(),
            },
            steps: steps
                .into_iter()
                .map(|step| ActionStep { at, step })
                .collect(),
        })
    }

    fn think(&mut self, text: &str) -> &mut Thread {
        self.push(ItemBody::Thinking { text: text.into() })
    }

    fn say(&mut self, text: &str) -> &mut Thread {
        self.push(ItemBody::Text { text: text.into() })
    }

    fn shown(&self) -> Vec<Shown> {
        items(&self.view)
    }
}

fn failed(error: &str) -> Step {
    Step::Failed {
        error: error.into(),
    }
}

fn groups(shown: &[Shown]) -> Vec<&Group> {
    shown
        .iter()
        .filter_map(|s| match &s.item {
            Item::Group(g) => Some(g),
            _ => None,
        })
        .collect()
}

fn rows(shown: &[Shown]) -> Vec<String> {
    shown
        .iter()
        .map(|s| match &s.item {
            Item::Group(g) => format!("group: {}", g.summary()),
            Item::Message { text, .. } => format!("message: {text}"),
            Item::Action(a) => format!("action: {}", action_line(a)),
            Item::Subagent(s) => format!("subagent: {}", sub_title(s)),
            Item::Delegated(t, _) => format!("delegated: {}", call_line(t)),
            Item::Separator(at, what) => format!("separator: {}", what.words(at.turn)),
            Item::RunBoundary { .. } => "run".into(),
            other => format!("{other:?}"),
        })
        .collect()
}

#[test]
fn tool_thinking_outcome_tool_thinking_is_one_group_and_the_failed_call_keeps_its_reason() {
    let mut t = Thread::new();
    t.say("Starting.")
        .call("a", "Bash")
        .result("a", "ok", false)
        .think("Now the report.")
        .call("b", "mcp__x100__report")
        .action(1, "tool", "report", vec![Step::Proposed])
        .action(
            1,
            "tool",
            "report",
            vec![failed("task T-3 is Done, not in progress")],
        )
        .result("b", "refused", true)
        .think("It was already done.")
        .say("Done.");
    let shown = t.shown();
    assert_eq!(
        rows(&shown),
        [
            "message: Starting.",
            "group: Ran 2 commands",
            "message: Done.",
        ]
    );
    let group = groups(&shown)[0];
    assert_eq!(group.failures(), 1);
    let keys: Vec<String> = group.parts.iter().map(Part::key).collect();
    assert_eq!(keys, ["call:a", "thinking:1", "call:b", "thinking:2"]);
    let Part::Call {
        outcome: Some(outcome),
        ..
    } = &group.parts[2]
    else {
        panic!("the report's outcome is on its call: {group:#?}");
    };
    assert_eq!(
        outcome_line(outcome),
        "x100 failed: task T-3 is Done, not in progress"
    );
}

#[test]
fn same_name_calls_with_a_late_failure_keep_their_outcomes_unassigned_and_shown_once() {
    let mut t = Thread::new();
    t.call("a", "mcp__x100__comment")
        .action(1, "tool", "comment", vec![Step::Proposed, Step::CarriedOut])
        .result("a", "posted", false)
        .call("b", "mcp__x100__comment")
        .action(2, "tool", "comment", vec![Step::Proposed]);
    let first_page = t.shown();
    assert_eq!(groups(&first_page)[0].failures(), 0);

    t.action(2, "tool", "comment", vec![failed("the task is closed")])
        .result("b", "posted", false);
    let shown = t.shown();
    assert_eq!(rows(&shown), ["group: Ran 2 commands"]);
    let group = groups(&shown)[0];
    assert!(
        group.parts.iter().all(|p| !matches!(
            p,
            Part::Call {
                outcome: Some(_),
                ..
            }
        )),
        "neither call can be told apart: {group:#?}"
    );
    let outcomes: Vec<String> = group
        .parts
        .iter()
        .filter_map(|p| match p {
            Part::Outcome(a) => Some(outcome_line(a)),
            _ => None,
        })
        .collect();
    assert_eq!(
        outcomes,
        ["x100 carried out", "x100 failed: the task is closed"]
    );
}

#[test]
fn a_proposal_and_its_outcome_on_different_pages_attach_to_the_one_call_that_matches() {
    let mut t = Thread::new();
    t.call("a", "Bash").call("b", "mcp__x100__report").action(
        7,
        "tool",
        "report",
        vec![Step::Proposed],
    );
    let before = t.shown();
    assert!(matches!(
        &groups(&before)[0].parts[1],
        Part::Call { outcome: Some(a), .. } if a.action == ActionId::from_u128(7)
    ));
    t.action(7, "tool", "report", vec![Step::CarriedOut]);
    let shown = t.shown();
    let group = groups(&shown)[0];
    assert_eq!(group.parts.len(), 2, "{group:#?}");
    assert!(matches!(
        &group.parts[1],
        Part::Call { outcome: Some(a), .. } if outcome_line(a) == "x100 carried out"
    ));
    assert_eq!(group.summary(), "Ran 2 commands");
}

#[test]
fn a_hold_and_then_its_denial_stay_outside_the_group_as_they_arrive() {
    let mut t = Thread::new();
    t.call("a", "Bash").call("b", "mcp__x100__task").action(
        3,
        "tool",
        "task",
        vec![Step::Proposed],
    );
    assert_eq!(rows(&t.shown()), ["group: Ran 2 commands"]);

    t.action(3, "tool", "task", vec![Step::Held]);
    assert_eq!(
        rows(&t.shown()),
        [
            "group: Ran 2 commands",
            "action: x100 · tool task · held for you",
        ]
    );

    t.action(3, "tool", "task", vec![Step::Denied])
        .result("b", "denied", true)
        .call("c", "Bash");
    assert_eq!(
        rows(&t.shown()),
        [
            "group: Ran 2 commands",
            "action: x100 · tool task · denied",
            "group: Ran 1 command",
        ]
    );
}

#[test]
fn merges_failed_endings_and_subagents_are_never_inside_a_group() {
    let mut t = Thread::new();
    t.call("a", "Bash")
        .action(
            4,
            "merge",
            "merge T-1",
            vec![Step::Proposed, Step::CarriedOut],
        )
        .call("b", "Bash")
        .push(ItemBody::TurnEnded {
            how: TurnEnd::Failed {
                detail: "the provider stopped".into(),
            },
        })
        .call("c", "Bash")
        .push(ItemBody::TurnEnded {
            how: TurnEnd::Interrupted,
        })
        .call("d", "Bash")
        .push(ItemBody::ToolCall {
            call: "toolu_live".into(),
            name: "Agent".into(),
            input: json!({ "description": "look around" }),
        })
        .push(ItemBody::SubagentStart {
            call: "toolu_live".into(),
            child_run: None,
            kind: Some("Explore".into()),
            description: Some("look around".into()),
            model: None,
            agent: None,
        })
        .call("e", "Bash")
        .push(ItemBody::ToolCall {
            call: "toolu_lost".into(),
            name: "Task".into(),
            input: json!({ "description": "never captured" }),
        })
        .call("f", "Bash");
    assert_eq!(
        rows(&t.shown()),
        [
            "group: Ran 1 command",
            "action: x100 · merge T-1 · carried out",
            "group: Ran 1 command",
            "separator: Turn 1 failed: the provider stopped",
            "group: Ran 1 command",
            "separator: Turn 1 interrupted",
            "group: Ran 1 command",
            "subagent: look around",
            "group: Ran 1 command",
            "delegated: Task never captured",
            "group: Ran 1 command",
        ]
    );
}

#[test]
fn a_completed_turn_draws_no_separator_so_its_work_joins_the_next_turns() {
    let mut t = Thread::new();
    t.push(ItemBody::TurnStarted)
        .call("a", "Bash")
        .push(ItemBody::TurnEnded {
            how: TurnEnd::Completed,
        })
        .push(ItemBody::TurnStarted)
        .call("b", "Bash")
        .push(ItemBody::TurnEnded {
            how: TurnEnd::Completed,
        });
    assert_eq!(rows(&t.shown()), ["group: Ran 2 commands"]);
}

#[test]
fn a_run_change_divides_groups() {
    let p = ProjectState::fold(&x100_core::testing::fernleaf().log).expect("the log folds");
    let info = |run: u128, started: u64| info(run, ThreadState::Ended, started);
    let mut first = Thread::new();
    first.call("a", "Bash");
    let mut second = Thread::new();
    second.call("b", "Bash");
    let mut shown = run_items(&p, &info(1, 10), &first.view);
    shown.extend(run_items(&p, &info(2, 20), &second.view));
    assert_eq!(
        rows(&shown),
        ["run", "group: Ran 1 command", "run", "group: Ran 1 command"]
    );
}

#[test]
fn an_approved_command_stays_visible_after_it_is_carried_out() {
    let mut t = Thread::new();
    t.call("a", "Bash")
        .action(
            5,
            "command",
            "rm -rf build",
            vec![Step::Proposed, Step::Held, Step::Approved, Step::CarriedOut],
        )
        .call("b", "Bash");
    assert_eq!(
        rows(&t.shown()),
        [
            "group: Ran 1 command",
            "action: x100 · command rm -rf build · carried out",
            "group: Ran 1 command",
        ]
    );
}

#[test]
fn messages_and_report_summaries_in_an_agents_own_thread_have_no_author_line() {
    let posted = |route: x100_core::message::Route| {
        let mut lead = View::default();
        lead.push(ThreadItem {
            thread: "lead".into(),
            position: Pos(1),
            after: Seq(1),
            thread_kind: ThreadKind::Lead,
            run_id: None,
            task_id: None,
            agent_id: None,
            lease: None,
            parent_call: None,
            turn: None,
            author: "lead".into(),
            at: Timestamp::from_millis(5),
            visibility: Visibility::Shared,
            item_id: "message:1".into(),
            streaming: false,
            read_state: None,
            body: ItemBody::LeadMessage {
                message: x100_core::id::MessageId::from_u128(1),
                route,
                text: "Hello".into(),
                attachments: vec![],
                in_reply_to: None,
                question: None,
                written: None,
            },
        });
        match items(&lead).remove(0).item {
            Item::Posted(p) => p,
            other => panic!("{other:?}"),
        }
    };
    let from_lead = posted(x100_core::message::Route::LeadToBuilder);
    assert_eq!((from_lead.label(), from_lead.builder()), (None, false));
    let from_builder = posted(x100_core::message::Route::BuilderToLead);
    assert_eq!((from_builder.label(), from_builder.builder()), (None, true));

    let mut report = View::default();
    report.blocks.push(Block::LeadReport {
        at: Timestamp::from_millis(6),
        task: x100_core::id::TaskId::from_u128(3),
        seq: x100_core::event::Seq(9),
        outcome: x100_core::task::Outcome::Completed,
        summary: "Shipped.".into(),
    });
    report.after.push(Seq(9));
    let Item::Posted(report) = items(&report).remove(0).item else {
        panic!("a report is a posted message");
    };
    assert_eq!(report.text, "Shipped.");
    assert_eq!((report.label(), report.builder()), (None, false));
}

#[test]
fn model_handoffs_name_both_models_at_the_new_turn_and_stay_outside_the_command_list() {
    let old = Lease::first(x100_core::id::RunId::from_u128(1));
    let mut t = Thread::new();
    let start = |model: &str| ItemBody::ConnectionStarted {
        from: Some(old),
        model: model.into(),
        effort: Effort::High,
    };
    t.push(start("second"));
    let visible = |t: &Thread| {
        let rows = items_with_models(&t.view, |lease| {
            assert_eq!(lease, old);
            Some("first".into())
        });
        folded(coalesced(rows), true, |_| false)
            .into_iter()
            .filter_map(|row| match row.item {
                Item::Separator(at, sep @ Separator::Handoff { .. }) => Some(sep.words(at.turn)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert!(visible(&t).is_empty());
    t.push(ItemBody::TurnStarted)
        .call("first-tool", "Bash")
        .result("first-tool", "", false)
        .push(start("second"))
        .push(ItemBody::TurnStarted)
        .push(ItemBody::ModelChange {
            model: "second".into(),
            effort: Some(Effort::Low),
        })
        .call("next", "Read")
        .push(ItemBody::ModelChange {
            model: "third".into(),
            effort: None,
        })
        .think("Recap.");
    assert_eq!(
        visible(&t),
        [
            "Model handoff · first → second",
            "Model handoff · second → third"
        ]
    );
}
