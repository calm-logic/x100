use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use x100_core::git::CommitId;
use x100_core::skill::{SkillName, SkillOrigin, SkillScope, SkillVersion};

use crate::assets;
use crate::error::{Error, Result};
use crate::format;
use crate::repo::Repo;
use crate::{SKILL_LIMIT, SKILLS_LIMIT, Skills};

pub const EXECUTIVE_SUMMARY: &str = "executive-summary";
pub const BUILD_AND_VERIFY: &str = "build-and-verify";
pub const DESIGN: &str = "design";
pub const BRAND_KIT: &str = "brand-kit";
pub const BRAND_VOICE: &str = "brand-voice";
pub const ORCHESTRATE_PLAN: &str = "orchestrate-plan";
pub const ORCHESTRATE: &str = "orchestrate";

pub const BUILTIN: &[(&str, &str)] = &[
    (
        EXECUTIVE_SUMMARY,
        include_str!("../skills/executive-summary/SKILL.md"),
    ),
    (
        BUILD_AND_VERIFY,
        include_str!("../skills/build-and-verify/SKILL.md"),
    ),
    (DESIGN, include_str!("../skills/design/SKILL.md")),
    (BRAND_KIT, include_str!("../skills/brand-kit/SKILL.md")),
    (BRAND_VOICE, include_str!("../skills/brand-voice/SKILL.md")),
    (
        ORCHESTRATE_PLAN,
        include_str!("../skills/orchestrate-plan/SKILL.md"),
    ),
    (ORCHESTRATE, include_str!("../skills/orchestrate/SKILL.md")),
];

const SEEDED_TRAILER: &str = "x100-seeded:";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    pub name: SkillName,
    pub origin: SkillOrigin,
    pub version: SkillVersion,
    pub revision: Option<CommitId>,
    pub shadows: Option<SkillOrigin>,
    pub shadowed: bool,
    pub description: String,
    pub text: String,
    pub assets_path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seeded {
    pub name: SkillName,
    pub version: SkillVersion,
    pub commit: CommitId,
    pub refreshed: bool,
}

fn project_required() -> Error {
    Error::Invalid("a project is required for project skills".into())
}

fn path_of(name: &SkillName) -> String {
    format!("{}/SKILL.md", name.0)
}

#[derive(Clone)]
struct Entry {
    text: String,
    revision: Option<CommitId>,
}

fn skill_of(
    name: SkillName,
    origin: SkillOrigin,
    entry: Entry,
    shadows: Option<SkillOrigin>,
    shadowed: bool,
) -> Skill {
    let meta = format::skill_meta(&entry.text);
    let assets_path = assets::sandbox_asset_dir(&name.0);
    Skill {
        name,
        origin,
        version: SkillVersion(meta.version),
        revision: entry.revision,
        shadows,
        shadowed,
        description: meta.description,
        text: entry.text,
        assets_path,
    }
}

fn shipped_skill(name: &str, text: &str) -> Skill {
    let entry = Entry {
        text: text.to_owned(),
        revision: None,
    };
    skill_of(
        SkillName(name.to_owned()),
        SkillOrigin::Shipped,
        entry,
        None,
        false,
    )
}

fn shadows(name: &SkillName, in_library: bool) -> Option<SkillOrigin> {
    if in_library {
        return Some(SkillOrigin::Library);
    }
    shipped_text(&name.0).map(|_| SkillOrigin::Shipped)
}

fn pick(
    scope: Option<SkillScope>,
    name: &SkillName,
    project: Option<Entry>,
    library: Option<Entry>,
) -> Option<Skill> {
    let in_project = project.is_some();
    let in_library = library.is_some();
    if scope != Some(SkillScope::Library)
        && let Some(entry) = project
    {
        let shadows = shadows(name, in_library);
        return Some(skill_of(
            name.clone(),
            SkillOrigin::Project,
            entry,
            shadows,
            false,
        ));
    }
    if scope == Some(SkillScope::Project) {
        return None;
    }
    if let Some(entry) = library {
        return Some(skill_of(
            name.clone(),
            SkillOrigin::Library,
            entry,
            None,
            in_project,
        ));
    }
    if scope.is_some() {
        return None;
    }
    shipped_text(&name.0).map(|text| shipped_skill(&name.0, text))
}

fn entry_of(repo: &Repo, path: &str) -> Result<Option<Entry>> {
    let Some(text) = repo.file(path)? else {
        return Ok(None);
    };
    let revision = repo.last_commit(path)?;
    Ok(Some(Entry { text, revision }))
}

fn shipped_text(name: &str) -> Option<&'static str> {
    BUILTIN
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, text)| *text)
}

fn unchanged_body(a: &str, b: &str) -> bool {
    format::with_version(a, 0) == format::with_version(b, 0)
}

fn is_unedited_seed(repo: &Repo, path: &str, existing: &str) -> Result<bool> {
    if repo.is_dirty(path)? {
        return Ok(false);
    }
    let Some(msg) = repo.last_commit_message(path)? else {
        return Ok(false);
    };
    let expected = format::sha256_hex(existing.as_bytes());
    Ok(msg.lines().any(|line| {
        line.trim()
            .strip_prefix(SEEDED_TRAILER)
            .is_some_and(|hex| hex.trim() == expected)
    }))
}

pub fn validate_name(name: &SkillName) -> Result<()> {
    if !format::skill_name_ok(&name.0) {
        return Err(Error::Invalid(format!(
            "`{}` is not a skill name: lower-case words joined by single hyphens",
            name.0
        )));
    }
    Ok(())
}

fn validate_skill(name: &SkillName, text: &str) -> Result<()> {
    validate_name(name)?;
    if text.len() > SKILL_LIMIT {
        return Err(Error::Invalid(format!(
            "the skill is {} bytes, over the {SKILL_LIMIT} a skill may hold",
            text.len()
        )));
    }
    let meta = format::skill_meta(text);
    if meta.name != name.0 {
        return Err(Error::Invalid(format!(
            "the front matter's name is `{}`, not `{}`",
            meta.name, name.0
        )));
    }
    if meta.description.is_empty() {
        return Err(Error::Invalid(
            "a skill needs a description in its front matter, which says when to use it".into(),
        ));
    }
    Ok(())
}

fn read_repo_skills(repo: &Repo, revisions: bool) -> Result<BTreeMap<SkillName, Entry>> {
    if !repo.exists() {
        return Ok(BTreeMap::new());
    }
    let files = repo.files()?;
    let commits = if revisions {
        repo.last_commits()?
    } else {
        BTreeMap::new()
    };
    let mut out = BTreeMap::new();
    for (path, text) in files {
        let Some(name) = path.strip_suffix("/SKILL.md").filter(|n| !n.contains('/')) else {
            continue;
        };
        if !format::skill_name_ok(name) {
            continue;
        }
        let revision = commits.get(&path).cloned();
        out.insert(SkillName(name.to_owned()), Entry { text, revision });
    }
    Ok(out)
}

impl Skills {
    pub fn ensure_library(&self) -> Result<Vec<Seeded>> {
        self.ensure_library_with(BUILTIN)
    }

    pub fn ensure_library_with(&self, builtins: &[(&str, &str)]) -> Result<Vec<Seeded>> {
        self.library.with_write_lock(|repo| {
            repo.ensure()?;
            let existing = repo.files()?;
            let mut seeded = Vec::new();
            for &(name, text) in builtins {
                let skill_name = SkillName(name.to_owned());
                validate_skill(&skill_name, text)?;
                let path = path_of(&skill_name);
                let (version, refreshed) = match existing.get(&path) {
                    None if repo.is_dirty(&path)? => continue,
                    None => (1, false),
                    Some(old) if unchanged_body(old, text) => continue,
                    Some(old) => {
                        if !is_unedited_seed(repo, &path, old)? {
                            continue;
                        }
                        (format::skill_meta(old).version + 1, true)
                    }
                };
                let written = format::with_version(text, version);
                let hash = format::sha256_hex(written.as_bytes());
                let action = if refreshed { "refresh" } else { "seed" };
                let message =
                    format!("x100: {action} built-in skill {name}\n\n{SEEDED_TRAILER} {hash}");
                if let Some(commit) = repo.commit_unlocked(&[(path, Some(written))], &message)? {
                    seeded.push(Seeded {
                        name: skill_name,
                        version: SkillVersion(version),
                        commit,
                        refreshed,
                    });
                }
            }
            Ok(seeded)
        })
    }

    pub fn read(&self, scope: Option<SkillScope>, name: &SkillName) -> Result<Skill> {
        let missing = || Error::NotFound(format!("skill {}", name.0));
        if !format::skill_name_ok(&name.0) {
            return Err(missing());
        }
        let path = path_of(name);
        let project = match (&self.project, scope) {
            (Some(repo), _) => entry_of(repo, &path)?,
            (None, Some(SkillScope::Project)) => return Err(project_required()),
            (None, _) => None,
        };
        let library = entry_of(&self.library, &path)?;
        pick(scope, name, project, library)
            .map(|skill| self.with_helper(skill))
            .ok_or_else(missing)
    }

    fn with_helper(&self, mut skill: Skill) -> Skill {
        let installed = self
            .data_dir
            .as_deref()
            .is_some_and(|dir| assets::installed_helper(dir).is_some());
        if installed && assets::needs_helper(&skill.name.0) {
            skill.assets_path = Some(assets::sandbox_helper_dir());
        }
        self.in_place(skill)
    }

    fn in_place(&self, mut skill: Skill) -> Skill {
        let Some(data_dir) = self.data_dir.as_deref().filter(|_| self.assets_in_place) else {
            return skill;
        };
        if skill.assets_path.is_some() {
            skill.assets_path = assets::host_asset_dir(data_dir, &skill.name.0);
        }
        skill
    }

    pub fn list(&self, scope: Option<SkillScope>) -> Result<Vec<Skill>> {
        self.catalog(scope, true)
    }

    fn catalog(&self, scope: Option<SkillScope>, revisions: bool) -> Result<Vec<Skill>> {
        let project = match &self.project {
            Some(repo) => read_repo_skills(repo, revisions)?,
            None if scope == Some(SkillScope::Project) => return Err(project_required()),
            None => BTreeMap::new(),
        };
        let library = read_repo_skills(&self.library, revisions)?;
        let mut names: BTreeSet<SkillName> = BTreeSet::new();
        if scope != Some(SkillScope::Library) {
            names.extend(project.keys().cloned());
        }
        if scope != Some(SkillScope::Project) {
            names.extend(library.keys().cloned());
        }
        if scope.is_none() {
            names.extend(
                BUILTIN
                    .iter()
                    .map(|(name, _)| SkillName((*name).to_owned())),
            );
        }
        Ok(names
            .into_iter()
            .filter_map(|name| {
                let in_project = project.get(&name).cloned();
                let in_library = library.get(&name).cloned();
                pick(scope, &name, in_project, in_library)
            })
            .map(|skill| self.with_helper(skill))
            .collect())
    }

    pub fn write(
        &self,
        scope: SkillScope,
        name: &SkillName,
        text: &str,
        base_revision: Option<&CommitId>,
        message: &str,
    ) -> Result<Option<(SkillVersion, CommitId)>> {
        validate_skill(name, text)?;
        let repo = match scope {
            SkillScope::Library => &self.library,
            SkillScope::Project => self.project.as_ref().ok_or_else(project_required)?,
        };
        let path = path_of(name);
        repo.with_write_lock(|repo| {
            let fallback_version = match scope {
                SkillScope::Project => self
                    .library
                    .file(&path)?
                    .as_deref()
                    .or_else(|| shipped_text(&name.0))
                    .map_or(0, |t| format::skill_meta(t).version),
                SkillScope::Library => 0,
            };
            if repo.is_dirty(&path)? {
                return Err(Error::Conflict(format!(
                    "skill {} has uncommitted edits in its checkout: commit or discard them first",
                    name.0
                )));
            }
            let current = repo.file(&path)?;
            let current_rev = if current.is_some() {
                repo.last_commit(&path)?
            } else {
                None
            };
            match (&current_rev, base_revision) {
                (Some(cur), Some(expected)) if cur == expected => {}
                (Some(cur), Some(expected)) => {
                    return Err(Error::Conflict(format!(
                        "skill {} is at revision {}, not {}",
                        name.0, cur.0, expected.0
                    )));
                }
                (Some(cur), None) => {
                    return Err(Error::Conflict(format!(
                        "skill {} already exists at revision {}: pass base_revision to update it",
                        name.0, cur.0
                    )));
                }
                (None, Some(expected)) => {
                    return Err(Error::Conflict(format!(
                        "skill {} does not exist in this scope yet, so base_revision {} does not match",
                        name.0, expected.0
                    )));
                }
                (None, None) => {}
            }
            if let Some(old) = &current
                && unchanged_body(old, text)
            {
                return Ok(None);
            }
            repo.ensure()?;
            let version = match current.as_deref() {
                Some(old) => format::skill_meta(old).version + 1,
                None => fallback_version + 1,
            };
            let written = format::with_version(text, version);
            Ok(repo
                .commit_unlocked(&[(path, Some(written))], message)?
                .map(|commit| (SkillVersion(version), commit)))
        })
    }

    pub fn skills_section(&self, always: &[&str], hidden: &[&str]) -> Result<String> {
        let mut all = self.catalog(None, false)?;
        all.retain(|s| !hidden.contains(&s.name.0.as_str()));
        Ok(section(&all, always))
    }
}

pub fn format_loaded(skill: &Skill) -> String {
    match &skill.assets_path {
        Some(path) => format!("Assets (read-only): {}\n\n{}", path.display(), skill.text),
        None if assets::needs_helper(&skill.name.0) => format!(
            "Assets: none here, because the orchestration helper is not installed. Keep the plan \
             and the state by hand, and skip the helper commands below.\n\n{}",
            skill.text
        ),
        None => skill.text.clone(),
    }
}

pub fn builtin_section(always: &[&str], hidden: &[&str]) -> String {
    let all: Vec<Skill> = BUILTIN
        .iter()
        .filter(|(name, _)| !hidden.contains(name))
        .map(|(name, text)| shipped_skill(name, text))
        .collect();
    section(&all, always)
}

fn section(all: &[Skill], always: &[&str]) -> String {
    let mut out = String::new();
    let (full, listed): (Vec<&Skill>, Vec<&Skill>) = all
        .iter()
        .partition(|s| always.contains(&s.name.0.as_str()));
    for s in &full {
        let part = format!(
            "SKILL {} (follow it where it says it applies):\n{}\n",
            s.name.0, s.text
        );
        if out.len() + part.len() > SKILLS_LIMIT {
            break;
        }
        out.push_str(&part);
    }
    if listed.is_empty() {
        return out;
    }
    out.push_str("SKILLS YOU CAN LOAD (`load_skill`, by name):\n");
    let reserve = 80;
    let mut shown = 0;
    for s in &listed {
        let line = format!(
            "- {} (version {}, {}): {}\n",
            s.name.0,
            s.version.0,
            s.origin.as_str(),
            s.description
        );
        if out.len() + line.len() + reserve > SKILLS_LIMIT {
            break;
        }
        out.push_str(&line);
        shown += 1;
    }
    if shown < listed.len() {
        out.push_str(&format!(
            "- ... and {} more skills, not listed here\n",
            listed.len() - shown
        ));
    }
    out
}

pub fn library_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("skills")
}

pub fn project_skills_dir(project_dir: &Path) -> PathBuf {
    project_dir.join("skills")
}
