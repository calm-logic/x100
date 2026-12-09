use x100_core::harness::Tier;

pub fn child_tier(parent: Tier) -> Tier {
    match parent {
        Tier::Top => Tier::Mid,
        Tier::Mid | Tier::Small => Tier::Small,
    }
}

pub(crate) fn preference(target: Tier, actual: Tier) -> (bool, u8) {
    (actual > target, (target as u8).abs_diff(actual as u8))
}
