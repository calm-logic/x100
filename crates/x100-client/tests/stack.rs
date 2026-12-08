use std::time::Duration;

use x100_client::questions::Card;
use x100_client::stack::{self, Body, Item};
use x100_core::action::{ActionKind, ClassifiedBy, Request};
use x100_core::event::ProjectEvent;
use x100_core::fold::{DaemonState, Key, ProjectState};
use x100_core::id::{ActionId, MessageId};
use x100_core::message::{Choice, Message, Question, Route};
use x100_core::party::Actor;
use x100_core::testing::{LogBuilder, daemon_log, fernleaf};
use x100_core::time::Timestamp;

struct Stack {
    log: Vec<x100_core::event::Envelope<ProjectEvent>>,
    daemon: DaemonState,
    approval: ActionId,
    question: MessageId,
    merge: ActionId,
    before: usize,
}

fn question(b: &mut LogBuilder, body: &str) -> MessageId {
    let id = b.id(MessageId::new);
    let ceo = b.state().project().expect("created").ceo;
    b.push(
        Actor::Agent(ceo),
        ProjectEvent::MessageSent(Message {
            id,
            route: Route::CeoToBuilder,
            body: body.into(),
            attachments: vec![],
            in_reply_to: None,
            question: Some(Question {
                header: "States".into(),
                options: vec![
                    Choice {
                        label: "Ready".into(),
                        description: "Start now".into(),
                        recommended: true,
                    },
                    Choice {
                        label: "Later".into(),
                        description: "Wait".into(),
                        recommended: false,
                    },
                ],
            }),
        }),
    );
    id
}

fn held_command(b: &mut LogBuilder, command: &str) -> ActionId {
    let agent = b.state().project().expect("created").ceo;
    let lease = b
        .state()
        .live_leases()
        .find(|d| d.run.agent == agent)
        .expect("the project lead is connected")
        .lease;
    b.held(
        agent,
        Request::Command {
            lease,
            command: command.into(),
        },
        ActionKind::SendOutside,
        ClassifiedBy::Rules,
        "It sends mail.",
    )
}

fn stack_of_three() -> Stack {
    let f = fernleaf();
    let daemon = DaemonState::fold(&daemon_log(x100_core::testing::START)).unwrap();
    let mut b = LogBuilder::after(f.log.clone());
    let before = stack::items(b.state(), &daemon).len();
    b.advance(Duration::from_secs(60));
    let approval = held_command(&mut b, "mail --to all");
    b.advance(Duration::from_secs(60));
    let question = question(&mut b, "Which state first?");
    b.advance(Duration::from_secs(60));
    let ceo = b.state().project().unwrap().ceo;
    let merge = b.held(
        ceo,
        Request::Merge { task: f.site },
        ActionKind::Merge,
        ClassifiedBy::Rules,
        "A merge waits for you.",
    );
    Stack {
        log: b.finish(),
        daemon,
        approval,
        question,
        merge,
        before,
    }
}

fn keys(items: &[Item]) -> Vec<Key> {
    items.iter().map(|i| i.key).collect()
}

fn ours(s: &Stack, p: &ProjectState) -> Vec<Key> {
    stack::items(p, &s.daemon)
        .into_iter()
        .map(|i| i.key)
        .filter(|k| {
            [
                Key::Action(s.approval),
                Key::Question(s.question),
                Key::Action(s.merge),
            ]
            .contains(k)
        })
        .collect()
}

fn question_item(n: u128, at: u64) -> Item {
    Item {
        key: Key::Question(MessageId::from_u128(n)),
        since: Timestamp::from_millis(at),
        body: Body::Question(Card {
            id: MessageId::from_u128(n),
            header: "States".into(),
            body: format!("Question {n}?"),
            options: vec![Choice {
                label: "Ready".into(),
                description: "Now".into(),
                recommended: false,
            }],
        }),
    }
}

fn keys_of(ns: &[u128]) -> Vec<Key> {
    ns.iter()
        .map(|n| Key::Question(MessageId::from_u128(*n)))
        .collect()
}

fn items_of(ns: &[u128]) -> Vec<Item> {
    ns.iter().map(|n| question_item(*n, *n as u64)).collect()
}

#[test]
fn an_approval_a_question_and_a_held_merge_come_out_in_the_order_they_began() {
    let s = stack_of_three();
    let p = ProjectState::fold(&s.log).expect("the log folds");
    assert_eq!(
        ours(&s, &p),
        vec![
            Key::Action(s.approval),
            Key::Question(s.question),
            Key::Action(s.merge)
        ]
    );
    let items = stack::items(&p, &s.daemon);
    assert_eq!(items.len(), s.before + 3, "nothing else was added");
    let of = |key| items.iter().find(|i| i.key == key).unwrap();
    let Body::Approval(a) = &of(Key::Action(s.approval)).body else {
        panic!("a held command is an approval");
    };
    assert!(!a.merge && a.what.contains("mail --to all"), "{a:?}");
    assert_eq!(a.why, "It sends mail.");
    assert!(a.risk.is_some());
    let Body::Question(card) = &of(Key::Question(s.question)).body else {
        panic!("a question is a card");
    };
    assert_eq!(card.id, s.question);
    assert_eq!(card.options.len(), 2);
    let Body::Approval(m) = &of(Key::Action(s.merge)).body else {
        panic!("a held merge is an approval");
    };
    assert!(m.merge, "{m:?}");
    assert!(m.task.is_some(), "a merge names its task: {m:?}");
}

#[test]
fn two_items_from_the_same_moment_are_ordered_by_key() {
    let s = stack_of_three();
    let mut log = s.log.clone();
    let at_of = |log: &[x100_core::event::Envelope<ProjectEvent>], key: Key| {
        log.iter()
            .find(|e| match (&e.event, key) {
                (ProjectEvent::ActionProposed(a), Key::Action(id)) => a.id == id,
                (ProjectEvent::MessageSent(m), Key::Question(id)) => m.id == id,
                _ => false,
            })
            .expect("in the log")
            .at
    };
    let held_at = at_of(&log, Key::Action(s.approval));
    let question_at = at_of(&log, Key::Question(s.question));
    for e in log.iter_mut() {
        if e.at == question_at
            && matches!(&e.event, ProjectEvent::MessageSent(m) if m.id == s.question)
        {
            e.at = held_at;
        }
    }
    let p = ProjectState::fold(&log).expect("the log folds");
    let waiting = p.waiting();
    let mine: Vec<_> = waiting
        .iter()
        .filter(|w| {
            matches!(w.key(), Key::Action(a) if a == s.approval)
                || w.key() == Key::Question(s.question)
        })
        .collect();
    assert_eq!(mine[0].since, mine[1].since, "a tie");
    let items = stack::items(&p, &s.daemon);
    let ordered: Vec<Key> = keys(&items)
        .into_iter()
        .filter(|k| {
            matches!(k, Key::Action(a) if *a == s.approval) || *k == Key::Question(s.question)
        })
        .collect();
    assert_eq!(
        ordered,
        mine.iter().map(|w| w.key()).collect::<Vec<_>>(),
        "the stack keeps the order the waiting list gives"
    );
    assert_eq!(
        ordered[0],
        Key::Action(s.approval),
        "an action sorts before a question"
    );
}

#[test]
fn with_nothing_selected_the_oldest_shows() {
    let items = items_of(&[1, 2, 3]);
    assert_eq!(stack::settle(&items, None, &[]), Some(keys_of(&[1])[0]));
    assert_eq!(stack::settle(&[], None, &[]), None);
}

#[test]
fn when_the_item_shown_second_of_three_leaves_the_one_that_followed_it_shows_second_of_two() {
    let before = keys_of(&[1, 2, 3]);
    let after = items_of(&[1, 3]);
    let shown = stack::settle(&after, Some(before[1]), &before).expect("an item shows");
    assert_eq!(shown, before[2]);
    assert_eq!(keys(&after).iter().position(|k| *k == shown), Some(1));
}

#[test]
fn when_the_last_item_shown_leaves_the_one_before_it_shows() {
    let before = keys_of(&[1, 2, 3]);
    let after = items_of(&[1, 2]);
    assert_eq!(
        stack::settle(&after, Some(before[2]), &before),
        Some(before[1])
    );
}

#[test]
fn when_several_leave_together_the_nearest_item_still_open_shows() {
    let before = keys_of(&[1, 2, 3, 4]);
    let after = items_of(&[1, 4]);
    assert_eq!(
        stack::settle(&after, Some(before[1]), &before),
        Some(before[3])
    );
    let after = items_of(&[1]);
    assert_eq!(
        stack::settle(&after, Some(before[2]), &before),
        Some(before[0])
    );
}

#[test]
fn when_the_only_item_leaves_nothing_shows() {
    let before = keys_of(&[1]);
    assert_eq!(stack::settle(&[], Some(before[0]), &before), None);
}

#[test]
fn a_new_item_never_changes_what_is_shown_it_only_raises_the_count() {
    let before = keys_of(&[1, 2]);
    let after = items_of(&[1, 2, 4]);
    assert_eq!(
        stack::settle(&after, Some(before[0]), &before),
        Some(before[0])
    );
    assert_eq!(after.len(), 3);
}

#[test]
fn a_new_item_older_than_the_one_shown_moves_its_place_but_not_the_item() {
    let before = keys_of(&[5, 6]);
    let after = items_of(&[3, 5, 6]);
    let shown = stack::settle(&after, Some(before[1]), &before).expect("an item shows");
    assert_eq!(shown, before[1]);
    assert_eq!(
        keys(&after).iter().position(|k| *k == shown),
        Some(2),
        "it was second of two and is now third of three"
    );
}

#[test]
fn a_plain_message_answers_the_question_on_screen_and_nothing_while_an_approval_shows() {
    let s = stack_of_three();
    let p = ProjectState::fold(&s.log).unwrap();
    let items = stack::items(&p, &s.daemon);
    assert_eq!(
        stack::reply_target(&items, Some(Key::Question(s.question))),
        Some(s.question)
    );
    assert_eq!(
        stack::reply_target(&items, Some(Key::Action(s.approval))),
        None
    );
    assert_eq!(
        stack::reply_target(&items, Some(Key::Action(s.merge))),
        None
    );
    assert_eq!(stack::reply_target(&items, None), None);
}

#[test]
fn the_oldest_open_question_is_still_what_a_message_with_no_screen_answers() {
    let s = stack_of_three();
    let mut b = LogBuilder::after(s.log.clone());
    b.advance(Duration::from_secs(60));
    let newer = question(&mut b, "And the colour?");
    let p = b.state();
    let oldest = x100_client::waiting::question_answered(p, None).map(|m| m.message.id);
    assert!(oldest.is_some() && oldest != Some(newer));
    assert!(p.open_questions().any(|m| m.message.id == s.question));
}

#[test]
fn the_terminal_answers_the_question_on_screen_and_a_plain_line_while_an_approval_shows() {
    let s = stack_of_three();
    let mut b = LogBuilder::after(s.log.clone());
    b.advance(Duration::from_secs(60));
    let newer = question(&mut b, "And the colour?");
    let p = b.state();
    assert_eq!(
        x100_client::questions::terminal_answer(p, Some(newer), "2", false).unwrap(),
        (Some(newer), "Later".into())
    );
    assert_eq!(
        x100_client::questions::terminal_answer(p, Some(s.question), "1", false).unwrap(),
        (Some(s.question), "Ready".into())
    );
    assert_eq!(
        x100_client::questions::terminal_answer(p, None, "2", false).unwrap(),
        (None, "2".into()),
        "with an approval on screen a number is only text"
    );
}

#[test]
fn a_request_longer_than_four_thousand_characters_shows_its_ends_and_says_what_is_left_out() {
    let f = fernleaf();
    let daemon = DaemonState::fold(&daemon_log(x100_core::testing::START)).unwrap();
    let mut b = LogBuilder::after(f.log.clone());
    let command = (1..=1_000)
        .map(|n| format!("line {n:04}"))
        .collect::<Vec<_>>()
        .join("\n");
    let id = held_command(&mut b, &command);
    let items = stack::items(b.state(), &daemon);
    let item = items
        .iter()
        .find(|i| i.key == Key::Action(id))
        .expect("the command is in the stack");
    let a = item.approval().expect("an approval");
    let shown: usize = a.details.iter().map(|l| l.chars().count() + 1).sum();
    assert!(shown < 4_500, "{shown} characters are shown");
    assert_eq!(a.details.first().map(String::as_str), Some("line 0001"));
    assert_eq!(a.details.last().map(String::as_str), Some("line 1000"));
    let cut = a
        .details
        .iter()
        .find(|l| l.ends_with("characters in the middle are not shown"))
        .expect("the cut is named");
    let left_out: usize = cut.split(' ').next().unwrap().parse().unwrap();
    assert_eq!(
        left_out + shown - cut.chars().count() - 1,
        command.chars().count() + 1
    );
    assert!(a.what.starts_with("run line 0001"), "{}", a.what);
}
