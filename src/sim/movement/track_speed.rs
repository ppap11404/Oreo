//! ProcessMovement publishes the class target; TrackProcess consumes it.
//! Class targets and the speed prefix retain native binary64 values.

use super::movement_bridge::{cell_transition_bridge_update, projected_on_bridge};
use super::track_process::TrackFamily;
use crate::map::resolved_terrain::ResolvedTerrainGrid;
#[cfg(test)]
use crate::rules::locomotor_type::LocomotorKind;
use crate::rules::object_type::ObjectType;
use crate::rules::ruleset::RuleSet;
use crate::sim::game_entity::GameEntity;
use crate::sim::pathfinding::PathGrid;
use crate::sim::pathfinding::terrain_speed::TerrainSpeedConfig;
#[cfg(test)]
use crate::util::fixed_math::{SIM_ONE, SimFixed};
use crate::util::native_x87::{NativeF64Bits, sqrt_approx_length};

/// Pure read-only computation of the fresh-arm target speed fraction for
/// `next_cell` (`track_fresh`), with Road's row when `road` is set.
pub(super) fn fresh_track_target_pure(
    entity: &GameEntity,
    strength: i32,
    rules: &RuleSet,
    terrain: &ResolvedTerrainGrid,
    path_grid: Option<&PathGrid>,
    terrain_speed: &TerrainSpeedConfig,
    next_cell: (u16, u16),
    road: bool,
) -> Option<NativeF64Bits> {
    let loco = entity.locomotor.as_ref()?;
    let speed_type = loco.speed_type();
    let below_yellow = crate::sim::pathfinding::terrain_speed::is_at_or_below_condition_yellow(
        entity.health.current(),
        strength,
        rules.general.condition_yellow,
    );
    let road_row = road.then(|| {
        rules
            .terrain_rules
            .semantics_for_land_type(1)
            .map_or(NativeF64Bits::ONE, |road| {
                road.speed_costs.native_speed_multiplier_for(speed_type)
            })
    });
    let xy = super::ground_pose::position_world_xy(&entity.position);
    let on_bridge = entity.on_bridge();
    // Admission publishes speed before the track applies its cell crossing.
    // Project the candidate's layer without writing the actor's OnBridge flag.
    let next_on_bridge = path_grid
        .and_then(|grid| {
            let src = grid.cell(entity.position.rx(), entity.position.ry())?;
            let dst = grid.cell(next_cell.0, next_cell.1)?;
            let deck = if dst.has_structural_bridge() {
                terrain.corrected_high_bridge_deck_level(next_cell)
            } else {
                None
            };
            Some(projected_on_bridge(
                on_bridge,
                cell_transition_bridge_update(src, dst, deck),
            ))
        })
        .unwrap_or(on_bridge);
    Some(
        crate::sim::pathfinding::terrain_speed::fresh_track_speed_fraction(
            speed_type,
            (xy[0], xy[1]),
            next_cell,
            [on_bridge, next_on_bridge],
            road_row,
            terrain,
            terrain_speed,
            below_yellow,
        ),
    )
}

/// The native Process_Movement fresh arm's publication for its candidate
/// Cell (`track_fresh`), with Road's row when the retained height is two or
/// more levels from the Cell (`0x4B3C84`).
pub(super) fn publish_fresh_track_target(
    entity: &mut GameEntity,
    strength: i32,
    rules: &RuleSet,
    terrain: &ResolvedTerrainGrid,
    path_grid: Option<&PathGrid>,
    terrain_speed: &TerrainSpeedConfig,
    next_cell: (u16, u16),
    road: bool,
) {
    let Some(requested) = fresh_track_target_pure(
        entity,
        strength,
        rules,
        terrain,
        path_grid,
        terrain_speed,
        next_cell,
        road,
    ) else {
        return;
    };
    publish_target_fraction(entity, requested);
}

/// Drive4B3DFA..3E21 / Ship twin: a selector below 64 keeps the request on
/// the class target (+50); otherwise it goes to the Foot setter
/// (`SetSpeedFraction`4D3710) when it differs from the applied fraction.
fn publish_target_fraction(entity: &mut GameEntity, requested: NativeF64Bits) {
    let Some(loco) = entity.locomotor.as_mut() else {
        return;
    };
    let Some(family) = TrackFamily::from_kind(loco.active_kind()) else {
        return;
    };
    loco.ensure_installed_track_state();
    let Some(progress) = loco.track_progress(family) else {
        return;
    };
    let selector = progress.turn_index();
    if selector < 64 {
        loco.store_track_target_fraction_native(family, requested);
    } else {
        // 4B3E08 tests C3: Equal and Unordered skip the setter. The normal
        // finite stock result is representable in the local double spill.
        use crate::util::native_x87::{MaskedX87Chop53 as X, MaskedX87Ordering};
        if matches!(
            X::compare(
                X::load_f64(requested),
                X::load_f64(entity.foot_speed.native_applied_fraction())
            ),
            MaskedX87Ordering::Less | MaskedX87Ordering::Greater
        ) {
            entity
                .foot_speed
                .set_speed_fraction_native_bits(requested.bits());
        }
    }
}

/// Drive 0x004B0FBA..0x004B1087 / Ship 0x006A068A..0x006A0757: the 3-D
/// distance from the raw Foot coordinate (+0x9C) to the class destination
/// (+0x34). The destination's own Z is replaced (0x004B101D) by the ground
/// under its XY (0x00578080, slope-interpolated) plus the bridge height when
/// Map[destination] (0x00565730) has the structural flag 0x100. A null
/// destination is looked up as (0, 0); there is no null check.
///
/// The distance is `(dz² + dy²) + dx²` of the Foot coordinate less the
/// destination, through `Sqrt_Approx` (0x004CAC40) and `Math::ftol`
/// ([`sqrt_approx_length`]).
///
/// Ship adds the global at 0xB0782C, Drive the one at 0x8A07C4. Each has one
/// writer, a static initializer of 4 x its class height step (Ship 0x69EBD0,
/// Drive 0x4AF4C0); both are taken as the deck height (the executed rows
/// supply 416 for both; the height steps are not traced).
fn braking_distance(
    entity: &GameEntity,
    destination: Option<crate::sim::components::DriveCoord>,
    terrain: Option<&ResolvedTerrainGrid>,
    grid: Option<&PathGrid>,
) -> i32 {
    let destination =
        destination.unwrap_or(crate::sim::components::DriveCoord { x: 0, y: 0, z: 0 });
    let structural = crate::sim::cell_rect::get_cellclass_fallback_leptons(
        terrain,
        destination.x,
        destination.y,
    )
    .bridge_flags_0x1180()
        & crate::map::bridge_facts::BRIDGE_FLAG_STRUCTURAL
        != 0;
    // Headless fixtures without map cells read a level-0 ground.
    let destination_z = super::ground_pose::ground_surface_z_at(
        [destination.x, destination.y],
        structural,
        terrain,
        grid,
    )
    .unwrap_or_else(|| super::ground_pose::z_at_height(0, 0, structural));
    let current = super::ground_pose::object_location(entity, terrain);
    sqrt_approx_length([
        current.z.wrapping_sub(destination_z),
        current.y.wrapping_sub(destination.y),
        current.x.wrapping_sub(destination.x),
    ])
}

/// Pure read-only result of `Process_Drive_Track`'s speed prefix.
#[derive(Debug, Clone, Copy)]
pub(super) struct PureTrackSpeed {
    pub(super) budget: i32,
    pub(super) family: TrackFamily,
    pub(super) new_target: Option<NativeF64Bits>,
    pub(super) new_applied_bits: Option<u64>,
    pub(super) first_car: Option<u64>,
}

/// Pure read-only evaluation of `Process_Drive_Track`'s speed prefix
/// (`Drive 0x004B0F20..0x004B1295`, `Ship 0x006A05F0..0x006A095D`).
pub(super) fn advance_pure(
    entity: &GameEntity,
    mover_facts: crate::sim::world::MoverFacts,
    object: Option<&ObjectType>,
    rules: &RuleSet,
    houses: &crate::sim::houses::Houses,
    terrain: Option<&ResolvedTerrainGrid>,
    grid: Option<&PathGrid>,
) -> Option<PureTrackSpeed> {
    let loco = entity.locomotor.as_ref()?;
    let family = TrackFamily::from_kind(loco.active_kind())?;
    let selector = loco.track_progress(family).map_or(-1, |p| p.turn_index());
    let retained_target = loco.track_target_fraction_native(family);
    advance_pure_with_track(
        entity,
        mover_facts,
        object,
        rules,
        houses,
        terrain,
        grid,
        family,
        selector,
        retained_target,
    )
}

/// Pure read-only speed prefix using an explicit `(family, selector, retained_target)`,
/// allowing fresh-arm acceptance to evaluate its immediate cursor-0 `Process_Track`
/// without mutating the entity first.
pub(super) fn advance_pure_with_track(
    entity: &GameEntity,
    mover_facts: crate::sim::world::MoverFacts,
    object: Option<&ObjectType>,
    rules: &RuleSet,
    houses: &crate::sim::houses::Houses,
    terrain: Option<&ResolvedTerrainGrid>,
    grid: Option<&PathGrid>,
    family: TrackFamily,
    selector: i32,
    retained_target: Option<NativeF64Bits>,
) -> Option<PureTrackSpeed> {
    let loco = entity.locomotor.as_ref()?;
    let speed =
        super::foot_speed::adjusted_speed(entity, object, rules.general.veteran_speed, houses);
    let destination = loco.track_destination(family);
    let prefix = super::drive_locomotion::TrackSpeedPrefix {
        accelerates: mover_facts.drive_accelerates(),
        unit_passive: entity.category() == crate::map::entities::EntityCategory::Unit
            && object.is_some_and(|object| object.passive),
        selector,
        // Drive's brake reads the object's max speed (vt+0x38C at
        // `0x004B10AC`), a Tiberian Sun limpet's included
        // (`sim::limpet::max_speed`); Ship's reads the type's.
        raw_type_speed: object.map_or(0, |o| {
            let speed = crate::util::fixed_math::ra2_speed_to_leptons_per_frame(o.speed);
            if family == TrackFamily::Drive {
                crate::sim::limpet::max_speed(entity, speed)
            } else {
                speed
            }
        }),
        accel: object.map_or(NativeF64Bits::POSITIVE_ZERO, |o| o.accel_factor),
        decel: object.map_or(NativeF64Bits::POSITIVE_ZERO, |o| o.decel_factor),
        slowdown_distance: object.map_or(0, |o| o.slowdown_distance),
        sinking: entity.sinking.is_active(),
        crush_slowdown: entity.foot_speed.crush_slowdown(),
    };
    let mut applied = entity.foot_speed.native_applied_fraction();
    let mut new_target = None;
    let mut new_applied_bits = None;
    if let Some(target) = retained_target {
        let step = super::drive_locomotion::track_speed_prefix(
            &prefix,
            || braking_distance(entity, destination, terrain, grid),
            target,
            applied,
        );
        new_target = Some(step.target);
        if let Some(fraction) = step.set_fraction {
            applied = fraction;
            new_applied_bits = Some(fraction.bits());
        }
    }
    // Process_Drive_Track 4B1218 / Ship 6A08E0 reaches the follower
    // hand-off even on equality, when the setter above was skipped.
    let first_car = if prefix.applies_acceleration()
        && retained_target.is_some()
        && entity.category() == crate::map::entities::EntityCategory::Unit
    {
        entity.unit_follower()
    } else {
        None
    };
    let budget = super::foot_speed::owner_current_speed_from_native_fraction(
        speed,
        applied,
        entity.effect_speed_multiplier(),
    );
    Some(PureTrackSpeed {
        budget,
        family,
        new_target,
        new_applied_bits,
        first_car,
    })
}

/// One TrackProcess invocation consumes its retained class target, even when
/// callbacks have changed the path, terrain, health, or destination request.
/// Process_Drive_Track's speed prefix: Drive `0x004B0F20..0x004B1295`, Ship
/// `0x006A05F0..0x006A095D`.
pub(super) fn advance(
    entity: &mut GameEntity,
    mover_facts: crate::sim::world::MoverFacts,
    object: Option<&ObjectType>,
    rules: &RuleSet,
    houses: &crate::sim::houses::Houses,
    terrain: Option<&ResolvedTerrainGrid>,
    grid: Option<&PathGrid>,
) -> (i32, Option<u64>) {
    let Some(pure) = advance_pure(entity, mover_facts, object, rules, houses, terrain, grid) else {
        return (0, None);
    };
    if let Some(target) = pure.new_target
        && let Some(loco) = entity.locomotor.as_mut()
    {
        loco.store_track_target_fraction_native(pure.family, target);
    }
    if let Some(bits) = pure.new_applied_bits {
        entity.foot_speed.set_speed_fraction_native_bits(bits);
    }
    (pure.budget, pure.first_car)
}

#[cfg(all(test, tests_sim_movement))]
mod tests {
    use super::*;
    use crate::rules::ini_parser::IniFile;
    use crate::sim::movement::locomotor::LocomotorState;

    fn entity(kind: LocomotorKind, selector: i32, target: SimFixed) -> GameEntity {
        let mut entity = GameEntity::test_default(1, "MTNK", "Americans", 8, 8);
        entity.locomotor = Some(LocomotorState::for_test_kind(kind));
        let family = TrackFamily::from_kind(kind).unwrap();
        let loco = entity.locomotor.as_mut().unwrap();
        loco.ensure_installed_track_state();
        let mut progress = loco.track_progress(family).unwrap();
        progress.set_turn_index(selector);
        loco.store_track_progress(family, progress);
        loco.store_track_valid(family, true);
        loco.store_track_target_fraction(family, target);
        entity
    }

    #[test]
    fn retained_track_reads_new_crate_factor_without_a_new_move_order() {
        let rules = RuleSet::from_ini(&IniFile::from_str(
            "[VehicleTypes]\n0=MTNK\n[MTNK]\nSpeed=4\nStrength=100\n",
        ))
        .unwrap();
        let object = rules.object("MTNK").unwrap();
        for kind in [LocomotorKind::Drive, LocomotorKind::Ship] {
            let mut mover = entity(kind, 0, SIM_ONE);
            let mut facts = crate::sim::world::MoverFacts::default();
            facts.set_drive_accelerates_for_test(false);
            assert_eq!(
                advance(
                    &mut mover,
                    facts,
                    Some(object),
                    &rules,
                    &Default::default(),
                    None,
                    None
                ),
                (10, None)
            );
            assert!(mover.foot_speed.accept_speed_crate(
                crate::util::native_x87::NativeF64Bits::from_bits(1.2_f64.to_bits())
            ));
            assert_eq!(
                advance(
                    &mut mover,
                    facts,
                    Some(object),
                    &rules,
                    &Default::default(),
                    None,
                    None
                ),
                (11, None)
            );
        }
    }

    #[test]
    fn fresh_track_speed_uses_deck_grade_over_a_ground_ramp() {
        use crate::map::bridge_facts::{BRIDGE_FLAG_ANCHOR_SELF, BRIDGE_FLAG_STRUCTURAL};
        use crate::map::resolved_terrain::test_flat_cell;

        let mut src = test_flat_cell(0, 0);
        src.level = 3;
        src.slope_type = 1;
        src.bridge_facts.raw_flags = BRIDGE_FLAG_STRUCTURAL | BRIDGE_FLAG_ANCHOR_SELF;
        src.bridge_facts.fixed_deck_level = Some(9);
        let mut deck = test_flat_cell(1, 0);
        deck.level = 5;
        deck.bridge_facts.raw_flags = BRIDGE_FLAG_STRUCTURAL;
        let mut raised_deck = test_flat_cell(1, 1);
        raised_deck.level = 1;
        raised_deck.bridge_facts.raw_flags = BRIDGE_FLAG_STRUCTURAL | BRIDGE_FLAG_ANCHOR_SELF;
        raised_deck.bridge_facts.fixed_deck_level = Some(10);
        let mut approach = test_flat_cell(0, 1);
        approach.level = 9;
        let terrain = ResolvedTerrainGrid::from_cells(2, 2, vec![src, deck, approach, raised_deck]);
        let grid = PathGrid::from_resolved_terrain(&terrain);

        let rules = RuleSet::from_ini(&IniFile::from_str("[Road]\nTrack=50%\n")).unwrap();
        let speed = TerrainSpeedConfig {
            tracked_uphill: NativeF64Bits::from_bits(0.75_f64.to_bits()),
            tracked_downhill: NativeF64Bits::from_bits(1.25_f64.to_bits()),
            ..Default::default()
        };
        let mut mover = entity(LocomotorKind::Drive, 0, SIM_ONE);
        let mut target = |xy, on_bridge, next, road| {
            mover.position.put_world_xy(xy);
            mover.set_on_bridge(on_bridge);
            publish_fresh_track_target(
                &mut mover,
                100,
                &rules,
                &terrain,
                Some(&grid),
                &speed,
                next,
                road,
            );
            mover
                .locomotor
                .as_ref()
                .unwrap()
                .track_target_fraction_native(TrackFamily::Drive)
                .unwrap()
        };
        let native = |value: f64| NativeF64Bits::from_bits(value.to_bits());
        let deck_xy = [200, 200];
        assert_eq!(
            target(deck_xy, true, (1, 0), false),
            native(1.0),
            "level deck"
        );
        assert_eq!(
            target(deck_xy, true, (1, 1), true),
            native(0.375),
            "uphill deck on Road"
        );
        assert_eq!(
            target(deck_xy, true, (0, 1), false),
            native(1.0),
            "level exit"
        );
        assert_eq!(
            target([128, 384], false, (0, 0), false),
            native(1.0),
            "level entry"
        );
        assert_eq!(
            target(deck_xy, false, (1, 0), false),
            native(0.75),
            "underpass grade"
        );
    }

    #[test]
    fn track_budget_reads_the_live_type_speed() {
        let rules = RuleSet::from_ini(&IniFile::from_str(
            "[VehicleTypes]\n0=MTNK\n[MTNK]\nStrength=100\nSpeed=6\nAccelerates=no\n",
        ))
        .unwrap();
        for kind in [LocomotorKind::Drive, LocomotorKind::Ship] {
            let mut mover = entity(kind, 0, SIM_ONE);
            let mut facts = crate::sim::world::MoverFacts::default();
            facts.set_drive_accelerates_for_test(false);
            assert_eq!(
                advance(
                    &mut mover,
                    facts,
                    rules.object("MTNK"),
                    &rules,
                    &Default::default(),
                    None,
                    None
                ),
                (15, None)
            );
        }
    }

}
