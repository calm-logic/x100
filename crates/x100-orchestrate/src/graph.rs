use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::plan::Node;

pub const MAX_NODES: usize = 256;

#[derive(Debug)]
pub struct Graph {
    pub index: BTreeMap<String, usize>,
    pub preds: Vec<Vec<usize>>,
    pub succs: Vec<Vec<usize>>,
    pub order: Vec<usize>,
    pub bottom: Vec<u32>,
    ancestors: Vec<BTreeSet<usize>>,
}

pub fn id_ok(id: &str) -> bool {
    let mut chars = id.chars();
    id.len() <= 64
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

impl Graph {
    pub fn new(nodes: &[Node]) -> Result<Graph, Vec<String>> {
        if nodes.is_empty() {
            return Err(vec!["the plan has no nodes".to_owned()]);
        }
        if nodes.len() > MAX_NODES {
            return Err(vec![format!(
                "the plan has {} nodes, over the {MAX_NODES} one plan may hold",
                nodes.len()
            )]);
        }
        let mut errors = Vec::new();
        let mut index = BTreeMap::new();
        for (i, node) in nodes.iter().enumerate() {
            if !id_ok(&node.id) {
                errors.push(format!(
                    "`{}` is not an id: lower-case letters, digits, `-` and `_`, at most 64",
                    node.id
                ));
            }
            if index.insert(node.id.clone(), i).is_some() {
                errors.push(format!("the id `{}` is used twice", node.id));
            }
        }
        let mut preds = vec![Vec::new(); nodes.len()];
        for (i, node) in nodes.iter().enumerate() {
            for dep in &node.after {
                match index.get(dep) {
                    None => errors.push(format!(
                        "`{}` comes after `{dep}`, which is not a node",
                        node.id
                    )),
                    Some(&j) if j == i => {
                        errors.push(format!("`{}` comes after itself", node.id));
                    }
                    Some(&j) if !preds[i].contains(&j) => preds[i].push(j),
                    Some(_) => {}
                }
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        let mut succs = vec![Vec::new(); nodes.len()];
        for (i, ps) in preds.iter().enumerate() {
            for &p in ps {
                succs[p].push(i);
            }
        }
        let order = topological(&preds, &succs);
        if order.len() < nodes.len() {
            let stuck: Vec<&str> = (0..nodes.len())
                .filter(|i| !order.contains(i))
                .map(|i| nodes[i].id.as_str())
                .collect();
            return Err(vec![format!(
                "the plan has a dependency cycle among: {}",
                stuck.join(", ")
            )]);
        }
        let mut ancestors = vec![BTreeSet::new(); nodes.len()];
        for &i in &order {
            for &p in &preds[i] {
                let inherited = ancestors[p].clone();
                ancestors[i].extend(inherited);
                ancestors[i].insert(p);
            }
        }
        let mut bottom = vec![0u32; nodes.len()];
        for &i in order.iter().rev() {
            let downstream = succs[i].iter().map(|&s| bottom[s]).max().unwrap_or(0);
            bottom[i] = nodes[i].est_min.saturating_add(downstream);
        }
        Ok(Graph {
            index,
            preds,
            succs,
            order,
            bottom,
            ancestors,
        })
    }

    pub fn is_ancestor(&self, ancestor: usize, of: usize) -> bool {
        self.ancestors[of].contains(&ancestor)
    }

    pub fn may_run_together(&self, a: usize, b: usize) -> bool {
        a != b && !self.is_ancestor(a, b) && !self.is_ancestor(b, a)
    }
}

fn topological(preds: &[Vec<usize>], succs: &[Vec<usize>]) -> Vec<usize> {
    let mut waiting: Vec<usize> = preds.iter().map(Vec::len).collect();
    let mut ready: VecDeque<usize> = (0..preds.len()).filter(|&i| waiting[i] == 0).collect();
    let mut order = Vec::with_capacity(preds.len());
    while let Some(i) = ready.pop_front() {
        order.push(i);
        for &s in &succs[i] {
            waiting[s] -= 1;
            if waiting[s] == 0 {
                ready.push_back(s);
            }
        }
    }
    order
}
