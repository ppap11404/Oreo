//! A super weapon building's charge animations: the SuperAnim slots 14..17
//! (`SuperAnim=`, `SuperAnimTwo=`, `SuperAnimThree=`, `SuperAnimFour=`).
//!
//! Slot 14 plays while the weapon charges, 15 opens, 16 holds open and 17
//! closes. The building's first opening picks 14 or 16
//! ([`Simulation::open_super_weapon_anims`]); each UpdateAnimation then swaps
//! 14 for 15 once little charge remains and 16 for 17 once the weapon has
//! recharged from a launch ([`Simulation::update_super_weapon_anims`]). The
//! completion transitions 15 -> 16 and 17 -> 14 belong to the slot owner
//! (`building_anim_slot_expired`).
//!
//! Evidence: `tools/superweapon_oracle.py` runs both blocks on the original
//! code (`super_anim` and `opening_super_anim` rows), replayed in the tests
//! below.

use crate::rules::capability::Capability as Policy;
use crate::rules::object_type::ObjectType;
use crate::rules::ruleset::RuleSet;
use crate::sim::building_art::clear_building_anim_slot;
use crate::sim::building_art::set_building_anim_slot;
use crate::sim::building_upgrades::BuildingUpgradeArtNames;
use crate::sim::dirty_cells::DirtyCells;
use crate::sim::houses::Houses;
use crate::sim::intern::StringInterner;
use crate::sim::native_identity::NativeUniqueIdCursor;
use crate::sim::ore_growth::OreGrowthConfig;
use crate::sim::ore_growth::OreGrowthState;
use crate::sim::power_system::PowerStates;
use crate::sim::projectile::ProjectileStore;
use crate::sim::rng::SimRng;
use crate::sim::scenario_session::ScenarioSession;
use crate::sim::superweapon::SuperWeapons;
use crate::sim::terrain_object::TerrainObjectStore;
use crate::sim::vision::FogState;
use crate::sim::wave::WaveStore;
use crate::sim::world::AlphaShapes;
use crate::sim::world::ExpiryListeners;
use crate::sim::world::FrameChannel;
use crate::sim::world::ObjectSubstrate;
use crate::sim::world::SimSoundEvent;
use crate::sim::world::WorldMap;
use crate::sim::world::gated::LifecycleTestEvents;
use crate::util::native_x87::{NativeF32Bits, X87Chop53, X87Ordering};

const SUPER_ANIM: u8 = 14;
const SUPER_ANIM_OPENING: u8 = 15;
const SUPER_ANIM_OPEN: u8 = 16;
const SUPER_ANIM_CLOSING: u8 = 17;

/// `[0x007E44C0]`, `(float)(1 / 900)`: frames to minutes.
const FRAMES_TO_MINUTES: NativeF32Bits = NativeF32Bits::from_bits(0x3A91_A2B4);
/// `[0x007E44C4]` = 990.0: a `ChargedAnimTime=` above it turns the swaps off.
const CHARGED_ANIM_TIME_LIMIT: f32 = 990.0;

/// `fild remaining; fmul [0x7E44C0]; fcomp ChargedAnimTime` with the swap
/// taken unless the product is greater (`TEST AH,0x41; JE`, `0x0045105E`).
fn near_charged(remaining: i32, charged_anim_time: f32) -> bool {
    let minutes = X87Chop53::mul(
        X87Chop53::load_i32(remaining),
        X87Chop53::load_f32(FRAMES_TO_MINUTES).expect("finite native constant"),
    );
    if charged_anim_time.is_nan() {
        // An unordered compare sets C0 and C3: the swap is taken.
        return true;
    }
    let Ok(limit) = X87Chop53::load_f32(NativeF32Bits::from_bits(charged_anim_time.to_bits()))
    else {
        // -inf: every charge compares greater (+inf never passes the 990
        // gate).
        return false;
    };
    X87Chop53::compare(minutes, limit) != X87Ordering::Greater
}

/// `(remaining / 15) * 60 <= 4` (`0x0044645A..0x0044647B`, a signed
/// truncating division): the first opening shows the open slot only when
/// the weapon is a whole second from ready or less.
fn opens_charged(remaining: i32) -> bool {
    (remaining / 15).wrapping_mul(60) <= 4
}

/// The type's `SuperWeapon=` array index (`+0x16F0`, -1 for none).
fn super_weapon_index(object: &ObjectType, rules: &RuleSet) -> Option<i32> {
    object
        .super_weapon
        .as_deref()
        .and_then(|name| rules.super_weapon_index(name))
        .map(|index| index as i32)
}

/// VERA's Superweapon Limit: the frames left on `building`'s own shot of the
/// Super its `SuperWeapon=` names. `None` when the type keeps gamemd's one
/// charge per house, so the stock pass below answers (a Battle Lab shares the
/// house's charge). Each such building opens and closes its own anims on its
/// own timer instead of all of them on the first building's.
fn own_charge_remaining(
    interner: &StringInterner,
    super_weapons: &SuperWeapons,
    binary_frame: u32,
    entity: &crate::sim::game_entity::GameEntity,
    object: &ObjectType,
) -> Option<i32> {
    if !object.super_weapon_per_building {
        return None;
    }
    let id = interner.get(object.super_weapon.as_deref()?)?;
    let instance = super_weapons.get(&entity.owner())?.get(&id)?;
    instance.building_charge_remaining(entity.stable_id(), binary_frame as i32)
}

/// `BuildingClass::OnConstructionComplete @ 0x00445F80`'s first-opening
/// block `0x004463F0..0x00446580`: for each of the owner's Supers
/// matching the type's `SuperWeapon=`, construct slot 16 when its charge
/// is (all but) complete, else slot 14, in the damaged or garrisoned
/// variant the opening's other slots take. Ares 3.0
/// BuildingClass_Place_SuperWeaponAnimsB 10034AE0 (hook `0x0044656D`)
/// skips the stock second loop to `0x00446580`, the end of this block.
pub(crate) fn open_super_weapon_anims(
    object_placement_scope_depth: u32,
    substrate: &mut ObjectSubstrate,
    interner: &mut StringInterner,
    building_upgrade_art_names: &BuildingUpgradeArtNames,
    terrain_objects: &mut TerrainObjectStore,
    ore_growth_config: &OreGrowthConfig,
    ore_growth_state: &mut OreGrowthState,
    session: &ScenarioSession,
    rng: &mut SimRng,
    native_unique_ids_slot: &mut Option<NativeUniqueIdCursor>,
    fog: &mut FogState,
    lifecycle_test_events: &mut LifecycleTestEvents,
    sounds: &mut FrameChannel<SimSoundEvent>,
    projectiles: &mut ProjectileStore,
    waves: &mut WaveStore,
    houses: &Houses,
    expiry_listeners: &mut ExpiryListeners,
    map: &mut WorldMap,
    dirty_cells: &mut DirtyCells,
    power_states: &PowerStates,
    super_weapons: &SuperWeapons,
    alpha_shapes: &mut AlphaShapes,
    id: u64,
    damaged: bool,
    garrisoned: bool,
    rules: &RuleSet,
) {
    let Some(entity) = substrate.entities.get(id) else {
        return;
    };
    let remaining = if rules.allows(Policy::GameplaySuperweaponSuperweaponCharge) {
        // Installed Ares4463F0 ->10034A60 replaces the retail Type-vs-
        // definition-index scan. No eligible Super still creates14 when
        // the primary definition exists (10034A91..10034ACD).
        let selected = crate::sim::superweapon::first_available_building_super(
            &substrate.entities,
            &*interner,
            session,
            houses,
            super_weapons,
            rules,
            entity,
        )
        .map(|instance| {
            let frame = session.binary_frame() as i32;
            // The building's own shot under the Superweapon Limit, else
            // the House's one charge ([`own_charge_remaining`]).
            instance
                .building_charge_remaining(id, frame)
                .unwrap_or_else(|| instance.charge_remaining(frame))
        });
        if let Some(remaining) = selected {
            vec![remaining]
        } else {
            let primary = interner
                .object_type(entity.type_ref(), rules)
                .and_then(|object| super_weapon_index(object, rules))
                .is_some();
            if primary {
                set_building_anim_slot(
                    object_placement_scope_depth,
                    &mut *substrate,
                    &mut *interner,
                    building_upgrade_art_names,
                    &mut *terrain_objects,
                    ore_growth_config,
                    &mut *ore_growth_state,
                    session,
                    &mut *rng,
                    &mut *native_unique_ids_slot,
                    &mut *fog,
                    &mut *lifecycle_test_events,
                    &mut *sounds,
                    &mut *projectiles,
                    &mut *waves,
                    &mut *expiry_listeners,
                    &mut map.resolved_terrain,
                    &map.shared_cell_dummy,
                    &mut map.overlay_grid,
                    &mut map.smudge_grid,
                    &mut *dirty_cells,
                    power_states,
                    &mut *alpha_shapes,
                    id,
                    SUPER_ANIM,
                    damaged,
                    garrisoned,
                    0,
                    rules,
                );
            }
            return;
        }
    } else {
        let owner = entity.owner();
        let Some(object) = interner.object_type(entity.type_ref(), rules) else {
            return;
        };
        let Some(index) = super_weapon_index(object, rules) else {
            return;
        };
        match own_charge_remaining(
            &*interner,
            super_weapons,
            session.binary_frame(),
            entity,
            object,
        ) {
            Some(remaining) => vec![remaining],
            None => crate::sim::superweapon::supers_of_kind_remaining(
                &*interner,
                super_weapons,
                session.binary_frame(),
                rules,
                owner,
                index,
            ),
        }
    };
    for remaining in remaining {
        let slot = if opens_charged(remaining) {
            SUPER_ANIM_OPEN
        } else {
            SUPER_ANIM
        };
        set_building_anim_slot(
            object_placement_scope_depth,
            &mut *substrate,
            &mut *interner,
            building_upgrade_art_names,
            &mut *terrain_objects,
            ore_growth_config,
            &mut *ore_growth_state,
            session,
            &mut *rng,
            &mut *native_unique_ids_slot,
            &mut *fog,
            &mut *lifecycle_test_events,
            &mut *sounds,
            &mut *projectiles,
            &mut *waves,
            &mut *expiry_listeners,
            &mut map.resolved_terrain,
            &map.shared_cell_dummy,
            &mut map.overlay_grid,
            &mut map.smudge_grid,
            &mut *dirty_cells,
            power_states,
            &mut *alpha_shapes,
            id,
            slot,
            damaged,
            garrisoned,
            0,
            rules,
        );
    }
}

/// `BuildingClass::UpdateAnimation @ 0x004509D0`'s SuperAnim block
/// `0x00450F9E..0x00451145`, reached on every visit (Ares 3.0
/// BuildingClass_ProcessAnims_SuperWeaponsB 10034B60, hook `0x00451132`,
/// skips the stock second pass to its end). Outside
/// Construction and Selling, for a type with `ChargedAnimTime=` at most
/// 990: for each of the owner's Supers matching the type's
/// `SuperWeapon=`, a charge within `ChargedAnimTime` minutes of ready
/// replaces an occupied slot 14 with 15 (`0x00451063..0x004510CC`);
/// otherwise an occupied slot 16 gives way to 17
/// (`0x004510CE..0x0045112D`). The new slot takes the damaged variant
/// when the building is at or below ConditionYellow, never the
/// garrisoned one.
pub(crate) fn update_super_weapon_anims(
    object_placement_scope_depth: u32,
    substrate: &mut ObjectSubstrate,
    interner: &mut StringInterner,
    building_upgrade_art_names: &BuildingUpgradeArtNames,
    terrain_objects: &mut TerrainObjectStore,
    ore_growth_config: &OreGrowthConfig,
    ore_growth_state: &mut OreGrowthState,
    session: &ScenarioSession,
    rng: &mut SimRng,
    native_unique_ids_slot: &mut Option<NativeUniqueIdCursor>,
    fog: &mut FogState,
    lifecycle_test_events: &mut LifecycleTestEvents,
    sounds: &mut FrameChannel<SimSoundEvent>,
    projectiles: &mut ProjectileStore,
    waves: &mut WaveStore,
    houses: &Houses,
    expiry_listeners: &mut ExpiryListeners,
    map: &mut WorldMap,
    dirty_cells: &mut DirtyCells,
    power_states: &PowerStates,
    super_weapons: &SuperWeapons,
    alpha_shapes: &mut AlphaShapes,
    id: u64,
    rules: &RuleSet,
) {
    use crate::sim::mission::MissionType;
    let Some(entity) = substrate.entities.get(id) else {
        return;
    };
    let ares = rules.allows(Policy::GameplaySuperweaponSuperweaponCharge);
    let owner = entity.owner();
    let health = entity.health;
    if matches!(
        entity.mission.current().known(),
        Some(MissionType::Construction | MissionType::Selling)
    ) {
        return;
    }
    let Some(object) = interner.object_type(entity.type_ref(), rules) else {
        return;
    };
    // The stock pass leaves here without a `SuperWeapon=` index; Ares
    // asks for the building's available Super below instead.
    let index = super_weapon_index(object, rules);
    if !ares && index.is_none() {
        return;
    }
    let charged_anim_time = object.charged_anim_time;
    if charged_anim_time > CHARGED_ANIM_TIME_LIMIT {
        return;
    }
    let strength = object.strength;
    let remaining = if ares {
        // Ares450F9E ->10034AF0: unavailable returns451145; only an
        // actual selected instance reaches the shared retail timer body.
        let Some(instance) = crate::sim::superweapon::first_available_building_super(
            &substrate.entities,
            &*interner,
            session,
            houses,
            super_weapons,
            rules,
            entity,
        ) else {
            return;
        };
        let frame = session.binary_frame() as i32;
        vec![
            object
                .super_weapon_per_building
                .then(|| instance.building_charge_remaining(id, frame))
                .flatten()
                .unwrap_or_else(|| instance.charge_remaining(frame)),
        ]
    } else {
        let Some(index) = index else {
            return;
        };
        match own_charge_remaining(
            &*interner,
            super_weapons,
            session.binary_frame(),
            entity,
            object,
        ) {
            Some(remaining) => vec![remaining],
            None => crate::sim::superweapon::supers_of_kind_remaining(
                &*interner,
                super_weapons,
                session.binary_frame(),
                rules,
                owner,
                index,
            ),
        }
    };
    for remaining in remaining {
        let (occupied, replacement) = if near_charged(remaining, charged_anim_time) {
            (SUPER_ANIM, SUPER_ANIM_OPENING)
        } else {
            (SUPER_ANIM_OPEN, SUPER_ANIM_CLOSING)
        };
        let present = substrate
            .entities
            .get(id)
            .is_some_and(|entity| entity.building_art.anim_slots[usize::from(occupied)].is_some());
        if !present {
            continue;
        }
        clear_building_anim_slot(
            &mut *substrate,
            &mut *terrain_objects,
            &mut *fog,
            &mut *sounds,
            &mut *projectiles,
            &mut *waves,
            &mut *expiry_listeners,
            map.smudge_grid.as_ref(),
            &mut *alpha_shapes,
            id,
            occupied,
        );
        let damaged =
            super::requested_damage_state(health, strength, rules.general.condition_yellow);
        set_building_anim_slot(
            object_placement_scope_depth,
            &mut *substrate,
            &mut *interner,
            building_upgrade_art_names,
            &mut *terrain_objects,
            ore_growth_config,
            &mut *ore_growth_state,
            session,
            &mut *rng,
            &mut *native_unique_ids_slot,
            &mut *fog,
            &mut *lifecycle_test_events,
            &mut *sounds,
            &mut *projectiles,
            &mut *waves,
            &mut *expiry_listeners,
            &mut map.resolved_terrain,
            &map.shared_cell_dummy,
            &mut map.overlay_grid,
            &mut map.smudge_grid,
            &mut *dirty_cells,
            power_states,
            &mut *alpha_shapes,
            id,
            replacement,
            damaged,
            false,
            0,
            rules,
        );
    }
}

#[cfg(all(test, tests_sim_a_b))]
mod tests {
    //! Native comparisons (`tools/superweapon_oracle.py` sections
    //! `super_anim` and `opening_super_anim`; `--check` regenerates them).

    use super::*;

    #[test]
    fn frames_to_minutes_constant_is_the_retail_float() {
        assert_eq!(f32::from_bits(FRAMES_TO_MINUTES.bits()), 1.0f32 / 900.0);
    }
}
