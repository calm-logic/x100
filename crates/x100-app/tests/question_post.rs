use x100_app::markdown::{Block, Markdown};
use x100_client::questions;
use x100_core::id::MessageId;
use x100_core::message::{Choice, Message, Question, Route};

fn asking() -> Message {
    Message {
        id: MessageId::from_u128(1),
        route: Route::LeadToBuilder,
        body: "Which state first?".into(),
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
                    description: "Wait for tomorrow".into(),
                    recommended: false,
                },
            ],
        }),
        thread: None,
        written: None,
        outside: None,
    }
}

#[test]
fn a_question_post_puts_the_header_the_question_and_each_option_with_its_description_on_their_own_lines()
 {
    let md = Markdown::parse(&questions::display(&asking()));
    let lines: Vec<String> = md
        .blocks()
        .iter()
        .map(|b| match b {
            Block::Paragraph(i) => format!("p {}", i.text),
            Block::Item { marker, body, .. } => format!("{marker} {}", body.text),
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(
        lines,
        [
            "p States\nWhich state first?",
            "1. Ready (Recommended)\nStart now",
            "2. Later\nWait for tomorrow"
        ]
    );
}
