//! What the app says when the daemon is another build, and so cannot be used: at the start, in
//! the main area where the projects would be, and later, in place of "Reconnecting to the daemon".

use x100_proto::Mismatch;

/// The mismatch as the app says it: a sentence.
pub fn says(m: &Mismatch) -> String {
    let text = m.to_string();
    let mut chars = text.chars();
    let first = chars.next().map(|c| c.to_uppercase().collect::<String>());
    format!("{}{}.", first.unwrap_or_default(), chars.as_str())
}
