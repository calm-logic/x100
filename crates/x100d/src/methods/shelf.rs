use x100_proto::{ListSkills, ReadSkill, RpcError, SkillInfo, SkillWritten, Skills, WriteSkill};

use super::{project, refused};
use crate::hub::Hub;

fn info(s: x100_skills::Skill) -> SkillInfo {
    SkillInfo {
        name: s.name,
        origin: s.origin,
        version: s.version,
        revision: s.revision,
        shadows: s.shadows,
        shadowed: s.shadowed,
        description: s.description,
        body: s.text,
        assets_path: s.assets_path.map(|p| p.display().to_string()),
    }
}

pub async fn skills(hub: &Hub, p: ListSkills) -> Result<Skills, RpcError> {
    if let Some(id) = p.project {
        project(hub, id)?;
    }
    let skills = hub.orch.skills(p.project, p.scope).await.map_err(refused)?;
    Ok(Skills {
        skills: skills.into_iter().map(info).collect(),
    })
}

pub async fn read_skill(hub: &Hub, p: ReadSkill) -> Result<SkillInfo, RpcError> {
    if let Some(id) = p.project {
        project(hub, id)?;
    }
    let skill = hub
        .orch
        .read_skill(p.project, p.scope, p.name)
        .await
        .map_err(refused)?;
    Ok(info(skill))
}

pub async fn write_skill(hub: &Hub, p: WriteSkill) -> Result<SkillWritten, RpcError> {
    if let Some(id) = p.project {
        project(hub, id)?;
    }
    let (version, commit) = hub
        .orch
        .write_skill(p.project, p.scope, p.name, p.text, p.base_revision)
        .await
        .map_err(refused)?;
    Ok(SkillWritten { version, commit })
}

pub async fn reflect(
    hub: &Hub,
    p: x100_proto::Reflect,
) -> Result<x100_proto::Reflecting, RpcError> {
    project(hub, p.project)?;
    let task = hub.orch.reflect(p.project).await.map_err(refused)?;
    Ok(x100_proto::Reflecting { task })
}
