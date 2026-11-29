//! The decision cards every client reads, and the text the asking agent receives.
use x100_core::fold::ProjectState;
use x100_core::id::MessageId;
use x100_core::message::Choice;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub id: MessageId,
    pub header: String,
    pub body: String,
    pub options: Vec<Choice>,
}

pub fn cards(p: &ProjectState) -> Vec<Card> {
    p.open_questions()
        .map(|m| Card {
            id: m.message.id,
            header: m
                .message
                .question
                .as_ref()
                .map_or("Question", |q| &q.header)
                .to_owned(),
            body: m.message.body.clone(),
            options: m
                .message
                .question
                .as_ref()
                .map_or_else(Vec::new, |q| q.options.clone()),
        })
        .collect()
}

impl Card {
    /// Choices are numbered from one in all clients. No choice is implicitly submitted.
    pub fn answer(&self, choice: Option<usize>, text: &str) -> Result<String, String> {
        match choice {
            Some(n) => self
                .options
                .get(n.wrapping_sub(1))
                .map(|o| o.label.clone())
                .ok_or_else(|| "choose a listed option number".into()),
            None if text.trim().is_empty() => Err("the answer is empty".into()),
            None if self.options.is_empty() => Ok(text.to_owned()),
            None => Ok(format!("free-form: {}", text.trim())),
        }
    }

    pub fn numbered(&self) -> String {
        let mut text = format!("{}\n{}", self.header, self.body);
        for (i, o) in self.options.iter().enumerate() {
            text.push_str(&format!(
                "\n{}. {}{}\n   {}",
                i + 1,
                o.label,
                if o.recommended { " (Recommended)" } else { "" },
                o.description
            ));
        }
        text
    }
}

/// The question and choices also stay readable in chat history after the card is answered.
pub fn display(message: &x100_core::message::Message) -> String {
    match &message.question {
        Some(q) => Card {
            id: message.id,
            header: q.header.clone(),
            body: message.body.clone(),
            options: q.options.clone(),
        }
        .numbered(),
        None => message.body.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use x100_core::message::Message;

    #[test]
    fn options_round_trip_with_the_message_and_answers_name_the_choice_or_free_form_text() {
        let m: Message = serde_json::from_value(serde_json::json!({
            "id": MessageId::from_u128(1), "route": "ceo_to_builder", "body": "Which state?",
            "attachments": [], "in_reply_to": null,
            "question": {"header": "States", "options": [
                {"label":"Ready", "description":"Start now", "recommended":true},
                {"label":"Wait", "description":"Start later"}
            ]}
        }))
        .unwrap();
        let q = m.question.as_ref().unwrap();
        q.validate().unwrap();
        let card = Card {
            id: m.id,
            header: q.header.clone(),
            body: m.body.clone(),
            options: q.options.clone(),
        };
        assert_eq!(card.answer(Some(1), "").unwrap(), "Ready");
        assert_eq!(card.answer(Some(2), "").unwrap(), "Wait");
        assert_eq!(
            card.answer(None, " tomorrow ").unwrap(),
            "free-form: tomorrow"
        );
        assert!(card.answer(Some(0), "").is_err());
        assert!(card.answer(Some(3), "").is_err());
        assert!(card.answer(None, " ").is_err());
        assert!(display(&m).contains("1. Ready (Recommended)\n   Start now"));
        assert_eq!(
            serde_json::from_str::<Message>(&serde_json::to_string(&m).unwrap()).unwrap(),
            m
        );
        let mut old = serde_json::to_value(&m).unwrap();
        old.as_object_mut().unwrap().remove("question");
        assert!(
            serde_json::from_value::<Message>(old)
                .unwrap()
                .question
                .is_none()
        );
    }
}
