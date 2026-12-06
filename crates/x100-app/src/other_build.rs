use x100_proto::Mismatch;

pub fn says(m: &Mismatch) -> String {
    let text = m.to_string();
    let mut chars = text.chars();
    let first = chars.next().map(|c| c.to_uppercase().collect::<String>());
    format!("{}{}.", first.unwrap_or_default(), chars.as_str())
}
