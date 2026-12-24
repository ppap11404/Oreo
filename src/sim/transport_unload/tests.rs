//! Transport unload handler tests: cadence, LIFO order, the pre-turn, the
//! IFV keep-one rule, the hover water→land pre-move, Move cancellation, the
//! Unload order's stop, the Is_Moving gate and the landed-only aircraft gate.

use crate::map::resolved_terrain::{ResolvedTerrainCell, ResolvedTerrainGrid};
use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;
use crate::rules::terrain_rules::SpeedCostProfile;
use crate::sim::command::Command;
use crate::sim::mission::{MissionId, MissionType};
use crate::sim::passenger::PassengerRole;
use crate::sim::pathfinding::PathGrid;
use crate::sim::pathfinding::passability::LandType;
use crate::sim::world::effective_shared_cell_dummy;
#[cfg(any(test, feature = "test-support"))]
use crate::sim::world::install_fixture_path_grid;
use crate::sim::world::retain_process_state_for_load;
use crate::sim::world::{ConcealOutcome, Simulation};

const OWNER: &str = "Americans";
const MAP: u16 = 40;

/// `[SHAD]` is an `[AircraftTypes]` entry here so tests reach the aircraft
/// Unload slot; retail lists it under `[VehicleTypes]`, as `[HIND]` is here.
/// `[FV]` carries retail's `WeaponCount=17`: installed Ares SwitchGunner
/// (`10042480`, hook `0x70DC70`) bounds the mode by WeaponCount (Type+0x80C),
/// where the stock body keeps eighteen slots; without it every mode is 0.
fn rules() -> RuleSet {
    rules_with_patch("")
}

fn rules_with_patch(patch: &str) -> RuleSet {
    let mut ini = IniFile::from_str(
        "[InfantryTypes]\n0=E1\n[VehicleTypes]\n0=BFRT\n1=FV\n2=LCRF\n3=BGGY\n4=HIND\n\
         [AircraftTypes]\n0=SHAD\n\
         [BuildingTypes]\n[Countries]\n0=Americans\n\n\
         [General]\nFixtureOnly=1\n\n\
         [Unload]\nRate=.016\n[Move]\nRate=.016\n[Guard]\nRate=.03\n\n\
         [E1]\nStrength=125\nArmor=none\nSpeed=4\nSize=1\nIFVMode=1\n\
         Locomotor={4A582744-9839-11d1-B709-00A024DDAFD1}\n\n\
         [BFRT]\nStrength=600\nArmor=heavy\nSpeed=4\nROT=5\nPassengers=5\nSizeLimit=2\n\
         OpenTopped=yes\nLeaveTransportSound=ExitTransport\n\
         Locomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\n\n\
         [FV]\nStrength=200\nArmor=light\nSpeed=4\nROT=5\nPassengers=3\nSizeLimit=1\nTurret=yes\n\
         TurretCount=4\nWeaponCount=17\nGunner=yes\nNormalTurretWeapon=0\nMachineGunTurretWeapon=1\nMachineGunTurretIndex=2\nLocomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\n\n\
         [BGGY]\nStrength=100\nArmor=light\nSpeed=6\nROT=5\nSize=1\n\
         Locomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\n\n\
         [LCRF]\nStrength=300\nArmor=light\nSpeed=6\nROT=5\nPassengers=12\nSizeLimit=12\nSpeedType=Hover\n\
         MovementZone=Amphibious\nLocomotor={4A582742-9839-11d1-B709-00A024DDAFD1}\n\n\
         [SHAD]\nStrength=200\nArmor=light\nSpeed=14\nROT=5\nPassengers=5\nLandable=yes\n\
         SizeLimit=2\nSpeedType=Hover\nMovementZone=Fly\n\
         Locomotor={92612C46-F71F-11d1-AC9F-006008055BB5}\n\n\
         [HIND]\nStrength=200\nArmor=light\nSpeed=14\nROT=5\nPassengers=5\nSizeLimit=2\n\
         SpeedType=Hover\nMovementZone=Fly\n\
         Locomotor={92612C46-F71F-11d1-AC9F-006008055BB5}\n",
    );
    ini.merge(&IniFile::from_str(patch));
    RuleSet::from_ini(&ini).expect("transport unload test rules parse")
}

/// Stock-shaped `[Clear]` speed row: passable for every land mover, not for
/// pure Float movers.
fn clear_costs() -> SpeedCostProfile {
    SpeedCostProfile {
        foot: Some(crate::util::native_x87::NativeF32Bits::ONE),
        track: Some(crate::util::native_x87::NativeF32Bits::ONE),
        wheel: Some(crate::util::native_x87::NativeF32Bits::ONE),

        float: Some(crate::util::native_x87::NativeF32Bits::POSITIVE_ZERO),
        amphibious: Some(crate::util::native_x87::NativeF32Bits::ONE),
        float_beach: Some(crate::util::native_x87::NativeF32Bits::ONE),
        hover: Some(crate::util::native_x87::NativeF32Bits::ONE),
        winged: Some(crate::util::native_x87::NativeF32Bits::ONE),
    }
}

fn clear_cell(rx: u16, ry: u16) -> ResolvedTerrainCell {
    ResolvedTerrainCell {
        speed_costs: clear_costs(),
        base_speed_costs: clear_costs(),
        allows_tiberium: true,
        ..crate::map::resolved_terrain::test_loader_clear_cell(rx, ry)
    }
}

fn water_cell(rx: u16, ry: u16) -> ResolvedTerrainCell {
    let mut cell = clear_cell(rx, ry);
    let water = LandType::Water.as_index();
    cell.land_type = water;
    cell.base_land_type = water;
    let costs = SpeedCostProfile {
        foot: Some(crate::util::native_x87::NativeF32Bits::POSITIVE_ZERO),
        track: Some(crate::util::native_x87::NativeF32Bits::POSITIVE_ZERO),
        wheel: Some(crate::util::native_x87::NativeF32Bits::POSITIVE_ZERO),
        float: Some(crate::util::native_x87::NativeF32Bits::ONE),
        amphibious: Some(crate::util::native_x87::NativeF32Bits::ONE),
        float_beach: Some(crate::util::native_x87::NativeF32Bits::ONE),
        hover: Some(crate::util::native_x87::NativeF32Bits::ONE),
        winged: Some(crate::util::native_x87::NativeF32Bits::ONE),
    };
    cell.speed_costs = costs;
    cell.base_speed_costs = costs;
    cell
}

fn flat_terrain(water: impl Fn(u16, u16) -> bool) -> ResolvedTerrainGrid {
    crate::map::resolved_terrain::test_grid(MAP, MAP, |rx, ry| {
        if water(rx, ry) {
            water_cell(rx, ry)
        } else {
            clear_cell(rx, ry)
        }
    })
}

struct Fixture {
    sim: Simulation,
    rules: RuleSet,
    grid: PathGrid,
}

impl Fixture {
    fn new(water: impl Fn(u16, u16) -> bool) -> Self {
        let rules = rules();
        let mut sim = Simulation::new();
        let span = i32::from(MAP);
        sim.set_playfield_bounds_for_test(Some(crate::map::playfield::PlayfieldBounds {
            base: 0,
            off_fc: -span,
            off_100: -span,
            off_104: span * 2,
            off_108: span * 2,
        }));
        sim.install_resolved_terrain_for_new_map(flat_terrain(water));
        let grid = PathGrid::test_all_passable(MAP, MAP);
        install_fixture_path_grid(&mut sim.map.path_grid, Some(&grid));
        // Hover's Find_Path and its zone precheck read the zone topology and
        // the Map Size.
        sim.set_playfield_size_height_for_test(Some(i32::from(MAP)));
        let terrain = sim.map.resolved_terrain.as_ref().expect("fixture terrain");
        sim.map.zone_grid = Some(
            crate::sim::pathfinding::zone_map::ZoneGrid::build_with_terrain(
                &grid,
                terrain,
                &[],
                MAP,
                MAP,
            )
            .into(),
        );
        Self { sim, rules, grid }
    }

    fn spawn(&mut self, type_id: &str, rx: u16, ry: u16, facing: u8) -> u64 {
        self.sim
            .spawn_object(type_id, OWNER, rx, ry, facing, &self.rules)
            .unwrap_or_else(|| panic!("spawn {type_id}"))
    }

    /// Board `count` conscripts in spawn order (native `AddPassenger` prepends,
    /// so the last of these sits at the cargo head).
    fn board(&mut self, transport: u64, count: usize) -> Vec<u64> {
        let (trx, try_, open_topped) = {
            let t = self
                .sim
                .substrate
                .entities
                .get(transport)
                .expect("transport");
            let open_topped = self
                .sim
                .interner
                .object_type(t.type_ref(), &self.rules)
                .is_some_and(|object| object.open_topped);
            (t.position.rx(), t.position.ry(), open_topped)
        };
        let mut ids = Vec::new();
        for i in 0..count {
            let cell = (trx + 2 + i as u16, try_ + 2);
            let water = self
                .sim
                .map
                .resolved_terrain
                .as_ref()
                .unwrap()
                .cell(cell.0, cell.1)
                .unwrap()
                .land_type
                == LandType::Water.as_index();
            let pax = if water {
                // Supply already-limbo cargo for the landing-craft prestate.
                // Ordinary Foot Unlimbo correctly refuses this water row;
                // the measured unload starts with passengers already inside.
                self.sim
                    .spawn_object_limbo_at_height("E1", OWNER, cell.0, cell.1, 0, 0, &self.rules)
                    .unwrap()
            } else {
                let pax = self.spawn("E1", cell.0, cell.1, 0);
                assert_eq!(
                    self.sim.techno_limbo_with_rules(pax, &self.rules),
                    ConcealOutcome::Concealed
                );
                pax
            };
            let cargo = self
                .sim
                .substrate
                .entities
                .get_mut(transport)
                .and_then(|t| t.passenger_role_mut_for_test().cargo_mut())
                .expect("transport cargo");
            assert!(cargo.can_accept(1.0), "cargo accepts passenger {i}");
            cargo.board_forced_chain(&[(pax, 1.0)]);
            self.sim
                .substrate
                .entities
                .get_mut(pax)
                .expect("passenger")
                .set_passenger_role_for_test(PassengerRole::boarded_for_test(
                    transport,
                    open_topped,
                ));
            ids.push(pax);
        }
        ids
    }

    fn apply(&mut self, cmd: Command) -> bool {
        self.sim.apply_command(OWNER, &cmd, Some(&self.rules))
    }

    fn tick(&mut self) {
        let _ = self
            .sim
            .advance_tick(&[], Some(&self.rules), Some(&self.grid), None, 66);
    }

    fn frame(&self) -> u32 {
        self.sim.session.binary_frame()
    }

    fn revealed(&self, id: u64) -> bool {
        self.sim
            .substrate
            .entities
            .get(id)
            .is_some_and(|e| !e.lifecycle.in_limbo())
    }

    fn cargo_ids(&self, transport: u64) -> Vec<u64> {
        self.sim
            .substrate
            .entities
            .get(transport)
            .and_then(|t| t.passenger_role().cargo())
            .map(|c| c.passengers().to_vec())
            .unwrap_or_default()
    }

    fn mission(&self, id: u64) -> MissionId {
        self.sim
            .substrate
            .entities
            .get(id)
            .expect("entity")
            .mission
            .current()
    }

    fn cell(&self, id: u64) -> (u16, u16) {
        let e = self.sim.substrate.entities.get(id).expect("entity");
        (e.position.rx(), e.position.ry())
    }

    fn run_until_revealed_with_missions(
        &mut self,
        ids: &[u64],
        max_ticks: usize,
    ) -> Vec<(u64, u32, MissionId)> {
        let mut order = Vec::new();
        for _ in 0..max_ticks {
            self.tick();
            for &id in ids {
                if self.revealed(id) && !order.iter().any(|(seen, _, _)| *seen == id) {
                    let mission = self
                        .sim
                        .substrate
                        .entities
                        .get(id)
                        .expect("passenger")
                        .mission
                        .effective();
                    order.push((id, self.frame(), mission));
                }
            }
            if order.len() == ids.len() {
                break;
            }
        }
        order
    }
}

/// The water-to-land pre-move pushes no height gate (`0x0073D782`): a bank
/// two levels above the water still answers Find_Nearby_Passable_Cell, so the
/// landing craft is sent to it instead of waiting on the water.
#[test]
fn hover_transport_on_water_is_sent_to_a_raised_bank() {
    let mut fx = Fixture::new(|rx, _| rx < 25);
    let terrain = fx.sim.map.resolved_terrain.as_mut().unwrap();
    for y in 0..MAP {
        for x in 25..MAP {
            terrain.cell_mut_for_test(x, y).unwrap().level = 2;
        }
    }
    let lcrf = fx.spawn("LCRF", 20, 20, 0x40);
    fx.board(lcrf, 2);
    assert!(fx.apply(Command::UnloadPassengers { transport_id: lcrf }));

    let mut sent = None;
    for _ in 0..10 {
        fx.tick();
        sent = fx
            .sim
            .substrate
            .entities
            .get(lcrf)
            .unwrap()
            .navigation
            .nav_com();
        if sent.is_some() {
            break;
        }
    }
    assert!(
        matches!(sent, Some(crate::sim::components::NavTargetRef::Cell { rx, .. }) if rx >= 25),
        "sent to the raised bank: {sent:?}"
    );
}

#[test]
fn retail_hover_transport_fallback_assignment_survives_save_and_continues() {
    use crate::sim::components::NavTargetRef;
    use crate::sim::world::FrameEffects;

    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules_for_map("XMP03T4.MAP")
    else {
        return;
    };
    for kind in ["LCRF", "SAPC", "YHVR"] {
        let mut fx = Fixture::new(|_, _| true);
        fx.rules = retail.rules.clone();
        let carrier = fx.spawn(kind, 20, 20, 0);
        let passengers = fx.board(carrier, 2);
        let allocated: Vec<_> = (0..MAP)
            .flat_map(|y| (0..MAP).map(move |x| (x, y)))
            .filter(|&cell| cell != (0, 0))
            .collect();
        fx.sim
            .map
            .resolved_terrain
            .as_mut()
            .unwrap()
            .test_set_native_allocated_cells(&allocated);
        assert!(fx.apply(Command::UnloadPassengers {
            transport_id: carrier
        }));
        // Observe an ordinary Unload frame first. Hover's same-frame path
        // precheck rejects destination cell(0,0), clearing this assignment.
        for _ in 0..120 {
            let result = fx
                .sim
                .advance_tick(&[], Some(&fx.rules), Some(&fx.grid), None, 66);
            assert!(result.frame_committed, "{kind}: {result:?}");
            if fx
                .sim
                .substrate
                .entities
                .get(carrier)
                .unwrap()
                .mission
                .current()
                == MissionId::from_known(MissionType::Unload)
            {
                break;
            }
        }
        let entity = fx.sim.substrate.entities.get(carrier).unwrap();
        assert_eq!(
            entity.mission.current(),
            MissionId::from_known(MissionType::Unload)
        );
        assert_eq!(entity.navigation.nav_com(), None, "{kind}: completed frame");
        assert_eq!(entity.mission.handler_state(), super::STATE_PICK_EXIT);
        assert!(passengers.iter().all(|&id| !fx.revealed(id)));
        // Supply the next handler dispatch boundary explicitly to save the
        // nonnull handoff BEFORE Hover Process consumes it. This is not an
        // assertion that the target survives a completed ordinary frame.
        assert_eq!(
            super::unit_mission_unload(
                &mut fx.sim,
                &fx.rules,
                carrier,
                &mut FrameEffects::default(),
            ),
            10
        );
        assert_eq!(
            fx.sim
                .substrate
                .entities
                .get(carrier)
                .unwrap()
                .navigation
                .nav_com(),
            Some(NavTargetRef::cell(0, 0)),
            "{kind}: handler handoff"
        );
        let bytes = crate::sim::snapshot::GameSnapshot::save_validated(&fx.sim, 17, 23, "shore", 0);
        let mut restored = crate::sim::snapshot::GameSnapshot::load_validated(&bytes, 17, 23, "")
            .unwrap()
            .sim;
        retain_process_state_for_load(
            &mut restored.substrate.raw_cell_occupation,
            &mut restored.session,
            &mut restored.main_rng,
            &mut restored.mapgen_rng,
            &mut restored.map.resolved_terrain,
            &mut restored.map.shared_cell_dummy,
            crate::sim::world::SnapshotProcessState::Live(&fx.sim),
        );
        restored.map.resolved_terrain = fx.sim.map.resolved_terrain.clone();
        restored.restore_after_snapshot_load().unwrap();
        restored.rebuild_caches_after_load(
            fx.sim.map.resolved_terrain.as_ref().unwrap().clone(),
            fx.sim.terrain_speed_config().clone(),
            &fx.rules,
        );
        assert!(restored.rebuild_dynamic_navigation(&fx.rules));
        // Two continuation controls need independent mutable Dummy cells;
        // cloning terrain and retaining Live process state alone aliases it.
        let control_dummy = effective_shared_cell_dummy(
            fx.sim.map.resolved_terrain.as_ref(),
            &fx.sim.map.shared_cell_dummy,
        );
        restored.bind_shared_cell_dummy(control_dummy.fork_query_identity());
        assert!(
            !effective_shared_cell_dummy(
                restored.map.resolved_terrain.as_ref(),
                &restored.map.shared_cell_dummy
            )
            .same_identity(&control_dummy)
        );
        fx.sim.scenario_rng = crate::sim::rng::SimRng::new(0);
        // Player load clears planning tokens (6370B0 / 70BF79).
        fx.sim.reset_planning_after_player_load();
        for id in fx.sim.substrate.entities.keys_sorted() {
            fx.sim.substrate.restore_move_sound_state_after_load(id);
        }
        assert_eq!(
            restored.state_hash(),
            fx.sim.state_hash(),
            "{kind}: restored assignment"
        );
        for sim in [&mut fx.sim, &mut restored] {
            sim.map
                .resolved_terrain
                .as_ref()
                .unwrap()
                .native_cell_identity((40, 41));
            assert_eq!(
                crate::sim::movement::nav_target_coordinate(
                    NavTargetRef::cell(0, 0),
                    Some(carrier),
                    &sim.substrate.entities,
                    &sim.substrate.voxel_anims,
                    &sim.terrain_objects,
                    sim.map.resolved_terrain.as_ref(),
                    Some((&fx.rules, &sim.interner))
                )
                .unwrap()
                .x,
                40 * 256 + 128
            );
            // The current handler waits on the existing Hover destination;
            // it does not search again or drop cargo into the water.
            assert_eq!(
                super::unit_mission_unload(sim, &fx.rules, carrier, &mut FrameEffects::default()),
                10
            );
        }
        for _ in 0..8 {
            for sim in [&mut fx.sim, &mut restored] {
                let result = sim.advance_tick(&[], Some(&fx.rules), Some(&fx.grid), None, 66);
                assert!(result.frame_committed, "{kind}: {result:?}");
            }
            assert_eq!(
                restored.state_hash(),
                fx.sim.state_hash(),
                "{kind}: continued fallback"
            );
        }
        assert!(passengers.iter().all(|&id| !fx.revealed(id)));
        assert_eq!(
            fx.sim
                .substrate
                .entities
                .get(carrier)
                .unwrap()
                .navigation
                .nav_com(),
            None,
            "{kind}: Hover rejected cell(0,0) on continuation"
        );
    }
}

/// Aircraft Mission_Unload (`0x004151E0`, KickOutUnit `0x00415B10`) never
/// clears Transporter (`+0x11C`): a soldier who boarded through the
/// transport arm (`0x0051A463`) keeps it after a landed aircraft sets him
/// down, so trigger action 128 (`0x0050D6D0`) still skips him, until the
/// aircraft's removal clears it (PointerExpired `0x007078D5`). Dormant in
/// retail: no `[AircraftTypes]` entry has `Passengers=` (the fixture's SHAD
/// is retail's jumpjet `[VehicleTypes]` entry, whose Unit Mission_Unload
/// clears the field at `0x0073DBD1`). Ares 3.0 clears it as the soldier
/// leaves (AircraftClass_Mi_Unload_Blocked 10048B30, hook 0x415544).
#[test]
fn aircraft_unload_keeps_the_transporter_until_the_aircraft_goes() {
    use crate::sim::passenger::{BoardingArm, board_passenger};
    use crate::sim::world::{FrameEffects, UninitContext};
    let mut fx = Fixture::new(|_, _| false);
    let shad = fx.spawn("SHAD", 20, 20, 0);
    let soldier = fx.spawn("E1", 22, 22, 0);
    assert!(board_passenger(
        &mut fx.sim,
        &fx.rules,
        soldier,
        shad,
        BoardingArm::InfantryTransport,
        None,
        &mut FrameEffects::default(),
    ));
    let transporter = |fx: &Fixture| {
        let soldier = fx.sim.substrate.entities.get(soldier).unwrap();
        soldier.passenger_role().transporter()
    };
    assert_eq!(transporter(&fx), Some(shad), "boarding sets it");
    Simulation::set_object_height_unmarked(
        &mut fx.sim.substrate,
        &fx.sim.map.resolved_terrain,
        shad,
        0,
    );
    assert!(fx.apply(Command::UnloadPassengers { transport_id: shad }));
    for _ in 0..60 {
        if fx.revealed(soldier) {
            break;
        }
        fx.tick();
    }
    assert!(fx.revealed(soldier), "the soldier left the aircraft");
    if fx.rules.ares_form() {
        assert_eq!(transporter(&fx), None, "Ares clears it on the way out");
        return;
    }
    assert_eq!(transporter(&fx), Some(shad), "the aircraft unload keeps it");
    // UnInit's Limbo announcement finds the aircraft still alive; its class
    // destructor (`0x00414125`) announces the removal on the next tick.
    fx.sim
        .uninit_with_context(shad, UninitContext::new(&fx.rules));
    assert_eq!(transporter(&fx), Some(shad), "a live hull's Limbo keeps it");
    fx.tick();
    assert_eq!(transporter(&fx), None, "the aircraft's removal clears it");
}

/// The vehicle passenger's Find_Nearby_Passable_Cell (`0x0073DA96..0x0073DADD`)
/// runs the playfield anchor gate with no height gate. The passenger never
/// entered the playfield (`+0x3D5` clear, as a reinforcement's cargo), so its
/// `Can_Enter_Cell` does not refuse cells outside it (`0x0073F34C`), and the
/// strict pass takes octant 5, exit (19, 21), which lies outside this playfield
/// diamond (`y - x < 2`). Ring 0 fails and ring 1 answers. Its only in-diamond
/// cells besides the transport's own are (19, 20) and (20, 21), raised two
/// levels.
#[test]
fn vehicle_passenger_off_the_playfield_exit_lands_on_raised_in_playfield_ground() {
    let mut fx = Fixture::new(|_, _| false);
    fx.sim
        .set_playfield_bounds_for_test(Some(crate::map::playfield::PlayfieldBounds {
            base: 0,
            off_fc: -1,
            off_100: -100,
            off_104: 100,
            off_108: 200,
        }));
    let terrain = fx.sim.map.resolved_terrain.as_mut().unwrap();
    for (x, y) in [(19, 20), (20, 21)] {
        terrain.cell_mut_for_test(x, y).unwrap().level = 2;
    }
    let bfrt = fx.spawn("BFRT", 20, 20, 0);
    let bggy = fx.spawn("BGGY", 24, 24, 0);
    assert_eq!(
        fx.sim.techno_limbo_with_rules(bggy, &fx.rules),
        ConcealOutcome::Concealed
    );
    let cargo = fx
        .sim
        .substrate
        .entities
        .get_mut(bfrt)
        .and_then(|t| t.passenger_role_mut_for_test().cargo_mut())
        .expect("transport cargo");
    assert!(cargo.can_accept(1.0), "cargo accepts the vehicle");
    cargo.board_forced_chain(&[(bggy, 1.0)]);
    fx.sim
        .substrate
        .entities
        .get_mut(bggy)
        .expect("passenger")
        .set_passenger_role_for_test(PassengerRole::inside_for_test(bfrt, true));
    fx.sim
        .substrate
        .entities
        .get_mut(bggy)
        .expect("passenger")
        .set_in_playfield(false);
    assert!(fx.apply(Command::UnloadPassengers { transport_id: bfrt }));

    let order = fx.run_until_revealed_with_missions(&[bggy], 200);
    assert_eq!(order.len(), 1, "the vehicle left: {order:?}");
    let cell = fx.cell(bggy);
    assert!(
        [(19, 20), (20, 21)].contains(&cell),
        "placed on raised in-playfield ground, not the exit: {cell:?}"
    );
}
