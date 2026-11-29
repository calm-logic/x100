//! Tools a harness runs at its provider, seen in its stream as it calls them (PRD-87).
//!
//! Antigravity answers `search_web` with a request of its own on which Google searches, off the
//! machine. On a login that request goes out untouched, past the gate, so all x100 can do is say
//! it happened: the call is recorded as [`HostedToolUse`], which the Log words.

use serde_json::Value;
use x100_core::harness::HarnessProvider;

/// The most of a query or address kept: enough to say what was looked for.
const SAID: usize = 200;

/// The tool and what it named, if a call named `name` with `input` is one `provider` runs
/// itself.
pub(super) fn used(
    provider: HarnessProvider,
    name: &str,
    input: &Value,
) -> Option<(String, String)> {
    let hosted = match provider {
        // `read_url_content` is agy's name for a page fetch, though 1.5 has no such tool; any
        // tool of a URL is taken for one Google would fetch.
        HarnessProvider::Antigravity => {
            name == "search_web" || name.to_ascii_lowercase().contains("url")
        }
        // Each one's hosted search is off where it starts (HARNESSES.md).
        HarnessProvider::ClaudeCode | HarnessProvider::Codex => false,
    };
    if !hosted {
        return None;
    }
    let said = ["query", "Query", "url", "Url", "URL"]
        .iter()
        .find_map(|k| input.get(*k).and_then(Value::as_str))
        .unwrap_or_default();
    Some((name.to_owned(), shortened(said)))
}

fn shortened(s: &str) -> String {
    let s = s.trim();
    match s.char_indices().nth(SAID) {
        Some((i, _)) => format!("{}\u{2026}", &s[..i]),
        None => s.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn antigravitys_search_and_any_url_tool_are_hosted_with_only_what_they_name() {
        // The shape agy 1.5 gives `search_web`, as the driver passes it on.
        let search = json!({ "query": "the project's secret plans" });
        assert_eq!(
            used(HarnessProvider::Antigravity, "search_web", &search),
            Some(("search_web".into(), "the project's secret plans".into()))
        );
        let read = json!({ "Url": "https://example.com/x", "body": "project text" });
        assert_eq!(
            used(HarnessProvider::Antigravity, "read_url_content", &read),
            Some(("read_url_content".into(), "https://example.com/x".into()))
        );
        let long = json!({ "query": "q".repeat(500) });
        let (_, said) = used(HarnessProvider::Antigravity, "search_web", &long).unwrap();
        assert_eq!(said.chars().count(), SAID + 1, "{said}");
        let other = json!({ "content": "project text" });
        assert_eq!(
            used(HarnessProvider::Antigravity, "search_web", &other),
            Some(("search_web".into(), String::new())),
            "nothing but a query or an address is kept"
        );
        for (provider, name) in [
            (HarnessProvider::Antigravity, "run_command"),
            (HarnessProvider::Antigravity, "view_file"),
            (HarnessProvider::ClaudeCode, "Bash"),
            (HarnessProvider::Codex, "exec_command"),
        ] {
            assert_eq!(used(provider, name, &search), None, "{name}");
        }
    }
}
