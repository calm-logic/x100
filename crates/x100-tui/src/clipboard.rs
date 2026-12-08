use base64::Engine as _;

pub fn osc52(text: &str) -> String {
    let encoded = base64::engine::general_purpose::STANDARD.encode(text);
    format!("\x1b]52;c;{encoded}\x07")
}

pub fn available(term: Option<&str>) -> bool {
    !matches!(term, Some("dumb" | "linux"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_is_the_text_in_base64_inside_an_osc_52_sequence() {
        assert_eq!(osc52("**Hi**"), "\x1b]52;c;KipIaSoq\x07");
        assert!(available(Some("xterm-256color")) && available(None));
        assert!(!available(Some("dumb")) && !available(Some("linux")));
    }
}
