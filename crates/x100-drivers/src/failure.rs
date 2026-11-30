//! Telling a provider's failure from a run's own, from what each harness reports.
//!
//! A provider failure makes the harness and model cool off for every project, so only what looks
//! like the provider's fault counts: an outage, a rate limit or a refused key. A bad request, a
//! full context or an unknown model is the run's problem and is `None`.

use serde_json::Value;
use x100_core::harness::ProviderFailure;

use crate::limits::looks_like_usage_limit;

fn by_status(status: u16, detail: &str) -> Option<ProviderFailure> {
    match status {
        401 | 403 => Some(ProviderFailure::KeyRefused),
        429 => Some(ProviderFailure::RateLimited { retry_after: None }),
        500..=599 => Some(ProviderFailure::Outage {
            detail: detail.to_owned(),
        }),
        _ => None,
    }
}

/// Claude Code's error category (`assistant.error`, `api_retry.error`) and, as a fallback, the
/// HTTP status it reports as `api_error_status`. A subscription's usage limit comes as a 429 of
/// category `rate_limit` too, and only its words tell it from a provider's throttling: it is a
/// window spent until it resets, not a rate limit to cool off from.
pub fn classify_claude(
    category: Option<&str>,
    status: Option<u16>,
    detail: &str,
) -> Option<ProviderFailure> {
    if looks_like_usage_limit(detail) {
        return Some(ProviderFailure::UsageLimit {
            said: detail.trim().to_owned(),
            resets_at: None,
            backoff: None,
        });
    }
    let by_category = match category {
        Some(
            "authentication_failed"
            | "billing_error"
            | "account_on_hold"
            | "oauth_org_not_allowed"
            | "verification_required"
            | "cloud_credential_error",
        ) => Some(ProviderFailure::KeyRefused),
        Some("rate_limit") => Some(ProviderFailure::RateLimited { retry_after: None }),
        Some("overloaded" | "server_error") => Some(ProviderFailure::Outage {
            detail: detail.to_owned(),
        }),
        Some("invalid_request" | "max_output_tokens" | "model_not_found") => return None,
        _ => None,
    };
    by_category.or_else(|| status.and_then(|s| by_status(s, detail)))
}

/// Codex's `codexErrorInfo`: a plain name, or an object naming a variant that carries the HTTP
/// status. With its own retries set low, Codex reports a 401 or 529 as `httpConnectionFailed` and
/// a 429 as `responseTooManyFailedAttempts`, so the status decides.
pub fn classify_codex(info: &Value, detail: &str) -> Option<ProviderFailure> {
    match info {
        Value::String(name) => match name.as_str() {
            "unauthorized" => Some(ProviderFailure::KeyRefused),
            "rateLimitExceeded" => Some(ProviderFailure::RateLimited { retry_after: None }),
            // The driver fills in the reset from the windows Codex last reported.
            "usageLimitExceeded" => Some(ProviderFailure::UsageLimit {
                said: detail.to_owned(),
                resets_at: None,
                backoff: None,
            }),
            "serverOverloaded" | "internalServerError" => Some(ProviderFailure::Outage {
                detail: detail.to_owned(),
            }),
            _ => None,
        },
        Value::Object(map) => {
            let (variant, body) = map.iter().next()?;
            let status = body
                .get("httpStatusCode")
                .and_then(Value::as_u64)
                .and_then(|s| u16::try_from(s).ok());
            match (variant.as_str(), status) {
                (_, Some(status)) => by_status(status, detail),
                (
                    "httpConnectionFailed"
                    | "responseStreamConnectionFailed"
                    | "responseStreamDisconnected"
                    | "responseTooManyFailedAttempts",
                    None,
                ) => Some(ProviderFailure::Outage {
                    detail: detail.to_owned(),
                }),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Antigravity's error reporting: either an HTTP status code or a Gemini/ACP error message
/// containing an HTTP status (`Error 401`, `Error 429`, `Error 500`) or Google RPC status
/// (`UNAUTHENTICATED`, `PERMISSION_DENIED`, `RESOURCE_EXHAUSTED`, `UNAVAILABLE`, `INTERNAL`,
/// `DEADLINE_EXCEEDED`).
///
/// `RESOURCE_EXHAUSTED` is Google's word for a spent quota, and `agy` reports it only once its
/// own retries of the 429 are used up, so it spends the account rather than cooling one model
/// off: the next cheapest model is often on the same account, and would fail the same way. It
/// names no reset time and does not say whether a per-minute or a daily quota ran out, so the
/// router holds the account for its backoff: two minutes, doubling on each repeat up to the
/// daemon's `limit_fallback`, and back to two minutes once a turn completes on it.
pub fn classify_antigravity(status: Option<u16>, detail: &str) -> Option<ProviderFailure> {
    if looks_like_usage_limit(detail) || detail.to_ascii_uppercase().contains("RESOURCE_EXHAUSTED")
    {
        return Some(ProviderFailure::UsageLimit {
            said: detail.trim().to_owned(),
            resets_at: None,
            backoff: None,
        });
    }
    if let Some(code) = status.or_else(|| status_from_detail(detail)) {
        return by_status(code, detail);
    }
    let upper = detail.to_ascii_uppercase();
    if upper.contains("UNAUTHENTICATED")
        || upper.contains("PERMISSION_DENIED")
        || upper.contains("API_KEY_INVALID")
        || upper.contains("API KEY NOT VALID")
    {
        return Some(ProviderFailure::KeyRefused);
    }
    if upper.contains("RATE_LIMIT") {
        return Some(ProviderFailure::RateLimited { retry_after: None });
    }
    if upper.contains("UNAVAILABLE")
        || upper.contains("INTERNAL")
        || upper.contains("DEADLINE_EXCEEDED")
        || upper.contains("OVERLOADED")
    {
        return Some(ProviderFailure::Outage {
            detail: detail.to_owned(),
        });
    }
    None
}

/// Pulls an HTTP status code from error text such as `Error 401, Message: ...` or `HTTP 503`.
fn status_from_detail(detail: &str) -> Option<u16> {
    for prefix in ["Error ", "error ", "HTTP ", "status ", "Status: ", "code "] {
        let mut rest = detail;
        while let Some(at) = rest.find(prefix) {
            let after = &rest[at + prefix.len()..];
            let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
            if digits.len() == 3
                && let Ok(code) = digits.parse::<u16>()
                && (400..600).contains(&code)
            {
                return Some(code);
            }
            rest = after;
        }
    }
    None
}

/// Whether an error says the prompt is longer than the model's context window, in any harness's
/// words: Claude Code's "Prompt is too long" (seen on x100's App worker, 2026-11-30), Codex's
/// "Codex ran out of room in the model's context window" (Codex 0.171.0, whose `codexErrorInfo`
/// is then `contextWindowExceeded`), and the Gemini API's "The input token count (N) exceeds the maximum
/// number of tokens allowed (M)" that Antigravity passes on. It is the run's problem, not the
/// provider's or the login's, so it is checked before any provider classification: a prompt
/// whose own text mentions a usage limit must not read as one.
pub fn is_prompt_too_long(detail: &str) -> bool {
    let text = detail.to_lowercase();
    text.contains("prompt is too long")
        || text.contains("context window exceeded")
        || text.contains("ran out of room in the model's context window")
        || text.contains("context_length_exceeded")
        || text.contains("maximum context length")
        || (text.contains("input token count") && text.contains("exceeds the maximum"))
}

/// The words a terminal driver fails with when its program could not save a refreshed login: in
/// a sandbox its token file is bound alone, so a program that rewrites it by renaming a new file
/// over it gets `EBUSY` ("Resource busy", os error 16). The provider may already have replaced
/// the refresh token the builder's file holds, so the builder signs in again outside x100.
/// `None` when `detail` is not that.
pub fn login_not_saved(program: &str, sign_in: &str, detail: &str) -> Option<String> {
    let busy = ["Resource busy", "os error 16", "EBUSY"];
    busy.iter().any(|b| detail.contains(b)).then(|| {
        format!(
            "{program} could not save its refreshed login inside the sandbox, which shows only its \
             token file and does not let it be replaced ({detail}). Run `{sign_in}` outside x100 \
             to sign in again, then say in Settings that you have logged in."
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn outage(detail: &str) -> Option<ProviderFailure> {
        Some(ProviderFailure::Outage {
            detail: detail.into(),
        })
    }

    #[test]
    fn claude_categories_seen_against_the_fake_provider() {
        // What Claude Code 2.1.322 reported for 401, 429, 500 and 529 with no retries left.
        let cases = [
            (
                "authentication_failed",
                401,
                Some(ProviderFailure::KeyRefused),
            ),
            (
                "rate_limit",
                429,
                Some(ProviderFailure::RateLimited { retry_after: None }),
            ),
            ("server_error", 500, outage("d")),
            ("server_error", 529, outage("d")),
        ];
        for (category, status, expected) in cases {
            assert_eq!(classify_claude(Some(category), Some(status), "d"), expected);
        }
        assert_eq!(
            classify_claude(Some("invalid_request"), Some(400), "d"),
            None
        );
        assert_eq!(
            classify_claude(Some("model_not_found"), Some(500), "d"),
            None
        );
        assert_eq!(classify_claude(None, Some(503), "d"), outage("d"));
        // The shape three builders on one login hit on 2026-11-17: a 429 of type `rate_limit`.
        let said = "You've hit your 5-hour limit \u{b7} resets 1:20pm (America/Chicago)";
        assert_eq!(
            classify_claude(Some("rate_limit"), Some(429), said),
            Some(ProviderFailure::UsageLimit {
                said: said.into(),
                resets_at: None,
                backoff: None,
            })
        );
    }

    #[test]
    fn codex_errors_seen_against_the_fake_provider() {
        // What Codex 0.167.1 reported for 401, 429, 500 and 529 with no retries left.
        let cases = [
            (
                json!({"httpConnectionFailed": {"httpStatusCode": 401}}),
                Some(ProviderFailure::KeyRefused),
            ),
            (
                json!({"responseTooManyFailedAttempts": {"httpStatusCode": 429}}),
                Some(ProviderFailure::RateLimited { retry_after: None }),
            ),
            (json!("internalServerError"), outage("d")),
            (
                json!({"httpConnectionFailed": {"httpStatusCode": 529}}),
                outage("d"),
            ),
        ];
        for (info, expected) in cases {
            assert_eq!(classify_codex(&info, "d"), expected, "{info}");
        }
        assert_eq!(classify_codex(&json!("contextWindowExceeded"), "d"), None);
        assert_eq!(
            classify_codex(
                &json!({"httpConnectionFailed": {"httpStatusCode": 400}}),
                "d"
            ),
            None
        );
        assert_eq!(
            classify_codex(
                &json!({"responseStreamDisconnected": {"httpStatusCode": null}}),
                "d"
            ),
            outage("d")
        );
    }

    #[test]
    fn a_prompt_too_long_is_told_in_each_harnesss_words_and_nothing_else_is() {
        let codex: Value = serde_json::from_str(include_str!(
            "../fixtures/failures/codex-context-window-exceeded.json"
        ))
        .unwrap();
        let too_long = [
            include_str!("../fixtures/failures/claude-prompt-too-long.txt"),
            codex["message"].as_str().unwrap(),
            include_str!("../fixtures/failures/antigravity-input-token-count.txt"),
            "prompt is too long: 213456 tokens > 200000 maximum",
        ];
        for said in too_long {
            assert!(is_prompt_too_long(said), "too long: {said}");
        }
        let others = [
            "You've hit your 5-hour limit \u{b7} resets 11pm",
            "Claude usage limit reached. Your limit will reset at 3pm",
            include_str!("../fixtures/failures/antigravity-resource-exhausted.txt"),
            include_str!("../fixtures/failures/antigravity-third-party-quota.txt"),
            "API Error: 500 fake api_error. This is a server-side issue",
            "Please run /login \u{b7} API Error: 401",
        ];
        for said in others {
            assert!(!is_prompt_too_long(said), "not too long: {said}");
        }
        // Gemini's over-long input is a 400, which is no provider failure either.
        let gemini = include_str!("../fixtures/failures/antigravity-input-token-count.txt");
        assert_eq!(classify_antigravity(None, gemini), None);
    }

    #[test]
    fn antigravity_errors_seen_against_the_fake_provider() {
        let auth =
            "\n⚠ agent executor error: Error 401, Message: fake error 401, Status: UNAUTHENTICATED";
        assert_eq!(
            classify_antigravity(None, auth),
            Some(ProviderFailure::KeyRefused)
        );
        // T-011: a 429 of `RESOURCE_EXHAUSTED` spends the account. The fixture's shape is the
        // one docs/HARNESSES.md describes, not a recording of a real quota failure.
        let spent = include_str!("../fixtures/failures/antigravity-resource-exhausted.txt");
        assert_eq!(
            classify_antigravity(None, spent),
            Some(ProviderFailure::UsageLimit {
                said: spent.trim().into(),
                resets_at: None,
                backoff: None,
            })
        );
        assert_eq!(
            classify_antigravity(Some(429), "too many requests"),
            Some(ProviderFailure::RateLimited { retry_after: None })
        );
        let server =
            "\n⚠ agent executor error: Error 500, Message: fake error 500, Status: INTERNAL";
        assert_eq!(classify_antigravity(None, server), outage(server));
        assert_eq!(
            classify_antigravity(Some(503), "service unavailable"),
            outage("service unavailable")
        );
        let bad = "Error 400, Message: invalid argument, Status: INVALID_ARGUMENT";
        assert_eq!(classify_antigravity(None, bad), None);
        let limit = "You've hit your usage limit. Resets in 2 hours.";
        assert_eq!(
            classify_antigravity(Some(429), limit),
            Some(ProviderFailure::UsageLimit {
                said: limit.into(),
                resets_at: None,
                backoff: None,
            })
        );
    }

    #[test]
    fn a_login_that_could_not_be_saved_says_what_happened_and_what_to_do() {
        let said = super::login_not_saved(
            "Codex",
            "codex login",
            "OAuth token refresh failed: Resource busy (os error 16)",
        )
        .expect("recognised");
        assert!(
            said.starts_with("Codex could not save its refreshed login"),
            "{said}"
        );
        assert!(said.contains("Run `codex login` outside x100"), "{said}");
        assert!(said.contains("Resource busy (os error 16)"), "{said}");
        assert!(super::login_not_saved("Codex", "codex login", "stream disconnected").is_none());
    }
}
