use std::collections::{HashMap, HashSet};
use std::path::Path;

use x100_core::git::CommitId;

use super::{Git, name_ok, run, run_raw};
use crate::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    File { size: u64 },
    Link,
    Dir,
    Submodule,
}

impl Git {
    pub fn entries(&self, rev: &str, paths: &[String]) -> Result<HashMap<String, Entry>> {
        name_ok(rev)?;
        let asked: Vec<&String> = paths
            .iter()
            .filter(|p| !p.is_empty() && !p.starts_with('-') && !p.contains('\0'))
            .collect();
        if asked.is_empty() {
            return Ok(HashMap::new());
        }
        let mut args = vec!["ls-tree", "-z", "-l", "--full-tree", rev, "--"];
        args.extend(asked.iter().map(|p| p.as_str()));
        let o = run(&self.project, &args, &[])?;
        Ok(tree(&o.stdout).collect())
    }

    pub fn folder(&self, commit: &CommitId, path: &str) -> Result<Vec<(String, Entry)>> {
        name_ok(&commit.0)?;
        let folder = format!("{}:{path}", commit.0);
        let o = run(
            &self.project,
            ["ls-tree", "-z", "-l", "--full-tree", &folder],
            &[],
        )?;
        Ok(tree(&o.stdout).collect())
    }

    pub fn blob(&self, rev: &str, path: &str) -> Result<Option<Vec<u8>>> {
        name_ok(rev)?;
        name_ok(path)?;
        let spec = format!("{rev}:{path}");
        let o = run_raw(&self.project, ["cat-file", "blob", &spec], &[])?;
        Ok(o.status.success().then_some(o.stdout))
    }

    pub fn submodules(&self, worktree: &Path) -> Result<HashSet<String>> {
        let o = run(worktree, ["ls-files", "-s", "-z"], &[])?;
        Ok(o.stdout
            .split(|b| *b == 0)
            .filter_map(|entry| std::str::from_utf8(entry).ok()?.split_once('\t'))
            .filter(|(meta, _)| meta.starts_with("160000 "))
            .map(|(_, path)| path.to_owned())
            .collect())
    }
}

fn tree(listed: &[u8]) -> impl Iterator<Item = (String, Entry)> + '_ {
    listed.split(|b| *b == 0).filter_map(|line| {
        let line = std::str::from_utf8(line).ok()?;
        let (meta, path) = line.split_once('\t')?;
        let mut words = meta.split_whitespace();
        let (mode, _, _, size) = (words.next()?, words.next()?, words.next()?, words.next()?);
        let entry = match mode {
            "120000" => Entry::Link,
            "040000" => Entry::Dir,
            "160000" => Entry::Submodule,
            "100644" | "100755" => Entry::File {
                size: size.parse().ok()?,
            },
            _ => return None,
        };
        Some((path.to_owned(), entry))
    })
}
