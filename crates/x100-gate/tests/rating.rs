//! The rating's one question through each decision model's adapter, without a network: the
//! request it builds for a message, and what it reads from an answer, a refusal and an option
//! that was not offered.

use serde_json::{Value, json};
use x100_core::decision::DecisionProvider;
use x100_core::rating::Difficulty;
use x100_gate::decision::model;
use x100_gate::rate;

const MESSAGE: &str = "Build a booking site for my yoga studio";

/// The rating question as `provider` lays it out, with its key.
fn question(provider: DecisionProvider, body: &Value) -> (String, Value) {
    match provider {
        DecisionProvider::OpenAi => {
            let list = body["questions"].as_array().unwrap();
            assert_eq!(list.len(), 1);
            (
                list[0]["name"].as_str().unwrap().to_owned(),
                list[0].clone(),
            )
        }
        _ => {
            let map = body["questions"].as_object().unwrap();
            assert_eq!(map.len(), 1);
            let (k, v) = map.iter().next().unwrap();
            (k.clone(), v.clone())
        }
    }
}

fn options(q: &Value) -> Vec<String> {
    match (q.get("criteria"), q.get("choices")) {
        (Some(Value::Object(m)), None) => m.keys().cloned().collect(),
        (None, Some(Value::Array(l))) => l
            .iter()
            .map(|c| c["value"].as_str().unwrap().to_owned())
            .collect(),
        other => panic!("no options: {other:?}"),
    }
}

/// An answer of `option` to the one question, in `provider`'s shape.
fn answer(provider: DecisionProvider, option: &str) -> Value {
    let a = json!({"type": "choice", "choice": option, "confidence": 0.8});
    match provider {
        DecisionProvider::OpenAi => {
            let mut a = a;
            a["name"] = "difficulty".into();
            json!({"answers": [a], "usage": {"input_tokens": 120}})
        }
        DecisionProvider::Gemini => {
            json!({"answers": {"difficulty": a}, "usage": {"total_input_tokens": 120}})
        }
        DecisionProvider::Jev => {
            json!({"answers": {"difficulty": a}, "usage": {"input_tokens": 120}})
        }
    }
}

#[test]
fn each_provider_asks_one_closed_question_about_the_message_and_reads_the_rating() {
    let asking = rate::asking(MESSAGE);
    for provider in DecisionProvider::ALL {
        let m = model(provider);
        let body = m.body(&asking);
        let input = match provider {
            DecisionProvider::Jev => &body["state"],
            _ => &body["input"],
        };
        assert!(input.as_str().unwrap().ends_with(MESSAGE), "{provider:?}");
        let (key, q) = question(provider, &body);
        assert_eq!(key, "difficulty");
        assert_eq!(q["type"], "choice");
        let mut got = options(&q);
        got.sort();
        assert_eq!(got, ["easy", "hard", "medium", "very_hard"], "{provider:?}");
        assert!(!q["instructions"].as_str().unwrap().contains(MESSAGE));

        for (option, want) in ["easy", "medium", "hard", "very_hard"]
            .into_iter()
            .zip(Difficulty::ALL)
        {
            let reply = m.read(
                &asking,
                200,
                answer(provider, option).to_string().as_bytes(),
            );
            assert_eq!(reply.input_tokens, Some(120));
            let (difficulty, sure) = rate::difficulty(&reply.answer.unwrap());
            assert_eq!(
                (difficulty, sure.value()),
                (want, 80),
                "{provider:?} {option}"
            );
        }

        let unoffered = m.read(
            &asking,
            200,
            answer(provider, "trivial").to_string().as_bytes(),
        );
        assert!(unoffered.answer.is_err(), "{provider:?}");
        let silent = match provider {
            DecisionProvider::OpenAi => {
                json!({"answers": [{"type": "refusal", "name": "difficulty"}]})
            }
            _ => json!({"answers": {}}),
        };
        let refused = m.read(&asking, 200, silent.to_string().as_bytes());
        assert!(refused.answer.is_err(), "{provider:?}");
    }
}
