//! Receiver preparation: Techno armor/gates and Object entry/kernel.
//! Object's mutable packet rewrite, HP commit and native return classification
//! live in combat::object_health and execute once after this preparation.
//! The represented order follows Techno701900 and Object5F5390.

use super::gates::{evaluate_early_gates, evaluate_late_gates};
use super::kernel::{DamageWarhead, apply_warhead_damage};
use super::{DamageGate, DamageOutcome, DefenceDivisors, ImmunityInputs, TargetDamageView};
use crate::util::native_x87::MaskedX87Chop53 as X;

/// `TechnoClass::ReceiveDamage @ 0x00701900`'s defence divides for a
/// defended, non-negative hit (`0x00701939..0x007019E3`), each an x87 divide
/// (53-bit, chop) and `Math::ftol`'s low 32 bits:
/// `ftol(damage / (GetArmorMultForType * Techno+0x158))`, then for a STRONGER
/// rank `ftol(damage / VeteranArmor)`, then at least 1. A zero divisor gives
/// an infinity whose conversion is 0, so the hit still lands for 1.
///
/// Native execution: `tools/spatial_oracle/damage_build.py` (`receive` rows).
pub(crate) fn defence_divides(damage: i32, divisors: &DefenceDivisors) -> i32 {
    defence_divides_unfloored(damage, divisors).max(1)
}

/// The same divides without `0x007019D8`'s `< 1 -> 1` floor, which the
/// Phobos shield hook suppresses for the zero packet it owns.
pub(crate) fn defence_divides_unfloored(damage: i32, divisors: &DefenceDivisors) -> i32 {
    let mut damage = X::ftol_i32_low_masked(X::div(
        X::load_i32(damage),
        X::mul(
            X::load_f32(divisors.house_type_armor),
            X::load_f64(divisors.unit_armor),
        ),
    ));
    // Phobos 0x00701966 divides the stock result again by the active effects'
    // armor product, as a C++ double divide and int cast.
    if divisors.ae_armor != 1.0 {
        damage = crate::sim::attach_effect::divide_i32(damage, divisors.ae_armor);
    }
    if let Some(rank_armor) = divisors.rank_armor {
        damage = X::ftol_i32_low_masked(X::div(X::load_i32(damage), X::load_f64(rank_armor)));
    }
    damage
}

/// Prepare the receiver packet without committing HP or predicting its result.
/// A missing warhead takes the kernel's null-pointer exit at 4891A3.
/// `distance_leptons` is the impact
/// distance in the kernel lepton unit (256 leptons/cell).
pub(crate) fn receive_damage(
    incoming: i32,
    warhead: Option<DamageWarhead>,
    target: &TargetDamageView,
    divisors: &DefenceDivisors,
    gates: &ImmunityInputs,
    distance_leptons: i32,
    scenario_no_damage: bool,
    max_damage: i32,
) -> DamageOutcome {
    let unaffected = DamageOutcome {
        readiness_damage: None,
        apply_object_damage: false,
        hp_delta: 0,
        post_object_damage: None,
        psychedelic_value: None,
        invulnerability_impact_damage: None,
        reached_survivor_postlude: false,
    };

    // Positive receiver divides (`0x0070192B..0x00701933` skips them for
    // ignoreDefenses or a heal). gamemd runs them BEFORE the immunity gates
    // (TypeImmune included), so the gates are evaluated below. A zero packet
    // still divides (0 stays 0); only the later `< 1 -> 1` floor is suppressed
    // when the Phobos shield hook owns the zero, as `0x7019D8` does.
    let mut dmg = incoming;
    if !gates.ignore_defenses && dmg >= 0 {
        dmg = defence_divides_unfloored(dmg, divisors);
        if !gates.skip_low_damage_check {
            dmg = dmg.max(1);
        }
    }

    // Techno701ADB..701B62 changes readiness after TypeImmune/IC/warp,
    // before later gates can reject the HP damage. Keep that packet even
    // when a later gate returns early; the live receiver owns its mutation.
    let (gate, readiness_damage) = match evaluate_early_gates(gates) {
        Some(gate) => (gate, None),
        None => (evaluate_late_gates(gates), Some(dmg)),
    };
    let unaffected = DamageOutcome {
        readiness_damage,
        ..unaffected
    };
    let kernel_damage = |damage, distance| {
        warhead.map_or(0, |warhead| {
            apply_warhead_damage(
                damage,
                warhead.cell_spread,
                warhead.percent_at_max,
                warhead.armor_multiplier,
                distance,
                scenario_no_damage,
                max_damage,
            )
        })
    };
    match gate {
        DamageGate::Nullified { clear_damage } => {
            return DamageOutcome {
                // Techno701A2C and701CFC/1D1F/1D3E retain the defended value;
                // the other early gates write zero through the actual pointer.
                post_object_damage: Some(if clear_damage { 0 } else { dmg }),
                ..unaffected
            };
        }
        DamageGate::Invulnerable => {
            return DamageOutcome {
                invulnerability_impact_damage: Some(dmg.wrapping_shl(1)),
                post_object_damage: Some(0),
                ..unaffected
            };
        }
        DamageGate::MindControlled => {
            // Accepted Psychedelic is a separate Techno receiver transaction:
            // run the same signed kernel at literal distance zero, store its
            // result in Techno state, and return code 1 before Object HP.
            let psychedelic_value = kernel_damage(dmg, 0);
            return DamageOutcome {
                readiness_damage,
                apply_object_damage: false,
                hp_delta: 0,
                post_object_damage: Some(psychedelic_value),
                psychedelic_value: Some(psychedelic_value),
                invulnerability_impact_damage: None,
                reached_survivor_postlude: false,
            };
        }
        DamageGate::Pass => {}
    }

    // ObjectClass::ReceiveDamage entry gate. Ordered area receivers always
    // enter with ignoreDefenses=false, so an Immune type returns before the
    // ordinary kernel, HP write, and every downstream callback. This stays
    // after the Techno gates because accepted Psychedelic returns above without
    // delegating to ObjectClass.
    //
    // `ObjectClass::ReceiveDamage @ 0x005F5390` opens with `if (Health < 1)
    // return 0`, ahead of the Immune test: the kernel, the building min-1, the
    // HP write and the state classification are all skipped for an
    // already-dead receiver, while the Techno tail still feeds the anger nodes
    // the PRE-kernel damage. An area record never gets here dead:
    // `Apply_area_damage` checks Health before dispatching it
    // (`world_receiver::area_record_dispatches`). The direct callers do — the
    // bridge, C4 and Ivan expiry receivers and Blowup_All.
    // The `Health < 1` half is UNCONDITIONAL — only the Immune clause is behind
    // `ignoreDefenses`, which VERA's C4 and Ivan expiry receivers set.
    if target.current_hp < 1 || dmg == 0 || (!gates.ignore_defenses && target.object_immune) {
        return DamageOutcome {
            post_object_damage: Some(dmg),
            reached_survivor_postlude: true,
            ..unaffected
        };
    }

    // Ares ObjectClass_ReceiveDamage_Relative (10053A80, hook 0x5F53E5):
    // after the entry gate and before the Verses kernel, RelativeDamage
    // replaces the packet and keeps its sign; ignoreDefenses does not skip it.
    if let Some(relative) = target.relative_damage {
        dmg = if dmg < 0 {
            relative.wrapping_neg()
        } else {
            relative
        };
    }

    // Verses kernel (falloff -> Verses -> cap; also re-runs the D1/D2 early-outs).
    let delta = if gates.ignore_defenses {
        dmg
    } else {
        kernel_damage(dmg, distance_leptons)
    };

    // Object HP mutation, Building minimum, packet clamp and return-code
    // classification belong to object_health::commit, after preparation.
    DamageOutcome {
        readiness_damage,
        apply_object_damage: true,
        hp_delta: delta,
        post_object_damage: Some(delta),
        psychedelic_value: None,
        invulnerability_impact_damage: None,
        reached_survivor_postlude: true,
    }
}

#[cfg(all(test, tests_sim_combat_d_z))]
pub(crate) mod tests {
    use super::*;
    use crate::sim::combat::damage::{DefenceDivisors, ImmunityInputs, TargetDamageView};
    use crate::util::native_x87::NativeF64Bits;

    const MAXD: i32 = 10000;

    fn direct_warhead(verses: f64) -> Option<DamageWarhead> {
        Some(DamageWarhead {
            cell_spread: 0.0,
            percent_at_max: 1.0,
            armor_multiplier: multiplier(verses),
        })
    }

    fn tgt(_strength: i32, hp: i32) -> TargetDamageView {
        TargetDamageView {
            current_hp: hp,
            object_immune: false,
            relative_damage: None,
        }
    }
    fn allow() -> ImmunityInputs {
        ImmunityInputs {
            affects_allies: true,
            ..Default::default()
        }
    }
    fn multiplier(v: f64) -> NativeF64Bits {
        NativeF64Bits::from_bits(v.to_bits())
    }

    /// `ObjectClass::ReceiveDamage @ 0x005F5390` returns before the kernel for
    /// a receiver already at zero health, and the Techno tail feeds the anger
    /// nodes the PRE-kernel value.
    #[test]
    fn gsi_08_09_dead_target_skips_the_kernel_and_reports_pre_kernel_damage() {
        let dead = receive_damage(
            400,
            direct_warhead(0.25),
            &tgt(300, 0),
            &DefenceDivisors::default(),
            &allow(),
            0,
            false,
            MAXD,
        );
        assert_eq!(dead.hp_delta, 0);
        // Pre-kernel: the two armour divides are no-ops here, so 400 survives
        // whole rather than being scaled by the 0.25 Verses entry.
        assert_eq!(dead.post_object_damage, Some(400));
        assert!(dead.reached_survivor_postlude);
    }

    /// The `Health < 1` half of the entry gate is unconditional: only the
    /// Immune clause sits behind `ignoreDefenses`. VERA's two `ignore_defenses`
    /// callers are the C4 and Ivan expiry receivers, which is exactly the
    /// same-blast cascade the gate exists to stop.
    #[test]
    fn gsi_08_09_dead_target_is_gated_even_when_defenses_are_ignored() {
        let ignoring = ImmunityInputs {
            affects_allies: true,
            ignore_defenses: true,
            ..Default::default()
        };
        let out = receive_damage(
            400,
            direct_warhead(1.0),
            &tgt(300, 0),
            &DefenceDivisors::default(),
            &ignoring,
            0,
            false,
            MAXD,
        );
        assert_eq!(out.hp_delta, 0);
    }

    /// One HP is still alive, so the gate must not fire.
    #[test]
    fn gsi_08_09_hp_one_still_enters_the_kernel() {
        let alive = receive_damage(
            400,
            direct_warhead(0.25),
            &tgt(300, 1),
            &DefenceDivisors::default(),
            &allow(),
            0,
            false,
            MAXD,
        );
        assert_eq!(alive.hp_delta, 100);
    }

    #[test]
    fn non_building_zero_verses_is_unaffected() {
        // A unit whose Verses collapses to 0 is genuinely unaffected (no floor).
        let o = receive_damage(
            10,
            direct_warhead(0.0001),
            &tgt(1000, 1000),
            &DefenceDivisors::default(),
            &allow(),
            0,
            false,
            MAXD,
        );
        assert_eq!(o.hp_delta, 0);
    }

    #[test]
    fn mindcontrol_applies_zero_hp() {
        let g = ImmunityInputs {
            attacker_present: true,
            psychedelic: true,
            ..allow()
        };
        let o = receive_damage(
            100,
            direct_warhead(1.0),
            &tgt(300, 300),
            &DefenceDivisors::default(),
            &g,
            0,
            false,
            MAXD,
        );
        assert_eq!(o.hp_delta, 0);
        assert_eq!(o.psychedelic_value, Some(100));
    }

    #[test]
    fn invulnerability_returns_native_doubled_impact_argument() {
        let g = ImmunityInputs {
            invulnerable: true,
            ..allow()
        };
        let o = receive_damage(
            100,
            direct_warhead(1.0),
            &tgt(300, 300),
            &DefenceDivisors::default(),
            &g,
            0,
            false,
            MAXD,
        );
        assert_eq!(o.hp_delta, 0);
        assert_eq!(o.invulnerability_impact_damage, Some(200));
    }
}
