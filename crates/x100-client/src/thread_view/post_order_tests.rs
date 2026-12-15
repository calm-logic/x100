use super::*;

fn first_message() -> (ProjectState, View, Timestamp, String) {
    let project = ProjectState::fold(&x100_core::testing::fernleaf().log).unwrap();
    let m = project
        .messages()
        .find(|m| m.message.route == x100_core::message::Route::BuilderToLead)
        .expect("the builder wrote to the project lead");
    let mut lead = View::default();
    lead.push(x100_core::thread::ThreadItem {
        position: x100_core::thread::Pos(1),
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

fn said(at: Timestamp, text: &str) -> Shown {
    Shown {
        key: format!("run:{text}"),
        item: Item::Message {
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
fn what_the_builder_said_is_before_what_it_set_off_in_the_same_millisecond() {
    let (project, lead, at, you) = first_message();
    let rows = interleave_lead_chat(
        vec![said(at, "the turn it set off")],
        &lead,
        &project,
        false,
    );
    let order = order(&rows);
    let you = order.iter().position(|l| *l == you).unwrap();
    let turn = order
        .iter()
        .position(|l| l == "the turn it set off")
        .unwrap();
    assert!(you < turn, "{order:?}");
}

#[test]
fn messages_from_before_the_rows_read_wait_while_earlier_runs_are_unread() {
    let (project, lead, at, you) = first_message();
    let later = Timestamp::from_millis(at.as_millis() + 1_000);
    let rows = vec![said(later, "a later run")];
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
        .into_stored(x100_core::thread::Pos(if open { 3 } else { 2 }))
}

#[test]
fn an_open_card_older_than_the_rows_read_is_shown_and_a_settled_one_waits() {
    let (project, mut lead, at, _) = first_message();
    lead.push(card(at, false));
    lead.push(card(at, true));
    let later = Timestamp::from_millis(at.as_millis() + 1_000);
    let rows = interleave_lead_chat(vec![said(later, "a later run")], &lead, &project, true);
    let needs: Vec<bool> = rows
        .iter()
        .filter_map(|row| match &row.item {
            Item::Need(need) => Some(need.is_open()),
            _ => None,
        })
        .collect();
    assert_eq!(needs, [true], "only the open card, though it is older");
}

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
        route: x100_core::message::Route::LeadToBuilder,
        body: items.join("\n\n"),
        attachments: vec![],
        in_reply_to: None,
        question: None,
        written: Some(x100_core::message::Written {
            run: lease.run,
            items: items.iter().map(|i| (*i).to_owned()).collect(),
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
        run.push(row.into_stored(x100_core::thread::Pos(n)));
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
        .into_stored(x100_core::thread::Pos(1)),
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
fn what_the_builder_says_after_an_answer_stays_after_it_in_the_same_millisecond() {
    let (project, mut lead, rows) = written(&["Done."]);
    let (_, mut next, _, you) = first_message();
    let Block::LeadMessage { at: answered, .. } = lead.blocks[0] else {
        panic!("{:?}", lead.blocks)
    };
    if let Block::LeadMessage { at, .. } = &mut next.blocks[0] {
        *at = answered;
    }
    lead.blocks.append(&mut next.blocks);
    assert!(rows.iter().all(|row| row.item.at() == Some(answered)));
    let shown = order(&interleave_lead_chat(rows, &lead, &project, false));
    assert_eq!(shown, ["Looking.", "Done.", &you, ""]);
}
