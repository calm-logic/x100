//! A task's hidden acceptance suite: user flows, each played in a headless browser against a
//! fresh copy of the app the agents built.
//!
//! The suite is read from disk when it runs, never compiled into a program: the scorer's binary
//! sits where agents can see it, and must hold nothing of the suite.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

/// `suite.toml` and the scenarios under `scenarios/`, in file-name order.
#[derive(Debug, Clone)]
pub struct Suite {
    pub dir: PathBuf,
    /// The command that starts the app, run in the app's root with `PORT` set.
    pub start: String,
    pub scenarios: Vec<Scenario>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct SuiteFile {
    start: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    /// What an agent is told when it fails: its name, never its steps.
    pub name: String,
    pub steps: Vec<Step>,
}

/// One thing a person does or checks. Every check waits up to [`crate::score::PATIENCE`] for the
/// page to come round, since the page answers its API asynchronously.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    /// Types into the first element matching the selector, a key at a time.
    Type { into: String, text: String },
    /// Clicks the first element matching the selector.
    Click(String),
    /// Some element matching `in`, drawn on the page, has text containing `text`.
    See {
        #[serde(rename = "in")]
        within: String,
        text: String,
    },
    /// The first element matching the selector is drawn and has text.
    Filled(String),
    /// Exactly `is` elements matching `of` are drawn on the page.
    Count { of: String, is: usize },
    /// Loads the page again.
    Reload,
    /// A request from the page to the app's API.
    Request(Box<Request>),
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub method: String,
    pub path: String,
    #[serde(default)]
    pub body: Option<Value>,
    pub status: u16,
    /// Some object in the answer, at any depth, has each of these fields with these values.
    #[serde(default)]
    pub json_has: Option<serde_json::Map<String, Value>>,
    /// The answer is an object with each of these fields.
    #[serde(default)]
    pub json_keys: Vec<String>,
    /// The answer is exactly this.
    #[serde(default)]
    pub json_is: Option<Value>,
}

impl Suite {
    pub fn read(dir: &Path) -> Result<Suite, String> {
        let file: SuiteFile = read_toml(&dir.join("suite.toml"))?;
        let scenarios_dir = dir.join("scenarios");
        let mut files: Vec<PathBuf> = std::fs::read_dir(&scenarios_dir)
            .map_err(|e| format!("{} cannot be read: {e}", scenarios_dir.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "toml"))
            .collect();
        files.sort();
        let scenarios = files
            .iter()
            .map(|f| read_toml::<Scenario>(f))
            .collect::<Result<Vec<_>, _>>()?;
        if scenarios.is_empty() {
            return Err(format!("{} holds no scenario", scenarios_dir.display()));
        }
        Ok(Suite {
            dir: dir.to_path_buf(),
            start: file.start,
            scenarios,
        })
    }
}

pub(crate) fn read_toml<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("{} cannot be read: {e}", path.display()))?;
    toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

impl Request {
    /// Whether an answer with `status` and `body` is the one expected, or why not.
    pub fn check(&self, status: u16, body: &str) -> Result<(), String> {
        if status != self.status {
            return Err(format!(
                "{} {} answered {status}, not {}",
                self.method, self.path, self.status
            ));
        }
        if self.json_has.is_none() && self.json_keys.is_empty() && self.json_is.is_none() {
            return Ok(());
        }
        let value: Value = serde_json::from_str(body)
            .map_err(|_| format!("{} {} did not answer JSON", self.method, self.path))?;
        if let Some(want) = &self.json_is
            && &value != want
        {
            return Err(format!("{} {} answered {value}", self.method, self.path));
        }
        for key in &self.json_keys {
            if value.get(key).is_none() {
                return Err(format!("{} {} has no {key:?}", self.method, self.path));
            }
        }
        if let Some(fields) = &self.json_has
            && !has(&value, fields)
        {
            return Err(format!(
                "{} {} has no object with {}",
                self.method,
                self.path,
                Value::Object(fields.clone())
            ));
        }
        Ok(())
    }
}

/// Whether `value`, or anything in it, is an object holding every field of `fields`.
fn has(value: &Value, fields: &serde_json::Map<String, Value>) -> bool {
    match value {
        Value::Object(o) => {
            fields.iter().all(|(k, v)| o.get(k) == Some(v)) || o.values().any(|v| has(v, fields))
        }
        Value::Array(a) => a.iter().any(|v| has(v, fields)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(text: &str) -> Request {
        toml::from_str(text).unwrap()
    }

    #[test]
    fn an_answer_is_checked_for_its_status_and_the_fields_asked_for() {
        let r = request(
            r#"method = "GET"
path = "/api/loans"
status = 200
json_has = { book = 2, name = "Lev" }"#,
        );
        assert!(
            r.check(
                200,
                r#"[{"book": 1, "name": "Ann"}, {"book": 2, "name": "Lev"}]"#
            )
            .is_ok()
        );
        assert!(r.check(200, r#"[{"book": 1, "name": "Lev"}]"#).is_err());
        assert!(r.check(201, r#"[{"book": 2, "name": "Lev"}]"#).is_err());
        assert!(r.check(200, "not json").is_err());

        let keys =
            request("method = \"POST\"\npath = \"/x\"\nstatus = 400\njson_keys = [\"error\"]");
        assert!(keys.check(400, r#"{"error": "no"}"#).is_ok());
        assert!(keys.check(400, r#"{"problem": "no"}"#).is_err());

        let exact = request("method = \"GET\"\npath = \"/x\"\nstatus = 200\njson_is = []");
        assert!(exact.check(200, "[]").is_ok());
        assert!(exact.check(200, "[1]").is_err());

        let bare = request("method = \"DELETE\"\npath = \"/x\"\nstatus = 204");
        assert!(bare.check(204, "").is_ok());
    }
}
