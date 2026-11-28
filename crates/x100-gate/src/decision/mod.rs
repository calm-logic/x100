//! The decision models, behind one trait: each adapter turns an [`Asking`] (an input and choice
//! questions) into its provider's request, and the provider's answer into the option picked for
//! each question, or into why there is none. Pure: the daemon sends the request and hands back
//! what came.
//!
//! Two parts of the daemon ask: the gate's classifier ([`crate::classify`]) and the rating of the
//! builder's first message ([`crate::rate`]). Models do not see a question's key, so each
//! question's whole text is its instructions, and each option is named for what it means and
//! described. `docs/DECISION_MODELS.md` has what each provider needs.

mod gemini;
mod jev;
mod openai;

use serde::Deserialize;
use serde_json::Value;
use x100_core::decision::DecisionProvider;
use x100_core::money::{Money, Price, Rates};

pub use gemini::Gemini;
pub use jev::Jev;
pub use openai::OpenAi;

/// One provider's API.
pub trait DecisionModel: Sync {
    fn provider(&self) -> DecisionProvider;
    /// The model asked, pinned: an alias that moves would change answers unseen.
    fn model(&self) -> &'static str;
    /// The path of the call on the provider's host, which is
    /// [`DecisionProvider::host`].
    fn path(&self) -> &'static str;
    /// Input tokens are charged at this; output is free on all three.
    fn price(&self) -> Price;
    /// The header that carries the key, holding `key`. The daemon gives the credential's
    /// reference, which the vault's proxy swaps for the value.
    fn key_header(&self, key: &str) -> (&'static str, String);
    /// The request's JSON body.
    fn body(&self, asking: &Asking) -> Value;
    /// Reads the answer's status and body to what was asked.
    fn read(&self, asking: &Asking, status: u16, body: &[u8]) -> Reply;
    /// The request's JSON body for a caller-supplied dynamic choice question (e.g. `classify_batch`).
    fn body_dynamic(&self, asking: &DynamicAsking) -> Value;
    /// Reads the answer's status and body for a dynamic choice question.
    fn read_dynamic(&self, asking: &DynamicAsking, status: u16, body: &[u8]) -> DynamicReply;
}

/// The adapter for `provider`.
pub fn model(provider: DecisionProvider) -> &'static dyn DecisionModel {
    match provider {
        DecisionProvider::Gemini => &Gemini,
        DecisionProvider::OpenAi => &OpenAi,
        DecisionProvider::Jev => &Jev,
    }
}

/// What is put to a decision model: the input, and the questions about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asking {
    pub input: String,
    pub questions: &'static [&'static Choice],
}

/// The option a model picked for one question, and how sure it said it was, from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Picked {
    pub option: &'static str,
    pub confidence: f64,
}

/// What an answer said: an option for every question, in the order asked.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub answer: Result<Vec<Picked>, Unanswered>,
    /// The input tokens the provider counted, when it said; they are charged whatever the answer.
    pub input_tokens: Option<u64>,
}

/// Why there is no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unanswered {
    pub why: String,
    /// The provider was busy or failed in a way it says to retry after a short wait.
    pub again: bool,
}

impl Unanswered {
    pub(crate) fn new(why: impl Into<String>) -> Self {
        Self {
            why: why.into(),
            again: false,
        }
    }
}

/// A choice question as every provider gets it.
#[derive(Debug, PartialEq, Eq)]
pub struct Choice {
    pub key: &'static str,
    pub instructions: &'static str,
    pub options: &'static [(&'static str, &'static str)],
}

/// A dynamically constructed choice question (owned strings), used by `classify_batch`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicChoice {
    pub key: String,
    pub instructions: String,
    pub options: Vec<(String, String)>,
}

/// A dynamically constructed decision-model request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicAsking {
    pub input: String,
    pub questions: Vec<DynamicChoice>,
}

/// One picked option from a dynamic choice question.
#[derive(Debug, Clone, PartialEq)]
pub struct DynamicPicked {
    pub option: String,
    pub confidence: f64,
}

/// What a dynamic answer said: one picked option per question in order.
#[derive(Debug, Clone, PartialEq)]
pub struct DynamicReply {
    pub answer: Result<Vec<DynamicPicked>, Unanswered>,
    pub input_tokens: Option<u64>,
}

/// A choice answer as all three give it, less the probabilities, which are not used.
#[derive(Debug, Deserialize)]
pub(crate) struct ChoiceAnswer {
    #[serde(rename = "type")]
    pub kind: String,
    pub choice: Value,
    pub confidence: Option<f64>,
}

/// The picks from the answers, one per question in the order asked, strictly: a choice answer,
/// an option that was offered, and a confidence from 0 to 1. Anything else is no answer.
pub(crate) fn picks(
    provider: &str,
    asking: &Asking,
    mut answer: impl FnMut(&str) -> Option<ChoiceAnswer>,
) -> Result<Vec<Picked>, Unanswered> {
    asking
        .questions
        .iter()
        .map(|q| {
            let key = q.key;
            let a = answer(key).ok_or_else(|| {
                Unanswered::new(format!("{provider} did not answer the {key} question"))
            })?;
            if a.kind != "choice" {
                return Err(Unanswered::new(format!(
                    "{provider}'s answer to the {key} question is not a choice"
                )));
            }
            let choice = a.choice.as_str().ok_or_else(|| {
                Unanswered::new(format!("{provider}'s {key} choice is not an option"))
            })?;
            let option = q
                .options
                .iter()
                .find(|(o, _)| *o == choice)
                .map(|(o, _)| *o)
                .ok_or_else(|| {
                    Unanswered::new(format!("{provider} chose a {key} that was not offered"))
                })?;
            let confidence = a
                .confidence
                .filter(|c| (0.0..=1.0).contains(c))
                .ok_or_else(|| {
                    Unanswered::new(format!(
                        "{provider} gave no confidence from 0 to 1 for the {key} question"
                    ))
                })?;
            Ok(Picked { option, confidence })
        })
        .collect()
}

/// Same strict validation as [`picks`] for dynamically constructed questions.
pub(crate) fn picks_dynamic(
    provider: &str,
    asking: &DynamicAsking,
    mut answer: impl FnMut(&str) -> Option<ChoiceAnswer>,
) -> Result<Vec<DynamicPicked>, Unanswered> {
    asking
        .questions
        .iter()
        .map(|q| {
            let key = q.key.as_str();
            let a = answer(key).ok_or_else(|| {
                Unanswered::new(format!("{provider} did not answer the {key} question"))
            })?;
            if a.kind != "choice" {
                return Err(Unanswered::new(format!(
                    "{provider}'s answer to the {key} question is not a choice"
                )));
            }
            let choice = a.choice.as_str().ok_or_else(|| {
                Unanswered::new(format!("{provider}'s {key} choice is not an option"))
            })?;
            let option = q
                .options
                .iter()
                .find(|(o, _)| o == choice)
                .map(|(o, _)| o.clone())
                .ok_or_else(|| {
                    Unanswered::new(format!("{provider} chose a {key} that was not offered"))
                })?;
            let confidence = a
                .confidence
                .filter(|c| (0.0..=1.0).contains(c))
                .ok_or_else(|| {
                    Unanswered::new(format!(
                        "{provider} gave no confidence from 0 to 1 for the {key} question"
                    ))
                })?;
            Ok(DynamicPicked { option, confidence })
        })
        .collect()
}

pub(crate) fn criteria_dynamic(choice: &DynamicChoice) -> serde_json::Map<String, Value> {
    choice
        .options
        .iter()
        .map(|(o, d)| (o.clone(), Value::String(d.clone())))
        .collect()
}

/// Input tokens at `per_million` dollars in millionths, output free.
pub(crate) fn input_price(per_million_micros: u64) -> Price {
    let per_million = Money::from_micros(per_million_micros);
    Price {
        rates: Rates {
            input: per_million,
            output: Money::ZERO,
            cache_read: per_million,
            cache_write_short: per_million,
            cache_write_long: per_million,
        },
        long_context: None,
    }
}

/// A status other than 200, with what the body says of it. Rate limits and overloads, and a
/// server's own failures, may pass if asked again shortly.
pub(crate) fn failed(provider: &str, status: u16, said: Option<String>) -> Unanswered {
    let again = matches!(status, 429 | 500 | 502 | 503 | 504 | 529);
    let why = match said {
        Some(said) => format!("{provider} answered {status}: {}", short(&said)),
        None => format!("{provider} answered {status}"),
    };
    Unanswered { why, again }
}

/// A provider's own words, on one line and cut, for the builder to read on a held action.
pub(crate) fn short(text: &str) -> String {
    let line: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(200)
        .collect();
    line
}

/// The JSON of a 200 answer, or why it is not JSON.
pub(crate) fn json<T: for<'de> Deserialize<'de>>(
    provider: &str,
    body: &[u8],
) -> Result<T, Unanswered> {
    serde_json::from_slice(body)
        .map_err(|_| Unanswered::new(format!("{provider}'s answer is not one it documents")))
}

/// The input as a string, with nothing else of the asker's anywhere in the request.
pub(crate) fn input(asking: &Asking) -> Value {
    Value::String(asking.input.clone())
}

/// Each question as a map from option to description, for the providers that take one.
pub(crate) fn criteria(q: &Choice) -> serde_json::Map<String, Value> {
    q.options
        .iter()
        .map(|(o, d)| ((*o).to_owned(), Value::from(*d)))
        .collect()
}
