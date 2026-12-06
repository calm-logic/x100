use std::path::Path;

use x100_core::event::ProjectEvent;
use x100_core::git::CommitId;
use x100_core::party::Actor;
use x100_core::skill::{SkillName, SkillScope, SkillVersion};
use x100_skills::{Skill, Skills};

use crate::builder::Refused;
use crate::ctx::ProjectCtx;

fn open(data_dir: &Path, project_dir: Option<&Path>) -> Skills {
    match project_dir {
        Some(dir) => Skills::for_project(data_dir, dir),
        None => Skills::library(data_dir),
    }
}

fn failed(e: x100_skills::Error) -> Refused {
    match e {
        x100_skills::Error::NotFound(m) => Refused::NotFound(m),
        x100_skills::Error::Invalid(m) | x100_skills::Error::Conflict(m) => Refused::Rejected(m),
        other => Refused::WrongState(other.to_string()),
    }
}

pub(crate) fn skills(
    data_dir: &Path,
    project_dir: Option<&Path>,
    scope: Option<SkillScope>,
) -> Result<Vec<Skill>, Refused> {
    let repo = open(data_dir, project_dir);
    let _ = repo.ensure_library();
    repo.list(scope).map_err(failed)
}

pub(crate) fn read_skill(
    data_dir: &Path,
    project_dir: Option<&Path>,
    scope: Option<SkillScope>,
    name: &SkillName,
) -> Result<Skill, Refused> {
    let repo = open(data_dir, project_dir);
    let _ = repo.ensure_library();
    match scope {
        Some(s) => repo.read_scope(s, name),
        None => repo.resolve(name),
    }
    .map_err(failed)
}

pub(crate) fn write_skill(
    data_dir: &Path,
    ctx: Option<&ProjectCtx>,
    scope: SkillScope,
    name: SkillName,
    text: String,
    base_revision: Option<CommitId>,
) -> Result<(SkillVersion, CommitId), Refused> {
    if scope == SkillScope::Project && ctx.is_none() {
        return Err(Refused::Rejected(
            "a project is required for project skills".into(),
        ));
    }
    let repo = open(data_dir, ctx.map(|c| c.store.dir.as_path()));
    let _ = repo.ensure_library();
    let message = format!("skill {}: written by the builder", name.0);
    if let Some(ctx) = ctx {
        let w = ctx.writer();
        let (version, commit) = repo
            .write(scope, &name, &text, base_revision.as_ref(), &message)
            .map_err(failed)?
            .ok_or_else(|| Refused::Rejected(format!("{} already says that", name.0)))?;
        w.append(vec![(
            Actor::Builder,
            ProjectEvent::SkillCommitted {
                scope,
                skill: name,
                version,
                commit: commit.clone(),
            },
        )])?;
        return Ok((version, commit));
    }
    repo.write(scope, &name, &text, base_revision.as_ref(), &message)
        .map_err(failed)?
        .ok_or_else(|| Refused::Rejected(format!("{} already says that", name.0)))
}
