use super::*;
use crate::rules::ini_parser::IniFile;
use crate::sim::command::{Command, CommandEnvelope};
use crate::sim::world::TickResult;

fn fixture(kind: &str, facing: u8, rot: u8, deploy_facing: u8) -> (Simulation, RuleSet, u64) {
    fixture_with_sound(kind, facing, rot, deploy_facing, None)
}

fn fixture_with_sound(
    kind: &str,
    facing: u8,
    rot: u8,
    deploy_facing: u8,
    sound: Option<&str>,
) -> (Simulation, RuleSet, u64) {
    let sound_line = sound.map_or(String::new(), |s| format!("DeploySound={s}\n"));
    let text = format!(
        "[InfantryTypes]\n[AircraftTypes]\n[VehicleTypes]\n0={kind}\n[BuildingTypes]\n0=YARD\n[{kind}]\nStrength=1000\nSpeed=5\nROT={rot}\nLocomotor={{4A582741-9839-11d1-B709-00A024DDAFD1}}\nDeploysInto=YARD\n{sound_line}[YARD]\nStrength=1000\nConstructionYard=yes\nDeployFacing={deploy_facing}\n[Unload]\nRate=0.016\n[Clear]\nBuildable=yes\n"
    );
    let rules = RuleSet::from_ini_with_fixed_art_for_test(
        &IniFile::from_str(&text),
        &IniFile::from_str("[YARD]\nFoundation=4x3\n"),
    )
    .unwrap();
    let mut sim = Simulation::new();
    crate::sim::arena_fixture::flat_ground(&mut sim, &rules);
    // No house AI/opponent defeat system in these command/locomotor fixtures.
    let id = sim
        .spawn_object(kind, "Americans", 20, 22, facing, &rules)
        .unwrap();
    (sim, rules, id)
}
#[test]
fn mcv_conversion_uses_the_editions_positional_sound_only_on_success() {
    use crate::rules::native_processing::RulesLayerStack;
    use crate::rules::sound_ini::SoundRegistry;
    use crate::sim::world::SimSoundEvent;

    let sounds = SoundRegistry::from_ini(&IniFile::from_str("[SoundList]\n0=DropCue\n1=SlamCue\n"));
    for (ra2, key, facing, expected) in [
        (true, "DropCue", 128, Some("DropCue")),
        (true, "Unknown", 128, None),
        (true, "DropCue", 0, None),
        (false, "DropCue", 128, Some("VehicleCue")),
    ] {
        crate::util::ra2_launch::set_override(ra2);
        let (mut sim, mut rules, id) = fixture_with_sound("AMCV", facing, 5, 4, Some("VehicleCue"));
        let mut layers = RulesLayerStack::new(IniFile::from_str(&format!(
            "[AudioVisual]\nBuildingDrop={key}\nBuildingSlam=SlamCue\n"
        )));
        layers.push(
            crate::rules::native_processing::RulesLayerKind::Scenario,
            IniFile::from_str("[AudioVisual]\nBuildingDrop=Unregistered\n"),
        );
        let processed = layers
            .process_with_fixed_art_and_sounds(&IniFile::empty(), &sounds)
            .unwrap();
        rules.bind_type_sound_references(&processed, &sounds);
        let unit = sim.entities().get(id).unwrap();
        let owner = unit.owner();
        let location = crate::sim::movement::ground_pose::object_location(
            unit,
            sim.map.resolved_terrain.as_ref(),
        );
        assert!(sim.deploy_mcv(id, &rules, None, &mut FrameEffects::default()));
        assert_eq!(yards(&sim), usize::from(facing == 128));
        let cues: Vec<_> = sim
            .sound_events()
            .iter()
            .filter_map(|event| match event {
                SimSoundEvent::VocAt {
                    sound_id,
                    audible_to,
                    rx,
                    ry,
                    sub_x,
                    sub_y,
                    world_z_leptons,
                } => {
                    assert!(ra2);
                    assert_eq!(*audible_to, Some([owner; 2]));
                    let coord = crate::sim::anim_class::AnimWorldCoord::from_cell_sub_z(
                        *rx, *ry, *sub_x, *sub_y, 0,
                    );
                    assert_eq!(
                        [coord.x, coord.y, *world_z_leptons],
                        [location.x, location.y, location.z]
                    );
                    Some(sound_id.name_in(&rules))
                }
                SimSoundEvent::EntityDeployed {
                    deploy_sound_id,
                    world,
                } => {
                    assert!(!ra2);
                    assert_eq!(*world, location.into());
                    Some(sim.interner.resolve(*deploy_sound_id))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            cues,
            expected.as_slice(),
            "ra2={ra2} key={key} facing={facing}"
        );
    }
    crate::util::ra2_launch::clear_override();
}

fn tick(sim: &mut Simulation, rules: &RuleSet, command: Option<Command>) -> TickResult {
    let cmds: Vec<_> = command
        .into_iter()
        .map(|cmd| {
            CommandEnvelope::new(
                sim.interner.get("Americans").unwrap(),
                sim.session.tick() + 1,
                cmd,
            )
        })
        .collect();
    let grid = sim.map.path_grid.clone();
    sim.advance_tick(&cmds, Some(rules), grid.as_deref(), None, 22)
}
fn yards(sim: &Simulation) -> usize {
    sim.substrate
        .entities
        .values()
        .filter(|e| !e.death.is_dying() && sim.interner.resolve(e.type_ref()) == "YARD")
        .count()
}

/// The yard an MCV deploys into in frame D builds up from its type's Buildup
/// control. The conversion removes the current Logic object; the compacting
/// cursor skips its appended yard that frame. Its first visit at D+1 promotes
/// Construction after the body; the first handler at D+2 begins the raw clock.

/// Phobos `IronCurtain.KeptOnDeploy` / `ForceShield.KeptOnDeploy`: a
/// converting MCV carries an active curtain when the type's key (else the
/// `[CombatDamage]` global) allows it. Force Shield's global default is
/// false and Iron Curtain's is true.
#[cfg(feature = "phobos")]
#[test]
fn deploy_carries_the_curtain_only_when_kept_on_deploy_allows_it() {
    use crate::sim::superweapon::invulnerability::{
        InvulnKind, apply_invulnerability, is_invulnerable,
    };

    let fixture = |vehicle_extra: &str, extra: &str| {
        let text = format!(
            "[InfantryTypes]\n[AircraftTypes]\n[VehicleTypes]\n0=MCV\n[BuildingTypes]\n0=YARD\n\
             [MCV]\nStrength=1000\nSpeed=5\nROT=5\n\
             Locomotor={{4A582741-9839-11d1-B709-00A024DDAFD1}}\nDeploysInto=YARD\n{vehicle_extra}\
             [YARD]\nStrength=1000\nConstructionYard=yes\nDeployFacing=0\n\
             [Unload]\nRate=0.016\n[Clear]\nBuildable=yes\n{extra}"
        );
        let rules = RuleSet::from_ini_with_fixed_art_for_test(
            &IniFile::from_str(&text),
            &IniFile::from_str("[YARD]\nFoundation=4x3\n"),
        )
        .unwrap();
        let mut sim = Simulation::new();
        crate::sim::arena_fixture::flat_ground(&mut sim, &rules);
        let id = sim
            .spawn_object("MCV", "Americans", 20, 22, 0, &rules)
            .unwrap();
        (sim, rules, id)
    };

    for (kind, vehicle_extra, combat_extra, carried) in [
        ("IronCurtain", "", "", true),
        (
            "IronCurtain",
            "",
            "[CombatDamage]\nIronCurtain.KeptOnDeploy=no\n",
            false,
        ),
        (
            "IronCurtain",
            "IronCurtain.KeptOnDeploy=yes\n",
            "[CombatDamage]\nIronCurtain.KeptOnDeploy=no\n",
            true,
        ),
        ("ForceShield", "", "", false),
        ("ForceShield", "ForceShield.KeptOnDeploy=yes\n", "", true),
    ] {
        let (mut sim, rules, id) = fixture(vehicle_extra, combat_extra);
        let kind = match kind {
            "IronCurtain" => InvulnKind::IronCurtain,
            _ => InvulnKind::ForceShield,
        };
        let frame = sim.session.binary_frame();
        apply_invulnerability(
            sim.substrate.entities.get_mut(id).unwrap(),
            frame,
            1000,
            kind,
        );
        assert!(is_invulnerable(
            sim.substrate
                .entities
                .get(id)
                .unwrap()
                .invulnerability
                .as_ref(),
            frame
        ));
        tick(&mut sim, &rules, Some(Command::DeployMcv { entity_id: id }));
        let mut yard = None;
        for _ in 0..200 {
            tick(&mut sim, &rules, None);
            yard = sim
                .substrate
                .entities
                .values()
                .find(|e| !e.death.is_dying() && e.category() == EntityCategory::Structure)
                .map(|e| e.stable_id());
            if yard.is_some() {
                break;
            }
        }
        let yard = yard.expect("the MCV converts");
        let carried_state = sim
            .substrate
            .entities
            .get(yard)
            .unwrap()
            .invulnerability
            .clone();
        assert_eq!(
            carried_state.is_some(),
            carried,
            "{kind:?} {vehicle_extra:?} {combat_extra:?}"
        );
        if let Some(state) = carried_state {
            assert_eq!(state.kind(), kind);
        }
    }
}

/// Original construction route rows pin the subsequent 29x1 completion.
#[test]
fn a_deployed_yard_completes_its_buildup_after_the_conversion_frame() {
    let (mut sim, mut rules, id) = fixture("SMCV", 0, 5, 4);
    rules.set_buildup_control_for_test("YARD", [0, 29, 1]);
    tick(&mut sim, &rules, Some(Command::DeployMcv { entity_id: id }));
    let mut converted = None;
    let mut completed = None;
    for _ in 0..200 {
        let frame = sim.session.binary_frame();
        tick(&mut sim, &rules, None);
        let yard = sim
            .substrate
            .entities
            .values()
            .find(|e| !e.death.is_dying() && e.category() == EntityCategory::Structure);
        if let Some(yard) = yard {
            converted.get_or_insert(frame);
            if !yard.building_up() {
                completed = Some(frame);
                break;
            }
        }
    }
    let converted = converted.expect("the MCV converts");
    assert_eq!(completed, Some(converted + 2 + 28));
}

#[test]
fn pending_turn_roundtrips_through_save_and_hashes_its_latches() {
    let (mut sim, rules, id) = fixture("AMCV", 0, 5, 4);
    tick(&mut sim, &rules, Some(Command::DeployMcv { entity_id: id }));
    tick(&mut sim, &rules, None);
    let hash = sim.state_hash();
    sim.substrate
        .entities
        .get_mut(id)
        .unwrap()
        .seldom
        .mcv_deploy_pending
        .set_for_test(false);
    assert_ne!(hash, sim.state_hash());
    sim.substrate
        .entities
        .get_mut(id)
        .unwrap()
        .seldom
        .mcv_deploy_pending
        .set_for_test(true);
    assert!(rules.object("AMCV").unwrap().move_sound.is_empty());
    let sound = sim.substrate.entities.move_sound(id).unwrap();
    assert!(!sound.is_active());
    assert_eq!(sound.countdown(), 3);
    let data = crate::sim::snapshot::GameSnapshot::save_validated(&sim, 1, 2, "pending MCV", 0);
    let mut restored = crate::sim::snapshot::GameSnapshot::load(&data).unwrap().sim;
    restored.restore_after_snapshot_load().unwrap();
    // A save carries no map: the load re-installs the scenario's cells.
    crate::sim::arena_fixture::flat_ground(&mut restored, &rules);
    // Retail's save reader deliberately reinitializes Scenario RNG. Align the
    // control run to that documented load contract before comparing continuation.
    sim.scenario_rng = crate::sim::rng::SimRng::new(0);
    let loaded_sound = restored.substrate.entities.move_sound(id).unwrap();
    assert!(!loaded_sound.is_active());
    assert_eq!(loaded_sound.countdown(), 0);
    // The turn refreshed Foot+540 despite the empty MoveSound vector.
    // FootLoad4DB60D..4DB624 resets it; align that one load transition too,
    // without reloading the control's deployment/facing/mission authority.
    sim.substrate.restore_move_sound_state_after_load(id);
    assert_eq!(sim.state_hash(), restored.state_hash());
    for _ in 0..80 {
        let a = tick(&mut sim, &rules, None);
        let b = tick(&mut restored, &rules, None);
        assert_eq!(a.spawned_entities, b.spawned_entities);
        assert_eq!(sim.state_hash(), restored.state_hash());
    }
    assert_eq!(yards(&restored), 1);
}
/// Event9's4C77C7 query must not find a factory after its Mark removal just
/// because the retained entity still has its old foundation/position.
#[test]
fn cell_building_query_deploy_ignores_a_stored_unmarked_factory() {
    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
        return;
    };
    let rules = retail.rules;
    assert!(rules.object("GAWEAP").unwrap().weapons_factory);
    let mut sim = Simulation::new();
    crate::sim::arena_fixture::flat_ground(&mut sim, &rules);
    let factory = sim
        .spawn_object("GAWEAP", "Americans", 20, 20, 0, &rules)
        .unwrap();
    assert!(sim.unmark_entity_remove(factory, crate::sim::world::UninitContext::new(&rules)));
    let mcv = sim
        .spawn_object("AMCV", "Americans", 21, 21, 0, &rules)
        .unwrap();
    assert!(crate::sim::deploy::issue_order(
        &mut sim,
        mcv,
        &rules,
        &mut crate::sim::world::FrameEffects::default()
    ));
    assert_eq!(
        sim.entities().get(mcv).unwrap().mission.queued().known(),
        Some(MissionType::Unload)
    );
}
