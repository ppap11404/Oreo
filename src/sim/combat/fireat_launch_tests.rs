//! Production frames for FireAt's launch geometry on retail rules and art:
//! the launch speed (`WeaponTypeClass::GetSpeed @ 0x00773070`) from the
//! barrel's FLH, and the moving-target lead (`0x0070BCB0`). Skipped without
//! the retail `ini/rulesmd.ini` and `ini/artmd.ini`.

use crate::rules::ruleset::RuleSet;
use crate::sim::command::{Command, CommandEnvelope};
use crate::sim::projectile::ProjectileCoord;
use crate::sim::world::Simulation;
use crate::sim::world::intern_rule_type_ids;
/// Original BuildingType constructor45DEBC and reader460F87, replayed via
/// tools.spatial_oracle.building_prism.laser_type_inputs on each retail yard:
/// GAYARD/YAYARD [300,200,0], NAYARD [256,256,0]. Building4500A0 adds this
/// to GetCoords; FireAt, laser and bolt endpoints use that virtual.
#[test]
fn retail_shipyard_target_offset_reaches_effect_coordinate() {
    let Some(fixture) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
        return;
    };
    let rules = fixture.rules;
    for (name, offset) in [
        ("GAYARD", [300, 200, 0]),
        ("NAYARD", [256, 256, 0]),
        ("YAYARD", [300, 200, 0]),
        ("GAPOWR", [0, 0, 0]),
    ] {
        let mut sim = Simulation::new();
        let id = sim
            .spawn_object(name, "Russians", 10, 20, 0, &rules)
            .unwrap();
        let target = sim.substrate.entities.get(id).unwrap();
        let centre = crate::sim::movement::ground_pose::object_get_coords(target, None);
        assert_eq!(
            super::fire_coord::effect_target_coordinate(
                &sim.substrate.entities,
                &sim.interner,
                &sim.terrain_objects,
                sim.map.resolved_terrain.as_ref(),
                &sim.map.shared_cell_dummy,
                &rules,
                super::TargetKind::Entity(id)
                    .projectile_target(&sim.terrain_objects, sim.map.resolved_terrain.as_ref())
            ),
            Some(ProjectileCoord::new(
                centre.x + offset[0],
                centre.y + offset[1],
                centre.z + offset[2]
            )),
            "{name} target point"
        );
    }
}

#[test]
fn grand_cannon_recoil_state_cannot_change_simulation_hash_or_rng() {
    let Some(mut duel) = Duel::new() else {
        return;
    };
    let cannon = duel.spawn("GTGCAN", "Americans", 20, 20, 64);
    let hash = duel.sim.state_hash();
    let rng = duel.sim.scenario_rng.logical_state();
    let entity = duel.sim.substrate.entities.get_mut(cannon).unwrap();
    entity.fire_voxel_recoil(true);
    entity.update_voxel_recoil();
    assert!(entity.voxel_recoil().1);
    assert_eq!(duel.sim.state_hash(), hash);
    assert_eq!(duel.sim.scenario_rng.logical_state(), rng);
}

struct Duel {
    sim: Simulation,
    rules: RuleSet,
    grid: crate::sim::pathfinding::PathGrid,
    /// Projectiles alive before the latest tick.
    before: std::collections::BTreeSet<u64>,
}

impl Duel {
    fn new() -> Option<Self> {
        let rules = crate::rules::retail_ini_fixture::retail_unlayered_rules_with_art()?;
        let mut sim = Simulation::new();
        for (name, side, human) in [("Americans", 0, true), ("Russians", 1, true)] {
            let id = sim.interner.intern(name);
            sim.houses
                .register(crate::sim::house_state::HouseState::new(
                    id, side, None, human, 0, 10,
                ));
        }
        let grid = crate::sim::arena_fixture::flat_arena(&mut sim, &rules);
        // Production binds every rule identity before building the derived
        // type table. A table built with only House IDs cannot resolve types
        // interned by later spawns, including destination preflight inputs.
        intern_rule_type_ids(&mut sim.interner, &rules);
        sim.resolve_type_handles(&rules);
        Some(Self {
            sim,
            rules,
            grid,
            before: std::collections::BTreeSet::new(),
        })
    }

    fn spawn(&mut self, kind: &str, owner: &str, rx: u16, ry: u16, facing: u8) -> u64 {
        let id = self
            .sim
            .spawn_object(kind, owner, rx, ry, facing, &self.rules)
            .unwrap_or_else(|| panic!("spawn {kind}"));
        assert!(
            self.sim
                .object_type(self.sim.entities().get(id).unwrap().type_ref(), &self.rules)
                .is_some(),
            "spawned {kind} must have a bound production type identity"
        );
        id
    }

    fn order(&mut self, owner: &str, command: Command) {
        let owner = self.sim.interner.intern(owner);
        self.sim.queue_command(CommandEnvelope::new(
            owner,
            self.sim.session.tick() + 1,
            command,
        ));
    }

    fn tick(&mut self) {
        self.sim.fire_events.clear_for_test();
        self.before = self.sim.projectiles.iter().map(|(&id, _)| id).collect();
        let commands = self.sim.take_due_commands();
        self.sim
            .advance_tick(&commands, Some(&self.rules), Some(&self.grid), None, 67);
    }

    fn location(&self, id: u64) -> ProjectileCoord {
        let entity = self.sim.substrate.entities.get(id).unwrap();
        ProjectileCoord::new(
            i32::from(entity.position.rx()) * 256 + entity.position.sub_x().to_num::<i32>(),
            i32::from(entity.position.ry()) * 256 + entity.position.sub_y().to_num::<i32>(),
            crate::sim::movement::ground_pose::object_world_z_leptons(
                entity,
                self.sim.map.resolved_terrain.as_ref(),
            ),
        )
    }

    fn actor_state(&self, id: u64) -> String {
        let Some(actor) = self.sim.substrate.entities.get(id) else {
            return format!("{id}: retired");
        };
        format!(
            "{id}: location={:?}, health={}, mission={:?}, target={:?}, nav={:?}, moving={:?}, fraction={:?}, last_fire={}",
            self.location(id),
            actor.health.current(),
            actor.mission,
            actor.attack_target,
            actor.navigation.nav_com(),
            crate::sim::movement::motion_query::is_moving(actor),
            actor.foot_speed.applied_fraction(),
            self.sim
                .substrate
                .entities
                .last_fire_frame(actor.stable_id())
                .unwrap()
                .frame(),
        )
    }

    /// The first shell the firer launched this frame, if any. It has already
    /// taken its first AI step in the frame's tail, so it is recognised as
    /// new rather than by standing on its launch origin.
    fn launched_by(&self, firer: u64) -> Option<&crate::sim::projectile::Projectile> {
        self.sim
            .projectiles
            .iter()
            .map(|(_, projectile)| projectile)
            .find(|projectile| {
                projectile.source_id() == firer && !self.before.contains(&projectile.id())
            })
    }
}

/// A Rhino driving south past the Grizzly is led: the shell is launched at
/// where it will be, south of where it stands at the shot (`0x0070BCB0`'s lead
/// along its facing). Movement runs before combat in a frame, so the Rhino's
/// position after the frame is its position at the shot.
#[test]
fn a_moving_rhino_is_led() {
    let Some(mut duel) = Duel::new() else {
        return;
    };
    let grizzly = duel.spawn("MTNK", "Americans", 16, 16, 64);
    let rhino = duel.spawn("HTNK", "Russians", 20, 10, 128);
    duel.order(
        "Russians",
        Command::Move {
            entity_id: rhino,
            target_rx: 20,
            target_ry: 28,
        },
    );
    duel.order(
        "Americans",
        Command::Attack {
            attacker_id: grizzly,
            target_id: rhino,
        },
    );
    let mut moving_frames = 0;
    for _ in 0..240 {
        let moving = duel
            .sim
            .substrate
            .entities
            .get(rhino)
            .is_some_and(|entity| {
                crate::sim::movement::motion_query::is_moving(entity) == Some(true)
            });
        moving_frames += u32::from(moving);
        duel.tick();
        let Some(shell) = duel.launched_by(grizzly) else {
            continue;
        };
        if !moving {
            continue;
        }
        let target = duel.location(rhino);
        let [vx, vy, _] = shell
            .velocity()
            .native()
            .map(|bits| f64::from_bits(bits.bits()));
        // Where the launch heading crosses the Rhino's column, relative to
        // the Rhino: the lead, `ftol(d / (GetSpeed * 0.9) * Rhino speed)`.
        let crossing = shell.launch_origin().y as f64
            + vy / vx * (target.x - shell.launch_origin().x) as f64
            - target.y as f64;
        // About 230 here; the unled heading crosses within ~15 of the Rhino.
        assert!(
            crossing > 100.0,
            "the shell aims {crossing:.1} leptons south of the Rhino"
        );
        return;
    }
    panic!(
        "no shell was launched at the moving Rhino ({moving_frames} moving frames); {}; {}",
        duel.actor_state(grizzly),
        duel.actor_state(rhino),
    );
}

/// An `AreaFire=` weapon fires at the cell under its Unit firer, not at the
/// ordered target (`TechnoClass::FireAt 0x006FE140..0x006FE1D8`): a Chaos
/// Drone told to attack a GI two cells east releases its gas (PsychGasCreate,
/// CellSpread 3) around itself. A GI two cells west of the drone goes
/// berserk; one two cells beyond the target does not. The drone keeps the
/// target as its TarCom.
#[test]
fn a_chaos_drone_gasses_its_own_cell() {
    let Some(mut duel) = Duel::new() else {
        return;
    };
    let drone = duel.spawn("CAOS", "Russians", 16, 16, 64);
    let target = duel.spawn("E1", "Americans", 18, 16, 192);
    let near_drone = duel.spawn("E1", "Americans", 14, 16, 64);
    let past_target = duel.spawn("E1", "Americans", 20, 16, 192);
    duel.order(
        "Russians",
        Command::Attack {
            attacker_id: drone,
            target_id: target,
        },
    );
    let berserk = |duel: &Duel, id: u64| {
        duel.sim
            .substrate
            .entities
            .get(id)
            .is_some_and(|entity| entity.berserk.is_active())
    };
    for _ in 0..120 {
        duel.tick();
        let Some(shot) = duel
            .sim
            .fire_events
            .iter()
            .find(|event| event.attacker_id == drone)
        else {
            continue;
        };
        assert_eq!(
            shot.target,
            super::TargetKind::Cell(16, 16),
            "the gas is fired at the drone's own cell"
        );
        let actor = duel.sim.substrate.entities.get(drone).unwrap();
        assert_eq!(
            actor.attack_target.target(),
            Some(super::TargetKind::Entity(target)),
            "TarCom keeps the GI"
        );
        for _ in 0..4 {
            if berserk(&duel, near_drone) {
                break;
            }
            duel.tick();
        }
        assert!(
            berserk(&duel, near_drone),
            "the GI beside the drone is gassed"
        );
        assert!(
            !berserk(&duel, past_target),
            "the GI beyond the target, out of the drone's spread, is not"
        );
        return;
    }
    panic!(
        "the drone never fired; {}; {}",
        duel.actor_state(drone),
        duel.actor_state(target)
    );
}
