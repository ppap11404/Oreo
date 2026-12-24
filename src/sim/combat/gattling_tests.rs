//! Native parity for the Gattling stage owner (`gattling`): the original
//! bodies and accessors (`tools/spatial_oracle/gattling_stage.py`) and the
//! unit's per-frame firing update (`gattling_unit_fire.py`), replayed through
//! the production code.

use super::GattlingState;
use crate::rules::gattling_type::GattlingStages;
use crate::sim::combat::gattling::gattling_stop_sale_loop;
use crate::sim::movement::ground_pose::foot_set_location_marked;
// ---- the unit's per-frame firing update, through the production tail ----

/// A `[YTNK]`-shaped vehicle: the retail stage tables and six weapons whose
/// `Report=` sounds carry the oracle's sound numbers (`S1`..`S6`, elite
/// `S101`..`S106`). `slot0 = false` leaves `Weapon1=` out.
fn unit_fire_rules(is_gattling: bool, slot0: bool) -> crate::rules::ruleset::RuleSet {
    let mut text =
        String::from("[VehicleTypes]\n0=GTNK\n[InfantryTypes]\n[BuildingTypes]\n[AircraftTypes]\n");
    text.push_str(&format!(
        "[GTNK]\nStrength=300\nArmor=light\nTurret=yes\nIsGattling={}\nTurretCount=1\n\
         WeaponCount=6\nWeaponStages=3\nStage1=200\nStage2=400\nStage3=600\n\
         EliteStage1=100\nEliteStage2=200\nEliteStage3=300\nRateUp=1\nRateDown=50\n",
        if is_gattling { "yes" } else { "no" }
    ));
    for slot in 0..6 {
        if slot > 0 || slot0 {
            text.push_str(&format!(
                "Weapon{0}=W{1}\nEliteWeapon{0}=E{1}\n",
                slot + 1,
                slot
            ));
        }
    }
    for slot in 0..6 {
        text.push_str(&format!(
            "[W{slot}]\nDamage=25\nROF=16\nRange=6\nWarhead=WH\nReport=S{}\n\
             [E{slot}]\nDamage=25\nROF=16\nRange=6\nWarhead=WH\nReport=S{}\n",
            slot + 1,
            101 + slot
        ));
    }
    text.push_str("[WH]\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n");
    crate::rules::ruleset::RuleSet::from_ini(&crate::rules::ini_parser::IniFile::from_str(&text))
        .expect("gattling unit rules")
}

// ---- production regressions through `advance_tick` ----

/// A Gattling Tank (`GTNK`, the retail `[YTNK]` tables, sight and locomotor)
/// whose stage weapons differ (`G0`..`G5`, each with its own report), a
/// transport it fits and a sturdy target.
fn spin_rules() -> crate::rules::ruleset::RuleSet {
    let mut text = String::from(
        "[VehicleTypes]\n0=GTNK\n1=POST\n2=HOVR\n[InfantryTypes]\n[BuildingTypes]\n\
         [AircraftTypes]\n\
         [GTNK]\nStrength=300\nArmor=light\nSpeed=6\nTurret=yes\nROT=10\nIsGattling=yes\n\
         TurretCount=1\nWeaponCount=6\nWeaponStages=3\nStage1=200\nStage2=400\nStage3=600\n\
         EliteStage1=100\nEliteStage2=200\nEliteStage3=300\nRateUp=1\nRateDown=50\nSize=3\n\
         Sight=10\nLocomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\n",
    );
    for slot in 0..6 {
        text.push_str(&format!("Weapon{}=G{slot}\n", slot + 1));
    }
    text.push_str(
        "[POST]\nStrength=30000\nArmor=heavy\n\
         [HOVR]\nStrength=300\nArmor=light\nSpeed=6\nPassengers=5\nSizeLimit=6\n\
         Locomotor={4A582742-9839-11D1-B709-00A024DDAFD1}\n",
    );
    for slot in 0..6 {
        text.push_str(&format!(
            "[G{slot}]\nDamage=1\nROF=16\nRange=6\nWarhead=WH\nReport=Loop{slot}\n"
        ));
    }
    text.push_str("[WH]\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n");
    crate::rules::ruleset::RuleSet::from_ini(&crate::rules::ini_parser::IniFile::from_str(&text))
        .expect("spin-up rules")
}

/// The tank (YuriCountry, human) on the flat arena, where the ordinary fog
/// update gives it sight, and its orders as the player's commands.
struct Spin {
    sim: crate::sim::world::Simulation,
    rules: crate::rules::ruleset::RuleSet,
    tank: u64,
}

impl Spin {
    /// The tank alone: nothing it could pick a target from.
    fn new() -> Self {
        let rules = spin_rules();
        let mut sim = crate::sim::world::Simulation::new();
        for (name, side, human) in [("YuriCountry", 2, true), ("Americans", 0, false)] {
            let id = sim.interner.intern(name);
            sim.houses
                .register(crate::sim::house_state::HouseState::new(
                    id, side, None, human, 0, 10,
                ));
        }
        crate::sim::arena_fixture::flat_arena(&mut sim, &rules);
        let tank = sim
            .spawn_object("GTNK", "YuriCountry", 10, 10, 0, &rules)
            .expect("spawn GTNK");
        Self { sim, rules, tank }
    }
}

/// A tank boarding a transport enters with its spin reset: `+0xC4`, the
/// value and the stage are zeroed ahead of the captive release
/// (`0x0073A6FC..0x0073A70F`), and Limbo releases its loop.
#[test]
fn a_gattling_tank_boards_with_its_spin_reset() {
    let mut spin = Spin::new();
    let hover = spin
        .sim
        .spawn_object("HOVR", "YuriCountry", 11, 10, 0, &spin.rules)
        .expect("spawn HOVR");
    // Supplied already-arrived component boundary, after Enter has retained
    // the live transport reference. Unit73A692 requires the same physical
    // cell; adjacency alone is not native arrival.
    let arrival = crate::sim::movement::ground_pose::position_world_coord(
        &spin.sim.substrate.entities.get(hover).unwrap().position,
    );
    foot_set_location_marked(
        spin.sim.playfield_bounds(),
        spin.sim.object_placement_scope_depth(),
        &mut spin.sim.substrate,
        &spin.sim.interner,
        &spin.sim.session,
        &spin.sim.fog,
        &mut spin.sim.lifecycle_test_events,
        &mut spin.sim.houses,
        &mut spin.sim.map.zone_grid,
        &mut spin.sim.map.path_grid,
        &spin.sim.map.structure_navigation_cells,
        &mut spin.sim.map.resolved_terrain,
        &mut spin.sim.map.overlay_grid,
        &mut spin.sim.power_states,
        &spin.sim.trigger_runtime,
        spin.tank,
        arrival,
        &spin.rules,
        None,
    );
    {
        let tank = spin.sim.substrate.entities.get_mut(spin.tank).unwrap();
        *tank.gattling = GattlingState::from_fields(2, 600, true);
        tank.navigation
            .set_nav_com_for_test(Some(crate::sim::components::NavTargetRef::object(hover)));
        tank.mission.set_current_for_test(
            crate::sim::mission::MissionId::from_known(crate::sim::mission::MissionType::Enter),
            0,
        );
    }
    assert_eq!(
        crate::sim::radio::transmit(
            &mut spin.sim,
            spin.tank,
            hover,
            crate::sim::radio::RadioMessage::Hello,
            crate::sim::radio::RadioPayload::default(),
            &spin.rules,
            &mut crate::sim::world::FrameEffects::default(),
        ),
        crate::sim::radio::RadioResponse::Roger,
    );
    spin.sim.sound_events.clear_for_test();
    spin.sim
        .per_cell_process(
            spin.tank,
            crate::sim::movement::PerCellReason::Arrival,
            &spin.rules,
            None,
            &mut crate::sim::world::FrameEffects::default(),
        )
        .unwrap();
    let tank = spin.sim.substrate.entities.get(spin.tank).unwrap();
    assert!(tank.passenger_role().is_inside_transport());
    assert_eq!((tank.gattling.stage(), tank.gattling.value()), (0, 0));
    assert_eq!(tank.mission.ai_counter(), 0);
    assert!(!tank.gattling.report_latch());
    let owner = super::gattling_sound_owner(spin.tank);
    assert!(spin.sim.sound_events.iter().any(|event| matches!(
        event,
        crate::sim::world::SimSoundEvent::GattlingLoopRelease { owner: released }
            if *released == owner
    )));
}

/// Stage and value survive a save and are hashed; the latch does not survive
/// (`TechnoClass::Load` clears it, `0x0070C20E`), so the first charge after a
/// load starts the loop again.
#[test]
fn gattling_state_round_trips_and_is_hashed() {
    let mut spin = Spin::new();
    *spin
        .sim
        .substrate
        .entities
        .get_mut(spin.tank)
        .unwrap()
        .gattling = GattlingState::from_fields(1, 321, true);
    let bytes = crate::sim::snapshot::GameSnapshot::save(&spin.sim, 0, 0, "gattling", 0);
    let mut restored = crate::sim::snapshot::GameSnapshot::load(&bytes)
        .expect("snapshot")
        .sim;
    restored
        .restore_after_snapshot_load()
        .expect("gattling snapshot restores");
    let tank = restored.substrate.entities.get(spin.tank).unwrap();
    assert_eq!((tank.gattling.stage(), tank.gattling.value()), (1, 321));
    assert!(!tank.gattling.report_latch());
    let hashed = restored.state_hash();
    *restored
        .substrate
        .entities
        .get_mut(spin.tank)
        .unwrap()
        .gattling = GattlingState::from_fields(1, 322, false);
    assert_ne!(restored.state_hash(), hashed, "the value is hashed");
}

/// Ares TechnoClass_UpdateGattling_Cycle (Ares.dll 1004B6C0, hook 0x70DEBA):
/// the stage test reads the charged value rather than the starting one, and
/// a `Gattling.Cycle` type at the cap restarts at stage 0 with its loop
/// stopped and the latch clear.
#[test]
fn ares_cycle_hook_tests_the_charged_value_and_restarts_a_cyclic_type() {
    let table =
        GattlingStages::from_fields(3, [50, 100, 150, 0, 0, 0], [50, 100, 150, 0, 0, 0], 10, 5);
    let charge = |value, stage, ares_cycle| {
        let mut state = GattlingState::from_fields(stage, value, true);
        let mut stops = 0;
        let effects = state.increase(
            &table,
            false,
            1,
            ares_cycle,
            |_| Some(0),
            || stops += 1,
            || 0,
        );
        let stage_up = effects.stage_up;
        (
            state.stage(),
            state.value(),
            state.report_latch(),
            stage_up,
            stops,
        )
    };
    assert_eq!(charge(45, 0, None), (0, 55, true, false, 0));
    assert_eq!(charge(45, 0, Some(false)), (1, 55, false, true, 1));
    assert_eq!(charge(150, 2, Some(false)), (2, 150, true, false, 0));
    assert_eq!(charge(150, 2, Some(true)), (0, 0, false, false, 1));
}

/// NPatch (NPExt item 73, #2970): entering the Selling mission releases the
/// Report loop immediately instead of waiting for stage 2's limbo.
#[test]
fn npatch_sale_stops_a_looping_gattling_report() {
    let rules = unit_fire_rules(true, true);
    let mut sim = crate::sim::world::Simulation::new();
    let id = sim
        .spawn_object("GTNK", "Americans", 10, 10, 0, &rules)
        .expect("spawn GTNK");
    *sim.substrate.entities.get_mut(id).unwrap().gattling =
        GattlingState::from_fields(1, 600, true);
    gattling_stop_sale_loop(&mut sim.substrate.entities, &mut sim.sound_events, id);
    assert!(
        !sim.substrate
            .entities
            .get(id)
            .unwrap()
            .gattling
            .report_latched()
    );
    assert!(sim.sound_events.iter().any(|event| matches!(
        event,
        crate::sim::world::SimSoundEvent::GattlingLoopRelease { owner }
            if *owner == crate::sim::combat::gattling::gattling_sound_owner(id)
    )));
}
