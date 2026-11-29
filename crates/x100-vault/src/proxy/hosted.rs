//! Gemini's hosted tools, refused on their way to the provider (PRD-87).
//!
//! A tool such as `googleSearch` or `urlContext` is run by Google: the model asks, and Google
//! searches or fetches any address the model names, off the machine and past the gate, so an
//! address can carry the project's data out. A Gemini request is let through only with the tools
//! x100's drivers declare themselves, `functionDeclarations`, which run on the machine where the
//! gate sees them. Anything else is refused, a tool Google adds later included, and so is a body
//! the proxy cannot read whole or reads in more than one way.
//!
//! The check fails closed. A path is read as Google reads it, percent-decoded, and one that
//! names a call that makes the model answer in any form this does not recognise is refused. On
//! Google's own Gemini host, every call is refused but the few that run no model and those whose
//! tools are read here.

use serde::Deserialize;
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

/// The tool entries a request may carry, in both spellings Google's JSON parser takes.
const ALLOWED: &[&str] = &["functionDeclarations", "function_declarations"];

/// Google's Gemini API host, where every call is accounted for.
const GEMINI_HOST: &str = "generativelanguage.googleapis.com";

/// Calls on [`GEMINI_HOST`] that run no model with tools, let through unread.
const PLAIN_CALLS: &[&str] = &["countTokens", "embedContent", "batchEmbedContents"];

/// How a request is checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Checked {
    /// A call that makes the model answer, or makes a cache it answers from: its `tools` are
    /// read.
    Tools,
    /// Refused unread, for the reason given.
    Refused(String),
}

/// How a request with `method` to `host` at `path`, its path without the query, is checked, or
/// `None` to let it through unread.
pub(crate) fn checked(host: &str, method: &str, path: &str) -> Option<Checked> {
    let on_gemini = host.eq_ignore_ascii_case(GEMINI_HOST);
    let refused = |what: &str| {
        Some(Checked::Refused(format!(
            "the proxy refuses a Gemini call it cannot account for ({what}): its tools could not \
             be checked"
        )))
    };
    // Google decodes the path before it routes the call, so it is read decoded here, and on
    // Google's own host an encoded path is refused outright.
    let Some(decoded) = decoded(path) else {
        return refused("a path that does not decode");
    };
    if on_gemini && decoded != path {
        return refused("a percent-encoded path");
    }
    if decoded.to_ascii_lowercase().contains("bidigeneratecontent") {
        return refused("a live session");
    }
    // The call, as `models/<model>:<call>` names it: the last segment that is not empty.
    let last = decoded
        .rsplit('/')
        .find(|s| !s.is_empty())
        .unwrap_or_default();
    let call = last.split_once(':').map(|(_, m)| m);
    let cache = decoded.split('/').any(|s| s == "cachedContents");
    match call {
        Some("generateContent" | "streamGenerateContent") => return Some(Checked::Tools),
        Some("batchGenerateContent" | "asyncBatchGenerateContent") => {
            return refused("a batch");
        }
        // Named in a form not read above: `;` after it, a second colon, another case, a
        // trailing `/` (the last segment is the one before it).
        Some(c) if c.to_ascii_lowercase().contains("generatecontent") => {
            return refused("a call named in a form not recognised");
        }
        _ => {}
    }
    // A cache is made with a POST to `cachedContents` and changed with a PATCH to one of them;
    // either carries the tools the model answers from it with.
    if cache && !matches!(method, "GET" | "HEAD" | "DELETE") {
        return Some(Checked::Tools);
    }
    if !on_gemini {
        return None;
    }
    // Google's own host: what runs no model is let through, and nothing else.
    if matches!(method, "GET" | "HEAD" | "DELETE") || call.is_some_and(|c| PLAIN_CALLS.contains(&c))
    {
        return None;
    }
    refused("a call that is not one of those read here")
}

/// `path` with every `%XX` decoded, or `None` if one is not two hex digits or the result is not
/// UTF-8.
fn decoded(path: &str) -> Option<String> {
    if !path.contains('%') {
        return Some(path.to_owned());
    }
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Why a request checked as `how`, sent with `encoding` and `body`, is refused, or `None` to let
/// it through.
pub(crate) fn refused(how: &Checked, encoding: Option<&str>, body: &[u8]) -> Option<String> {
    if let Checked::Refused(why) = how {
        return Some(why.clone());
    }
    if encoding.is_some_and(|e| !e.trim().eq_ignore_ascii_case("identity")) {
        return Some(
            "the proxy refuses a compressed Gemini request: its tools cannot be read".into(),
        );
    }
    if body.is_empty() {
        return None;
    }
    // Read strictly: a key given twice reads as the last here, and Google's parser may read
    // the first, so a body that says two things is refused.
    let request = match serde_json::from_slice::<Strict>(body) {
        Ok(Strict(Value::Object(request))) => request,
        Ok(_) => {
            return Some("the proxy refuses a Gemini request that is not a JSON object".into());
        }
        Err(e) if e.to_string().starts_with(DUPLICATE) => {
            return Some(format!(
                "the proxy refuses a Gemini request with {e}: it could be read two ways"
            ));
        }
        Err(_) => return Some("the proxy refuses a Gemini request that is not JSON".into()),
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

const DUPLICATE: &str = "a key given twice";

/// A JSON value read with every object's keys distinct, at any depth.
struct Strict(Value);

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(StrictVisitor).map(Strict)
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("JSON")
    }

    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }

    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(Value::from(v))
    }

    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(Value::from(v))
    }

    fn visit_f64<E>(self, v: f64) -> Result<Value, E> {
        Ok(Value::from(v))
    }

    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(Value::String(v.to_owned()))
    }

    fn visit_string<E>(self, v: String) -> Result<Value, E> {
        Ok(Value::String(v))
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_none<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(Strict(v)) = seq.next_element()? {
            items.push(v);
        }
        Ok(Value::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut out = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            let Strict(value) = map.next_value()?;
            if out.contains_key(&key) {
                return Err(de::Error::custom(format!("{DUPLICATE}, `{key}`")));
            }
            out.insert(key, value);
        }
        Ok(Value::Object(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OTHER: &str = "provider.example";

    #[test]
    fn the_calls_that_carry_tools_are_checked_on_every_version_and_host() {
        for host in [GEMINI_HOST, OTHER] {
            for version in ["v1", "v1beta", "v1alpha"] {
                for method in ["generateContent", "streamGenerateContent"] {
                    let path = format!("/{version}/models/gemini-3.8-flash:{method}");
                    assert_eq!(checked(host, "POST", &path), Some(Checked::Tools), "{path}");
                }
                let cache = format!("/{version}/cachedContents");
                assert_eq!(
                    checked(host, "POST", &cache),
                    Some(Checked::Tools),
                    "{cache}"
                );
                let one = format!("/{version}/cachedContents/abc");
                assert_eq!(checked(host, "PATCH", &one), Some(Checked::Tools), "{one}");
                assert_eq!(checked(host, "GET", &one), None, "{one}");
                let batch = format!("/{version}/models/gemini-3.8-flash:batchGenerateContent");
                assert!(matches!(
                    checked(host, "POST", &batch),
                    Some(Checked::Refused(_))
                ));
            }
            let live =
                "/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";
            assert!(matches!(
                checked(host, "GET", live),
                Some(Checked::Refused(_))
            ));
        }
        for other in [
            "/v1beta/models",
            "/v1/models/gemini-3.8-flash:countTokens",
            "/v1/chat/completions",
        ] {
            assert_eq!(checked(OTHER, "POST", other), None, "{other}");
        }
    }

    /// Google decodes `%3A` to `:` and may read `;` or a trailing `/` past the call, so a call
    /// written so has its tools read or is refused, never let through unread. On Google's own
    /// host an encoded path is refused outright.
    #[test]
    fn a_call_named_in_another_form_is_read_or_refused_never_let_through() {
        let model = "/v1beta/models/gemini-3.8-flash";
        let refused = |how: Option<Checked>| matches!(how, Some(Checked::Refused(_)));
        // (path, on Google's host, on another): R refused, T tools read.
        for (path, google, other) in [
            (format!("{model}%3AgenerateContent"), 'R', 'T'),
            (format!("{model}%3astreamGenerateContent"), 'R', 'T'),
            (format!("{model}:generateContent/"), 'T', 'T'),
            (format!("{model}:generateContent;x=1"), 'R', 'R'),
            (format!("{model}:streamGenerateContent;"), 'R', 'R'),
            (format!("{model}:GenerateContent"), 'R', 'R'),
            (format!("{model}:generateContent:x"), 'R', 'R'),
            ("/v1beta/cachedContents%2Fabc".to_owned(), 'R', 'T'),
            (format!("{model}%ZZ:generateContent"), 'R', 'R'),
            (
                "/models/gemini-3.8-flash:generateContent".to_owned(),
                'T',
                'T',
            ),
        ] {
            for (host, want) in [(GEMINI_HOST, google), (OTHER, other)] {
                let how = checked(host, "POST", &path);
                match want {
                    'R' => assert!(refused(how.clone()), "{host} {path}: {how:?}"),
                    _ => assert_eq!(how, Some(Checked::Tools), "{host} {path}"),
                }
            }
        }
        // Elsewhere, a path that only mentions the word is no call of Gemini's.
        assert_eq!(checked(OTHER, "GET", "/acme/src/generateContent.ts"), None);
    }

    /// On Google's own host, what x100 cannot account for is refused: only reads and calls
    /// that run no model with tools go through unread.
    #[test]
    fn on_googles_host_an_unrecognised_call_is_refused() {
        for (method, path) in [
            ("GET", "/v1beta/models"),
            ("GET", "/v1beta/models/gemini-3.8-flash"),
            ("POST", "/v1beta/models/gemini-3.8-flash:countTokens"),
            ("POST", "/v1beta/models/text-embedding-004:embedContent"),
        ] {
            assert_eq!(checked(GEMINI_HOST, method, path), None, "{method} {path}");
        }
        for (method, path) in [
            ("POST", "/v1beta/tunedModels"),
            ("POST", "/upload/v1beta/files"),
            ("POST", "/v1beta/models/gemini-3.8-flash:predict"),
            ("POST", "/"),
        ] {
            assert!(
                matches!(
                    checked(GEMINI_HOST, method, path),
                    Some(Checked::Refused(_))
                ),
                "{method} {path}"
            );
        }
    }

    #[test]
    fn a_key_given_twice_anywhere_is_refused() {
        for body in [
            r#"{"tools":[{"googleSearch":{}}],"tools":[]}"#,
            r#"{"tools":[],"tools":[{"googleSearch":{}}]}"#,
            r#"{"tools":[{"functionDeclarations":[],"functionDeclarations":[]}]}"#,
            r#"{"contents":[{"role":"user","role":"model"}],"tools":[]}"#,
        ] {
            let why = refused(&Checked::Tools, None, body.as_bytes()).expect(body);
            assert!(why.contains("given twice"), "{body}: {why}");
        }
        assert_eq!(
            refused(
                &Checked::Tools,
                None,
                br#"{"contents":[],"tools":[{"functionDeclarations":[]}]}"#
            ),
            None
        );
    }
}
