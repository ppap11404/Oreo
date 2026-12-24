//! Retail Prism bounce integration through FireAt and the live detonation
//! receiver. Original SpawnShrapnel46A310 precedes Apply_area_damage469A83;
//! every child is constructed/fired and its beam copied before either damage
//! callbacks or the next child. These tests do not emulate the native driver.

use super::{
    CombatEmit, TargetKind, build_attacker_snapshot, combat_weapon, world_fire, world_receiver,
};
use crate::rules::ruleset::RuleSet;
use crate::sim::projectile::{ProjectileDetonation, ProjectileDetonationReason, ProjectileTarget};
use crate::sim::world::intern_rule_type_ids;
use crate::sim::world::{FrameEffects, LifecycleOutput, LifecycleTestEvent, Simulation};

struct PrismScene {
    world: Simulation,
    rules: RuleSet,
    source: u64,
    victim: u64,
    neighbor: u64,
}

impl PrismScene {
    fn new(truck: bool, elite: bool) -> Option<Self> {
        Self::at(truck, elite, 7)
    }

    fn at(truck: bool, elite: bool, source_rx: u16) -> Option<Self> {
        let rules = crate::rules::retail_ini_fixture::retail_battle_rules()?.rules;
        // These stock children never read the absent native Bullet+130
        // WeaponType through RadLevel or Inviso FlakScatter. The general
        // null-weapon distinction is a separate unresolved Bullet path.
        for name in ["CometFragment", "SuperCometFragment"] {
            let weapon = rules.weapon(name).unwrap();
            assert_eq!(weapon.rad_level, 0);
            assert!(
                !rules
                    .projectile(weapon.projectile.as_deref().unwrap())
                    .unwrap()
                    .flak_scatter
            );
        }
        let mut world = crate::sim::arena_fixture::rival_arena(&rules, 31);
        intern_rule_type_ids(&mut world.interner, &rules);
        world.resolve_type_handles(&rules);
        let source = world
            .spawn_object("SREF", "Americans", source_rx, 16, 64, &rules)
            .unwrap();
        let victim = world
            .spawn_object(
                if truck { "DTRUCK" } else { "MTNK" },
                "Russians",
                16,
                16,
                0,
                &rules,
            )
            .unwrap();
        let neighbor = world
            .spawn_object("E1", "Russians", 17, 16, 0, &rules)
            .unwrap();
        world
            .spawn_object("E1", "Russians", 16, 17, 0, &rules)
            .unwrap();
        if truck {
            world
                .substrate
                .entities
                .get_mut(victim)
                .unwrap()
                .health
                .set_for_test(1);
        }
        if elite {
            world
                .substrate
                .entities
                .get_mut(source)
                .unwrap()
                .veterancy
                .set_elite();
        }
        world
            .assign_target_represented(
                source,
                Some(TargetKind::Entity(victim)),
                &rules,
                &mut FrameEffects::default(),
            )
            .unwrap();
        Some(Self {
            world,
            rules,
            source,
            victim,
            neighbor,
        })
    }

    fn launch(&mut self) -> u64 {
        self.launch_from(self.source, TargetKind::Entity(self.victim))
    }

    fn launch_from(&mut self, source: u64, target: TargetKind) -> u64 {
        self.world.session.set_binary_frame_for_test(100);
        let (target_coords, target_type_ref) = match target {
            TargetKind::Entity(id) => {
                let target = self.world.substrate.entities.get(id).unwrap();
                (
                    (
                        target.position.rx(),
                        target.position.ry(),
                        target.position.sub_x(),
                        target.position.sub_y(),
                    ),
                    target.type_ref(),
                )
            }
            TargetKind::Cell(rx, ry) => (
                (
                    rx,
                    ry,
                    crate::util::fixed_math::SimFixed::from_num(128),
                    crate::util::fixed_math::SimFixed::from_num(128),
                ),
                self.world.interner.intern(""),
            ),
        };
        let actor = self.world.substrate.entities.get(source).unwrap();
        let object = self
            .world
            .interner
            .object_type(actor.type_ref(), &self.rules)
            .unwrap();
        let selected = combat_weapon::resolve_weapon_index(
            &self.rules,
            actor,
            object,
            0,
            &self.world.substrate.entities,
            &self.world.interner,
        )
        .unwrap();
        let shot = world_fire::AdmittedFire {
            snap: build_attacker_snapshot(actor, target, None),
            obj: object,
            selected,
            target_coords,
            target_type_ref,
            is_garrison: false,
        };
        world_fire::emit_admitted_fire(
            &mut self.world,
            &self.rules,
            shot,
            100,
            &mut CombatEmit::default(),
            None,
            &mut FrameEffects::default(),
        )
        .expect("retail Comet launch")
    }

    fn admit_tree(&mut self, rx: u16, ry: u16) -> u64 {
        assert_eq!(
            crate::sim::terrain_spawn::construct_terrain_objects(
                &mut self.world,
                &[crate::map::overlay::TerrainObject {
                    rx,
                    ry,
                    name: "TREE01".into()
                }],
                &self.rules,
                false,
            ),
            1
        );
        self.world.terrain_objects.cell_index()[&(rx, ry)]
    }

    fn detonate(&mut self, parent: u64) {
        let bullet = self.world.projectiles.get(parent).unwrap();
        let impact = ProjectileDetonation {
            projectile_id: parent,
            source_id: bullet.source_id(),
            target: bullet.target(),
            impact: bullet.position(),
            payload: bullet.payload(),
            reason: ProjectileDetonationReason::ReachedTarget,
        };
        let mut run = world_receiver::ReceiverRun::default();
        world_receiver::commit_projectiles(&mut self.world, &mut run, &[impact], &self.rules, None);
        run.finish();
    }
}

#[test]
fn retail_comet_selects_a_terrain_head_and_copies_its_bounce_beam() {
    let Some(mut scene) = PrismScene::new(false, false) else {
        return;
    };
    // SpawnShrapnel46A4D7..46A509 accepts a houseless Terrain head. The
    // first CellSpread offset is (1,-1), before either existing E1 neighbor.
    // Use the map Terrain owner, including its real Cell/Display admission.
    let tree_id = scene.admit_tree(17, 15);
    let tree = &scene.world.terrain_objects.objects()[&tree_id];
    let tree_coord = tree.world_coord();
    let tree_health = tree.health();
    assert!(tree.is_live() && !tree.in_logic_vector());
    assert_eq!(tree_health, 200, "retail TREE01 uses TreeStrength");
    assert_eq!(
        scene
            .world
            .substrate
            .occupancy
            .cell_objects(
                17,
                15,
                crate::sim::movement::locomotor::MovementLayer::Ground,
                Some(tree_id),
            )
            .next(),
        Some(crate::sim::occupancy::CellObjectMember::Terrain(tree_id))
    );
    assert!(!scene.rules.warhead("CometWH").unwrap().wood);

    let parent = scene.launch();
    let origin = scene.world.projectiles.get(parent).unwrap().position();
    scene.world.lifecycle_outputs.clear_for_test();
    scene.detonate(parent);
    let mut children: Vec<_> = scene
        .world
        .projectiles
        .iter()
        .filter(|(id, _)| **id != parent)
        .map(|(_, child)| child)
        .collect();
    children.sort_by_key(|child| child.id());
    assert_eq!(
        children.len(),
        5,
        "the tree consumes one ordinary child slot"
    );
    assert_eq!(
        children[0].launch_target(),
        tree_coord,
        "first ring head must retain Terrain identity through child Fire"
    );
    assert_eq!(children[0].target(), ProjectileTarget::Terrain(tree_id));
    assert_eq!(
        children[0].position(),
        tree_coord,
        "stock Inviso child is placed at Terrain +58"
    );
    let beams: Vec<_> = scene
        .world
        .lifecycle_outputs
        .iter()
        .filter_map(|output| match output {
            LifecycleOutput::LaserCreated(birth) => Some(birth),
            _ => None,
        })
        .collect();
    assert_eq!(beams.len(), 5);
    assert_eq!(beams[0].from, origin);
    assert_eq!(beams[0].to, tree_coord, "first beam copies Terrain +A4");
    assert_eq!(
        scene.world.terrain_objects.objects()[&tree_id].health(),
        tree_health,
        "CometWH Wood=false does not damage the tree"
    );
}

#[test]
fn retail_comet_creates_each_bounce_beam_at_the_live_child_birth() {
    let Some(mut scene) = PrismScene::new(false, false) else {
        return;
    };
    let parent = scene.launch();
    let origin = scene.world.projectiles.get(parent).unwrap().position();
    scene.world.lifecycle_outputs.clear_for_test();
    scene.detonate(parent);
    let beams: Vec<_> = scene
        .world
        .lifecycle_outputs
        .iter()
        .filter_map(|output| match output {
            LifecycleOutput::LaserCreated(birth) => Some(birth),
            _ => None,
        })
        .collect();
    assert_eq!(
        beams.len(),
        5,
        "normal Comet creates five visible bounce beams"
    );
    assert_eq!(
        scene.world.projectiles.len(),
        6,
        "children are live before the detonation receiver returns"
    );
    for beam in beams {
        assert_eq!(beam.from, origin);
        assert_eq!(beam.width, 1);
        assert!(!beam.supported);
        assert_eq!(beam.duration, 15);
    }
}

#[test]
fn stock_truck_death_notifies_a_child_selected_before_parent_damage() {
    let Some(mut scene) = PrismScene::new(true, false) else {
        return;
    };
    let parent = scene.launch();
    scene.world.clear_lifecycle_test_events_for_test();
    scene.detonate(parent);
    assert!(
        !scene
            .world
            .substrate
            .entities
            .get(scene.neighbor)
            .unwrap()
            .lifecycle
            .object_alive(),
        "stock Demobomb callback kills the selected ring neighbor"
    );
    assert!(scene.world.lifecycle_test_events_for_test().iter().any(|event| matches!(event,
        LifecycleTestEvent::ProjectilePointerExpiredVisited { expired_id, projectile_id, projectile_resolvable: true, target: ProjectileTarget::Cell { rx: 17, ry: 16 }, .. }
            if *expired_id == scene.neighbor && *projectile_id != parent
    )), "an already-registered child receives the target's native expiry callback");
}

#[test]
fn building_bounce_places_child_at_get_coords_and_beam_at_target_offset() {
    let Some(mut scene) = PrismScene::new(false, false) else {
        return;
    };
    let terrain = scene.world.map.resolved_terrain.take();
    let yard = scene
        .world
        .spawn_object("GAYARD", "Russians", 18, 15, 0, &scene.rules)
        .unwrap();
    scene.world.map.resolved_terrain = terrain;
    let target = scene.world.substrate.entities.get(yard).unwrap();
    let center = crate::sim::movement::ground_pose::object_get_coords(
        target,
        scene.world.map.resolved_terrain.as_ref(),
    );
    let center = crate::sim::projectile::ProjectileCoord::new(center.x, center.y, center.z);
    let endpoint = super::fire_coord::effect_target_coordinate(
        &scene.world.substrate.entities,
        &scene.world.interner,
        &scene.world.terrain_objects,
        scene.world.map.resolved_terrain.as_ref(),
        &scene.world.map.shared_cell_dummy,
        &scene.rules,
        ProjectileTarget::Entity(yard),
    )
    .unwrap();
    assert_ne!(
        center, endpoint,
        "retail yard TargetCoordOffset exercises the different target virtuals"
    );
    let parent = scene.launch();
    scene.world.lifecycle_outputs.clear_for_test();
    scene.detonate(parent);
    let child = scene
        .world
        .projectiles
        .iter()
        .map(|(_, p)| p)
        .find(|p| p.target() == ProjectileTarget::Entity(yard))
        .expect("yard participates in the rings");
    assert_eq!(child.position(), center);
    assert_eq!(child.launch_target(), center);
    assert!(
        scene
            .world
            .lifecycle_outputs
            .iter()
            .any(|e| matches!(e,LifecycleOutput::LaserCreated(b) if b.to == endpoint))
    );
}
