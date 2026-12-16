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
    a.screen.clock.advance(Duration::from_secs(1));
    a.screen.ctrl('u');
    a.screen.type_text("See the plan");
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
        target: x100_core::message::ChatTarget::Primary,
        draft: Box::new(draft),
        result: Err(ClientError::Disconnected),
    });
    a.screen.press(KeyCode::Enter);
    let text = a.screen.text();
    a.screen.press(KeyCode::End);
    a.screen.press(KeyCode::Enter);
    assert!(a.screen.text().contains("│Tomorrow"));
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

struct Held(Option<std::path::PathBuf>);

impl Held {
    fn upload(a: &mut Asked) -> Held {
        let plan = a.run.daemon.dir.path().join("plan.txt");
        let made = std::process::Command::new("mkfifo")
            .arg(&plan)
            .status()
            .expect("mkfifo runs");
        assert!(made.success(), "mkfifo: {made}");
        a.screen.ctrl('a');
        a.screen.type_text(&plan.display().to_string());
        a.screen.press(KeyCode::Enter);
        Held(Some(plan))
    }

    fn finish(mut self) {
        let plan = self.0.take().unwrap();
        std::fs::write(plan, "The plan.\n").unwrap();
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(plan) = self.0.take() {
            std::thread::spawn(move || std::fs::write(plan, ""));
        }
    }
}

impl Asked {
    fn told(&mut self, what: &str) {
        let until = std::time::Instant::now() + WAIT;
        loop {
            self.screen.text();
            let notice = self.screen.tui.app.notice.clone();
            if notice.as_ref().is_some_and(|n| n.text.contains(what)) {
                return;
            }
            assert!(
                std::time::Instant::now() < until,
                "never told {what}: {notice:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
fn a_file_that_arrives_late_stays_with_the_question_it_was_attached_under() {
    let mut a = Asked::new();
    let held = Held::upload(&mut a);
    a.answered_elsewhere(0);
    a.screen
        .wait_for("the next question", |t| t.contains("Decision · 1 of 2"));
    a.screen.type_text("For the second");
    let text = a.screen.text();
    assert!(text.contains("┌Already answered: "), "{text}");
    a.screen.press(KeyCode::Enter);
    a.told("still uploading");
    held.finish();
    a.told("Attached plan.txt");
    a.screen.press(KeyCode::Enter);
    let text = a.screen.text();
    assert!(text.contains("has already been answered"), "{text}");
    assert!(text.contains("│For the second"), "{text}");
    assert!(text.contains("Attached: [plan.txt]"), "{text}");
    a.sent(&[answer(&a.cards[0], "Decided elsewhere")]);
}

#[test]
fn a_file_whose_draft_was_cleared_joins_no_later_draft() {
    let mut a = Asked::new();
    let held = Held::upload(&mut a);
    a.screen.type_text("Never mind");
    a.screen.press(KeyCode::Esc);
    a.answered_elsewhere(0);
    a.screen
        .wait_for("the next question", |t| t.contains("Decision · 1 of 2"));
    a.screen.type_text("Tomorrow");
    held.finish();
    a.told("plan.txt was not attached");
    let text = a.screen.text();
    assert!(text.contains("│Tomorrow"), "{text}");
    assert!(!text.contains("Attached: "), "{text}");
    a.screen.press(KeyCode::Enter);
    a.sent(&[
        answer(&a.cards[0], "Decided elsewhere"),
        answer(&a.cards[1], "free-form: Tomorrow"),
    ]);
    assert!(a.attached(a.cards[1].id).is_empty());
}

#[test]
fn a_file_that_arrives_while_the_settings_are_open_is_attached_and_sending_goes_on() {
    let mut a = Asked::new();
    let held = Held::upload(&mut a);
    a.screen.ctrl('g');
    held.finish();
    a.told("Attached plan.txt");
    a.screen.press(KeyCode::Esc);
    let text = a.screen.text();
    assert!(text.contains("Attached: [plan.txt]"), "{text}");
    a.screen.type_text("As in the plan");
    a.screen.press(KeyCode::Enter);
    a.sent(&[answer(&a.cards[0], "free-form: As in the plan")]);
    assert_eq!(a.attached(a.cards[0].id), ["plan.txt"]);
}

#[test]
fn a_draft_refused_while_the_settings_are_open_is_there_after_them() {
    let mut a = Asked::new();
    a.screen.type_text("See @/no/such/path");
    a.screen.press(KeyCode::Enter);
    a.screen.ctrl('g');
    a.told("Not sent: ");
    a.screen.press(KeyCode::Esc);
    let text = a.screen.text();
    assert!(text.contains("│See @/no/such/path"), "{text}");
    for _ in 0..2 {
        a.screen.ctrl('o');
        a.screen.tui.app.open_project(a.project);
        let text = a.screen.text();
        assert!(text.contains("│See @/no/such/path"), "{text}");
        assert!(
            text.contains(&format!("┌Answering: {}", a.cards[0].body)),
            "{text}"
        );
    }
    a.sent(&[]);
}

#[test]
fn a_file_that_arrives_in_another_project_stays_in_its_own() {
    let mut a = Asked::new();
    let other = a
        .run
        .rt
        .block_on(a.run.client.request(CreateProject {
            source: x100_proto::ProjectSource::New {
                name: "Other".into(),
            },
            settings: None,
        }))
        .unwrap()
        .project;
    a.run
        .rt
        .block_on(
            a.run
                .client
                .wait_for(WAIT, |s| s.projects.get(&other).map(|_| ())),
        )
        .unwrap();
    let held = Held::upload(&mut a);
    a.screen.type_text("As in the plan");
    a.screen.ctrl('o');
    a.screen.tui.app.open_project(other);
    let text = a.screen.text();
    assert!(text.contains("┌Message the project lead"), "{text}");
    assert!(!text.contains("As in the plan"), "{text}");
    a.screen.type_text("For the other");
    held.finish();
    a.told("Attached plan.txt");
    let text = a.screen.text();
    assert!(text.contains("│For the other"), "{text}");
    assert!(!text.contains("Attached: "), "{text}");

    a.screen.ctrl('o');
    a.screen.tui.app.open_project(a.project);
    let text = a.screen.text();
    assert!(text.contains("│As in the plan"), "{text}");
    assert!(text.contains("Attached: [plan.txt]"), "{text}");
    a.screen.press(KeyCode::Enter);
    let text = a.screen.text();
    assert!(
        text.contains("│As in the plan"),
        "the Enter that opened the project, pressed again, sends nothing:\n{text}"
    );
    a.screen.clock.advance(Duration::from_secs(1));
    a.screen.press(KeyCode::Enter);
    a.sent(&[answer(&a.cards[0], "free-form: As in the plan")]);
    assert_eq!(a.attached(a.cards[0].id), ["plan.txt"]);
    a.screen.tui.app.open_project(other);
    let text = a.screen.text();
    assert!(text.contains("│For the other"), "{text}");
}

impl Asked {
    fn refused_while_choosing(&mut self, path: &str, card: usize) {
        self.screen.type_text("See @/no/such/path");
        self.screen.press(KeyCode::Enter);
        for _ in 0..card {
            self.screen.alt(KeyCode::Down);
        }
        self.screen.ctrl('a');
        self.screen.type_text(path);
        self.told("Not sent: ");
        self.screen.press(KeyCode::Enter);
    }

    fn shows_the_refused_answer(&mut self) {
        let text = self.screen.text();
        assert!(text.contains("│See @/no/such/path"), "{text}");
        assert!(
            text.contains(&format!("┌Answering: {}", self.cards[0].body)),
            "{text}"
        );
        assert!(!text.contains("unsent"), "{text}");
    }
}

fn a_chosen_file_joins_no_refused_answer(card: usize) {
    let mut a = Asked::new();
    let plan = a.file();
    a.refused_while_choosing(&plan, card);
    let text = a
        .screen
        .wait_for("the file", |t| t.contains("Attached: [plan.txt]"));
    assert!(
        text.contains(&format!("┌Answering: {}", a.cards[card].body)),
        "{text}"
    );
    assert!(!text.contains("│See @/no/such/path"), "{text}");
    assert!(text.contains("1 unsent"), "{text}");
    a.screen.type_text("As in the plan");
    a.screen.press(KeyCode::Enter);
    let text = a
        .screen
        .wait_for("the refused answer", |t| t.contains("│See @/no/such/path"));
    assert!(!text.contains("Attached: "), "{text}");
    a.sent(&[answer(&a.cards[card], "free-form: As in the plan")]);
    assert_eq!(a.attached(a.cards[card].id), ["plan.txt"]);
}

#[test]
fn a_file_chosen_for_one_question_joins_no_refused_answer_to_another() {
    a_chosen_file_joins_no_refused_answer(1);
}

#[test]
fn a_file_chosen_for_a_new_answer_joins_no_refused_one_to_the_same_question() {
    a_chosen_file_joins_no_refused_answer(0);
}

#[test]
fn a_refused_answer_is_back_when_the_file_chosen_for_another_question_fails() {
    let mut a = Asked::new();
    a.refused_while_choosing("/no/such/file", 1);
    a.told("/no/such/file: ");
    a.shows_the_refused_answer();
    a.sent(&[]);
}

#[test]
fn a_refused_answer_is_back_when_the_text_typed_since_is_erased() {
    let mut a = Asked::new();
    a.screen.type_text("See @/no/such/path");
    a.screen.press(KeyCode::Enter);
    a.screen.type_text("Another thought");
    a.told("Not sent: ");
    let text = a.screen.text();
    assert!(text.contains("│Another thought"), "{text}");
    assert!(text.contains("1 unsent"), "{text}");
    a.screen.ctrl('u');
    a.shows_the_refused_answer();
    a.screen.ctrl('u');
    a.shows_the_refused_answer();
    a.screen.ctrl('w');
    a.shows_the_refused_answer();
    a.screen.press(KeyCode::End);
    a.screen.press(KeyCode::Backspace);
    a.shows_the_refused_answer();
    a.screen.press(KeyCode::Home);
    a.screen.press(KeyCode::Delete);
    a.shows_the_refused_answer();
    a.screen.press(KeyCode::Esc);
    a.shows_the_refused_answer();
    a.screen.ctrl('o');
    a.screen.tui.app.open_project(a.project);
    a.shows_the_refused_answer();
    a.sent(&[]);
}

#[test]
fn a_failed_upload_and_reopening_allow_immediate_corrections_but_hold_enter() {
    let mut a = Asked::new();
    a.screen.type_text("Tues");
    a.screen.ctrl('a');
    a.screen.type_text("/no/such/file");
    a.screen.press(KeyCode::Enter);
    a.told("/no/such/file: ");
    for typo in ["z", "x"] {
        a.screen.type_text(typo);
        a.screen.press(KeyCode::Backspace);
        a.screen.press(KeyCode::Enter);
        assert_eq!(a.screen.tui.app.drafts().unwrap().open.input.text(), "Tues");
        a.screen.ctrl('o');
        a.screen.tui.app.open_project(a.project);
    }
    a.sent(&[]);
}

#[test]
fn conversations_keep_their_drafts_questions_and_uploads_when_switching() {
    let mut a = Asked::new();
    a.screen.type_text("Tomorrow");
    let held = Held::upload(&mut a);
    a.screen.ctrl('n');
    let new = a.screen.text();
    assert!(new.contains("New conversation"), "{new}");
    assert!(
        !new.contains("Decision ·") && !new.contains("Tomorrow"),
        "{new}"
    );
    a.screen.type_text("Check the release");
    held.finish();
    a.told("Attached plan.txt");
    assert!(a.screen.tui.app.drafts().unwrap().open.files.is_empty());
    a.screen.ctrl('l');
    let primary = a.screen.text();
    assert!(
        primary.contains("│Tomorrow") && primary.contains("Attached: [plan.txt]"),
        "{primary}"
    );
    assert_eq!(
        a.screen.tui.app.drafts().unwrap().open.to,
        Some(To::Question(a.cards[0].id))
    );
    a.screen.ctrl('n');
    assert!(a.screen.text().contains("│Check the release"));
    a.screen.clock.advance(Duration::from_secs(1));
    a.screen.press(KeyCode::Enter);
    let extra = a
        .screen
        .wait_for("the new conversation", |t| t.contains("Chat 2/2"));
    assert!(!extra.contains("Decision ·"), "{extra}");
    a.screen.type_text("2");
    a.screen.press(KeyCode::Enter);
    a.until("the second message goes to the new conversation", |p| {
        let first = p
            .messages()
            .find(|m| m.message.body == "Check the release")?;
        let second = p.messages().find(|m| m.message.body == "2")?;
        for m in [first, second] {
            assert_eq!(m.message.thread, Some(first.message.id));
            assert_eq!(m.message.in_reply_to, None);
            assert!(m.message.attachments.is_empty());
        }
        Some(())
    });
    a.screen.ctrl('l');
    let primary = a.screen.text();
    assert!(
        primary.contains("Decision · 1 of 3") && primary.contains("│Tomorrow"),
        "{primary}"
    );
    assert!(!primary.contains("Check the release"), "{primary}");
    a.screen.clock.advance(Duration::from_secs(1));
    a.screen.press(KeyCode::Enter);
    a.until("the restored answer goes to the primary question", |p| {
        let answer = p.message(p.message(a.cards[0].id)?.reply?)?;
        assert_eq!(answer.message.body, "free-form: Tomorrow");
        assert_eq!(answer.message.thread, None);
        assert_eq!(answer.message.attachments.len(), 1);
        Some(())
    });
}
