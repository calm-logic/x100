use sha2::{Digest, Sha256};

use crate::graph::Graph;
use crate::plan::{self, Plan};
use crate::{validate, yaml};

pub const PLAN_LIMIT: usize = 1024 * 1024;

#[derive(Debug)]
pub struct Checked {
    pub plan: Plan,
    pub graph: Graph,
    pub digest: String,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let sum = Sha256::digest(bytes);
    let mut out = String::with_capacity(sum.len() * 2);
    for byte in sum {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub fn check(text: &str) -> Result<Checked, Vec<String>> {
    if text.len() > PLAN_LIMIT {
        return Err(vec![format!("the plan is over {PLAN_LIMIT} bytes")]);
    }
    let value = yaml::parse(text).map_err(|e| vec![e])?;
    let plan = plan::from_value(value)?;
    let graph = Graph::new(&plan.nodes)?;
    let problems = validate::problems(&plan, &graph);
    if !problems.is_empty() {
        return Err(problems);
    }
    Ok(Checked {
        plan,
        graph,
        digest: sha256_hex(text.as_bytes()),
    })
}
