//! Retained TechnoClass firing indices, independent of Target and its orders.

use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};

/// Techno+3B8: ctor6F2F01 initializes zero; FireAt6FF274 increments before
/// GetROF and6FF2C5 stores the signed remainder afterwards. Target assignment
/// to another non-null target does not reset it. Assign_Target6FCF5B clears
/// it on a changed assignment to null (the same-target early exit does not).
/// A spawn manager's missile launch whose GetWeapon(0) has `Burst > 1` sets
/// it to the slot's parity around its GetFLH and stores 0 after the child's
/// Unlimbo (`0x006B73F6`, `0x006B7585`).
/// Unit ReceiveGunner/RemoveGunner increment the receiving owner's index
/// before GetROF without applying a remainder (`0x00746493`, `0x0074656C`).
/// This owner replaces the old target-owned remaining-shot count. FLH and
/// the next GetROF branch both read this retained index.
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize)]
pub struct WeaponBurst {
    index: i32,
    /// Techno+43C: constructor6F3046 initializes zero. FireAt6FEADA reads
    /// this independent fan position, then6FEBC5..6FEBDC increments/wraps
    /// it. Assign_Target and the ordinary burst's remainder do not reset it.
    #[serde(default)]
    radial_index: i32,
}

impl Hash for WeaponBurst {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.index.hash(state);
        // Preserve established hashes when the additional retained state is
        // zero; no fan history then distinguishes this object.
        if self.radial_index != 0 {
            b"radial-fire-index".hash(state);
            self.radial_index.hash(state);
        }
    }
}

impl WeaponBurst {
    pub(crate) fn index(self) -> i32 {
        self.index
    }

    pub(crate) fn next_index(self) -> i32 {
        self.index.wrapping_add(1)
    }

    /// Store the signed INC before GetROF. Gunner handover keeps this value;
    /// a completed FireAt also applies its weapon's remainder below.
    pub(crate) fn advance(&mut self) -> i32 {
        self.index = self.next_index();
        self.index
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn radial_index(self) -> i32 {
        self.radial_index
    }

    /// Consume the positive RadialFireSegments fan at6FEAC5..6FEBE6. This
    /// occurs before pitch/launch can fail, independently of complete_shot.
    /// Preserve signed INC and CMP, including out-of-range loaded counters.
    pub(crate) fn take_radial_index(&mut self, segments: i32) -> i32 {
        let index = self.radial_index;
        if segments > 0 {
            let next = index.wrapping_add(1);
            self.radial_index = if next >= segments { 0 } else { next };
        }
        index
    }

    /// Store 0: Assign_Target's null arm (`0x006FCF5B`) and a missile launch
    /// that set the index to its slot's parity (`SpawnManagerClass::AI`,
    /// `0x006B7585`).
    pub(crate) fn reset(&mut self) {
        self.index = 0;
    }

    pub(crate) fn complete_shot(&mut self, burst: i32) {
        // Native faults on Burst=0. Aircraft never calls FireAt for that
        // value; the ordinary caller retains its existing max(1) policy.
        self.index = self.advance().wrapping_rem(burst);
    }
}

/// NPatch bug-fix item 43 (#2949): a Unit's `Burst=1` direct shot consumes a
/// two-slot parity, so the FLH lateral mirror alternates launch sides. Native
/// wrapped the single-slot burst to 0 and the Aegis fired from one side
/// forever. Other classes keep the native remainder — the DESO and SHK are
/// infantry — and a multi-slot burst is unchanged.
pub(crate) fn npatch_burst_slots(
    burst: i32,
    category: crate::map::entities::EntityCategory,
    npatch_fixes: bool,
) -> i32 {
    if npatch_fixes && category == crate::map::entities::EntityCategory::Unit && burst == 1 {
        2
    } else {
        burst.max(1)
    }
}

#[cfg(all(test, tests_sim_combat_a_c))]
mod tests {
    use crate::sim::combat::TargetKind;
    use crate::sim::mission::concrete_effects::represented_assign_target;

    /// NPATCH (NPExt bug-fix changelog item 54, issue #2945): the resumed
    /// burst completes and wraps, so a Burst weapon cannot cycle fresh
    /// bursts through a mid-burst cancellation.
    #[test]
    fn npatch_an_interrupted_burst_resumes_instead_of_reloading_free() {
        use crate::rules::{ini_parser::IniFile, ruleset::RuleSet};
        use crate::sim::command::Command;
        use crate::sim::pathfinding::PathGrid;
        use crate::sim::world::Simulation;

        for (explicit, expected) in [(None, true), (Some(false), false), (Some(true), true)] {
            let mut source = String::from(
                "[Animations]\n0=VEHCHUTE\n\
                 [General]\nNPatch=yes\nVehicleParachute=VEHCHUTE\n\
                 [VehicleTypes]\n0=TANK\n[TANK]\nStrength=200\nSpeed=6\nPrimary=Gun\n\
                 [Gun]\nDamage=10\nROF=100\nRange=8\nBurst=2\n",
            );
            if let Some(on) = explicit {
                source.push_str(&format!(
                    "[Capabilities]\ncombat.burst.retain_on_clear={on}\n"
                ));
            }
            let rules = RuleSet::from_ini(&IniFile::from_str(&source)).unwrap();
            assert!(rules.npatch(), "VehicleParachute turns NPatch on");
            let grid = PathGrid::new(32, 32);
            let mut sim = Simulation::with_seed(0);
            crate::sim::world::install_fixture_path_grid(&mut sim.map.path_grid, Some(&grid));
            let id = sim
                .spawn_object("TANK", "Americans", 4, 4, 64, &rules)
                .unwrap();
            let (entity, passive_scan) = sim
                .substrate
                .entities
                .get_mut_with_passive_scan(id)
                .unwrap();
            represented_assign_target(
                entity,
                passive_scan,
                Some(TargetKind::Cell(5, 4)),
                rules.allows(crate::rules::capability::Capability::CombatBurstRetainOnClear),
            );
            entity.seldom.weapon_burst.complete_shot(2);
            assert_eq!(entity.seldom.weapon_burst.index(), 1, "mid-burst");
            assert!(sim.apply_command("Americans", &Command::Stop { entity_id: id }, Some(&rules)));
            assert_eq!(
                sim.substrate
                    .entities
                    .get(id)
                    .unwrap()
                    .seldom
                    .weapon_burst
                    .index(),
                i32::from(expected),
                "clear-target policy must apply to the stop command"
            );
            // The resumed burst completes: the next shot wraps back to 0.
            let entity = sim.substrate.entities.get_mut(id).unwrap();
            entity.seldom.weapon_burst.complete_shot(2);
            assert_eq!(entity.seldom.weapon_burst.index(), i32::from(!expected));
        }
    }

}

/// NPatch item 43 (#2949): a Unit's Burst=1 shot uses two parity slots, so
/// the FLH side alternates and the stored index stays 0/1. Infantry (DESO,
/// SHK), other classes, multi-slot bursts and stock keep the native slot.
#[cfg(all(test, tests_sim_combat_a_c))]
mod npatch_burst_tests {
    use super::*;

    #[test]
    fn npatch_a_unit_burst_one_shot_alternates_and_stays_bounded() {
        use crate::map::entities::EntityCategory;
        assert_eq!(npatch_burst_slots(1, EntityCategory::Unit, true), 2);
        let mut state = WeaponBurst::default();
        for expected in [1, 0, 1, 0] {
            state.complete_shot(npatch_burst_slots(1, EntityCategory::Unit, true));
            assert_eq!(state.index(), expected);
        }
        for (burst, category, fixes, expected) in [
            (1, EntityCategory::Infantry, true, 1),
            (1, EntityCategory::Unit, false, 1),
            (2, EntityCategory::Unit, true, 2),
            (1, EntityCategory::Structure, true, 1),
        ] {
            assert_eq!(
                npatch_burst_slots(burst, category, fixes),
                expected,
                "{category:?} burst {burst} fixes {fixes}"
            );
        }
    }
}
