use x100_core::comment::Target;
use x100_core::effort::Effort;
use x100_core::event::{ProjectEvent, Seq};
use x100_core::fold::{Answer, ChatItem, ProjectState};
use x100_core::id::{CommentId, InboxItemId, JobId, MessageId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::Schedule;
use x100_core::message::{Message, Route, Written};
use x100_core::party::{Actor, Party};
use x100_core::run::{Failure, Lease, LeaseEvent, Via};
use x100_core::signal::{Reflection, Trigger};
use x100_core::testing::{Fernleaf, LogBuilder, fernleaf};
use x100_core::time::Timestamp;
use x100_core::tool::JobRequest;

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

fn reflects(b: &mut LogBuilder, f: &Fernleaf) -> TaskId {
    let task = b.open_delegated(
        Party::Builder,
        f.lead,
        "Reflect on the last piece of work",
        "Look back.",
        Effort::High,
    );
    let reflection = Reflection {
        task,
        trigger: Trigger::Builder,
    };
    b.push(Actor::Builder, ProjectEvent::ReflectionStarted(reflection));
    task
}

fn reads(b: &mut LogBuilder, lead: Lease, f: &Fernleaf) {
    let items = given(b, lead, f, Via::Steer);
    let event = LeaseEvent::SteerRead { items };
    b.push(Actor::Daemon, ProjectEvent::Lease { lease: lead, event });
}

#[test]
fn what_the_lead_writes_once_it_turns_to_a_reflection_answers_no_message_before_it() {
    let (mut b, lead, f) = lead_at_rest();
    let reflection = reflects(&mut b, &f);
    b.turn(lead, 1_000, |_| {});
    let asked = b.builder_says("What colour is the footer?", None);
    b.turn(lead, 1_000, |b| {
        let public = head(b);
        assert_eq!(b.state().lead_answers(public, None), Some(public));
        let what = InboxItem::Comment {
            on: Target::Task(reflection),
            comment: CommentId::from_u128(1),
        };
        b.deliver(f.lead, what);
        reads(b, lead, &f);
        let private = head(b);
        assert_eq!(b.state().lead_answers(private, None), None);
        assert!(b.state().lead_reflected(private, None));
        assert_eq!(
            b.state().lead_answers(public, None),
            Some(public),
            "words written before it still answer"
        );
        assert_eq!(answer(b, asked), Answer::Read);
        b.builder_says("And the header?", None);
        reads(b, lead, &f);
        assert_eq!(b.state().lead_answers(head(b), None), Some(head(b)));
        assert!(b.state().lead_reflected(private, None));
    });
}

#[test]
fn what_follows_the_report_on_a_reflection_answers_no_message_and_what_came_before_does() {
    let (mut b, lead, f) = lead_at_rest();
    let reflection = reflects(&mut b, &f);
    b.turn(lead, 1_000, |_| {});
    b.builder_says("What colour is the footer?", None);
    b.turn(lead, 1_000, |b| {
        let before = head(b);
        b.report(lead, reflection, "Nothing to change.");
        assert_eq!(b.state().lead_answers(head(b), None), None);
        assert_eq!(b.state().lead_answers(before, None), Some(before));
        assert!(b.state().lead_ends_reflecting());
    });
}

fn waiting(b: &LogBuilder, f: &Fernleaf) -> Vec<InboxItemId> {
    let lead = b.state().agent(f.lead).expect("the project lead");
    lead.inbox.waiting().collect()
}

#[test]
fn a_message_and_a_reflection_are_never_taken_together_however_often_the_turn_is_lost() {
    let (mut b, lead, f) = lead_at_rest();
    let reflection = reflects(&mut b, &f);
    b.turn(lead, 1_000, |_| {});
    b.builder_says("What colour is the footer?", None);
    let public = waiting(&b, &f);
    let what = InboxItem::Comment {
        on: Target::Task(reflection),
        comment: CommentId::from_u128(1),
    };
    let private = vec![b.deliver(f.lead, what)];
    for _ in 0..2 {
        let both = waiting(&b, &f);
        assert_eq!(both.len(), public.len() + private.len());
        let given = b.state().taken_at_a_start(f.lead, both);
        assert_eq!(given, public);
        let event = LeaseEvent::TurnStarted { given };
        b.push(Actor::Daemon, ProjectEvent::Lease { lease: lead, event });
        let left = waiting(&b, &f);
        assert_eq!(left, private);
        assert!(b.state().taken_in_a_turn(f.lead, left).is_empty());
        let event = LeaseEvent::TurnInterrupted;
        b.push(Actor::Daemon, ProjectEvent::Lease { lease: lead, event });
    }
    let given = waiting(&b, &f);
    let event = LeaseEvent::TurnStarted { given };
    b.push(Actor::Daemon, ProjectEvent::Lease { lease: lead, event });
    assert_eq!(
        b.state().lead_answers(head(&b), None),
        None,
        "a turn that was given both is private"
    );
}

fn woken(b: &mut LogBuilder, f: &Fernleaf, job: JobId) -> InboxItemId {
    let note = "Look at the cache skill again.".into();
    b.deliver(f.lead, InboxItem::Job { job, note })
}

fn assert_kept_apart(b: &mut LogBuilder, lead: Lease, f: &Fernleaf, private: Vec<InboxItemId>) {
    let before = waiting(b, f);
    assert_eq!(before, private);
    b.builder_says("What colour is the footer?", None);
    let both = waiting(b, f);
    let public: Vec<InboxItemId> = both
        .iter()
        .copied()
        .filter(|i| !private.contains(i))
        .collect();
    assert_eq!(b.state().taken_at_a_start(f.lead, both), public);
    for (given, answers) in [(public, true), (private, false)] {
        let event = LeaseEvent::TurnStarted { given };
        b.push(Actor::Daemon, ProjectEvent::Lease { lease: lead, event });
        assert_eq!(b.state().lead_answers(head(b), None).is_some(), answers);
        let event = LeaseEvent::TurnEnded;
        b.push(Actor::Daemon, ProjectEvent::Lease { lease: lead, event });
    }
}

#[test]
fn a_wake_queued_while_only_a_reflection_is_open_stays_private_once_it_is_reported() {
    let (mut b, lead, f) = lead_at_rest();
    let open = b
        .state()
        .agent(f.lead)
        .expect("the lead")
        .open_tasks
        .clone();
    b.turn(lead, 1_000, |b| {
        for task in open {
            b.report(lead, task, "Done.");
        }
    });
    let reflection = reflects(&mut b, &f);
    let mut wake = None;
    b.turn(lead, 1_000, |b| {
        wake = Some(woken(b, &f, JobId::from_u128(1)));
        b.report(lead, reflection, "Nothing to change.");
    });
    assert_kept_apart(&mut b, lead, &f, wake.into_iter().collect());
}

#[test]
fn a_wake_a_reflection_scheduled_is_private_beside_other_work_and_any_other_is_not() {
    let (mut b, lead, f) = lead_at_rest();
    let reflection = reflects(&mut b, &f);
    let mut job = None;
    b.turn(lead, 1_000, |b| {
        let when = Schedule::Once {
            at: Timestamp::from_millis(4_102_444_800_000),
        };
        let does = JobRequest::Wake {
            agent: f.lead,
            note: "Look at the cache skill again.".into(),
        };
        job = Some(b.schedule(lead, when, does));
        b.report(lead, reflection, "Nothing to change.");
    });
    let wake = woken(&mut b, &f, job.expect("a job"));
    assert_kept_apart(&mut b, lead, &f, vec![wake]);
    b.builder_says("Schedule another check.", None);
    let mut public_job = None;
    b.turn(lead, 1_000, |b| {
        let when = Schedule::Once {
            at: Timestamp::from_millis(4_102_444_800_000),
        };
        let does = JobRequest::Wake {
            agent: f.lead,
            note: "Look at the cache skill again.".into(),
        };
        public_job = Some(b.schedule(lead, when, does));
    });
    let other = woken(&mut b, &f, public_job.expect("the public job"));
    b.builder_says("And the header?", None);
    let both = waiting(&b, &f);
    assert!(both.contains(&other));
    assert_eq!(b.state().taken_at_a_start(f.lead, both.clone()), both);
}

#[test]
fn word_of_a_failure_is_as_private_as_what_it_cut_off() {
    let (mut b, lead, f) = lead_at_rest();
    let reflection = reflects(&mut b, &f);
    b.turn(lead, 1_000, |_| {});
    let failed = |redoing: Vec<InboxItemId>| InboxItem::TurnFailed {
        task: Some(reflection),
        failure: Failure::StreamBroke,
        redoing,
    };
    let lost = |b: &mut LogBuilder, given: Vec<InboxItemId>, reported: Option<TaskId>| {
        let event = LeaseEvent::TurnStarted {
            given: given.clone(),
        };
        b.push(Actor::Daemon, ProjectEvent::Lease { lease: lead, event });
        if let Some(task) = reported {
            b.report(lead, task, "Nothing to change.");
        }
        let event = LeaseEvent::TurnInterrupted;
        b.push(Actor::Daemon, ProjectEvent::Lease { lease: lead, event });
        b.deliver(f.lead, failed(given))
    };
    b.builder_says("Make it blue.", None);
    let asked = waiting(&b, &f);
    lost(&mut b, asked, None);
    let redo = waiting(&b, &f);
    assert_eq!(redo.len(), 2);
    assert_eq!(
        b.state().taken_at_a_start(f.lead, redo.clone()),
        redo,
        "a message is redone with word of what cut it off"
    );
    b.turn(lead, 1_000, |b| {
        b.lead_writes(lead, "Blue it is.");
    });
    let what = InboxItem::Comment {
        on: Target::Task(reflection),
        comment: CommentId::from_u128(1),
    };
    let given = vec![b.deliver(f.lead, what)];
    lost(&mut b, given, Some(reflection));
    let redo = waiting(&b, &f);
    assert_eq!(redo.len(), 2);
    assert_kept_apart(&mut b, lead, &f, redo);
}

#[test]
fn in_a_turn_on_a_reflection_a_message_waits_for_the_next_one() {
    let (mut b, lead, f) = lead_at_rest();
    reflects(&mut b, &f);
    b.turn(lead, 1_000, |b| {
        b.builder_says("What colour is the footer?", None);
        let asked = waiting(b, &f);
        assert!(b.state().taken_in_a_turn(f.lead, asked).is_empty());
    });
    let asked = waiting(&b, &f);
    assert_eq!(b.state().taken_at_a_start(f.lead, asked.clone()), asked);
    b.turn(lead, 1_000, |b| {
        assert_eq!(b.state().lead_answers(head(b), None), Some(head(b)));
    });
}

#[test]
fn every_answer_given_before_an_interruption_is_one_the_lead_has_given() {
    let (mut b, lead, _) = lead_at_rest();
    b.builder_says("Make it blue.", None);
    let starts = |b: &mut LogBuilder| {
        let agent = b.state().lease(lead).expect("the connection").run.agent;
        let inbox = &b.state().agent(agent).expect("the project lead").inbox;
        let event = LeaseEvent::TurnStarted {
            given: inbox.waiting().collect(),
        };
        b.push(Actor::Daemon, ProjectEvent::Lease { lease: lead, event });
    };
    let answers = ["Blue it is.", "It is blue now."];
    let mut attempts = Vec::new();
    for words in answers {
        starts(&mut b);
        attempts.push(head(&b));
        assert!(!b.state().lead_says_again(head(&b), words), "{words}");
        b.lead_writes(lead, words);
        let event = LeaseEvent::TurnInterrupted;
        b.push(Actor::Daemon, ProjectEvent::Lease { lease: lead, event });
    }
    starts(&mut b);
    for words in answers {
        assert!(b.state().lead_says_again(head(&b), words), "{words}");
    }
    assert!(!b.state().lead_says_again(head(&b), "Bold it is."));
    attempts.push(head(&b));
    let replay = ProjectState::fold(&b.finish()).unwrap();
    assert_eq!(
        attempts
            .into_iter()
            .map(|at| replay.shows_narration(at))
            .collect::<Vec<_>>(),
        [true, false, false]
    );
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
            outside: None,
            route: Route::LeadToBuilder,
            body: "The header is blue.".into(),
            attachments: vec![],
            in_reply_to: None,
            question: None,
            thread: None,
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

#[test]
fn a_second_conversation_cannot_steer_the_first_or_consume_its_answer() {
    use x100_core::message::ChatTarget::{Primary, Thread};
    let (mut b, lead, f) = lead_at_rest();
    let first = b.builder_says("First question", None);
    let primary = waiting(&b, &f);
    let id = b.builder_starts_thread("Second question\nWith detail");
    let queued = *waiting(&b, &f).last().unwrap();
    let given = b.state().taken_at_a_start(f.lead, waiting(&b, &f));
    assert_eq!(given, primary);
    let event = LeaseEvent::TurnStarted { given };
    b.push(Actor::Daemon, ProjectEvent::Lease { lease: lead, event });
    assert!(b.state().taken_in_a_turn(f.lead, vec![queued]).is_empty());
    let event = LeaseEvent::TurnEnded;
    b.push(Actor::Daemon, ProjectEvent::Lease { lease: lead, event });
    assert_eq!(answer(&b, first), Answer::Read);
    b.turn(lead, 1000, |b| {
        let reply = b.lead_writes(lead, "Second answer");
        assert_eq!(b.state().message_target(reply), Thread(id));
        let (task, _) = b.delegate(
            lead,
            "Design",
            "Choose a colour",
            "Plan the palette",
            Effort::Low,
        );
        assert_eq!(b.state().task_target(task), Thread(id));
        assert!(b.state().tasks().any(|t| t.task.id == task));
    });
    assert_eq!(answer(&b, id), Answer::Handled);
    assert_eq!(answer(&b, first), Answer::Read);
    assert_eq!(b.state().message_target(first), Primary);
    assert_eq!(
        b.state().conversations().last().unwrap().title,
        "Second question"
    );
}

#[test]
fn scheduled_wakes_and_delegations_return_to_the_originating_conversation() {
    use x100_core::message::ChatTarget::{Primary, Thread};
    let (mut b, lead, f) = lead_at_rest();
    let root = b.builder_starts_thread("Check the release");
    let mut jobs = vec![];
    let delay = std::time::Duration::from_secs(60);
    b.turn(lead, 1000, |b| {
        let when = Schedule::Once {
            at: b.now() + delay,
        };
        for job in [
            JobRequest::Wake {
                agent: f.lead,
                note: "Check the release".into(),
            },
            JobRequest::Delegate {
                name: Some("Release".into()),
                reuse: None,
                title: "Prepare notes".into(),
                ask: "List changes".into(),
                effort: Effort::Low,
            },
        ] {
            jobs.push(b.schedule(lead, when, job));
        }
    });
    b.builder_says("Back to the landing page", None);
    b.turn(lead, 1000, |_| {});
    assert_eq!(b.state().agent_thread(f.lead), None);
    b.advance(delay);
    assert!(b.fire(jobs[0]).is_none());
    let wake = *waiting(&b, &f).last().unwrap();
    assert_eq!(b.state().input_target(&[wake]), Thread(root));
    let task = b.fire(jobs[1]).unwrap();
    assert_eq!(b.state().task_target(task), Thread(root));
    assert_eq!(b.state().task_target(f.site), Primary);
}
