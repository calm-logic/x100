use serde_json::Value;

pub(super) struct Segment {
    pub source: String,
    pub text: String,
}

impl Segment {
    pub fn ends_at(&self, update: &Value, after_a_thought: bool) -> bool {
        match update["sessionUpdate"].as_str() {
            Some("tool_call" | "user_message_chunk" | "user_message") => true,
            Some("agent_thought_chunk") => self.is_whole(),
            Some("agent_message_chunk") if after_a_thought => {
                let next = update["content"]["text"].as_str();
                next.is_some_and(|next| !self.goes_on_with(next))
            }
            _ => false,
        }
    }

    fn is_whole(&self) -> bool {
        let said = self
            .text
            .trim_end_matches(['*', '_', '`', ')', '"', '\u{201d}']);
        said.ends_with(['.', '!', '?', ':', '\u{2026}', '\n'])
    }

    fn goes_on_with(&self, next: &str) -> bool {
        let mid_word = |c: char| c.is_whitespace() || c.is_lowercase() || ".,;:)".contains(c);
        self.text.ends_with(' ') || next.starts_with(mid_word)
    }
}
