use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Work,
    Integrate,
    Review,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Trust {
    Advisory,
    Authoritative,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CacheUse {
    Use,
    Authoritative,
    Bypass,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub max_concurrent: u32,
    pub classes: BTreeMap<String, u32>,
    pub max_attempts: u32,
    pub max_repair_rounds: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cache {
    pub trust: Trust,
    pub key_fields: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Defaults {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub harness: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Accept {
    pub cmd: String,
    pub cache: Option<CacheUse>,
    #[serde(default)]
    pub unkeyed: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reviewer {
    pub reviews: Vec<String>,
    #[serde(default)]
    pub other_family: bool,
    pub max_repairs: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub id: String,
    pub kind: Kind,
    pub goal: String,
    #[serde(default)]
    pub after: Vec<String>,
    #[serde(default)]
    pub owns: Vec<String>,
    pub resources: Vec<String>,
    pub est_min: u32,
    pub budget_min: u32,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub harness: Option<String>,
    pub reuse: Option<String>,
    #[serde(default)]
    pub skills: Vec<String>,
    pub accept: Accept,
    pub reviewer: Option<Reviewer>,
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub version: u32,
    pub base: String,
    pub limits: Limits,
    pub cache: Option<Cache>,
    pub defaults: Defaults,
    pub nodes: Vec<Node>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    version: u32,
    base: String,
    limits: Limits,
    cache: Option<Cache>,
    defaults: Option<Defaults>,
    nodes: Vec<Value>,
}

pub fn from_value(value: Value) -> Result<Plan, Vec<String>> {
    let header: Header = serde_json::from_value(value).map_err(|e| vec![e.to_string()])?;
    let mut nodes = Vec::with_capacity(header.nodes.len());
    let mut errors = Vec::new();
    for (position, raw) in header.nodes.into_iter().enumerate() {
        let label = raw
            .get("id")
            .and_then(Value::as_str)
            .map_or_else(|| format!("node {position}"), |id| format!("node `{id}`"));
        match serde_json::from_value::<Node>(raw) {
            Ok(node) => nodes.push(node),
            Err(e) => errors.push(format!("{label}: {e}")),
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(Plan {
        version: header.version,
        base: header.base,
        limits: header.limits,
        cache: header.cache,
        defaults: header.defaults.unwrap_or_default(),
        nodes,
    })
}

impl Node {
    pub fn model<'a>(&'a self, defaults: &'a Defaults) -> Option<&'a str> {
        self.model.as_deref().or(defaults.model.as_deref())
    }

    pub fn effort<'a>(&'a self, defaults: &'a Defaults) -> Option<&'a str> {
        self.effort.as_deref().or(defaults.effort.as_deref())
    }

    pub fn harness<'a>(&'a self, defaults: &'a Defaults) -> Option<&'a str> {
        self.harness.as_deref().or(defaults.harness.as_deref())
    }
}
