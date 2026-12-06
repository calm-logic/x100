use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct Suite {
    pub dir: PathBuf,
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
    pub name: String,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    Type {
        into: String,
        text: String,
    },
    Click(String),
    See {
        #[serde(rename = "in")]
        within: String,
        text: String,
    },
    Filled(String),
    Count {
        of: String,
        is: usize,
    },
    Reload,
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
    #[serde(default)]
    pub json_has: Option<serde_json::Map<String, Value>>,
    #[serde(default)]
    pub json_keys: Vec<String>,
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
