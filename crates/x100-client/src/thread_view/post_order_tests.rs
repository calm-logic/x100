use super::*;

const ASKED: Seq = Seq(40);

fn first_message() -> (ProjectState, View, Timestamp, String) {
    let project = ProjectState::fold(&x100_core::testing::fernleaf().log).unwrap();
    let m = project
        .messages()
        .find(|m| m.message.route == x100_core::message::Route::BuilderToLead)
        .expect("the builder wrote to the project lead");
    let mut lead = View::default();
    lead.push(x100_core::thread::ThreadItem {
        position: x100_core::thread::Pos(1),
        after: ASKED,
        thread: "lead".into(),
        thread_kind: x100_core::thread::ThreadKind::Lead,
        item_id: format!("message:{}", m.message.id),
        run_id: None,
        lease: None,
        parent_call: None,
        agent_id: None,
        task_id: None,
        turn: None,
        author: "builder".into(),
        at: m.at,
        visibility: x100_core::thread::Visibility::Shared,
        streaming: false,
        read_state: None,
        body: x100_core::thread::ItemBody::LeadMessage {
            message: m.message.id,
            route: m.message.route,
            text: m.message.body.clone(),
            attachments: m.message.attachments.clone(),
            in_reply_to: m.message.in_reply_to,
            question: m.message.question.clone(),
            written: m.message.written.clone(),
        },
    });
    let text = crate::questions::display(&m.message);
    let at = m.at;
    (project, lead, at, format!("You: {text}"))
}

fn said(after: Seq, at: Timestamp, text: &str) -> Shown {
    Shown {
        after,
        key: format!("run:{text}"),
        item: Item::Message {
            from: FileFrom::Main,
            at,
            text: text.into(),
        },
    }
}

fn order(rows: &[Shown]) -> Vec<String> {
    rows.iter()
        .map(|row| match &row.item {
            Item::Posted(post) if post.builder() => format!("You: {}", post.text),
            Item::Posted(post) => post.text.clone(),
            Item::Message { text, .. } => text.clone(),
            _ => String::new(),
        })
        .collect()
}

#[test]
fn what_the_builder_said_is_before_what_it_set_off_whatever_the_clock_read() {
    let (project, lead, at, you) = first_message();
    let earlier = Timestamp::from_millis(at.as_millis() - 1_000);
    let rows = vec![
        said(Seq(39), at, "the turn before"),
        said(ASKED, at, "the turn it set off"),
        said(Seq(41), earlier, "after the clock stepped back"),
    ];
    let rows = interleave_lead_chat(rows, &lead, &project, false);
    assert_eq!(
        order(&rows),
        [
            "the turn before",
            &you,
            "the turn it set off",
            "after the clock stepped back"
        ]
    );
}

#[test]
fn messages_from_before_the_rows_read_wait_while_earlier_runs_are_unread() {
    let (project, lead, at, you) = first_message();
    let rows = vec![said(Seq(50), at, "a later run")];
    let held = interleave_lead_chat(rows.clone(), &lead, &project, true);
    assert!(!order(&held).contains(&you), "{:?}", order(&held));
    let all = interleave_lead_chat(rows, &lead, &project, false);
    assert!(order(&all).contains(&you));
}

fn card(at: Timestamp, open: bool) -> x100_core::thread::ThreadItem {
    let mut need = x100_core::need::Need::open(x100_core::fold::Waiting {
        kind: x100_core::fold::WaitingKind::Paused,
        since: at,
    });
    if !open {
        need.settled = Some(x100_core::need::Settled {
            at,
            by: x100_core::party::Actor::Builder,
            how: x100_core::need::How::Resumed,
        });
    }
    let id = if open { "need:1" } else { "need:0" };
    need.item(id.into())
        .into_stored(x100_core::thread::Pos(if open { 3 } else { 2 }), ASKED)
}

#[test]
fn an_open_card_older_than_the_rows_read_is_shown_and_a_settled_one_waits() {
    let (project, mut lead, at, _) = first_message();
    lead.push(card(at, false));
    lead.push(card(at, true));
    let rows = vec![said(Seq(50), at, "a later run")];
    let rows = interleave_lead_chat(rows, &lead, &project, true);
    let needs: Vec<bool> = rows
        .iter()
        .filter_map(|row| match &row.item {
            Item::Need(need) => Some(need.is_open()),
            _ => None,
        })
        .collect();
    assert_eq!(needs, [true], "only the open card, though it is older");
}

const WROTE: Seq = Seq(39);
const SENT: Seq = Seq(45);

fn written(items: &[&str]) -> (ProjectState, View, Vec<Shown>) {
    let f = x100_core::testing::fernleaf();
    let mut b = x100_core::testing::LogBuilder::after(f.log);
    let lease = b
        .state()
        .live_leases()
        .find(|d| d.run.agent == f.lead)
        .expect("the project lead has a live connection")
        .lease;
    let id = x100_core::id::MessageId::from_u128(0xb0);
    let message = x100_core::message::Message {
        id,
        outside: None,
        route: x100_core::message::Route::LeadToBuilder,
        body: items.join("\n\n"),
        attachments: vec![],
        in_reply_to: None,
        question: None,
        thread: None,
        written: Some(x100_core::message::Written {
            run: lease.run,
            items: items.iter().map(|i| (*i).to_owned()).collect(),
            at: Timestamp::from_millis(0),
            after: WROTE,
        }),
    };
    b.push(
        x100_core::party::Actor::Agent(f.lead),
        x100_core::event::ProjectEvent::MessageSent(message.clone()),
    );
    let at = b.state().message(id).expect("sent").at;
    let key = ThreadKey::run(f.lead, lease.run);
    let item = |id: &str, body| {
        x100_core::thread::NewThreadItem::for_run(&key, lease, lease.run, id, at, body)
    };
    let mut run = View::default();
    let mut n = 0;
    let mut push = |row: x100_core::thread::NewThreadItem| {
        n += 1;
        run.push(row.into_stored(x100_core::thread::Pos(n), WROTE));
    };
    let text = |t: &str| x100_core::thread::ItemBody::Text { text: t.into() };
    push(item("looking", text("Looking.")));
    for i in items {
        push(item(i, text(i)));
    }
    push(item(
        "wait",
        x100_core::thread::ItemBody::ToolCall {
            call: "w".into(),
            name: "wait".into(),
            input: serde_json::Value::Null,
        },
    ));
    let rows = items_of(&key, &run);
    let mut lead = View::default();
    lead.push(
        x100_core::thread::NewThreadItem::for_lead(
            format!("message:{id}"),
            Some(f.lead),
            None,
            f.lead.to_string(),
            at,
            x100_core::thread::ItemBody::LeadMessage {
                message: id,
                route: message.route,
                text: message.body,
                attachments: vec![],
                in_reply_to: None,
                question: None,
                written: message.written,
            },
        )
        .into_stored(x100_core::thread::Pos(1), SENT),
    );
    (b.state().clone(), lead, rows)
}

fn items_of(key: &ThreadKey, run: &View) -> Vec<Shown> {
    let mut rows = items(run);
    for row in &mut rows {
        row.key = format!("{key}:{}", row.key);
    }
    rows
}

#[test]
fn a_message_the_lead_wrote_is_drawn_once_where_it_wrote_it() {
    for words in [vec!["Done."], vec!["Done.", "Two parts."]] {
        let (project, lead, rows) = written(&words);
        let before = interleave_lead_chat(rows.clone(), &View::default(), &project, false);
        let live: Vec<&str> = ["Looking."].into_iter().chain(words.clone()).collect();
        assert_eq!(
            order(&before)[..live.len()],
            live,
            "as it writes, the run's rows are the chat"
        );
        let shown = interleave_lead_chat(rows, &lead, &project, false);
        assert_eq!(
            order(&shown),
            ["Looking.", &words.join("\n\n"), ""],
            "the message stands in the place of its rows, before the wait"
        );
        assert!(
            matches!(&shown[1].item, Item::Posted(p) if p.by == By::Thread),
            "{shown:?}"
        );
    }
}

#[test]
fn equal_words_from_another_row_are_their_own_row() {
    let (project, lead, mut rows) = written(&["Done."]);
    let mut again = rows[1].clone();
    again.key = again.key.replace("text:Done.", "text:other");
    rows.push(again);
    let shown = order(&interleave_lead_chat(rows, &lead, &project, false));
    assert_eq!(shown, ["Looking.", "Done.", "", "Done."]);
}

#[test]
fn what_the_builder_says_after_an_answer_was_written_stays_after_it() {
    let (project, mut lead, mut rows) = written(&["Done."]);
    let (_, mut next, at, you) = first_message();
    let asked_before_it_was_sent = (WROTE.0 + 1..SENT.0).contains(&ASKED.0);
    assert!(asked_before_it_was_sent);
    lead.blocks.splice(0..0, next.blocks.drain(..));
    lead.after.splice(0..0, next.after.drain(..));
    rows.push(said(SENT, at, "The next turn."));
    let shown = order(&interleave_lead_chat(rows, &lead, &project, false));
    assert_eq!(shown, ["Looking.", "Done.", "", &you, "The next turn."]);
}

#[test]
fn an_answer_whose_row_was_stored_late_stands_before_the_message_it_never_saw() {
    let (project, mut lead, mut rows) = written(&["Done."]);
    for row in &mut rows {
        row.after = ASKED;
    }
    let (_, mut next, _, you) = first_message();
    lead.blocks.append(&mut next.blocks);
    lead.after.append(&mut next.after);
    let shown = order(&interleave_lead_chat(rows, &lead, &project, false));
    assert_eq!(shown, ["Looking.", "Done.", &you, ""]);
}

#[test]
fn the_chat_skips_private_run_text_through_a_reflections_end_and_resumes_after_reading_new_input() {
    use x100_core::effort::Effort;
    use x100_core::event::ProjectEvent;
    use x100_core::party::{Actor, Party};
    use x100_core::signal::{Reflection, Trigger};
    let f = x100_core::testing::fernleaf();
    let mut b = x100_core::testing::LogBuilder::after(f.log);
    let lease = b
        .state()
        .live_leases()
        .find(|r| r.run.agent == f.lead)
        .unwrap()
        .lease;
    let task = b.open_delegated(
        Party::Builder,
        f.lead,
        "Reflect",
        "Check the last delivery",
        Effort::High,
    );
    let at = b.now();
    let mut rows = vec![said(b.state().seq().unwrap(), at, "Before")];
    b.push(
        Actor::Daemon,
        ProjectEvent::ReflectionStarted(Reflection {
            task,
            trigger: Trigger::Schedule,
        }),
    );
    rows.push(said(b.state().seq().unwrap(), at, "Private plan"));
    b.builder_says("An interruption", None);
    b.turn(lease, 20, |b| {
        rows.push(said(
            b.state().seq().unwrap(),
            at,
            "Private after interruption",
        ));
    });
    b.report(lease, task, "Internal summary");
    b.push(
        Actor::Daemon,
        ProjectEvent::Task {
            task,
            event: x100_core::task::TaskEvent::Closed,
        },
    );
    assert!(b.state().open_reflection().is_none());
    rows.push(said(b.state().seq().unwrap(), at, "Private ending"));
    b.builder_says("What happened?", None);
    rows.push(said(b.state().seq().unwrap(), at, "Still private"));
    assert_eq!(
        order(&interleave_lead_chat(
            rows.clone(),
            &View::default(),
            b.state(),
            false
        )),
        ["Before"]
    );
    b.turn(lease, 20, |b| {
        rows.push(said(b.state().seq().unwrap(), at, "After"))
    });
    b.deliver(
        f.lead,
        x100_core::inbox::InboxItem::Comment {
            on: x100_core::comment::Target::Task(task),
            comment: x100_core::id::CommentId::from_u128(731),
        },
    );
    b.turn(lease, 20, |b| {
        rows.push(said(
            b.state().seq().unwrap(),
            at,
            "Private follow-up on the closed reflection",
        ))
    });
    b.builder_says("Continue the delivery", None);
    b.turn(lease, 20, |b| {
        rows.push(said(b.state().seq().unwrap(), at, "Continuing"))
    });
    let replay = ProjectState::fold(&b.finish()).unwrap();
    assert_eq!(
        order(&interleave_lead_chat(
            rows,
            &View::default(),
            &replay,
            false
        )),
        ["Before", "After", "Continuing"]
    );
}

#[test]
fn an_older_conversation_keeps_its_messages_when_only_a_newer_run_is_loaded() {
    use x100_core::message::ChatTarget;
    use x100_core::testing::{LogBuilder, fernleaf};
    let (_, lead, at, original) = first_message();
    let f = fernleaf();
    let mut b = LogBuilder::after(f.log);
    let lease = b
        .state()
        .live_leases()
        .find(|d| d.run.agent == f.lead)
        .unwrap()
        .lease;
    b.turn(lease, 1000, |_| {});
    let root = b.builder_starts_thread("Second topic");
    b.turn(lease, 1000, |_| {});
    let latest = b.state().seq().unwrap();
    assert!(latest > ASKED);
    let view = |target| {
        order(&interleave_conversation(
            vec![said(latest, at, "Other work")],
            &lead,
            b.state(),
            true,
            target,
        ))
    };
    assert_eq!(view(ChatTarget::Primary), [original]);
    assert_eq!(view(ChatTarget::Thread(root)), ["Other work"]);
    assert!(view(ChatTarget::New).is_empty());
}

#[test]
fn a_builder_bubble_replaces_its_delivery_but_preserves_other_news() {
    let (project, lead, at, you) = first_message();
    let id = items(&lead)[0]
        .key
        .strip_prefix(MESSAGE)
        .unwrap()
        .to_owned();
    let input = |text: String| Shown {
        after: ASKED,
        key: "input".into(),
        item: Item::Input {
            kind: InputKind::Delivery,
            at,
            text,
        },
    };
    let delivery = format!(
        "A message from the builder.\nMessage: {id}\nFrom: builder\n{you}\n\n---\n\nCurrent project conversation (primary): Garden"
    );
    let rows = interleave_lead_chat(vec![input(delivery.clone())], &lead, &project, false);
    assert_eq!(order(&rows), [you]);
    let mixed = format!("{delivery}\n\n---\n\nA task for you: verify the build");
    let rows = interleave_lead_chat(vec![input(mixed)], &lead, &project, false);
    assert!(rows.iter().any(|r|matches!(&r.item,Item::Input{text,..} if text.contains("verify the build")&&!text.contains(&id))));
}
