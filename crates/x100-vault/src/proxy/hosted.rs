//! Gemini's hosted tools, refused on their way to the provider (PRD-87).
//!
//! A tool such as `googleSearch` or `urlContext` is run by Google: the model asks, and Google
//! searches or fetches any address the model names, off the machine and past the gate, so an
//! address can carry the project's data out. A Gemini request is let through only with the tools
//! x100's drivers declare themselves, `functionDeclarations`, which run on the machine where the
//! gate sees them. Anything else is refused, a tool Google adds later included, and so is a body
//! the proxy cannot read whole.

use serde_json::Value;

/// The tool entries a request may carry, in both spellings Google's JSON parser takes.
const ALLOWED: &[&str] = &["functionDeclarations", "function_declarations"];

/// How a request path is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Checked {
    /// A call that makes the model answer, or makes a cache it answers from: its `tools` are
    /// read.
    Tools,
    /// A call whose tools cannot be read here, such as a batch or a live session: refused.
    Refused,
}

/// Whether `path`, a request's path without its query, is a Gemini call whose tools are checked.
/// The version segment may be any of Google's (`v1`, `v1beta`, `v1alpha`).
pub(crate) fn checked(path: &str) -> Option<Checked> {
    let versioned = path.split('/').any(|s| {
        s.len() > 1 && s.starts_with('v') && s[1..].starts_with(|c: char| c.is_ascii_digit())
    });
    if path.contains("BidiGenerateContent") {
        return Some(Checked::Refused);
    }
    if !versioned {
        return None;
    }
    let last = path.rsplit('/').next().unwrap_or_default();
    let method = last.rsplit_once(':').map(|(_, m)| m);
    match method {
        Some("generateContent" | "streamGenerateContent") => Some(Checked::Tools),
        Some("batchGenerateContent" | "asyncBatchGenerateContent") => Some(Checked::Refused),
        _ if path.contains("/cachedContents") => Some(Checked::Tools),
        _ => None,
    }
}

/// Why a request to `path`, checked as `how`, sent with `encoding` and `body`, is refused, or
/// `None` to let it through.
pub(crate) fn refused(how: Checked, encoding: Option<&str>, body: &[u8]) -> Option<String> {
    if how == Checked::Refused {
        return Some(
            "the proxy refuses a Gemini call whose tools it cannot read (a batch or a live session)"
                .into(),
        );
    }
    if encoding.is_some_and(|e| !e.trim().eq_ignore_ascii_case("identity")) {
        return Some(
            "the proxy refuses a compressed Gemini request: its tools cannot be read".into(),
        );
    }
    if body.is_empty() {
        return None;
    }
    let Ok(Value::Object(request)) = serde_json::from_slice::<Value>(body) else {
        return Some("the proxy refuses a Gemini request that is not a JSON object".into());
    };
    let tools = match request.get("tools") {
        None | Some(Value::Null) => return None,
        Some(Value::Array(tools)) => tools,
        Some(_) => {
            return Some("the proxy refuses a Gemini request whose tools are not a list".into());
        }
    };
    for tool in tools {
        let Value::Object(entry) = tool else {
            return Some("the proxy refuses a Gemini request with a tool it cannot read".into());
        };
        if let Some(hosted) = entry.keys().find(|k| !ALLOWED.contains(&k.as_str())) {
            return Some(format!(
                "the proxy refuses a Gemini request with the hosted tool `{hosted}`: Google would \
                 run it off the machine, where the gate cannot see it"
            ));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_calls_that_carry_tools_are_checked_on_every_version() {
        for version in ["v1", "v1beta", "v1alpha"] {
            for method in ["generateContent", "streamGenerateContent"] {
                let path = format!("/{version}/models/gemini-3.8-flash:{method}");
                assert_eq!(checked(&path), Some(Checked::Tools), "{path}");
            }
            let cache = format!("/{version}/cachedContents");
            assert_eq!(checked(&cache), Some(Checked::Tools), "{cache}");
            let batch = format!("/{version}/models/gemini-3.8-flash:batchGenerateContent");
            assert_eq!(checked(&batch), Some(Checked::Refused), "{batch}");
        }
        assert_eq!(
            checked(
                "/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent"
            ),
            Some(Checked::Refused)
        );
        for other in [
            "/v1beta/models",
            "/v1/models/gemini-3.8-flash:countTokens",
            "/generateContent",
        ] {
            assert_eq!(checked(other), None, "{other}");
        }
    }
}
