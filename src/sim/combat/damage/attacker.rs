//! `TechnoClass::FireAt @ 0x006FDD50`'s damage build (`0x006FE306..0x006FE45C`):
//! the integer damage the shot carries into its bullet, wave or immediate
//! detonation.
//!
//! In order, each stage an x87 multiply (53-bit, chop) and `Math::ftol`'s low
//! 32 bits:
//! 1. `Damage=` (WeaponType `+0xA4`), zeroed for `IsSonic=` (`+0x130`) or
//!    `UseFireParticles=` (`+0x129`): the Sonic wave (its `AmbientDamage=`)
//!    and the fire particles hurt instead of the bullet
//!    (`0x006FE306..0x006FE32A`).
//! 2. For a positive damage only (`JLE @ 0x006FE331`), the firepower fold
//!    `ftol(House+0x188 * Techno+0x160 * damage)` (`0x006FE33D..0x006FE34D`),
//!    then the FIREPOWER rank stage `ftol(damage * VeteranCombat)`
//!    (`0x006FE3C8..0x006FE3D8`). A heal is never rank-scaled.
//! 3. For any sign: an occupied building (`vt+0x400`) times the f32
//!    `OccupyDamageMultiplier=` (`0x006FE3F1`), a bunker-linked non-building
//!    (`+0x2E4`, `vt+0x2C != 6`) times `BunkerDamageMultiplier=`
//!    (`0x006FE421`), and a passenger in an open-topped transport (`+0x82`)
//!    times `OpenToppedDamageMultiplier=` (`0x006FE445`).
//!
//! Native execution: `tools/spatial_oracle/damage_build.py` (`fire` rows).

use crate::util::native_x87::{MaskedX87Chop53 as X, NativeF32Bits, NativeF64Bits};

/// The firer-side inputs of the damage build; each `Option` is `None` while
/// its native gate is closed.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FireDamageStages {
    /// `House+0x188`: `[Easy]/[Normal]/[Difficult] FirePower=` times the
    /// country's `Firepower=` (`HouseClass::SetDifficulty @ 0x004F6EC0`,
    /// `0x004F6F04..0x004F6F11`).
    pub house_firepower: NativeF64Bits,
    /// Effective `Techno+0x160`: permanent crate baseline and Ares attachments.
    pub unit_firepower: NativeF64Bits,
    /// `Rules+0x670` `VeteranCombat=` when the firer's rank holds FIREPOWER.
    pub rank_firepower: Option<NativeF64Bits>,
    /// `Rules+0xF40` `OccupyDamageMultiplier=` for an occupied building.
    pub occupied: Option<NativeF32Bits>,
    /// `Rules+0xF4C` `BunkerDamageMultiplier=` for a bunkered non-building.
    pub bunkered: Option<NativeF32Bits>,
    /// `Rules+0xF58` `OpenToppedDamageMultiplier=` for an open-topped passenger.
    pub open_topped: Option<NativeF32Bits>,
    /// Phobos `TechnoClass_FirepowerMultiplier` (`0x006FE352`, 8 bytes
    /// replaced): the firer's active AttachEffect `FirepowerMultiplier`
    /// product, applied after the native firepower fold and before the
    /// FIREPOWER rank stage.
    pub ae_firepower: f64,
}

/// The damage `FireAt` gives the shot; see the module documentation.
/// `zeroed` is the weapon's `IsSonic=` or `UseFireParticles=`.
pub(crate) fn fire_damage(damage: i32, zeroed: bool, stages: &FireDamageStages) -> i32 {
    let mut damage = if zeroed { 0 } else { damage };
    if damage > 0 {
        // FLD House+0x188; FMUL Techno+0x160; FIMUL damage.
        damage = X::ftol_i32_low_masked(X::mul(
            X::mul(
                X::load_f64(stages.house_firepower),
                X::load_f64(stages.unit_firepower),
            ),
            X::load_i32(damage),
        ));
        // Phobos 0x006FE352: a C++ double multiply, then MSVC's int cast.
        damage = crate::sim::attach_effect::scale_i32(damage, stages.ae_firepower);
        if let Some(multiplier) = stages.rank_firepower {
            damage = X::ftol_i32_low_masked(X::mul(X::load_i32(damage), X::load_f64(multiplier)));
        }
    }
    for multiplier in [stages.occupied, stages.bunkered, stages.open_topped]
        .into_iter()
        .flatten()
    {
        damage = X::ftol_i32_low_masked(X::mul(X::load_i32(damage), X::load_f32(multiplier)));
    }
    damage
}

#[cfg(all(test, tests_sim_combat_d_z))]
mod tests {
    use super::*;

    /// Phobos `TechnoClass_FirepowerMultiplier` (`0x006FE352`) multiplies the
    /// native firepower fold before the FIREPOWER rank stage; a heal, which
    /// skips the fold, skips it too.
    #[test]
    fn attach_effect_firepower_multiplies_between_the_fold_and_the_rank() {
        let stages = |ae_firepower| FireDamageStages {
            house_firepower: NativeF64Bits::ONE,
            unit_firepower: NativeF64Bits::ONE,
            rank_firepower: Some(NativeF64Bits::from_bits(1.5_f64.to_bits())),
            occupied: None,
            bunkered: None,
            open_topped: None,
            ae_firepower,
        };
        assert_eq!(fire_damage(100, false, &stages(2.0)), 300, "fold, AE, rank");
        assert_eq!(fire_damage(100, false, &stages(0.5)), 75);
        assert_eq!(fire_damage(100, false, &stages(0.0)), 0);
        assert_eq!(
            fire_damage(100, false, &stages(-1.0)),
            -150,
            "a negative multiplier flips the hit inside the positive gate"
        );
        assert_eq!(
            fire_damage(-10, false, &stages(2.0)),
            -10,
            "a heal skips the fold and the AE multiply"
        );
        assert_eq!(
            fire_damage(100, true, &stages(2.0)),
            0,
            "a zeroed weapon stays zero"
        );
    }
}
