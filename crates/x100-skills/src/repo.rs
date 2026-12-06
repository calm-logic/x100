use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use x100_core::git::CommitId;

use crate::error::{Error, Result, io};
use crate::git::{out, raw, run};

const MAIN: &str = "refs/heads/main";

static WRITING: Mutex<()> = Mutex::new(());

pub(crate) type Change = (String, Option<String>);

#[derive(Debug, Clone)]
pub(crate) struct Repo {
    dir: PathBuf,
}

impl Repo {
    pub fn at(dir: PathBuf) -> Repo {
        Repo { dir }
    }

    pub fn exists(&self) -> bool {
        self.dir.join(".git").exists()
    }

    pub fn ensure(&self) -> Result<bool> {
        if self.exists() {
            return Ok(false);
        }
        fs::create_dir_all(&self.dir).map_err(io(&self.dir))?;
        run(&self.dir, &["init", "-q", "-b", "main"], &[], None)?;
        run(
            &self.dir,
            &["commit", "-q", "--allow-empty", "-m", "x100: start"],
            &[],
            None,
        )?;
        Ok(true)
    }

    pub fn main_tip(&self) -> Result<CommitId> {
        out(
            &self.dir,
            &["rev-parse", "--verify", &format!("{MAIN}^{{commit}}")],
        )
        .map(CommitId)
    }

    pub fn files(&self) -> Result<BTreeMap<String, String>> {
        if !self.exists() {
            return Ok(BTreeMap::new());
        }
        let listed = run(
            &self.dir,
            &["ls-tree", "-r", "-z", "--name-only", MAIN],
            &[],
            None,
        )?;
        let paths: Vec<String> = listed
            .stdout
            .split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect();
        self.blobs(MAIN, &paths)
    }

    pub fn file(&self, path: &str) -> Result<Option<String>> {
        if !self.exists() {
            return Ok(None);
        }
        Ok(self.blobs(MAIN, &[path.to_owned()])?.remove(path))
    }

    pub fn last_commit(&self, path: &str) -> Result<Option<CommitId>> {
        if !self.exists() {
            return Ok(None);
        }
        let rev = out(
            &self.dir,
            &["log", "-n", "1", "--format=%H", MAIN, "--", path],
        )?;
        Ok((!rev.is_empty()).then_some(CommitId(rev)))
    }

    pub fn last_commits(&self) -> Result<BTreeMap<String, CommitId>> {
        if !self.exists() {
            return Ok(BTreeMap::new());
        }
        let o = run(
            &self.dir,
            &["log", "--format=%x00%H", "--name-only", MAIN],
            &[],
            None,
        )?;
        let text = String::from_utf8_lossy(&o.stdout);
        let mut found = BTreeMap::new();
        for chunk in text.split('\0') {
            let mut lines = chunk.lines();
            let Some(sha) = lines.next().map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            for path in lines.map(str::trim).filter(|p| !p.is_empty()) {
                found
                    .entry(path.to_owned())
                    .or_insert_with(|| CommitId(sha.to_owned()));
            }
        }
        Ok(found)
    }

    pub fn last_commit_message(&self, path: &str) -> Result<Option<String>> {
        if !self.exists() {
            return Ok(None);
        }
        let msg = out(
            &self.dir,
            &["log", "-n", "1", "--format=%B", MAIN, "--", path],
        )?;
        Ok((!msg.is_empty()).then_some(msg))
    }

    pub fn is_dirty(&self, path: &str) -> Result<bool> {
        if !self.exists() {
            return Ok(false);
        }
        let status = out(&self.dir, &["status", "--porcelain", "--", path])?;
        Ok(!status.is_empty())
    }

    fn blobs(&self, rev: &str, paths: &[String]) -> Result<BTreeMap<String, String>> {
        let mut found = BTreeMap::new();
        if paths.is_empty() {
            return Ok(found);
        }
        let input: String = paths.iter().map(|p| format!("{rev}:{p}\n")).collect();
        let o = run(
            &self.dir,
            &["cat-file", "--batch"],
            &[],
            Some(input.as_bytes()),
        )?;
        let mut rest = o.stdout.as_slice();
        for path in paths {
            let Some(eol) = rest.iter().position(|b| *b == b'\n') else {
                break;
            };
            let header = String::from_utf8_lossy(&rest[..eol]).into_owned();
            rest = &rest[eol + 1..];
            let mut words = header.split(' ');
            let (_oid, kind, size) = (words.next(), words.next(), words.next());
            if kind != Some("blob") {
                continue;
            }
            let size: usize = size.and_then(|s| s.parse().ok()).unwrap_or(0);
            let end = size.min(rest.len());
            found.insert(
                path.clone(),
                String::from_utf8_lossy(&rest[..end]).into_owned(),
            );
            rest = rest.get(end + 1..).unwrap_or(&[]);
        }
        Ok(found)
    }

    pub fn with_write_lock<T>(&self, f: impl FnOnce(&Repo) -> Result<T>) -> Result<T> {
        let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        f(self)
    }

    pub fn commit_unlocked(&self, changes: &[Change], message: &str) -> Result<Option<CommitId>> {
        let head = out(&self.dir, &["symbolic-ref", "HEAD"])?;
        if head != MAIN {
            return Err(Error::Invalid(format!(
                "{} has {head} checked out, not main: put main back before x100 writes here",
                self.dir.display()
            )));
        }
        let mut paths: Vec<&str> = Vec::new();
        for (path, content) in changes {
            let file = self.dir.join(path);
            match content {
                Some(text) => {
                    if let Some(parent) = file.parent() {
                        fs::create_dir_all(parent).map_err(io(parent))?;
                    }
                    fs::write(&file, text).map_err(io(&file))?;
                    paths.push(path);
                }
                None => match fs::remove_file(&file) {
                    Ok(()) => paths.push(path),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(io(&file)(e)),
                },
            }
        }
        let mut ls = vec!["ls-files", "-z", "--"];
        ls.extend(paths.iter().copied());
        let tracked = run(&self.dir, &ls, &[], None)?.stdout;
        let tracked: Vec<String> = tracked
            .split(|b| *b == 0)
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect();
        paths.retain(|p| {
            changes.iter().any(|(c, text)| c == p && text.is_some())
                || tracked.iter().any(|t| t == p)
        });
        if paths.is_empty() {
            return Ok(None);
        }
        let mut add = vec!["add", "-A", "--"];
        add.extend(paths.iter().copied());
        run(&self.dir, &add, &[], None)?;
        let mut diff = vec!["diff", "--cached", "--quiet", "--"];
        diff.extend(paths.iter().copied());
        if raw(&self.dir, &diff, &[], None)?.status.success() {
            return Ok(None);
        }
        let mut commit = vec!["commit", "-q", "--only", "-m", message, "--"];
        commit.extend(paths.iter().copied());
        run(&self.dir, &commit, &[], None)?;
        self.main_tip().map(Some)
    }
}
