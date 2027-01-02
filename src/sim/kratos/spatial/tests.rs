//! Compare the actual effect decisions and their ordered inputs with the
//! previous stable full scan. No external map, rules pack or renderer needed.

use super::*;
use crate::rules::ini_parser::IniFile;
use crate::sim::arena_fixture::{clear_ground_ini, rival_arena};
use crate::sim::projectile::{
    ProjectileCollisionPolicy, ProjectilePayload, ProjectileSpawn, ProjectileTrajectory,
    ProjectileVelocity, ProjectileVisualState, TargetExpiryPolicy,
};
use crate::sim::spatial::observation::{Sample, measure, report};

const SHOT: u64 = 8_000;
const FAR: [i32; 2] = [6_144, 6_144];

struct Scene {
    sim: Simulation,
    rules: RuleSet,
    command: Command,
    effect: Effect,
}

impl Scene {
    fn new(total: usize) -> Self {
        let rules = RuleSet::from_ini_with_fixed_art_for_test(
            &clear_ground_ini("[VehicleTypes]\n0=PROBE\n[PROBE]\nStrength=100\n"),
            &IniFile::from_str(""),
        )
        .unwrap();
        let mut sim = rival_arena(&rules, 7);
        let owner = sim.interner.intern("Americans");
        let enemy = sim.interner.intern("Russians");
        let unit = sim.interner.intern("PROBE");
        // Put the caster between cells. Its real centre differs from the
        // command cell centre used by the projectile query.
        assert!((8..SHOT as usize).contains(&total));
        for id in (1..=8u64).rev().chain(9..=total as u64) {
            let xy = match id {
                1 | 5 | 8 => [2047, 2048],
                2 => [2303, 2049],
                3 => [1791, 2048],
                4 => [2304, 2048],
                6 | 7 => [2047, 2049],
                _ => FAR,
            };
            let class = match id {
                7 => EntityCategory::Aircraft,
                8 => EntityCategory::Structure,
                _ => EntityCategory::Unit,
            };
            let mut actor =
                GameEntity::test_default_of_category(id, "PROBE", "Russians", 7, 8, class);
            actor.set_owner_for_test(if matches!(id, 1 | 5) { owner } else { enemy });
            actor.set_type_ref_for_test(unit);
            actor.lifecycle.set_in_limbo_for_test(id == 6);
            actor.position.put_world_xy(xy);
            if id == 7 {
                actor.position.put_z(4096);
            }
            if id == 3 {
                actor.set_on_bridge(true);
            }
            sim.substrate.entities.insert(actor);
        }
        Self {
            sim,
            rules,
            command: Command {
                id: 1,
                owner,
                cell: (7, 8),
                target: None,
                source: 1,
                initial: 1,
                serial: 7,
                definition: 0,
                effect: 0,
                operation: op::AREA_ATTACH,
                values: [0; 10],
                frame: 0,
                child: 0,
                previous: None,
                depth: 0,
                age: 0,
            },
            effect: Effect {
                kind: BROADCAST,
                range: [0, 256],
                filter: Filter {
                    houses: [false, false, true, false],
                    classes: [true; 4],
                    airborne: true,
                    techno: true,
                    projectile: true,
                    ..Filter::default()
                },
                ..Effect::default()
            },
        }
    }

    fn rounds(&mut self, total: usize) {
        let [x, y] = center(self.command.cell);
        let wh = self.sim.interner.intern("WH");
        let kind = self.sim.interner.intern("ROUND");
        for offset in 0..total as u64 {
            let [at_x, at_y] = match offset {
                0 => [x + 256, y + 1],
                1 => [x - 256, y],
                2 => [x, y],
                3 => [x + 257, y],
                _ => FAR,
            };
            let destination = if offset == 2 { 5 } else { 1 };
            let shot = ProjectileSpawn {
                native_unique_id: 0,
                line_trail: None,
                flat: false,
                source_id: 2,
                origin: ProjectileCoord::new(at_x, at_y, 9000),
                target: ProjectileTarget::Entity(destination),
                initial_target_position: ProjectileCoord::new(x, y, 0),
                payload: ProjectilePayload::new(40, wh, Some(kind), false),
                speed_leptons_per_frame: 64,
                velocity: ProjectileVelocity::new(64, 0, 0),
                trajectory: ProjectileTrajectory::Straight,
                guidance: None,
                visual: ProjectileVisualState::new(0, 0, 0),
                arm_frames: 0,
                fuse_frames: None,
                ranged_fuse: false,
                tracks_target: true,
                target_expiry: TargetExpiryPolicy::DetonateAtLastKnown,
                collision: ProjectileCollisionPolicy::NONE,
            };
            self.sim.projectiles.spawn(SHOT + offset, shot);
        }
    }

    fn visit<T>(&mut self, run: impl FnOnce(&mut Apply<'_, '_>, Command, &Effect) -> T) -> T {
        let mut effects = FrameEffects::default();
        run(
            &mut Apply {
                sim: &mut self.sim,
                rules: &self.rules,
                overlays: None,
                effects: &mut effects,
            },
            self.command,
            &self.effect,
        )
    }

    fn units(&mut self) -> Vec<(i32, u64)> {
        self.visit(|a, c, e| a.targets(c, e))
    }

    fn incoming(&mut self) -> Vec<(i32, u64, u64, ProjectileCoord)> {
        self.visit(|a, c, e| a.projectile_targets(c, e))
    }

    fn compare<T: std::fmt::Debug + PartialEq>(
        &mut self,
        read: fn(&mut Self) -> T,
        usage: SpatialUse,
    ) -> (T, Sample) {
        let state = self.sim.rng_state();
        let (expected, full) = measure(true, || read(self));
        let (actual, mut local) = measure(false, || read(self));
        assert_eq!(actual, expected);
        assert_eq!(self.sim.rng_state(), state);
        assert_eq!(full.len(), 1);
        assert_eq!(local.len(), 1);
        let observed = local.pop().unwrap();
        assert_eq!(observed.usage, usage);
        if !observed.fallback && self.command.id < SHOT {
            assert!(observed.candidates < full[0].candidates);
        }
        (actual, observed)
    }
}

#[test]
fn spatial_fields_match_full_order_after_move_capture_and_dense_fallback() {
    let mut scene = Scene::new(256);
    let expected = [(0, 8), (1, 7), (256, 2), (256, 3)];
    for (kind, action) in [
        (BROADCAST, op::AREA_ATTACH),
        (ATTACK_BEACON, op::ATTRACT),
        (BLACK_HOLE, op::PULL),
    ] {
        scene.command.operation = action;
        scene.effect.kind = kind;
        let (hits, probe) = scene.compare(Scene::units, SpatialUse::Field);
        assert_eq!(hits, expected, "integer sqrt includes (256, 1)");
        assert!(!probe.fallback);
        assert_eq!(probe.candidates, 8);
        assert_eq!(probe.updates, if kind == BROADCAST { 256 } else { 0 });
    }
    scene
        .sim
        .substrate
        .entities
        .get_mut(9)
        .unwrap()
        .position
        .put_world_xy([2048, 2048]);
    scene
        .sim
        .substrate
        .entities
        .change_owner(2, scene.command.owner);
    scene.effect.filter.airborne = false;
    let (hits, probe) = scene.compare(Scene::units, SpatialUse::Field);
    assert_eq!(hits, [(0, 8), (1, 9), (256, 3)]);
    assert_eq!(
        probe.updates, 1,
        "a capture without motion cannot move a bucket"
    );
    scene.effect.range = [2, 256];
    assert_eq!(scene.compare(Scene::units, SpatialUse::Field).0, [(256, 3)]);
    // Reading twice between ticks must observe both moves, including an
    // excursion through the negative-coordinate bucket at the map edge.
    for (id, xy) in [(1, [0, 0]), (3, [-256, -1]), (8, [-257, 0])] {
        scene
            .sim
            .substrate
            .entities
            .get_mut(id)
            .unwrap()
            .position
            .put_world_xy(xy);
    }
    assert_eq!(scene.compare(Scene::units, SpatialUse::Field).0, [(256, 3)]);
    for radius in [-1, i32::MAX] {
        scene.effect.range = [0, radius];
        let (hits, probe) = scene.compare(Scene::units, SpatialUse::Field);
        assert!(probe.fallback && hits.len() > 200);
    }
    for id in 10..200 {
        scene
            .sim
            .substrate
            .entities
            .get_mut(id)
            .unwrap()
            .position
            .put_world_xy([1, 0]);
    }
    scene.effect.range = [0, 256];
    let (hits, probe) = scene.compare(Scene::units, SpatialUse::Field);
    assert!(probe.fallback && hits.len() > 180);
    assert_eq!(probe.candidates, 256);
}

#[test]
fn spatial_field_uses_cell_centre_when_the_source_is_absent() {
    for total in [8, 256] {
        let mut scene = Scene::new(total);
        scene.command.id = 700;
        let (hits, sample) = scene.compare(Scene::units, SpatialUse::Field);
        assert_eq!(hits, [(179, 7), (180, 8), (181, 3)]);
        assert_eq!(sample.fallback, total == 8);
    }
}

#[test]
fn spatial_interception_tracks_committed_rounds_and_preserves_direct_targeting() {
    let mut scene = Scene::new(256);
    scene.rounds(256);
    scene.command.operation = op::INTERCEPT;
    let (rounds, probe) = scene.compare(Scene::incoming, SpatialUse::Projectile);
    assert_eq!(
        rounds.iter().map(|s| (s.0, s.1)).collect::<Vec<_>>(),
        [(256, SHOT), (256, SHOT + 1)]
    );
    assert_eq!(
        (probe.candidates, probe.updates, probe.fallback),
        (4, 256, false)
    );
    let [x, y] = center(scene.command.cell);
    let mut moving = scene.sim.projectiles.get(SHOT + 4).unwrap().clone();
    moving.set_position_for_test(ProjectileCoord::new(x + 1, y, 6000));
    assert_eq!(
        scene.incoming(),
        rounds,
        "an intent must not publish motion"
    );
    scene.sim.projectiles.commit_pure_flight(SHOT + 4, moving);
    let (after, probe) = scene.compare(Scene::incoming, SpatialUse::Projectile);
    assert_eq!(after.len(), 3);
    assert_eq!((after[0].0, after[0].1), (1, SHOT + 4));
    assert_eq!(probe.updates, 1);
    scene.effect.args[2] = 1;
    assert_eq!(
        scene.compare(Scene::incoming, SpatialUse::Projectile).0[0].1,
        SHOT + 2
    );
    // A re-fired round keeps its position but may change source between queries.
    scene.sim.projectiles.set_owner(SHOT + 2, 1);
    let (turned, probe) = scene.compare(Scene::incoming, SpatialUse::Projectile);
    assert_eq!(turned, after);
    assert_eq!(probe.updates, 0);
    scene.command.operation = op::PULL;
    scene.command.id = SHOT + 5;
    let (direct, probe) = scene.compare(Scene::incoming, SpatialUse::Projectile);
    assert_eq!(direct.len(), 1);
    assert_eq!(direct[0].1, SHOT + 5);
    assert!(direct[0].0 > 256);
    assert_eq!((probe.candidates, probe.fallback), (1, false));
}

#[test]
fn spatial_deflection_reselects_the_same_target_and_honours_the_same_cooldown() {
    fn run(reference: bool) -> Vec<(u64, ProjectileTarget, ProjectileCoord)> {
        let mut scene = Scene::new(256);
        scene.rounds(256);
        scene.command.operation = op::DEFLECT;
        scene.command.values[1] = 3;
        scene.effect.args[3] = ONE;
        let state = scene.sim.rng_state();
        let (after, probes) = measure(reference, || {
            scene.visit(|a, c, e| a.projectiles(c, e));
            assert!(scene.incoming().is_empty());
            scene
                .sim
                .projectiles
                .iter()
                .map(|(&id, p)| (id, p.target(), p.last_target_position()))
                .collect::<Vec<_>>()
        });
        assert_eq!(scene.sim.rng_state(), state);
        assert!(probes.iter().any(|p| p.usage == SpatialUse::Field));
        assert!(
            after
                .iter()
                .take(3)
                .all(|(_, target, _)| matches!(target, ProjectileTarget::Entity(2 | 3 | 7 | 8)))
        );
        after
    }
    assert_eq!(run(true), run(false));
}

#[test]
#[ignore = "measure sparse radius queries and committed motion separately from cold builds"]
fn measure_spatial_gameplay_queries() {
    const TICKS: usize = 128;
    let mut scene = Scene::new(2048);
    scene.rounds(2048);
    let run_tick = |scene: &mut Scene, tick: usize| {
        let pos = if tick % 2 == 0 { [1920, 2176] } else { FAR };
        scene
            .sim
            .substrate
            .entities
            .get_mut(10)
            .unwrap()
            .position
            .put_world_xy(pos);
        let mut round = scene.sim.projectiles.get(SHOT + 4).unwrap().clone();
        round.set_position_for_test(ProjectileCoord::new(pos[0], pos[1], 0));
        scene.sim.projectiles.commit_pure_flight(SHOT + 4, round);
        (scene.units(), scene.incoming())
    };
    let (_, cold) = measure(false, || run_tick(&mut scene, 0));
    report("cold", &cold, 1);
    let (indexed, warm) = measure(false, || {
        (1..=TICKS)
            .map(|tick| run_tick(&mut scene, tick))
            .collect::<Vec<_>>()
    });
    let (expected, full) = measure(true, || {
        (1..=TICKS)
            .map(|tick| run_tick(&mut scene, tick))
            .collect::<Vec<_>>()
    });
    assert_eq!(indexed, expected);
    assert!(
        warm.iter()
            .all(|p| p.candidates <= 9 && !p.fallback && p.updates == 1)
    );
    assert!(full.iter().all(|p| p.candidates == 2048 && p.fallback));
    report("hot", &warm, TICKS);
    report("full", &full, TICKS);
}
