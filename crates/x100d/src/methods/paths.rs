use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use x100_core::fold::ProjectState;
use x100_core::git::CommitId;
use x100_core::id::AgentId;
use x100_core::repo_file::{self, PathRefused};
use x100_proto::{
    Bytes, ErrorCode, FileFrom, FindPaths, FoundPath, FoundPaths, PathContent, ReadFrom, ReadPath,
    RpcError,
};
use x100_store::Git;
use x100_store::git::Entry;

use super::{blocking, project};
use crate::hub::Hub;

const LINKS_FOLLOWED: usize = 8;
const HEAD: usize = 8192;

pub(super) struct Place {
    pub git: Git,
    pub worktree: Option<PathBuf>,
    lead: Option<(AgentId, PathBuf)>,
    worktrees: Vec<(String, AgentId)>,
}

pub(super) fn not_found(why: impl Into<String>) -> RpcError {
    RpcError::new(ErrorCode::NotFound, why.into())
}

pub(super) fn refused(why: PathRefused, path: &str) -> RpcError {
    RpcError::new(ErrorCode::Rejected, why.why(path))
}

pub(super) fn place(s: &ProjectState, from: FileFrom) -> Result<Place, RpcError> {
    let dir = s
        .project()
        .and_then(|p| p.code_dir.clone())
        .ok_or_else(|| not_found("the project has no repository yet"))?;
    let git = Git::new(dir);
    let worktree = match from {
        FileFrom::Main => None,
        FileFrom::Worktree { agent } => {
            s.agent(agent)
                .ok_or_else(|| not_found(format!("no agent {agent}")))?;
            Some(worktree_of(&git, s, agent))
        }
        FileFrom::Run { agent, run } => {
            let record = s
                .run(run)
                .filter(|r| r.run.agent == agent)
                .ok_or_else(|| not_found(format!("no run {run} for agent {agent}")))?;
            let exact = git.run_worktree_path(agent, run);
            Some(if record.run.branched().is_some() || exact.is_dir() {
                exact
            } else {
                git.worktree_path(agent)
            })
        }
    };
    let lead = s.project().map(|p| (p.lead, worktree_of(&git, s, p.lead)));
    let worktrees = s
        .agents()
        .map(|a| (x100_store::short_id(a.id), a.id))
        .collect();
    Ok(Place {
        git,
        worktree,
        lead,
        worktrees,
    })
}

fn worktree_of(git: &Git, s: &ProjectState, agent: AgentId) -> PathBuf {
    s.latest_run(agent)
        .map(|r| git.run_worktree_path(agent, r.run.id))
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| git.worktree_path(agent))
}

pub async fn read(hub: &Hub, p: ReadPath) -> Result<PathContent, RpcError> {
    let store = project(hub, p.project)?;
    let place = store.log.with_state(|s| place(s, p.from))?;
    blocking(move || read_at(&place, p)).await
}

fn read_at(place: &Place, p: ReadPath) -> Result<PathContent, RpcError> {
    let rel = repo_file::relative(&p.path).map_err(|e| refused(e, &p.path))?;
    let Some(dir) = &place.worktree else {
        return read_main(place, rel, &p);
    };
    match read_worktree(dir, worktree_source(p.from), &rel, &p) {
        Err(gone) if gone.code == ErrorCode::NotFound && p.offset == 0 => {
            read_main(place, rel, &p).map_err(|_| gone)
        }
        read => read,
    }
}

pub(super) fn worktree_source(from: FileFrom) -> ReadFrom {
    match from {
        FileFrom::Worktree { agent } => ReadFrom::Worktree { agent },
        FileFrom::Run { agent, run } => ReadFrom::Run { agent, run },
        FileFrom::Main => unreachable!("main has no worktree"),
    }
}

fn read_worktree(
    dir: &Path,
    from: ReadFrom,
    rel: &str,
    p: &ReadPath,
) -> Result<PathContent, RpcError> {
    let (rel, real) = in_worktree(dir, rel, &p.path)?;
    let mut file = std::fs::File::open(&real).map_err(|e| not_found(e.to_string()))?;
    let size = file.metadata().map_err(|e| not_found(e.to_string()))?.len();
    let head = range(&mut file, 0, HEAD as u64)?;
    let paged = page(&rel, size, &head, p.offset, |at, len| {
        range(&mut file, at, len)
    })?;
    Ok(content(rel, &real, from, size, paged))
}

fn read_main(place: &Place, rel: String, p: &ReadPath) -> Result<PathContent, RpcError> {
    let commit = main_head(&place.git)?;
    let (rel, bytes) = at_main(&place.git, &commit.0, rel, &p.path)?;
    let size = bytes.len() as u64;
    let head = &bytes[..bytes.len().min(HEAD)];
    let paged = page(&rel, size, head, p.offset, |at, len| {
        Ok(bytes[at as usize..(at + len) as usize].to_vec())
    })?;
    let absolute = place.git.project_dir().join(&rel);
    let from = ReadFrom::Main { commit };
    Ok(content(rel, &absolute, from, size, paged))
}

pub(super) fn main_head(git: &Git) -> Result<CommitId, RpcError> {
    git.resolve("HEAD")
        .map_err(|e| not_found(format!("could not read main: {e}")))
}

fn range(file: &mut std::fs::File, at: u64, len: u64) -> Result<Vec<u8>, RpcError> {
    let failed = |e: std::io::Error| RpcError::new(ErrorCode::Internal, e.to_string());
    file.seek(SeekFrom::Start(at)).map_err(failed)?;
    let mut out = Vec::new();
    file.take(len).read_to_end(&mut out).map_err(failed)?;
    Ok(out)
}

fn page(
    rel: &str,
    size: u64,
    head: &[u8],
    offset: u64,
    read: impl FnOnce(u64, u64) -> Result<Vec<u8>, RpcError>,
) -> Result<Paged, RpcError> {
    let sniffed = repo_file::sniff(rel, head);
    let cap = sniffed.kind.cap();
    let offset = if sniffed.kind.paged() {
        offset.min(size)
    } else {
        0
    };
    let whole = sniffed.kind.paged() || size <= cap;
    let len = if whole { cap.min(size - offset) } else { 0 };
    let mut data = read(offset, len)?;
    let cut = offset + (data.len() as u64) < size;
    if cut && sniffed.kind.paged() {
        trim_page_boundary(sniffed.kind, &mut data);
    }
    Ok(Paged {
        kind: sniffed.kind,
        media_type: sniffed.media_type.to_owned(),
        offset,
        data: Bytes(data),
        cut,
    })
}

fn trim_page_boundary(kind: repo_file::FileKind, data: &mut Vec<u8>) {
    let end = match kind {
        repo_file::FileKind::Csv | repo_file::FileKind::Tsv => last_unquoted_newline(data),
        _ => data.iter().rposition(|b| *b == b'\n'),
    };
    if let Some(end) = end {
        data.truncate(end + 1);
    } else {
        trim_utf8_tail(data);
    }
}

fn last_unquoted_newline(data: &[u8]) -> Option<usize> {
    let mut in_quotes = false;
    let mut last = None;
    let mut i = 0;
    while i < data.len() {
        match data[i] {
            b'"' => {
                if in_quotes && i + 1 < data.len() && data[i + 1] == b'"' {
                    i += 1;
                } else {
                    in_quotes = !in_quotes;
                }
            }
            b'\n' if !in_quotes => last = Some(i),
            _ => {}
        }
        i += 1;
    }
    last
}

fn trim_utf8_tail(data: &mut Vec<u8>) {
    let mut back = 0;
    while back < 4 && back < data.len() {
        let byte = data[data.len() - 1 - back];
        if byte < 0x80 {
            return;
        }
        back += 1;
        if (byte & 0xC0) != 0x80 {
            let need = if byte >= 0xF0 {
                4
            } else if byte >= 0xE0 {
                3
            } else if byte >= 0xC0 {
                2
            } else {
                return;
            };
            if back < need && data.len() > back {
                data.truncate(data.len() - back);
            }
            return;
        }
    }
}

struct Paged {
    kind: x100_core::repo_file::FileKind,
    media_type: String,
    offset: u64,
    data: Bytes,
    cut: bool,
}

fn content(
    rel: String,
    absolute: &Path,
    read_from: ReadFrom,
    size: u64,
    paged: Paged,
) -> PathContent {
    PathContent {
        path: rel,
        absolute: absolute.display().to_string(),
        read_from,
        size,
        kind: paged.kind,
        media_type: paged.media_type,
        offset: paged.offset,
        data: paged.data,
        cut: paged.cut,
    }
}

fn at_main(
    git: &Git,
    commit: &str,
    rel: String,
    asked: &str,
) -> Result<(String, Vec<u8>), RpcError> {
    let rel = main_file(git, commit, rel, asked)?;
    let bytes = git
        .blob(commit, &rel)
        .map_err(|e| not_found(e.to_string()))?
        .ok_or_else(|| not_found(format!("main has no {asked}")))?;
    Ok((rel, bytes))
}

fn main_file(git: &Git, commit: &str, mut rel: String, asked: &str) -> Result<String, RpcError> {
    for _ in 0..LINKS_FOLLOWED {
        let entries = git
            .entries(commit, std::slice::from_ref(&rel))
            .map_err(|e| not_found(e.to_string()))?;
        match entries.get(&rel) {
            Some(Entry::File { .. }) => return Ok(rel),
            Some(Entry::Link) => {
                let target = git
                    .blob(commit, &rel)
                    .map_err(|e| not_found(e.to_string()))?
                    .unwrap_or_default();
                let target = String::from_utf8_lossy(&target).into_owned();
                rel = repo_file::follow(&rel, &target).map_err(|e| link_refused(e, asked))?;
            }
            _ => return Err(not_found(format!("main has no file {asked}"))),
        }
    }
    Err(RpcError::new(
        ErrorCode::Rejected,
        format!("{asked} is a link to a link more than {LINKS_FOLLOWED} times over"),
    ))
}

fn link_refused(why: PathRefused, asked: &str) -> RpcError {
    match why {
        PathRefused::Credentials(_) => refused(why, asked),
        _ => RpcError::new(
            ErrorCode::Rejected,
            format!("{asked} is a link that leaves the repository, which is not followed"),
        ),
    }
}

fn in_worktree(dir: &Path, rel: &str, asked: &str) -> Result<(String, PathBuf), RpcError> {
    let (inside, real) = inside_worktree(dir, rel, asked)?;
    if !real.is_file() {
        return Err(not_found(format!("{asked} is not a file")));
    }
    Ok((inside, real))
}

pub(super) fn inside_worktree(
    dir: &Path,
    rel: &str,
    asked: &str,
) -> Result<(String, PathBuf), RpcError> {
    let root = dir
        .canonicalize()
        .map_err(|_| not_found("the agent has no worktree now"))?;
    let candidate = root.join(rel);
    let real = candidate.canonicalize().map_err(|e| {
        if e.kind() != std::io::ErrorKind::NotFound
            && candidate
                .symlink_metadata()
                .is_ok_and(|m| m.file_type().is_symlink())
        {
            RpcError::new(
                ErrorCode::Rejected,
                format!("{asked} is a link loop, which is not followed"),
            )
        } else {
            not_found(format!("the worktree has no {asked}"))
        }
    })?;
    let inside = real.strip_prefix(&root).map_err(|_| {
        RpcError::new(
            ErrorCode::Rejected,
            format!("{asked} is a link that leaves the worktree, which is not followed"),
        )
    })?;
    let inside =
        repo_file::relative(&inside.to_string_lossy()).map_err(|e| link_refused(e, asked))?;
    Ok((inside, real))
}

pub async fn find(hub: &Hub, p: FindPaths) -> Result<FoundPaths, RpcError> {
    let store = project(hub, p.project)?;
    let place = store.log.with_state(|s| place(s, p.from))?;
    blocking(move || find_at(&place, p)).await
}

fn find_at(place: &Place, p: FindPaths) -> Result<FoundPaths, RpcError> {
    let scoped = p.readable || matches!(p.from, FileFrom::Run { .. });
    let named: Vec<Option<FoundPath>> = p
        .paths
        .iter()
        .map(|path| {
            if scoped {
                scoped_path(place, p.from, path, p.readable)
            } else {
                named(place, p.from, path)
            }
        })
        .collect();
    let at_main: Vec<String> = named
        .iter()
        .flatten()
        .filter(|f| f.from == FileFrom::Main)
        .map(|f| f.path.clone())
        .collect();
    let head = place.git.resolve("HEAD").ok();
    let main = match &head {
        Some(commit) => place
            .git
            .entries(&commit.0, &at_main)
            .map_err(|e| not_found(e.to_string()))?,
        None => Default::default(),
    };
    let found = named
        .into_iter()
        .map(|f| {
            let f = f?;
            if f.from != FileFrom::Main {
                return Some(f);
            }
            match main.get(&f.path) {
                Some(Entry::File { .. }) => Some(f),
                Some(Entry::Link) if p.readable => {
                    let path =
                        main_file(&place.git, &head.as_ref()?.0, f.path.clone(), &f.path).ok()?;
                    let path = scoped_relative(&path, true)?;
                    Some(FoundPath { path, ..f })
                }
                Some(Entry::Link) => Some(f),
                _ if scoped => None,
                _ => by_lead(place, f.path),
            }
        })
        .collect();
    Ok(FoundPaths { found })
}

fn scoped_relative(path: &str, readable: bool) -> Option<String> {
    let path = if readable {
        repo_file::relative(path).ok()?
    } else {
        plain(path)?
    };
    let first = path.split('/').next()?;
    (!first.eq_ignore_ascii_case(".x100")).then_some(path)
}

fn scoped_path(place: &Place, from: FileFrom, asked: &str, readable: bool) -> Option<FoundPath> {
    let path = Path::new(asked);
    if let Some(dir) = &place.worktree
        && let Some(rel) = (if path.is_absolute() {
            path.strip_prefix(dir).ok()
        } else {
            Some(path)
        })
    {
        let rel = scoped_relative(rel.to_str()?, readable)?;
        if readable {
            match in_worktree(dir, &rel, asked) {
                Ok((path, _)) => {
                    return Some(FoundPath {
                        path: scoped_relative(&path, true)?,
                        from,
                    });
                }
                Err(e) if e.code == ErrorCode::NotFound => {}
                Err(_) => return None,
            }
        } else if dir.join(&rel).is_file() {
            return Some(FoundPath { path: rel, from });
        }
        let allow_main = !path.is_absolute() || matches!(from, FileFrom::Run { .. });
        return allow_main.then_some(FoundPath {
            path: rel,
            from: FileFrom::Main,
        });
    }
    let rel = if path.is_absolute() {
        path.strip_prefix(place.git.project_dir()).ok()?.to_str()?
    } else {
        asked
    };
    Some(FoundPath {
        path: scoped_relative(rel, readable)?,
        from: FileFrom::Main,
    })
}

fn by_lead(place: &Place, path: String) -> Option<FoundPath> {
    let (agent, dir) = place.lead.as_ref()?;
    dir.join(&path).is_file().then_some(FoundPath {
        path,
        from: FileFrom::Worktree { agent: *agent },
    })
}

fn plain(path: &str) -> Option<String> {
    match repo_file::relative(path) {
        Ok(rel) => Some(rel),
        Err(PathRefused::Credentials(_)) => Some(
            path.split('/')
                .filter(|p| !p.is_empty() && *p != ".")
                .collect::<Vec<_>>()
                .join("/"),
        ),
        Err(_) => None,
    }
}

fn named(place: &Place, from: FileFrom, path: &str) -> Option<FoundPath> {
    if Path::new(path).is_absolute() {
        return absolute(place, path);
    }
    let rel = plain(path)?;
    if let (FileFrom::Worktree { agent }, Some(dir)) = (from, &place.worktree)
        && dir.join(&rel).is_file()
    {
        return Some(FoundPath {
            path: rel,
            from: FileFrom::Worktree { agent },
        });
    }
    Some(FoundPath {
        path: rel,
        from: FileFrom::Main,
    })
}

fn absolute(place: &Place, path: &str) -> Option<FoundPath> {
    let project = place.git.project_dir();
    let inside = Path::new(path).strip_prefix(project).ok()?;
    let inside = inside.to_string_lossy();
    let Some(rest) = inside.strip_prefix(".x100/worktrees/") else {
        if inside.starts_with(".x100/") {
            return None;
        }
        return plain(&inside).map(|path| FoundPath {
            path,
            from: FileFrom::Main,
        });
    };
    let (name, rel) = rest.split_once('/')?;
    let short = name.split('-').next()?;
    let agent = place
        .worktrees
        .iter()
        .find(|(s, _)| s == short)
        .map(|(_, a)| *a)?;
    let path = plain(rel)?;
    let there = Path::new(project)
        .join(".x100/worktrees")
        .join(name)
        .join(&path)
        .is_file();
    let from = if there {
        FileFrom::Worktree { agent }
    } else {
        FileFrom::Main
    };
    Some(FoundPath { path, from })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_page_without_newline_backs_off_to_a_utf8_char_boundary() {
        let full = "hello 🌍 world";
        let cut_mid = "hello ".len() + 2;
        let mut slice = full.as_bytes()[..cut_mid].to_vec();
        trim_page_boundary(repo_file::FileKind::Text, &mut slice);
        assert_eq!(std::str::from_utf8(&slice).unwrap(), "hello ");

        let complete = "hello 🌍".as_bytes().to_vec();
        let mut intact = complete.clone();
        trim_page_boundary(repo_file::FileKind::Text, &mut intact);
        assert_eq!(intact, complete);
    }

    #[test]
    fn csv_page_backs_off_before_an_open_quoted_multiline_field() {
        let csv = "a,b\n1,\"ok\"\n2,\"line one\nline two\"\n3,tail\n";
        let inside_quote = csv.find("line two").unwrap();
        let mut page1 = csv.as_bytes()[..inside_quote].to_vec();
        trim_page_boundary(repo_file::FileKind::Csv, &mut page1);
        assert_eq!(std::str::from_utf8(&page1).unwrap(), "a,b\n1,\"ok\"\n");
        let page2 = &csv.as_bytes()[page1.len()..];
        assert_eq!(
            std::str::from_utf8(page2).unwrap(),
            "2,\"line one\nline two\"\n3,tail\n"
        );
    }
}
