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

fn path_of(name: &SkillName) -> String {
    format!("{}/SKILL.md", name.0)
}

fn from_text(
    name: SkillName,
    origin: SkillOrigin,
    revision: Option<CommitId>,
    shadows: Option<SkillOrigin>,
    shadowed: bool,
    text: String,
) -> Skill {
    let meta = format::skill_meta(&text);
    let assets_path = assets::sandbox_asset_dir(&name.0);
    Skill {
        name,
        origin,
        version: SkillVersion(meta.version),
        revision,
        shadows,
        shadowed,
        description: meta.description,
        text,
        assets_path,
    }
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

fn validate_skill(name: &SkillName, text: &str) -> Result<()> {
    if !format::skill_name_ok(&name.0) {
        return Err(Error::Invalid(format!(
            "`{}` is not a skill name: lower-case words joined by single hyphens",
            name.0
        )));
    }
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

fn read_repo_skills(repo: &Repo) -> Result<BTreeMap<SkillName, (String, Option<CommitId>)>> {
    if !repo.exists() {
        return Ok(BTreeMap::new());
    }
    let files = repo.files()?;
    let commits = repo.last_commits()?;
    let mut out = BTreeMap::new();
    for (path, text) in files {
        let Some(name) = path.strip_suffix("/SKILL.md").filter(|n| !n.contains('/')) else {
            continue;
        };
        if !format::skill_name_ok(name) {
            continue;
        }
        let rev = commits.get(&path).cloned();
        out.insert(SkillName(name.to_owned()), (text, rev));
    }
    Ok(out)
}

impl Skills {
    pub fn validate_name(name: &SkillName) -> Result<()> {
        if !format::skill_name_ok(&name.0) {
            return Err(Error::Invalid(format!(
                "`{}` is not a skill name: lower-case words joined by single hyphens",
                name.0
            )));
        }
        Ok(())
    }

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
                let message = format!("x100: {action} built-in skill {name}\n\n{SEEDED_TRAILER} {hash}");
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

    pub fn resolve(&self, name: &SkillName) -> Result<Skill> {
        let missing = || Error::NotFound(format!("skill {}", name.0));
        if !format::skill_name_ok(&name.0) {
            return Err(missing());
        }
        let path = path_of(name);
        if let Some(project) = &self.project
            && let Some(text) = project.file(&path)?
        {
            let rev = project.last_commit(&path)?;
            let shadows = if self.library.file(&path)?.is_some() {
                Some(SkillOrigin::Library)
            } else if shipped_text(&name.0).is_some() {
                Some(SkillOrigin::Shipped)
            } else {
                None
            };
            return Ok(from_text(
                name.clone(),
                SkillOrigin::Project,
                rev,
                shadows,
                false,
                text,
            ));
        }
        if let Some(text) = self.library.file(&path)? {
            let rev = self.library.last_commit(&path)?;
            return Ok(from_text(
                name.clone(),
                SkillOrigin::Library,
                rev,
                None,
                false,
                text,
            ));
        }
        if let Some(text) = shipped_text(&name.0) {
            return Ok(from_text(
                name.clone(),
                SkillOrigin::Shipped,
                None,
                None,
                false,
                text.to_owned(),
            ));
        }
        Err(missing())
    }

    pub fn read_scope(&self, scope: SkillScope, name: &SkillName) -> Result<Skill> {
        let missing = || Error::NotFound(format!("skill {}", name.0));
        if !format::skill_name_ok(&name.0) {
            return Err(missing());
        }
        let path = path_of(name);
        match scope {
            SkillScope::Library => {
                let text = self.library.file(&path)?.ok_or_else(missing)?;
                let rev = self.library.last_commit(&path)?;
                let shadowed = match &self.project {
                    Some(project) => project.file(&path)?.is_some(),
                    None => false,
                };
                Ok(from_text(
                    name.clone(),
                    SkillOrigin::Library,
                    rev,
                    None,
                    shadowed,
                    text,
                ))
            }
            SkillScope::Project => {
                let project = self
                    .project
                    .as_ref()
                    .ok_or_else(|| Error::Invalid("a project is required for project skills".into()))?;
                let text = project.file(&path)?.ok_or_else(missing)?;
                let rev = project.last_commit(&path)?;
                let shadows = if self.library.file(&path)?.is_some() {
                    Some(SkillOrigin::Library)
                } else if shipped_text(&name.0).is_some() {
                    Some(SkillOrigin::Shipped)
                } else {
                    None
                };
                Ok(from_text(
                    name.clone(),
                    SkillOrigin::Project,
                    rev,
                    shadows,
                    false,
                    text,
                ))
            }
        }
    }

    pub fn list(&self, scope: Option<SkillScope>) -> Result<Vec<Skill>> {
        let library = read_repo_skills(&self.library)?;
        let project = match &self.project {
            Some(repo) => read_repo_skills(repo)?,
            None => BTreeMap::new(),
        };
        match scope {
            Some(SkillScope::Project) => {
                if self.project.is_none() {
                    return Err(Error::Invalid(
                        "a project is required for project skills".into(),
                    ));
                }
                Ok(project
                    .into_iter()
                    .map(|(name, (text, rev))| {
                        let shadows = if library.contains_key(&name) {
                            Some(SkillOrigin::Library)
                        } else if shipped_text(&name.0).is_some() {
                            Some(SkillOrigin::Shipped)
                        } else {
                            None
                        };
                        from_text(name, SkillOrigin::Project, rev, shadows, false, text)
                    })
                    .collect())
            }
            Some(SkillScope::Library) => Ok(library
                .into_iter()
                .map(|(name, (text, rev))| {
                    let shadowed = project.contains_key(&name);
                    from_text(name, SkillOrigin::Library, rev, None, shadowed, text)
                })
                .collect()),
            None => {
                let mut names: BTreeSet<SkillName> = BTreeSet::new();
                names.extend(project.keys().cloned());
                names.extend(library.keys().cloned());
                for &(name, _) in BUILTIN {
                    names.insert(SkillName(name.to_owned()));
                }
                let mut out = Vec::with_capacity(names.len());
                for name in names {
                    if let Some((text, rev)) = project.get(&name) {
                        let shadows = if library.contains_key(&name) {
                            Some(SkillOrigin::Library)
                        } else if shipped_text(&name.0).is_some() {
                            Some(SkillOrigin::Shipped)
                        } else {
                            None
                        };
                        out.push(from_text(
                            name,
                            SkillOrigin::Project,
                            rev.clone(),
                            shadows,
                            false,
                            text.clone(),
                        ));
                    } else if let Some((text, rev)) = library.get(&name) {
                        out.push(from_text(
                            name,
                            SkillOrigin::Library,
                            rev.clone(),
                            None,
                            false,
                            text.clone(),
                        ));
                    } else if let Some(text) = shipped_text(&name.0) {
                        out.push(from_text(
                            name,
                            SkillOrigin::Shipped,
                            None,
                            None,
                            false,
                            text.to_owned(),
                        ));
                    }
                }
                Ok(out)
            }
        }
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
            SkillScope::Project => self
                .project
                .as_ref()
                .ok_or_else(|| Error::Invalid("a project is required for project skills".into()))?,
        };
        let path = path_of(name);
        let fallback_version = match scope {
            SkillScope::Project => self
                .library
                .file(&path)?
                .as_deref()
                .or_else(|| shipped_text(&name.0))
                .map_or(0, |t| format::skill_meta(t).version),
            SkillScope::Library => 0,
        };
        repo.with_write_lock(|repo| {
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
        let mut all = self.list(None)?;
        all.retain(|s| !hidden.contains(&s.name.0.as_str()));
        Ok(section(&all, always))
    }
}

pub fn format_loaded(skill: &Skill) -> String {
    match &skill.assets_path {
        Some(path) => format!("Assets (read-only): {}\n\n{}", path.display(), skill.text),
        None => skill.text.clone(),
    }
}

pub fn builtin_section(always: &[&str], hidden: &[&str]) -> String {
    let all: Vec<Skill> = BUILTIN
        .iter()
        .filter(|(name, _)| !hidden.contains(name))
        .map(|(name, text)| {
            from_text(
                SkillName((*name).to_owned()),
                SkillOrigin::Shipped,
                None,
                None,
                false,
                (*text).to_owned(),
            )
        })
        .collect();
    section(&all, always)
}

fn origin_label(origin: SkillOrigin) -> &'static str {
    match origin {
        SkillOrigin::Project => "project",
        SkillOrigin::Library => "library",
        SkillOrigin::Shipped => "shipped",
    }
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
            origin_label(s.origin),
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
