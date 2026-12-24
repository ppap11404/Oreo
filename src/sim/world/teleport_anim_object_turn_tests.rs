//! The teleport locomotor's `[General] WarpOut=` animations are real
//! `AnimClass` instances constructed inside the mover's own object turn.

use super::*;
use crate::map::entities::EntityCategory;
use crate::map::resolved_terrain::ResolvedTerrainGrid;
use crate::rules::art_data::ArtRegistry;
use crate::rules::ini_parser::IniFile;
use crate::rules::locomotor_type::LocomotorKind;
use crate::sim::cell_neighbors::foot_neighbors_after_unlimbo;
use crate::sim::game_entity::GameEntity;
use crate::sim::house_threat::spatial_threat_after_unlimbo;
use crate::sim::movement::locomotor::LocomotorState;
use crate::sim::movement::teleport_movement::{TeleportPhase, TeleportState};
use crate::sim::world::common_raw_test_terrain_cell;
use crate::sim::world::sim_state_access::install_resolved_terrain_for_new_map;
#[cfg(any(test, feature = "test-support"))]
use crate::sim::world::sim_state_access::set_next_stable_object_id_for_test;

fn rules(bind_warp_art: bool) -> RuleSet {
    rules_with(bind_warp_art, "")
}

/// [`rules`] with `extra` appended to its rules INI.
fn rules_with(bind_warp_art: bool, extra: &str) -> RuleSet {
    let mut rules = RuleSet::from_ini(&IniFile::from_str(&format!(
        "[General]\nWarpOut=WARPOUT\n\n[InfantryTypes]\n0=CLEG\n\n\
         [VehicleTypes]\n0=CMON\n\n\
         [CLEG]\nStrength=100\nSpeed=4\nSensorsSight=1\nSpeedType=Foot\nMovementZone=Infantry\n\n\
         [CMON]\nStrength=100\nSpeed=4\nSensorsSight=1\n\n[Clear]\nFoot=100%\n{extra}",
    )))
    .unwrap();
    let mut art = ArtRegistry::from_ini(&IniFile::from_str(
        "[WARPOUT]\nFlat=yes\nTranslucent=yes\nRate=120\n",
    ));
    if bind_warp_art {
        art.bind_anim_frame_count_for_test("WARPOUT", 13);
    }
    rules.replace_art_registry_for_test(art);
    rules
}

/// Supply the already-revealed fixture's map-dependent Unlimbo producers
///before invoking its first native Cell destination. Keep the physical Z2.
fn install_destination_cells(sim: &mut Simulation, rules: &RuleSet) {
    let speed_costs = rules
        .terrain_rules
        .semantics_for_land_type(crate::rules::terrain_rules::LandType::Clear.as_index())
        .unwrap()
        .speed_costs;
    install_resolved_terrain_for_new_map(
        &mut sim.terrain_objects,
        &mut sim.houses,
        &mut sim.movement_pass_cache,
        &mut sim.map.resolved_terrain,
        &mut sim.map.shared_cell_dummy,
        &mut sim.map.real_cell_bridge_flags_0x1180,
        &mut sim.map.dynamic_terrain_cells,
        &mut sim.map.ice_cracks,
        ResolvedTerrainGrid::from_cells(
            32,
            32,
            (0..32)
                .flat_map(|y| {
                    (0..32).map(move |x| crate::map::resolved_terrain::ResolvedTerrainCell {
                        speed_costs,
                        base_speed_costs: speed_costs,
                        ..common_raw_test_terrain_cell(x, y, 2, false)
                    })
                })
                .collect(),
        ),
    );
    sim.playfield_bounds = Some(
        crate::map::playfield::PlayfieldBounds::from_normalized_local_size(32, -32, -32, 64, 64),
    );
    sim.playfield_size_height = Some(32);
    // Reveal preceded map installation in relocating_owner. Finish the same
    // Techno threat/Foot neighbor producers as the existing object-turn fixture.
    spatial_threat_after_unlimbo(
        &mut sim.substrate.entities,
        &sim.interner,
        &sim.house_alliances,
        &mut sim.houses,
        sim.map.resolved_terrain.as_ref(),
        1,
        rules,
        None,
    );
    foot_neighbors_after_unlimbo(
        &mut sim.substrate,
        &sim.interner,
        &sim.map.resolved_terrain,
        &mut sim.map.overlay_grid,
        1,
        rules,
    );
}

/// An infantryman on Teleport with a warp armed from cell 5,5.
fn relocating_legionnaire(target: (u16, u16)) -> Simulation {
    relocating_owner(EntityCategory::Infantry, "CLEG", target)
}

/// A Unit on Teleport without `Teleporter=` (the retail CMON and SMON) with a
/// warp armed from cell 5,5.
fn relocating_chrono_unit(target: (u16, u16)) -> Simulation {
    relocating_owner(EntityCategory::Unit, "CMON", target)
}

fn relocating_owner(category: EntityCategory, type_name: &str, target: (u16, u16)) -> Simulation {
    let mut sim = Simulation::with_seed(0);
    sim.fog.set_width_for_test(32);
    sim.fog.set_height_for_test(32);
    // Construct the actual class. Reclassifying a Unit test default leaves
    // Infantry's required fear/action runtime absent from its real AI turn.
    let mut entity = GameEntity::new_at_frame_zero_for_test(
        1,
        5,
        5,
        2,
        0,
        sim.intern("Americans"),
        crate::sim::combat::Health::new(100),
        sim.intern(type_name),
        category,
        0,
        5,
        category == EntityCategory::Unit,
    );
    // Preserve this fixture's original centre pose: the target coordinate is
    // also the centre. An Infantry constructor starts in slot2, so name the
    // supplied centre premise rather than accidentally changing the old test.
    if category == EntityCategory::Infantry {
        entity
            .position
            .set_sub_x_for_test(crate::util::lepton::CELL_CENTER_LEPTON);
        entity
            .position
            .set_sub_y_for_test(crate::util::lepton::CELL_CENTER_LEPTON);
        entity.set_sub_cell(Some(0));
    }
    entity.locomotor = Some(LocomotorState::for_test_kind(LocomotorKind::Teleport));
    entity.install_teleport_state_for_test(Some(TeleportState::for_test(
        TeleportPhase::Relocate,
        target.0,
        target.1,
        0,
    )));
    sim.substrate.entities.insert(entity);
    set_next_stable_object_id_for_test(&mut sim.substrate.next_stable_object_id, 2);
    assert!(matches!(
        sim.reveal(1),
        super::super::RevealOutcome::Revealed { .. }
    ));
    sim
}

#[test]
fn relocation_constructs_departure_and_arrival_warp_anims_in_the_mover_turn() {
    let rules = rules(true);
    let mut sim = relocating_legionnaire((8, 9));
    let warp_out = sim.intern("WARPOUT");

    sim.advance_live_object_turn(1, &rules, &mut techno_ai::ObjectAiCtx::default())
        .unwrap();

    let anims: Vec<_> = sim
        .substrate
        .anims
        .iter()
        .map(|(_, anim)| anim)
        .filter(|anim| anim.type_id() == warp_out)
        .collect();
    assert_eq!(anims.len(), 2, "one at the origin, one at the destination");
    let mut cells: Vec<_> = anims
        .iter()
        .map(|anim| {
            let (rx, ry, _, _, z) = anim.world_coord().to_cell_sub_z();
            (rx, ry, z)
        })
        .collect();
    cells.sort_unstable();
    // Each at the exact Location: the arrival's is the destination's (z 0).
    assert_eq!(cells, vec![(5, 5, 2), (8, 9, 0)]);
    for anim in &anims {
        assert_eq!(anim.draw_flags(), 0x600);
        assert_eq!(anim.z_adjust(), 0);
        assert_eq!(anim.runtime().delay_remaining, 0);
        assert_eq!(
            anim.runtime().rate_reload,
            crate::rules::art_data::art_rate_to_logic_frames(120),
            "the art section's own Rate=, through the one AnimType rule"
        );
    }
}

#[test]
fn teleport_without_relocation_keeps_incoming_bullet_target() {
    use crate::sim::projectile::ProjectileTarget;
    let rules = rules(false);
    for post_warp in [false, true] {
        let mut sim = relocating_legionnaire(if post_warp { (8, 9) } else { (5, 5) });
        install_destination_cells(&mut sim, &rules);
        let mut state = TeleportState::for_test(
            if post_warp {
                TeleportPhase::ChronoDelay
            } else {
                TeleportPhase::Relocate
            },
            8,
            9,
            10,
        );
        if !post_warp {
            // The native refusal compares full XYZ, not just the cell.
            state.set_destination_for_test(
                crate::sim::movement::ground_pose::position_world_coord(
                    &sim.substrate.entities.get(1).unwrap().position,
                ),
            );
        }
        sim.substrate
            .entities
            .get_mut(1)
            .unwrap()
            .install_teleport_state_for_test(Some(state));
        let mut shot = super::super::lifecycle_tests::gsi_05_02_projectile(1, None);
        shot.target = ProjectileTarget::Entity(1);
        sim.projectiles.spawn(99, shot);
        let expected = sim.projectiles.get(99).unwrap().clone();

        sim.advance_live_object_turn(1, &rules, &mut techno_ai::ObjectAiCtx::default())
            .unwrap();

        assert_eq!(sim.projectiles.get(99), Some(&expected));
    }
}

/// Teleport Process runs the arrival Per_Cell_Process (`0x0071971C`) before
/// its own Stop_Moving (`0x00719725`), so the Unit's own-cell arm reads
/// Is_Moving set (`0x0073AE65`): a unit warped onto a cell its Can_Enter_Cell
/// refuses keeps its strength, and the request is retired by the turn's end.
#[test]
fn a_warp_arrival_skips_the_units_own_cell_arm() {
    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[VehicleTypes]\n0=CMON\n[CMON]\nStrength=100\nSpeed=4\nSensorsSight=1\n\
         [Clear]\nFoot=100%\n[CombatDamage]\nC4Warhead=Super\n[Warheads]\n0=Super\n\
         [Super]\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n",
    ))
    .unwrap();
    let mut sim = relocating_chrono_unit((8, 9));
    install_destination_cells(&mut sim, &rules);
    let zero = Some(crate::util::native_x87::NativeF32Bits::POSITIVE_ZERO);
    let terrain = sim.map.resolved_terrain.as_mut().unwrap();
    terrain.cell_mut_for_test(8, 9).unwrap().speed_costs =
        crate::rules::terrain_rules::SpeedCostProfile {
            foot: zero,
            track: zero,
            wheel: zero,
            float: zero,
            amphibious: zero,
            float_beach: zero,
            hover: zero,
            winged: zero,
        };

    sim.advance_live_object_turn(1, &rules, &mut techno_ai::ObjectAiCtx::default())
        .unwrap();

    let unit = sim.substrate.entities.get(1).unwrap();
    assert_eq!((unit.position.rx(), unit.position.ry()), (8, 9));
    assert_eq!(unit.health.current(), 100);
    assert!(sim.combat_light_requests.as_slice().is_empty());
    assert_eq!(
        crate::sim::movement::motion_query::is_moving(unit),
        Some(false)
    );
}

/// The warp's first step is the shared detach sweep (`0x007193C7` ->
/// `0x0070D4A0`): an attacker aiming at the owner restores its suspended
/// mission and takes the class NULL setter, which also clears its
/// passive-acquire flag.
#[test]
fn the_warp_restores_its_attackers_suspended_missions() {
    use crate::sim::mission::state::MissionTestFixture;
    use crate::sim::mission::{MissionDispatchTimer, MissionId, MissionType};

    let rules = rules(false);
    let mut sim = relocating_legionnaire((8, 9));
    let mut attacker = GameEntity::test_default(2, "CMON", "Russians", 4, 5);
    attacker
        .attack_target
        .set_for_test(Some(crate::sim::combat::TargetKind::Entity(1)));
    attacker.mission.apply_test_fixture(MissionTestFixture {
        current: MissionId::from_known(MissionType::Attack),
        suspended: MissionId::from_known(MissionType::Guard),
        queued: MissionId::NONE,
        movement_bypass_latch: 0,
        handler_state: 0,
        mission_start_frame: 0,
        ai_counter: 0,
        dispatch_timer: MissionDispatchTimer::at_frame(0),
    });
    sim.substrate.entities.insert(attacker);
    sim.substrate
        .entities
        .passive_scan_mut_for_test(2)
        .unwrap()
        .set_passively_acquired_target_for_test(true);

    sim.advance_live_object_turn(1, &rules, &mut techno_ai::ObjectAiCtx::default())
        .unwrap();

    let attacker = sim.substrate.entities.get(2).unwrap();
    assert!(attacker.attack_target.target().is_none());
    assert!(!sim.substrate.entities.passive_scan(2).unwrap().acquired());
    assert_eq!(
        attacker.mission.current(),
        MissionId::from_known(MissionType::Guard)
    );
    assert_eq!(attacker.mission.suspended(), MissionId::NONE);
}

/// A mission Restore represents `Assign_Destination(saved, 1)` by NavCom and
/// the deferred flag. The Teleport Process entry finishes it through the
/// Infantry setter, so the man warps (`FootClass::Restore_Mission`
/// `0x004D8F99`, then `0x0051AA40` and Teleport Move_To `0x00718100`); no
/// route is built.
#[test]
fn a_restored_destination_warps_at_the_teleport_process_entry() {
    use crate::sim::components::NavTargetRef;
    use crate::sim::mission::concrete_effects::represented_assign_destination;
    let rules = rules(false);
    let mut sim = relocating_legionnaire((8, 9));
    install_destination_cells(&mut sim, &rules);
    let mover = sim.substrate.entities.get_mut(1).unwrap();
    mover.install_teleport_state_for_test(None);
    represented_assign_destination(mover, Some(NavTargetRef::cell(8, 9)));
    mover
        .navigation
        .set_pending_destination_setter_for_test(true);

    sim.advance_live_object_turn(1, &rules, &mut techno_ai::ObjectAiCtx::default())
        .unwrap();

    let mover = sim.substrate.entities.get(1).unwrap();
    assert_eq!((mover.position.rx(), mover.position.ry()), (8, 9));
    assert!(!mover.navigation.pending_destination_setter());
    assert!(crate::sim::movement::motion_query::is_moving(&mover) != Some(true));
}
