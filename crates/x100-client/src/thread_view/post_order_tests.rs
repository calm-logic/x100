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
    let rows = merge_lead_view(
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
    let held = merge_lead_view(rows.clone(), &lead, &project, true);
    assert!(!order(&held).contains(&you), "{:?}", order(&held));
    let all = merge_lead_view(rows, &lead, &project, false);
    assert!(order(&all).contains(&you));
}
