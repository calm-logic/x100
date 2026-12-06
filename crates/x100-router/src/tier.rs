//! The least tier the chief's new drivers run on, from the rating of the builder's first message.
//!
//! The rating names a tier ([`x100_core::rating::ChiefRating::tier`]): the mid tier at least, the
//! top tier for hard and very hard work. The chief's new drivers run on that tier or above, and
//! "cheapest" then picks the lowest that is allowed. When no harness the builder allows that this
//! daemon can start offers a model of that tier or above, the floor drops to the highest tier the
//! builder does allow. A project whose first message was never rated has no floor.
//!
//! A warm driver is not ended for its tier: the floor only moves when the builder allows a higher
//! tier, and the chief's next new driver takes it.

use x100_core::driver::Purpose;
use x100_core::harness::Tier;
use x100_core::id::AgentId;

use crate::world::World;

/// The least tier `agent`'s next new driver may run on, if one applies.
pub fn floor(world: &World, agent: AgentId, purpose: Purpose) -> Option<Tier> {
    let project = world.project.project()?;
    if agent != project.ceo || purpose != Purpose::Work {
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

/// The tier of every model offered by a harness the builder allows that this daemon can start.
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

/// A manager works at the delegator's tier. A leaf works one tier down, with Small as its floor.
pub fn delegated(parent: Tier, manager: bool) -> Tier {
    if manager { parent } else { leaf_tier(parent) }
}

/// The automatic target for a leaf worker.
pub fn leaf_tier(parent: Tier) -> Tier {
    match parent {
        Tier::Top => Tier::Mid,
        Tier::Mid | Tier::Small => Tier::Small,
    }
}

/// Closest tiers at or below the target come first, then the higher tiers in ascending order.
pub(crate) fn preference(target: Tier, actual: Tier) -> (bool, u8) {
    (actual > target, (target as u8).abs_diff(actual as u8))
}
