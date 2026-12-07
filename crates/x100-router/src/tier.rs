use x100_core::driver::RunPurpose;
use x100_core::harness::Tier;
use x100_core::id::AgentId;

use crate::world::World;

pub fn floor(world: &World, agent: AgentId, purpose: RunPurpose) -> Option<Tier> {
    let project = world.project.project()?;
    if agent != project.ceo || !matches!(purpose, RunPurpose::Work | RunPurpose::Lead) {
        return None;
    }
    let wanted = world.project.chief_rating()?.tier;
    let allowed = allowed_tiers(world);
    if allowed.iter().any(|t| *t >= wanted) {
        Some(wanted)
    } else {
        allowed.into_iter().max()
    }
}

fn allowed_tiers(world: &World) -> Vec<Tier> {
    let Some(project) = world.project.project() else {
        return Vec::new();
    };
    let allowed = &project.settings.allowed;
    world
        .daemon
        .harnesses()
        .filter(|h| allowed.contains(&h.id) && world.installed.harnesses.contains(&h.id))
        .flat_map(|h| h.models.iter().map(|m| m.tier))
        .collect()
}

pub fn delegated(parent: Tier, manager: bool) -> Tier {
    if manager { parent } else { leaf_tier(parent) }
}

pub fn leaf_tier(parent: Tier) -> Tier {
    match parent {
        Tier::Top => Tier::Mid,
        Tier::Mid | Tier::Small => Tier::Small,
    }
}

pub(crate) fn preference(target: Tier, actual: Tier) -> (bool, u8) {
    (actual > target, (target as u8).abs_diff(actual as u8))
}
