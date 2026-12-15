mod common;

use std::time::Duration;

use common::*;
use ratatui::crossterm::event::KeyCode;
use x100_client::{ClientError, questions::Card};
use x100_core::fold::{ChatItem, ProjectState};
use x100_core::id::{MessageId, ProjectId};
use x100_core::message::Route;
use x100_proto::CreateProject;
use x100_tui::draft::{Draft, To};
use x100_tui::msg::Msg;
use x100_tui::page::Target;
use x100_tui::remember::Remember;

type Sent = (Option<MessageId>, String);

struct Asked {
    run: Run,
    project: ProjectId,
    cards: Vec<Card>,
    screen: Screen,
}

fn in_stack_order(p: &ProjectState) -> Vec<Card> {
    x100_client::stack::items(p, &Default::default())
        .into_iter()
        .filter_map(|i| i.question().cloned())
        .collect()
}

impl Asked {
    fn new() -> Asked {
        let run = Run::scripted(
            include_str!("../../x100-orch/tests/scripts-single/questions.toml"),
            &[],
        );
        let project = run
            .rt
            .block_on(run.client.request(CreateProject {
                source: x100_proto::ProjectSource::New {
                    name: "Project".into(),
                },
                settings: None,
            }))
            .unwrap()
            .project;
        run.rt.block_on(seed_request(&run.client, project));
        run.rt
            .block_on(
                run.client
                    .send_chat(project, "Ask me three things", vec![], None),
            )
            .unwrap();
        let cards = run
            .rt
            .block_on(run.client.wait_for(WAIT, |s| {
                let cards = in_stack_order(s.projects.get(&project)?);
                (cards.len() == 3).then_some(cards)
            }))
            .expect("three cards");
        let mut screen = run.tui_sized(Remember::none(), 140, 48);
        screen.tui.app.open_project(project);
        let text = screen.wait_for("the first decision", |t| t.contains("Decision · 1 of 3"));
        assert!(text.contains(&cards[0].body), "{text}");
        Asked {
            run,
            project,
            cards,
            screen,
        }
    }

    fn answered_elsewhere(&self, card: usize) {
        self.run
            .rt
            .block_on(self.run.client.send_chat(
                self.project,
                "Decided elsewhere",
                vec![],
                Some(self.cards[card].id),
            ))
            .unwrap();
        let id = self.cards[card].id;
        self.until("the card closes", |p| {
            in_stack_order(p).iter().all(|c| c.id != id).then_some(())
        });
    }

    fn until<T>(&self, what: &str, done: impl Fn(&ProjectState) -> Option<T>) -> T {
        self.run
            .rt
            .block_on(
                self.run
                    .client
                    .wait_for(WAIT, |s| done(s.projects.get(&self.project)?)),
            )
            .unwrap_or_else(|e| panic!("{what}: {e}"))
    }

    fn sent(&self, expected: &[Sent]) {
        let all = |p: &ProjectState| -> Vec<Sent> {
            p.chat()
                .iter()
                .filter_map(|c| match c.item {
                    ChatItem::Message(id) => p.message(id),
                    ChatItem::Report { .. } => None,
                })
                .filter(|m| m.message.route == Route::BuilderToLead)
                .skip(1)
                .map(|m| (m.message.in_reply_to, m.message.body.clone()))
                .collect()
        };
        self.until("the messages", |p| {
            (all(p).len() >= expected.len()).then_some(())
        });
        let marker = "That is all".to_owned();
        self.run
            .rt
            .block_on(
                self.run
                    .client
                    .send_chat(self.project, marker.clone(), vec![], None),
            )
            .unwrap();
        let mut got = self.until("the marker", |p| {
            let sent = all(p);
            sent.iter().any(|(_, body)| *body == marker).then_some(sent)
        });
        got.retain(|(_, body)| *body != marker);
        assert_eq!(got, expected);
    }

    fn file(&self) -> String {
        let plan = self.run.daemon.dir.path().join("plan.txt");
        std::fs::write(&plan, "The plan.\n").unwrap();
        plan.display().to_string()
    }

    fn attached(&self, to: MessageId) -> Vec<String> {
        let p = self.run.client.project(self.project).unwrap();
        let answer = p
            .messages()
            .find(|m| m.message.in_reply_to == Some(to) && m.message.route == Route::BuilderToLead)
            .unwrap();
        answer
            .message
            .attachments
            .iter()
            .map(|f| p.file(*f).unwrap().file.name.clone())
            .collect()
    }
}

fn answer(card: &Card, body: &str) -> Sent {
    (Some(card.id), body.into())
}

#[test]
fn a_draft_for_a_question_that_closed_is_kept_until_ctrl_t_sends_it_elsewhere() {
    let mut a = Asked::new();
    a.screen.type_text("Tomorrow");
    a.answered_elsewhere(0);
    let text = a.screen.wait_for("the next question", |t| {
        t.contains("Decision · 1 of 2") && t.contains(&a.cards[1].body)
    });
    assert!(text.contains("│Tomorrow"), "{text}");
    for _ in 0..3 {
        a.screen.press(KeyCode::Enter);
        let text = a.screen.text();
        assert!(text.contains("│Tomorrow"), "the draft is kept:\n{text}");
        assert!(text.contains("has already been answered"), "{text}");
        assert!(text.contains("┌Already answered: "), "{text}");
    }
    a.screen.ctrl('t');
    let text = a.screen.text();
    let title = format!("┌Answering: {}", a.cards[1].body);
    assert!(text.contains(&title), "{text}");
    a.screen.press(KeyCode::Enter);
    a.sent(&[
        answer(&a.cards[0], "Decided elsewhere"),
        answer(&a.cards[1], "free-form: Tomorrow"),
    ]);
}

#[test]
fn a_choice_typed_before_the_screen_showed_the_close_goes_to_no_other_question() {
    let mut a = Asked::new();
    a.answered_elsewhere(0);
    a.screen.type_text("2");
    a.screen.press(KeyCode::Enter);
    let text = a.screen.text();
    assert!(text.contains("│2 "), "the draft is kept:\n{text}");
    assert!(text.contains("has already been answered"), "{text}");
    a.screen.press(KeyCode::Esc);
    let text = a.screen.text();
    assert!(
        text.contains(&format!("┌Answering: {}", a.cards[1].body)),
        "{text}"
    );
    a.screen.type_text("1");
    a.screen.press(KeyCode::Enter);
    a.sent(&[
        answer(&a.cards[0], "Decided elsewhere"),
        answer(&a.cards[1], "Ready"),
    ]);
}

#[test]
fn a_choice_stays_with_its_question_while_another_is_on_screen() {
    let mut a = Asked::new();
    a.screen.type_text("2");
    a.screen.alt(KeyCode::Down);
    let text = a.screen.text();
    assert!(text.contains("Decision · 2 of 3"), "{text}");
    assert!(
        text.contains(&format!("┌Answering: {}", a.cards[0].body)),
        "{text}"
    );
    assert!(
        text.contains("Ctrl-T makes what you have typed the answer to this question."),
        "{text}"
    );
    a.screen.press(KeyCode::Enter);
    a.until("the first question closes", |p| {
        (in_stack_order(p) == a.cards[1..]).then_some(())
    });
    a.screen
        .wait_for("the second question", |t| t.contains("Decision · 1 of 2"));
    a.screen.ctrl('t');
    let text = a.screen.text();
    assert!(text.contains("┌Message the project lead"), "{text}");
    a.screen.type_text("2");
    a.screen.press(KeyCode::Enter);
    a.sent(&[answer(&a.cards[0], "Later"), (None, "2".into())]);
}

#[test]
fn a_message_begun_before_a_question_came_up_stays_a_message() {
    let run = Run::scripted(STACK_SCRIPT, &[]);
    let s = run.stacked();
    let mut screen = run.tui_sized(Remember::none(), 120, 48);
    screen.tui.app.open_project(s.project);
    screen.wait_for("the first approval", |t| t.contains("Approval · 1 of 3"));
    screen.type_text("Use the small logo");
    run.rt
        .block_on(run.client.decide_action(
            s.project,
            s.first,
            x100_core::action::Decision::Approved,
        ))
        .unwrap();
    let text = screen.wait_for("the question", |t| t.contains("Decision · 1 of 2"));
    assert!(text.contains("┌Message the project lead"), "{text}");
    screen.press(KeyCode::Enter);
    let reply = run
        .rt
        .block_on(run.client.wait_for(WAIT, |c| {
            c.projects
                .get(&s.project)?
                .messages()
                .find(|m| m.message.body.contains("Use the small logo"))
                .map(|m| (m.message.in_reply_to, m.message.body.clone()))
        }))
        .unwrap();
    assert_eq!(reply, (None, "Use the small logo".into()));
    let p = run.client.project(s.project).unwrap();
    assert!(p.open_questions().any(|m| m.message.id == s.question));
}

#[test]
fn a_refused_answer_comes_back_whole_and_what_was_typed_since_is_kept() {
    let mut a = Asked::new();
    let plan = a.file();
    a.screen.ctrl('a');
    a.screen.type_text(&plan);
    a.screen.press(KeyCode::Enter);
    a.screen.type_text("See @/no/such/path");
    a.screen.press(KeyCode::Enter);
    let notice = a.screen.tui.app.notice.clone().expect("a notice");
    assert!(notice.text.contains("still uploading"), "{notice:?}");
    a.screen
        .wait_for("the file", |t| t.contains("Attached: [plan.txt]"));
    a.screen.press(KeyCode::Enter);
    a.screen.type_text("Another thought");
    let text = a
        .screen
        .wait_for("the refusal", |t| t.contains("Not sent: "));
    assert!(text.contains("│Another thought"), "{text}");
    assert!(!text.contains("Attached: "), "{text}");
    assert!(text.contains("1 unsent"), "{text}");

    a.screen.press(KeyCode::Esc);
    let text = a.screen.text();
    assert!(text.contains("│See @/no/such/path"), "{text}");
    assert!(text.contains("Attached: [plan.txt]"), "{text}");
    assert!(
        text.contains(&format!("┌Answering: {}", a.cards[0].body)),
        "{text}"
    );
    assert!(!text.contains("1 unsent"), "{text}");
    a.screen.ctrl('u');
    a.screen.type_text("See the plan");
    a.screen.clock.advance(Duration::from_secs(1));
    a.screen.press(KeyCode::Enter);
    a.sent(&[answer(&a.cards[0], "free-form: See the plan")]);
    assert_eq!(a.attached(a.cards[0].id), ["plan.txt"]);
}

#[test]
fn a_file_attached_under_a_question_that_closed_goes_to_no_other_question() {
    let mut a = Asked::new();
    let plan = a.file();
    a.screen.ctrl('a');
    a.screen.type_text(&plan);
    a.answered_elsewhere(0);
    a.screen
        .wait_for("the next question", |t| t.contains("Decision · 1 of 2"));
    a.screen.press(KeyCode::Enter);
    a.screen
        .wait_for("the file", |t| t.contains("Attached: [plan.txt]"));
    a.screen.type_text("As in the plan");
    a.screen.press(KeyCode::Enter);
    let text = a.screen.text();
    assert!(text.contains("has already been answered"), "{text}");
    assert!(text.contains("│As in the plan"), "{text}");
    assert!(text.contains("Attached: [plan.txt]"), "{text}");
    a.screen.ctrl('t');
    a.screen.press(KeyCode::Enter);
    a.sent(&[
        answer(&a.cards[0], "Decided elsewhere"),
        answer(&a.cards[1], "free-form: As in the plan"),
    ]);
    assert_eq!(a.attached(a.cards[1].id), ["plan.txt"]);
}

#[test]
fn enter_pressed_again_sends_once_and_opens_nothing() {
    let mut a = Asked::new();
    a.run.settle(a.project);
    a.screen.wait_for("a closed fold", |t| t.contains('▾'));
    let width = a.screen.tui.app.body.0 as usize;
    let fold = |a: &mut Asked| {
        let page = a.screen.tui.app.page(width).unwrap();
        page.targets().into_iter().find_map(|(i, t)| match t {
            Target::Toggle(_) => {
                let closed = page.items[i].line.to_string().ends_with('▾');
                Some((t.clone(), closed))
            }
            _ => None,
        })
    };
    let (row, closed) = fold(&mut a).expect("a closed fold in the chat");
    assert!(closed);
    assert!(a.screen.select(&row));
    a.screen.type_text("2");
    for _ in 0..4 {
        a.screen.press(KeyCode::Enter);
    }
    assert_eq!(
        fold(&mut a),
        Some((row, true)),
        "the row under it is as it was"
    );
    a.sent(&[answer(&a.cards[0], "Later")]);
}

#[test]
fn a_draft_refused_after_its_project_was_left_is_there_on_return() {
    let mut a = Asked::new();
    a.screen.type_text("See @/no/such/path");
    a.screen.press(KeyCode::Enter);
    a.screen.ctrl('o');
    a.screen
        .wait_for("the refusal", |t| t.contains("Not sent: "));
    a.screen.tui.app.open_project(a.project);
    let text = a.screen.wait_for("the chat", |t| t.contains("Decision · "));
    assert!(text.contains("│See @/no/such/path"), "{text}");
    assert!(
        text.contains(&format!("┌Answering: {}", a.cards[0].body)),
        "{text}"
    );
    a.sent(&[]);
}

#[test]
fn an_answer_that_may_have_arrived_is_not_sent_again_by_a_second_enter() {
    let mut a = Asked::new();
    let mut draft = Draft::default();
    draft.input.insert_str("Tomorrow");
    draft.to = Some(To::Question(a.cards[0].id));
    a.screen.tui.app.on_msg(Msg::Sent {
        project: a.project,
        draft: Box::new(draft),
        result: Err(ClientError::Disconnected),
    });
    a.screen.press(KeyCode::Enter);
    let text = a.screen.text();
    assert!(text.contains("│Tomorrow"), "{text}");
    assert!(text.contains("It may not have been sent: "), "{text}");
    assert!(!text.contains("Not sent"), "{text}");
    a.screen.clock.advance(Duration::from_secs(1));
    a.screen.press(KeyCode::Enter);
    a.sent(&[answer(&a.cards[0], "free-form: Tomorrow")]);
}

#[test]
fn a_draft_stays_in_the_box_while_the_daemon_is_gone() {
    let mut a = Asked::new();
    a.run.daemon.stop_now();
    a.screen.wait_for("the loss", |t| {
        t.contains("The connection to the daemon is lost")
    });
    a.screen.type_text("Tomorrow");
    a.screen.press(KeyCode::Enter);
    let notice = a.screen.tui.app.notice.clone().expect("a notice");
    assert!(notice.text.starts_with("Not sent: "), "{notice:?}");
    let text = a.screen.text();
    assert!(text.contains("│Tomorrow"), "{text}");
    a.run.daemon.start_again();
    a.screen.wait_for("it is back", |t| {
        !t.contains("The connection to the daemon is lost")
    });
    a.screen.press(KeyCode::Enter);
    a.sent(&[answer(&a.cards[0], "free-form: Tomorrow")]);
}
