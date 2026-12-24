//! `TechnoClass::EstimateDamage @ 0x006FDB80(target, weapon)`: the damage a
//! shot of `weapon` would deal `target`, which the target scan
//! (`Retaliate_And_Scan 0x007099B0`) and FireAt (`0x006FE622`) subtract from
//! the target's retained estimate (`Techno+0x70`,
//! [`crate::sim::estimated_health::EstimatedHealth`]).
//!
//! It chains the attacker's damage build with the receiver's divides and the
//! warhead kernel at distance 0, with one native quirk: the category armor is
//! the *target* house's multiplier for the *attacker's* type, times the
//! *attacker's* `ArmorMultiplier` (`0x006FDC5E..0x006FDC82`).
//!
//! Native execution: `tools/spatial_oracle/estimated_damage.py` runs the
//! original body with its type, rank, house-category, ftol and kernel callees;
//! [`tests`] replays every `estimator` row.

use super::attacker::{FireDamageStages, fire_damage};
use super::kernel::{DamageWarhead, apply_warhead_damage};
use super::{DefenceDivisors, receive::defence_divides};

/// Everything `0x006FDB80` reads besides its callees' tables.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EstimateInputs {
    /// `Damage=` (WeaponType `+0xA4`).
    pub damage: i32,
    /// `IsSonic=` (`+0x130`) or `UseFireParticles=` (`+0x129`): no estimate.
    pub zeroed: bool,
    /// The attacker's firepower fold and FIREPOWER rank stage; the building,
    /// bunker and open-topped stages are FireAt's alone and stay `None`.
    pub stages: FireDamageStages,
    /// The target house's category multiplier for the attacker's type, the
    /// attacker's `ArmorMultiplier`, and `VeteranArmor=` when the *target's*
    /// rank holds STRONGER (`0x006FDC87..0x006FDCFE`).
    pub divisors: DefenceDivisors,
    /// `Warhead=` (`+0xAC`); `None` returns 0, as the kernel's null arm does.
    pub warhead: Option<DamageWarhead>,
    /// `ScenarioClass` flag `0x20` (no damage).
    pub scenario_no_damage: bool,
    /// `[CombatDamage] MaxDamage=`.
    pub max_damage: i32,
}

/// `0x006FDB80`: 0 for a sonic or fire-particle weapon, the raw `Damage=` when
/// it is not positive, otherwise the damage build, the divides (at least 1) and
/// `Apply_warhead_damage @ 0x00489180` at distance 0. A null target (0) is the
/// caller's.
pub(crate) fn estimated_damage(inputs: &EstimateInputs) -> i32 {
    if inputs.zeroed {
        return 0;
    }
    if inputs.damage <= 0 {
        return inputs.damage;
    }
    let built = fire_damage(inputs.damage, false, &inputs.stages);
    let divided = defence_divides(built, &inputs.divisors);
    let Some(warhead) = inputs.warhead else {
        return 0;
    };
    apply_warhead_damage(
        divided,
        warhead.cell_spread,
        warhead.percent_at_max,
        warhead.armor_multiplier,
        0,
        inputs.scenario_no_damage,
        inputs.max_damage,
    )
}
