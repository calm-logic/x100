use std::io::{Read, Write};
use std::process::Stdio;

use super::{Git, command, name_ok};
use crate::error::io;
use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Blob {
    Found { size: u64, data: Vec<u8> },
    OutsideLink,
    Missing,
}

impl Git {
    pub fn blob(&self, rev: &str, path: &str) -> Result<Blob> {
        Ok(self
            .cat(rev, std::slice::from_ref(&path.to_owned()), true)?
            .pop()
            .unwrap_or(Blob::Missing))
    }

    pub fn blobs_exist(&self, rev: &str, paths: &[String]) -> Result<Vec<Blob>> {
        self.cat(rev, paths, false)
    }

    fn cat(&self, rev: &str, paths: &[String], with_data: bool) -> Result<Vec<Blob>> {
        self.sync_in();
        name_ok(rev)?;
        let asked: Vec<&String> = paths.iter().filter(|p| sendable(p)).collect();
        let mode = if with_data {
            "--batch"
        } else {
            "--batch-check"
        };
        let mut c = command(
            &self.project,
            ["cat-file", mode, "--follow-symlinks"],
            &[],
        );
        c.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = c.spawn().map_err(io(&self.project))?;
        let mut stdin = child.stdin.take().expect("piped");
        let input: String = asked.iter().map(|p| format!("{rev}:{p}\n")).collect();
        let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
        let mut out = Vec::new();
        child
            .stdout
            .take()
            .expect("piped")
            .read_to_end(&mut out)
            .map_err(io(&self.project))?;
        let _ = writer.join();
        child.wait().map_err(io(&self.project))?;
        let mut answers = parse(&out, asked.len(), with_data)?.into_iter();
        Ok(paths
            .iter()
            .map(|p| {
                if sendable(p) {
                    answers.next().unwrap_or(Blob::Missing)
                } else {
                    Blob::Missing
                }
            })
            .collect())
    }
}

fn sendable(path: &str) -> bool {
    !path.is_empty() && !path.contains(['\n', '\0'])
}

fn parse(out: &[u8], count: usize, with_data: bool) -> Result<Vec<Blob>> {
    let mut found = Vec::with_capacity(count);
    let mut at = 0;
    let bad = || Error::Git {
        args: "cat-file --follow-symlinks".into(),
        said: "an answer git does not give".into(),
    };
    let line = |at: &mut usize| -> Option<String> {
        let end = out[*at..].iter().position(|b| *b == b'\n')? + *at;
        let text = String::from_utf8_lossy(&out[*at..end]).into_owned();
        *at = end + 1;
        Some(text)
    };
    while found.len() < count {
        let head = line(&mut at).ok_or_else(bad)?;
        let words: Vec<&str> = head.split(' ').collect();
        let size = |w: &str| w.parse::<u64>().map_err(|_| bad());
        let blob = match words.as_slice() {
            [_, "missing"] | [_, "ambiguous"] => Blob::Missing,
            ["symlink" | "dangling" | "loop" | "notdir", n] => {
                let n = size(n)? as usize;
                at += n + 1;
                if words[0] == "symlink" {
                    Blob::OutsideLink
                } else {
                    Blob::Missing
                }
            }
            [_, kind, n] => {
                let n = size(n)?;
                let data = if with_data {
                    let end = at + n as usize;
                    let data = out.get(at..end).ok_or_else(bad)?.to_vec();
                    at = end + 1;
                    data
                } else {
                    Vec::new()
                };
                if *kind == "blob" {
                    Blob::Found { size: n, data }
                } else {
                    Blob::Missing
                }
            }
            _ => return Err(bad()),
        };
        found.push(blob);
    }
    Ok(found)
}
