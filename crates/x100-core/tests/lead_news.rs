use x100_core::event::{ProjectEvent, Seq};
use x100_core::fold::{Answer, ChatItem, ProjectState};
use x100_core::id::{InboxItemId, MessageId};
use x100_core::message::{Message, Route, Written};
use x100_core::party::Actor;
use x100_core::run::{Lease, LeaseEvent, Via};
use x100_core::testing::{Fernleaf, LogBuilder, fernleaf};
use x100_core::time::Timestamp;

fn lead_at_rest() -> (LogBuilder, Lease, Fernleaf) {
    let f = fernleaf();
    let mut b = LogBuilder::after(f.log.clone());
    let lead = b
        .state()
        .live_leases()
        .find(|d| d.run.agent == f.lead)
        .expect("the project lead has a live connection")
        .lease;
    b.turn(lead, 1_000, |b| {
        b.lead_writes(lead, "All read.");
    });
    (b, lead, f)
}

fn head(b: &LogBuilder) -> Seq {
    b.state().seq().expect("a log")
}

fn given(b: &mut LogBuilder, lead: Lease, f: &Fernleaf, via: Via) -> Vec<InboxItemId> {
    let given: Vec<InboxItemId> = b
        .state()
        .agent(f.lead)
        .expect("the project lead")
        .inbox
        .waiting()
        .collect();
    assert!(!given.is_empty());
    let event = LeaseEvent::ItemsGiven {
        given: given.clone(),
        via,
    };
    b.push(Actor::Daemon, ProjectEvent::Lease { lease: lead, event });
    given
}

fn answer(b: &LogBuilder, message: MessageId) -> Answer {
    b.state().message(message).expect("a message").answer
}

#[test]
fn a_steer_the_run_has_not_confirmed_brings_the_lead_nothing_new() {
    let (mut b, lead, f) = lead_at_rest();
    b.turn(lead, 1_000, |b| {
        b.builder_says("And the footer?", None);
        let items = given(b, lead, &f, Via::Steer);
        let before = head(b);
        assert_eq!(b.state().lead_answers(before, Some(0)), None);
        let event = LeaseEvent::SteerRead { items };
        b.push(Actor::Daemon, ProjectEvent::Lease { lease: lead, event });
        assert_eq!(b.state().lead_answers(before, Some(0)), None);
        assert_eq!(b.state().lead_answers(head(b), Some(0)), Some(head(b)));
    });
}

#[test]
fn words_stored_late_answer_only_what_was_read_before_the_wait_they_came_before() {
    let (mut b, lead, f) = lead_at_rest();
    let first = b.builder_says("What colour is the header?", None);
    b.turn(lead, 1_000, |b| {
        b.wait(lead, f.brief, "Waiting.", 10);
        let second = b.builder_says("What colour is the footer?", None);
        given(b, lead, &f, Via::Wait);
        let stored = head(b);
        let written = b
            .state()
            .lead_answers(stored, Some(0))
            .expect("the first message was read");
        assert!(written < stored);
        let message = Message {
            id: MessageId::from_u128(0xa1),
            route: Route::LeadToBuilder,
            body: "The header is blue.".into(),
            attachments: vec![],
            in_reply_to: None,
            question: None,
            written: Some(Written {
                run: lead.run,
                items: vec!["late".into()],
                at: b.now(),
                after: written,
            }),
        };
        b.push(Actor::Agent(f.lead), ProjectEvent::MessageSent(message));
        assert_eq!(answer(b, first), Answer::Handled);
        assert_eq!(answer(b, second), Answer::Read);
        assert_eq!(b.state().lead_answers(stored, Some(0)), None);
        assert_eq!(b.state().lead_answers(stored, Some(1)), Some(stored));
    });
}

#[test]
fn the_chat_keeps_the_order_of_the_log_when_the_clock_stands_still_or_steps_back() {
    let (mut b, lead, _) = lead_at_rest();
    let mut sent = vec![b.builder_says("One?", None)];
    b.turn(lead, 1_000, |b| sent.push(b.lead_writes(lead, "One.")));
    sent.push(b.builder_says("Two?", None));
    b.turn(lead, 1_000, |b| sent.push(b.lead_writes(lead, "Two.")));
    let mut log = b.finish();
    let steps: [fn(usize) -> u64; 2] = [|_| 5_000_000, |n| 5_000_000 - n as u64];
    for at in steps {
        for (n, e) in log.iter_mut().enumerate() {
            e.at = Timestamp::from_millis(at(n));
        }
        let state = ProjectState::fold(&log).unwrap();
        let chat = state.chat();
        assert!(chat.is_sorted_by_key(|entry| entry.seq));
        let last: Vec<MessageId> = chat[chat.len() - 4..]
            .iter()
            .map(|entry| match &entry.item {
                ChatItem::Message(m) => *m,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(last, sent);
    }
}
