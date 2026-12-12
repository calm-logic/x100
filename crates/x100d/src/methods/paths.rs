use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use x100_core::fold::ProjectState;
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

struct Place {
    git: Git,
    worktree: Option<PathBuf>,
    worktrees: Vec<(String, AgentId)>,
}

fn not_found(why: impl Into<String>) -> RpcError {
    RpcError::new(ErrorCode::NotFound, why.into())
}

fn refused(why: PathRefused, path: &str) -> RpcError {
    RpcError::new(ErrorCode::Rejected, why.why(path))
}

fn place(s: &ProjectState, from: FileFrom) -> Result<Place, RpcError> {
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
    };
    let worktrees = s
        .agents()
        .map(|a| (x100_store::short_id(a.id), a.id))
        .collect();
    Ok(Place {
        git,
        worktree,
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
    match (&place.worktree, p.from) {
        (Some(dir), FileFrom::Worktree { agent }) => {
            let (rel, real) = in_worktree(dir, &rel, &p.path)?;
            let mut file = std::fs::File::open(&real).map_err(|e| not_found(e.to_string()))?;
            let size = file.metadata().map_err(|e| not_found(e.to_string()))?.len();
            let head = range(&mut file, 0, HEAD as u64)?;
            let paged = page(&rel, size, &head, p.offset, |at, len| {
                range(&mut file, at, len)
            })?;
            Ok(content(
                rel,
                &real,
                ReadFrom::Worktree { agent },
                size,
                paged,
            ))
        }
        _ => {
            let commit = place
                .git
                .resolve("HEAD")
                .map_err(|e| not_found(format!("could not read main: {e}")))?;
            let (rel, bytes) = at_main(&place.git, &commit.0, rel, &p.path)?;
            let size = bytes.len() as u64;
            let head = &bytes[..bytes.len().min(HEAD)];
            let paged = page(&rel, size, head, p.offset, |at, len| {
                Ok(bytes[at as usize..(at + len) as usize].to_vec())
            })?;
            let absolute = place.git.project_dir().join(&rel);
            Ok(content(
                rel,
                &absolute,
                ReadFrom::Main { commit },
                size,
                paged,
            ))
        }
    }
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
    if cut
        && sniffed.kind.paged()
        && let Some(end) = data.iter().rposition(|b| *b == b'\n')
    {
        data.truncate(end + 1);
    }
    Ok(Paged {
        kind: sniffed.kind,
        media_type: sniffed.media_type.to_owned(),
        offset,
        data: Bytes(data),
        cut,
    })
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
    mut rel: String,
    asked: &str,
) -> Result<(String, Vec<u8>), RpcError> {
    for _ in 0..LINKS_FOLLOWED {
        let entries = git
            .entries(commit, std::slice::from_ref(&rel))
            .map_err(|e| not_found(e.to_string()))?;
        match entries.get(&rel) {
            Some(Entry::File { .. }) => {
                let bytes = git
                    .blob(commit, &rel)
                    .map_err(|e| not_found(e.to_string()))?
                    .ok_or_else(|| not_found(format!("main has no {asked}")))?;
                return Ok((rel, bytes));
            }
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
    let root = dir
        .canonicalize()
        .map_err(|_| not_found("the agent has no worktree now"))?;
    let real = root
        .join(rel)
        .canonicalize()
        .map_err(|_| not_found(format!("the worktree has no {asked}")))?;
    let inside = real.strip_prefix(&root).map_err(|_| {
        RpcError::new(
            ErrorCode::Rejected,
            format!("{asked} is a link that leaves the worktree, which is not followed"),
        )
    })?;
    let inside =
        repo_file::relative(&inside.to_string_lossy()).map_err(|e| link_refused(e, asked))?;
    if !real.is_file() {
        return Err(not_found(format!("{asked} is not a file")));
    }
    Ok((inside, real))
}

pub async fn find(hub: &Hub, p: FindPaths) -> Result<FoundPaths, RpcError> {
    let store = project(hub, p.project)?;
    let place = store.log.with_state(|s| place(s, p.from))?;
    blocking(move || find_at(&place, p)).await
}

fn find_at(place: &Place, p: FindPaths) -> Result<FoundPaths, RpcError> {
    let named: Vec<Option<FoundPath>> = p
        .paths
        .iter()
        .map(|path| named(place, p.from, path))
        .collect();
    let at_main: Vec<String> = named
        .iter()
        .flatten()
        .filter(|f| f.from == FileFrom::Main)
        .map(|f| f.path.clone())
        .collect();
    let main = match place.git.resolve("HEAD") {
        Ok(commit) => place
            .git
            .entries(&commit.0, &at_main)
            .map_err(|e| not_found(e.to_string()))?,
        Err(_) => Default::default(),
    };
    let found = named
        .into_iter()
        .map(|f| {
            f.filter(|f| match f.from {
                FileFrom::Main => {
                    matches!(main.get(&f.path), Some(Entry::File { .. } | Entry::Link))
                }
                FileFrom::Worktree { .. } => true,
            })
        })
        .collect();
    Ok(FoundPaths { found })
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
    let rel = plain(rel)?;
    Path::new(project)
        .join(".x100/worktrees")
        .join(name)
        .join(&rel)
        .is_file()
        .then_some(FoundPath {
            path: rel,
            from: FileFrom::Worktree { agent },
        })
}
