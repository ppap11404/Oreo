use super::*;
use crate::map::entities::EntityCategory;
use crate::rules::art_data::ArtRegistry;
use crate::rules::ini_parser::IniFile;
use crate::sim::anim_class::damage_fire::update_building_damage_fire;
use crate::sim::anim_class::lifecycle::anim_absolute_coord;
use crate::sim::anim_class::lifecycle::anim_pointer_expired;
use crate::sim::anim_class::lifecycle::destroy_anim;
use crate::sim::anim_class::lifecycle::destroy_anim_with_context;
use crate::sim::anim_class::lifecycle::detach_anim_from_owner;
use crate::sim::anim_class::lifecycle::presentation_anims;
use crate::sim::anim_class::lifecycle::scalar_delete_anim;
use crate::sim::anim_class::lifecycle::set_anim_owner_object;
#[cfg(any(test, feature = "test-support"))]
use crate::sim::anim_class::spawn::spawn_anim_object;
use crate::sim::anim_class::spawn::spawn_combat_explosion_anim;
use crate::sim::anim_class::store::present_effect_anims;
use crate::sim::combat::Health;
use crate::sim::game_entity::GameEntity;
use crate::sim::world::picture_draw_order;
use crate::sim::world::rebuild_logic_membership;
#[cfg(any(test, feature = "test-support"))]
use crate::sim::world::resubmit_entity_display_for_test;
use crate::sim::world::retain_process_state_for_load;
use crate::sim::world::rng_state;
#[path = "make_infantry_tests.rs"]
mod make_infantry;
#[path = "owner_attachment_tests.rs"]
mod owner_attachment;

/// Phobos' `AnimClass_AI_Early @ 0x423B95` replacement of the stock
/// `HideIfNoOre` test: the anim's cell `Get_Tiberium_Value @ 0x00485020`
/// hides it at or below `abs(HideIfNoOre.Threshold=)`, not only at zero.
#[test]
#[cfg(feature = "phobos")]
fn hide_if_no_ore_threshold_moves_the_value_cut_off() {
    use crate::sim::overlay_grid::OverlayGrid;
    use crate::sim::world::Simulation;

    let ini = IniFile::from_str(&format!(
        "[InfantryTypes]\n[VehicleTypes]\n[AircraftTypes]\n[BuildingTypes]\n{}",
        crate::sim::tiberium::test_support::tiberium_rules_text(),
    ));
    let mut rules = RuleSet::from_ini(&ini).expect("twinkle rules");
    let mut art = ArtRegistry::from_ini(&IniFile::from_str(
        "[TWNK1]\nLoopCount=-1\nDetailLevel=2\nHideIfNoOre=true\n\
         HideIfNoOre.Threshold=-60\nRate=450\n",
    ));
    art.bind_anim_frame_count_for_test("TWNK1", 8);
    rules.replace_art_registry_for_test(art);
    let overlays = crate::rules::overlay_types::OverlayTypeRegistry::from_ini(&ini, None);

    let hidden_over = |density: u8| {
        let mut sim = Simulation::new();
        sim.session.set_map_width_for_test(16);
        sim.session.set_map_height_for_test(16);
        let mut grid = OverlayGrid::new(16, 16);
        grid.place_overlay(8, 8, overlays.id_for_name("TIB01").unwrap(), density);
        *sim.overlay_grid_mut_for_test() = Some(grid);
        let type_id = sim.interner.intern("TWNK1");
        let id = spawn_anim_at_world(
            sim.object_placement_scope_depth(),
            &mut sim.substrate,
            &mut sim.interner,
            &mut sim.terrain_objects,
            &sim.ore_growth_config,
            &mut sim.ore_growth_state,
            &sim.session,
            &mut sim.scenario_rng,
            &mut sim.native_unique_ids,
            &mut sim.lifecycle_test_events,
            &mut sim.sound_events,
            &mut sim.projectiles,
            &mut sim.waves,
            &mut sim.map.resolved_terrain,
            &sim.map.shared_cell_dummy,
            &mut sim.map.overlay_grid,
            &mut sim.map.smudge_grid,
            &mut sim.dirty_cells,
            &mut sim.alpha_shapes,
            &rules,
            AnimClassSpawnDescriptor {
                loop_count: -1,
                ..runtime_descriptor(type_id, 0)
            },
            AnimWorldCoord {
                x: 8 * 256 + 128,
                y: 8 * 256 + 128,
                z: 0,
            },
        )
        .expect("the twinkle constructs");
        sim.visit_anim(
            id,
            &rules,
            Some(&overlays),
            &mut crate::sim::world::FrameEffects::default(),
        )
        .unwrap();
        sim.anim(id)
            .expect("the looping twinkle survives its visit")
            .draw_runtime
            .hidden
    };

    // `TiberiumClass::Value` times `OverlayData + 1`, so 50 against the
    // threshold's 60 and 125 over it.
    assert!(hidden_over(1), "50 <= abs(-60) hides the twinkle");
    assert!(!hidden_over(4), "125 > 60 leaves it drawing");
}

#[test]
fn building_uninit_expires_attached_fires_then_limbo_uninits_them_and_survives_save() {
    let (mut sim, rules, building_id) = damage_fire_fixture(false);
    sim.substrate
        .entities
        .get_mut(building_id)
        .unwrap()
        .health
        .set_for_test(50);
    update_building_damage_fire(
        sim.object_placement_scope_depth(),
        &mut sim.substrate,
        &mut sim.interner,
        &sim.building_upgrade_art_names,
        &mut sim.terrain_objects,
        &sim.ore_growth_config,
        &mut sim.ore_growth_state,
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.native_unique_ids,
        &mut sim.fog,
        &mut sim.lifecycle_test_events,
        &mut sim.sound_events,
        &mut sim.projectiles,
        &mut sim.waves,
        &mut sim.expiry_listeners,
        &mut sim.map.resolved_terrain,
        &sim.map.shared_cell_dummy,
        &mut sim.map.overlay_grid,
        &mut sim.map.smudge_grid,
        &mut sim.dirty_cells,
        &sim.power_states,
        &mut sim.alpha_shapes,
        building_id,
        &rules,
    );
    let ids = sim
        .entities()
        .get(building_id)
        .unwrap()
        .damage_fires
        .anim_ids;
    // This is the explicit attached-owner expiry control, as in the
    // native eight-slot corpus. The ordinary fire producer leavesCC0.
    for id in ids.into_iter().flatten() {
        set_anim_owner_object(
            &mut sim.substrate,
            &sim.interner,
            &mut sim.terrain_objects,
            sim.map.resolved_terrain.as_ref(),
            id,
            Some(building_id),
            &rules,
        );
    }
    let coords: Vec<_> = ids
        .iter()
        .flatten()
        .map(|id| (*id, sim.anim(*id).unwrap().world_coord))
        .collect();
    sim.sound_events.clear_for_test();
    sim.uninit_with_rules(building_id, &rules);
    // ObjectUnInit5F6616 expires the owner first (Anim425150: owner
    // cleared, +19B set), then its Limbo call reaches Building Limbo
    // 4458E4, which UnInits each fire (Release4255D5) and nulls its slot
    // before TechnoLimbo6F6C6B releases the empty4A4 handle.
    assert!(matches!(
        sim.sound_events.as_slice().last(),
        Some(SimSoundEvent::GattlingLoopRelease { owner })
            if *owner == crate::sim::combat::gattling::gattling_sound_owner(building_id)
    ));
    assert!(
        sim.entities()
            .get(building_id)
            .unwrap()
            .damage_fires
            .anim_ids
            .iter()
            .all(Option::is_none)
    );
    for (id, coord) in &coords {
        let anim = sim.anim(*id).unwrap();
        assert_eq!(anim.world_coord, *coord);
        assert_eq!(anim.owner_entity, None);
        assert!(anim.runtime.inactive);
        assert_eq!(anim.damage_fire_slot, None);
        assert!(sim.substrate.pending_delete.contains_object(id));
        assert_eq!(sim.substrate.display.layer_of(*id), None);
        assert!(sim.sound_events.iter().any(|event| matches!(event,
            SimSoundEvent::ObjectSoundReleased { owner } if *owner == *id)));
    }
    sim.scenario_rng = crate::sim::rng::SimRng::new(0);
    let hash = sim.state_hash();
    let bytes = crate::sim::snapshot::GameSnapshot::save(&sim, 0, 0, "building-expiry", 0);
    sim = crate::sim::snapshot::GameSnapshot::load(&bytes)
        .unwrap()
        .sim;
    sim.restore_after_snapshot_load().unwrap();
    assert_eq!(sim.state_hash(), hash);
    sim.process_pending_delete();
    assert!(sim.entities().get(building_id).is_none());
    for (id, _) in coords {
        assert!(sim.anim(id).is_none());
    }
}

fn damage_fire_fixture(can_be_occupied: bool) -> (Simulation, RuleSet, u64) {
    damage_fire_fixture_with_strength(can_be_occupied, 100)
}

fn damage_fire_fixture_with_strength(
    can_be_occupied: bool,
    strength: i32,
) -> (Simulation, RuleSet, u64) {
    damage_fire_fixture_with_offsets(
        can_be_occupied,
        strength,
        "DamageFireOffset0=-24,-1\nDamageFireOffset1=64,36\n",
    )
}

/// `offsets` are TESTART's `DamageFireOffsetN=` lines.
fn damage_fire_fixture_with_offsets(
    can_be_occupied: bool,
    strength: i32,
    offsets: &str,
) -> (Simulation, RuleSet, u64) {
    let rules_ini = IniFile::from_str(&format!(
        "[BuildingTypes]\n0=TESTBLD\n\n\
         [TESTBLD]\nStrength={strength}\nImage=TESTART\nCanBeOccupied={}\n\n\
         [General]\nDamageFireTypes=FIRE01,FIRE02,FIRE03\n\n\
         [AudioVisual]\nConditionYellow=50%\nConditionRed=25%\n",
        if can_be_occupied { "yes" } else { "no" },
    ));
    let art_ini = IniFile::from_str(&format!(
        "[TESTART]\nFoundation=4x4\n{offsets}\n\
         [FIRE01]\nRate=450\nLoopCount=-1\nStartSound=BuildingFireBig\n\n\
         [FIRE02]\nRate=450\nLoopCount=-1\nStartSound=BuildingFireMed\n\n\
         [FIRE03]\nRate=450\nLoopCount=-1\nStartSound=BuildingFireSmall\n",
    ));
    let mut rules = RuleSet::from_ini_with_fixed_art_for_test(&rules_ini, &art_ini)
        .expect("damage-fire rules and ART");
    let mut art = ArtRegistry::from_ini(&art_ini);
    art.bind_anim_frame_count_for_test("FIRE01", 30);
    art.bind_anim_frame_count_for_test("FIRE02", 64);
    art.bind_anim_frame_count_for_test("FIRE03", 30);
    rules.install_art_fixture(art);

    let mut sim = Simulation::new();
    let owner = sim.interner.intern("A");
    let type_ref = sim.interner.intern("TESTBLD");
    for name in ["FIRE01", "FIRE02", "FIRE03"] {
        sim.interner.intern(name);
    }
    let id = sim.substrate.allocate_stable_id();
    let mut building = GameEntity::new_at_frame_zero_for_test(
        id,
        10,
        10,
        0,
        0,
        owner,
        Health::new(100),
        type_ref,
        EntityCategory::Structure,
        0,
        5,
        false,
    );
    building
        .seldom
        .type_facts
        .set_foundation_for_test("4x4".to_string().into());
    sim.substrate.entities.insert(building);
    sim.reveal(id);
    (sim, rules, id)
}

/// Each `art_text` section is an AnimType, so the ordered Rules processor
/// reads its fixed-ART Type references (`Next=`, `TrailerAnim=`, ...) as
/// in production.
fn runtime_rules(art_text: &str, frame_counts: &[(&str, i32)]) -> RuleSet {
    let art_ini = IniFile::from_str(art_text);
    let animations: String = art_ini
        .section_names()
        .iter()
        .enumerate()
        .map(|(index, name)| format!("{index}={name}\n"))
        .collect();
    // SOUNDMD knows every sound the art names.
    let sounds: Vec<&str> = art_ini
        .section_names()
        .iter()
        .filter_map(|name| art_ini.section(name))
        .flat_map(|section| {
            ["StartSound", "Report", "StopSound"].map(|key| section.get_for_test(key))
        })
        .flatten()
        .collect();
    let mut rules = RuleSet::from_ini_with_fixed_art_and_sounds_for_test(
        &IniFile::from_str(&format!(
            "[General]\nDamageFireTypes=\n\n[AudioVisual]\nConditionYellow=50%\nConditionRed=25%\n\n\
             [Animations]\n{animations}"
        )),
        &art_ini,
        &sounds,
    )
    .unwrap();
    let mut art = ArtRegistry::from_ini(&art_ini);
    for &(name, frames) in frame_counts {
        art.bind_anim_frame_count_for_test(name, frames);
    }
    rules.install_art_fixture(art);
    rules
}

fn runtime_descriptor(type_name: InternedId, delay: u16) -> AnimClassSpawnDescriptor {
    AnimClassSpawnDescriptor {
        type_name,
        rx: 0,
        ry: 0,
        sub_x: crate::util::fixed_math::SIM_ZERO,
        sub_y: crate::util::fixed_math::SIM_ZERO,
        z: 0,
        delay,
        loop_count: 1,
        draw_flags: TRAILER_DRAW_FLAGS,
        z_adjust: 0,
        reverse: false,
        use_cell_drawer: false,
        terrain_attached: false,
        draw_runtime: AnimDrawRuntime::default(),
        owner: None,
    }
}

/// A presentation anim draws where gamemd's Display would hold it as an
/// ordinary anim: on Ground by its GetYSort key (Anim422BC0, inserted
/// by Ground551A90) among the members, not after all of them.
#[test]
fn a_ground_presentation_anim_sorts_among_the_ground_members() {
    use crate::sim::world::display_layers::DisplayLayer;
    let rules = runtime_rules("[PUFF]\nEnd=8\nLayer=Ground\n", &[("PUFF", 8)]);
    let zero = crate::util::fixed_math::SIM_ZERO;
    let mut sim = Simulation::new();
    present_effect_anims(&mut sim.effect_anims);
    let type_id = sim.interner.intern("PUFF");
    let near = spawn_combat_explosion_anim(
        sim.object_placement_scope_depth(),
        &mut sim.substrate,
        &mut sim.interner,
        &mut sim.terrain_objects,
        &sim.ore_growth_config,
        &mut sim.ore_growth_state,
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.native_unique_ids,
        &mut sim.lifecycle_test_events,
        &mut sim.sound_events,
        &mut sim.projectiles,
        &mut sim.waves,
        &sim.houses,
        &sim.effect_anims,
        &mut sim.map.resolved_terrain,
        &sim.map.shared_cell_dummy,
        &mut sim.map.overlay_grid,
        &mut sim.map.smudge_grid,
        &mut sim.dirty_cells,
        &mut sim.alpha_shapes,
        &rules,
        type_id,
        1,
        1,
        zero,
        zero,
        0,
        0,
    )
    .unwrap();
    let far = spawn_combat_explosion_anim(
        sim.object_placement_scope_depth(),
        &mut sim.substrate,
        &mut sim.interner,
        &mut sim.terrain_objects,
        &sim.ore_growth_config,
        &mut sim.ore_growth_state,
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.native_unique_ids,
        &mut sim.lifecycle_test_events,
        &mut sim.sound_events,
        &mut sim.projectiles,
        &mut sim.waves,
        &sim.houses,
        &sim.effect_anims,
        &mut sim.map.resolved_terrain,
        &sim.map.shared_cell_dummy,
        &mut sim.map.overlay_grid,
        &mut sim.map.smudge_grid,
        &mut sim.dirty_cells,
        &mut sim.alpha_shapes,
        &rules,
        type_id,
        10,
        10,
        zero,
        zero,
        0,
        0,
    )
    .unwrap();
    // X+Y 2000 lies between the kept anims' cells 1,1 and 10,10.
    let point = crate::sim::projectile::ProjectileCoord::new(1000, 1000, 0);
    let packet = crate::sim::combat::detonation_anim::placed_effect(type_id, point);
    crate::sim::world::damage_consequences::admit_explosion_effect(
        sim.object_placement_scope_depth(),
        &mut sim.substrate,
        &mut sim.interner,
        &mut sim.terrain_objects,
        &sim.ore_growth_config,
        &mut sim.ore_growth_state,
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.native_unique_ids,
        &mut sim.lifecycle_test_events,
        &mut sim.sound_events,
        &mut sim.projectiles,
        &mut sim.waves,
        &mut sim.houses,
        &sim.effect_anims,
        &mut sim.map.resolved_terrain,
        &sim.map.shared_cell_dummy,
        &mut sim.map.overlay_grid,
        &mut sim.map.smudge_grid,
        &mut sim.dirty_cells,
        &mut sim.alpha_shapes,
        &rules,
        packet,
    );
    let (puff, layer) = presentation_anims(&sim.substrate.anims).next().unwrap();
    assert_eq!(layer, DisplayLayer::GROUND);
    let ground: Vec<u64> = picture_draw_order(
        &sim.substrate.display,
        &sim.substrate.entities,
        &sim.substrate.anims,
        &sim.substrate.particle_systems,
        &sim.interner,
        &sim.terrain_objects,
        Some(&rules),
    )
    .into_iter()
    .filter(|&(layer, _)| layer == DisplayLayer::GROUND)
    .map(|(_, id)| id)
    .collect();
    assert_eq!(ground, [near, puff, far]);
}

#[test]
fn gsi_13_04_draw_and_terrain_attachment_state_roundtrip_and_hash() {
    let rules = runtime_rules("[DRAW]\nRate=900\nEnd=1\n", &[("DRAW", 1)]);
    let mut sim = Simulation::new();
    let mut descriptor = runtime_descriptor(sim.interner.intern("DRAW"), 0);
    descriptor.draw_runtime = AnimDrawRuntime {
        hidden: false,
        special_hidden: true,
        translucency_ramp: 6,
        forced_translucent: true,
    };
    descriptor.use_cell_drawer = true;
    descriptor.terrain_attached = true;
    let draw_runtime = descriptor.draw_runtime;
    let id = spawn_anim_object(
        sim.object_placement_scope_depth(),
        &mut sim.substrate,
        &mut sim.interner,
        &mut sim.terrain_objects,
        &sim.ore_growth_config,
        &mut sim.ore_growth_state,
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.native_unique_ids,
        &mut sim.lifecycle_test_events,
        &mut sim.sound_events,
        &mut sim.projectiles,
        &mut sim.waves,
        &mut sim.map.resolved_terrain,
        &sim.map.shared_cell_dummy,
        &mut sim.map.overlay_grid,
        &mut sim.map.smudge_grid,
        &mut sim.dirty_cells,
        &mut sim.alpha_shapes,
        &rules,
        descriptor,
    )
    .unwrap();
    assert_eq!(sim.anim(id).unwrap().draw_runtime, draw_runtime);

    let serialized = crate::util::save_codec::serialize(&sim.substrate.anims).unwrap();
    let restored: AnimStore = crate::util::save_codec::deserialize(&serialized).unwrap();
    assert_eq!(restored.get(id).unwrap().draw_runtime, draw_runtime);
    assert!(restored.get(id).unwrap().use_cell_drawer);
    assert!(restored.get(id).unwrap().terrain_attached);

    let before = sim.state_hash();
    sim.substrate.anims.get_mut(id).unwrap().terrain_attached = false;
    assert_ne!(sim.state_hash(), before);
}

/// The store saves as the former derived newtype `AnimStore(map)` (the
/// touch log is never saved), and every mutable hand-out is noted for the
/// pointer-expiry listener index.
#[test]
fn anim_store_saves_as_before_and_notes_every_hand_out() {
    #[derive(Serialize)]
    #[serde(rename = "AnimStore")]
    struct Former<'a>(&'a BTreeMap<AnimId, AnimObject>);
    let rules = runtime_rules("[DRAW]\nRate=900\nEnd=1\n", &[("DRAW", 1)]);
    let mut sim = Simulation::new();
    let descriptor = runtime_descriptor(sim.interner.intern("DRAW"), 0);
    let id = spawn_anim_object(
        sim.object_placement_scope_depth(),
        &mut sim.substrate,
        &mut sim.interner,
        &mut sim.terrain_objects,
        &sim.ore_growth_config,
        &mut sim.ore_growth_state,
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.native_unique_ids,
        &mut sim.lifecycle_test_events,
        &mut sim.sound_events,
        &mut sim.projectiles,
        &mut sim.waves,
        &mut sim.map.resolved_terrain,
        &sim.map.shared_cell_dummy,
        &mut sim.map.overlay_grid,
        &mut sim.map.smudge_grid,
        &mut sim.dirty_cells,
        &mut sim.alpha_shapes,
        &rules,
        descriptor,
    )
    .unwrap();
    let store = &mut sim.substrate.anims;
    let as_btree: BTreeMap<AnimId, AnimObject> =
        store.iter().map(|(&id, a)| (id, a.clone())).collect();
    let former = Former(&as_btree);
    assert_eq!(
        crate::util::save_codec::serialize(&*store).unwrap(),
        crate::util::save_codec::serialize(&former).unwrap()
    );
    assert_eq!(
        serde_json::to_string(&*store).unwrap(),
        serde_json::to_string(&former).unwrap()
    );
    let bytes = crate::util::save_codec::serialize(&*store).unwrap();
    let restored: AnimStore = crate::util::save_codec::deserialize(&bytes).unwrap();
    assert_eq!(
        crate::util::save_codec::serialize(&restored).unwrap(),
        bytes
    );

    // Nothing has been derived from a fresh store yet.
    let keys = AnimTouchReader::ExpiryListeners;
    assert_eq!(store.take_touched(keys), Touched::All);
    assert!(store.get(id).is_some());
    assert_eq!(store.take_touched(keys), Touched::Ids(Vec::new()));
    store.get_mut(id).unwrap().z_adjust += 1;
    let removed = store.remove(id).unwrap();
    store.insert(removed);
    assert_eq!(store.take_touched(keys), Touched::Ids(vec![id]));
    assert_eq!(store.clone().take_touched(keys), Touched::All);
    let _ = store.values_mut().count();
    assert_eq!(store.take_touched(keys), Touched::All);
}

#[test]
fn destroy_releases_report_before_optional_stop_sound_once() {
    let rules = runtime_rules(
        "[A]\nReport=StartCue\nStopSound=EndCue\nEnd=2\nLoopCount=1\n",
        &[("A", 2)],
    );
    let mut sim = Simulation::new();
    let type_id = sim.interner.intern("A");
    let id = spawn_anim_object(
        sim.object_placement_scope_depth(),
        &mut sim.substrate,
        &mut sim.interner,
        &mut sim.terrain_objects,
        &sim.ore_growth_config,
        &mut sim.ore_growth_state,
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.native_unique_ids,
        &mut sim.lifecycle_test_events,
        &mut sim.sound_events,
        &mut sim.projectiles,
        &mut sim.waves,
        &mut sim.map.resolved_terrain,
        &sim.map.shared_cell_dummy,
        &mut sim.map.overlay_grid,
        &mut sim.map.smudge_grid,
        &mut sim.dirty_cells,
        &mut sim.alpha_shapes,
        &rules,
        runtime_descriptor(type_id, 0),
    )
    .unwrap();
    let world = anim_absolute_coord(
        &sim.substrate.entities,
        &sim.substrate.anims,
        sim.map.resolved_terrain.as_ref(),
        id,
    )
    .unwrap();
    let stop = sim.interner.intern("ENDCUE");
    sim.sound_events.clear_for_test();
    destroy_anim(
        sim.object_placement_scope_depth(),
        &mut sim.substrate,
        &mut sim.interner,
        &sim.building_upgrade_art_names,
        &mut sim.terrain_objects,
        &sim.ore_growth_config,
        &mut sim.ore_growth_state,
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.native_unique_ids,
        &mut sim.fog,
        &mut sim.lifecycle_test_events,
        &mut sim.sound_events,
        &mut sim.projectiles,
        &mut sim.waves,
        &mut sim.expiry_listeners,
        &mut sim.map.resolved_terrain,
        &sim.map.shared_cell_dummy,
        &mut sim.map.overlay_grid,
        &mut sim.map.smudge_grid,
        &mut sim.dirty_cells,
        &sim.power_states,
        &mut sim.alpha_shapes,
        id,
        &rules,
    );
    destroy_anim(
        sim.object_placement_scope_depth(),
        &mut sim.substrate,
        &mut sim.interner,
        &sim.building_upgrade_art_names,
        &mut sim.terrain_objects,
        &sim.ore_growth_config,
        &mut sim.ore_growth_state,
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.native_unique_ids,
        &mut sim.fog,
        &mut sim.lifecycle_test_events,
        &mut sim.sound_events,
        &mut sim.projectiles,
        &mut sim.waves,
        &mut sim.expiry_listeners,
        &mut sim.map.resolved_terrain,
        &sim.map.shared_cell_dummy,
        &mut sim.map.overlay_grid,
        &mut sim.map.smudge_grid,
        &mut sim.dirty_cells,
        &sim.power_states,
        &mut sim.alpha_shapes,
        id,
        &rules,
    );
    // Original4255D5 releases +1A0 before425618 plays the optional
    // StopSound. Repeated queued Destroy cannot stop the released cue.
    assert!(matches!(sim.sound_events.as_slice(), [
        SimSoundEvent::ObjectSoundReleased { owner },
        SimSoundEvent::AnimationStopped { anim_id, stop_sound_id: Some(sound), world: at },
    ] if *owner == id && *anim_id == id && *sound == stop && *at == world));
    // UnInit4255B0/UnInit5F65F0 retire the receiver without changing19B.
    // The retained physical identity cannot be revealed before the drain.
    assert!(!sim.anim(id).unwrap().runtime.inactive);
    assert_eq!(sim.substrate.pending_delete.object_ids(), vec![id]);
    assert!(!sim.anim(id).unwrap().in_logic_vector);
    assert_eq!(sim.display_layers().layer_of(id), None);
    assert!(!sim.reveal_anim(id, &rules, true));
    sim.process_pending_delete();
    assert!(sim.anim(id).is_none());
}

#[test]
fn anim_store_slots_scheduler_and_hash_roundtrip() {
    let (mut sim, rules, building_id) = damage_fire_fixture(false);
    sim.substrate
        .entities
        .get_mut(building_id)
        .unwrap()
        .health
        .set_for_test(50);
    update_building_damage_fire(
        sim.object_placement_scope_depth(),
        &mut sim.substrate,
        &mut sim.interner,
        &sim.building_upgrade_art_names,
        &mut sim.terrain_objects,
        &sim.ore_growth_config,
        &mut sim.ore_growth_state,
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.native_unique_ids,
        &mut sim.fog,
        &mut sim.lifecycle_test_events,
        &mut sim.sound_events,
        &mut sim.projectiles,
        &mut sim.waves,
        &mut sim.expiry_listeners,
        &mut sim.map.resolved_terrain,
        &sim.map.shared_cell_dummy,
        &mut sim.map.overlay_grid,
        &mut sim.map.smudge_grid,
        &mut sim.dirty_cells,
        &sim.power_states,
        &mut sim.alpha_shapes,
        building_id,
        &rules,
    );
    assert!(sim.substrate.pending_delete.is_empty());
    // Native in-scenario load restarts Scenario RNG from Seed0; isolate
    // AnimStore/scheduler persistence on that same post-load cursor.
    sim.scenario_rng = crate::sim::rng::SimRng::new(0);
    let expected_hash = sim.state_hash();
    let expected_order = sim.live_object_order_snapshot();
    let bytes = crate::util::save_codec::serialize(&sim).expect("serialize sim with AnimStore");
    let mut restored: Simulation =
        crate::util::save_codec::deserialize(&bytes).expect("deserialize AnimStore");
    rebuild_logic_membership(
        &mut restored.substrate,
        &mut restored.terrain_objects,
        &mut restored.projectiles,
        &mut restored.waves,
        restored.map.smudge_grid.as_ref(),
    );
    assert_eq!(restored.live_object_order_snapshot(), expected_order);
    assert_eq!(restored.state_hash(), expected_hash);
    assert!(restored.sound_events.is_empty());
    assert_eq!(
        restored
            .substrate
            .entities
            .get(building_id)
            .unwrap()
            .damage_fires
            .anim_ids,
        sim.substrate
            .entities
            .get(building_id)
            .unwrap()
            .damage_fires
            .anim_ids,
    );
}
