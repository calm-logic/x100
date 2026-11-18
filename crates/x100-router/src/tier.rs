//! The least tier the chief's new drivers run on, from the rating of the builder's first message.
//!
//! The rating names a tier ([`x100_core::rating::ChiefRating::tier`]): the mid tier at least, the
//! top tier for hard and very hard work. The chief's new drivers run on that tier or above, and
//! "cheapest" then picks the lowest that is allowed. When the builder allows no model of that tier
//! or above on the harnesses this daemon can start, the floor drops to the highest tier the
//! builder does allow, so the chief always starts. Nothing else's driver is chosen by tier, and a
//! project whose first message was never rated, as in a log from before ratings, has no floor.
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

/// The tier of every model the builder allows on a harness this daemon can start.
fn allowed_tiers(world: &World) -> Vec<Tier> {
    let Some(project) = world.project.project() else {
        return Vec::new();
    };
    let allowed = &project.settings.allowed;
    world
        .daemon
        .harnesses()
        .filter(|h| world.installed.harnesses.contains(&h.id))
        .flat_map(|h| {
            h.models
                .iter()
                .filter(move |m| {
                    allowed.contains(&x100_core::harness::HarnessModel {
                        harness: h.id,
                        model: m.model.clone(),
                    })
                })
                .map(|m| m.tier)
        })
        .collect()
}
