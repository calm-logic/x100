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

pub trait DecisionModel: Sync {
    fn provider(&self) -> DecisionProvider;
    fn model(&self) -> &'static str;
    fn path(&self) -> &'static str;
    fn price(&self) -> Price;
    fn key_header(&self, key: &str) -> (&'static str, String);
    fn body(&self, asking: &Asking) -> Value;
    fn read(&self, asking: &Asking, status: u16, body: &[u8]) -> Reply;
    fn body_dynamic(&self, asking: &DynamicAsking) -> Value;
    fn read_dynamic(&self, asking: &DynamicAsking, status: u16, body: &[u8]) -> DynamicReply;
}

pub fn model(provider: DecisionProvider) -> &'static dyn DecisionModel {
    match provider {
        DecisionProvider::Gemini => &Gemini,
        DecisionProvider::OpenAi => &OpenAi,
        DecisionProvider::Jev => &Jev,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asking {
    pub input: String,
    pub questions: &'static [&'static Choice],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Picked {
    pub option: &'static str,
    pub confidence: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub answer: Result<Vec<Picked>, Unanswered>,
    pub input_tokens: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unanswered {
    pub why: String,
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

#[derive(Debug, PartialEq, Eq)]
pub struct Choice {
    pub key: &'static str,
    pub instructions: &'static str,
    pub options: &'static [(&'static str, &'static str)],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicChoice {
    pub key: String,
    pub instructions: String,
    pub options: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicAsking {
    pub input: String,
    pub questions: Vec<DynamicChoice>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DynamicPicked {
    pub option: String,
    pub confidence: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DynamicReply {
    pub answer: Result<Vec<DynamicPicked>, Unanswered>,
    pub input_tokens: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ChoiceAnswer {
    #[serde(rename = "type")]
    pub kind: String,
    pub choice: Value,
    pub confidence: Option<f64>,
}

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

pub(crate) fn failed(provider: &str, status: u16, said: Option<String>) -> Unanswered {
    let again = matches!(status, 429 | 500 | 502 | 503 | 504 | 529);
    let why = match said {
        Some(said) => format!("{provider} answered {status}: {}", short(&said)),
        None => format!("{provider} answered {status}"),
    };
    Unanswered { why, again }
}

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

pub(crate) fn json<T: for<'de> Deserialize<'de>>(
    provider: &str,
    body: &[u8],
) -> Result<T, Unanswered> {
    serde_json::from_slice(body)
        .map_err(|_| Unanswered::new(format!("{provider}'s answer is not one it documents")))
}

pub(crate) fn input(asking: &Asking) -> Value {
    Value::String(asking.input.clone())
}

pub(crate) fn criteria(q: &Choice) -> serde_json::Map<String, Value> {
    q.options
        .iter()
        .map(|(o, d)| ((*o).to_owned(), Value::from(*d)))
        .collect()
}
