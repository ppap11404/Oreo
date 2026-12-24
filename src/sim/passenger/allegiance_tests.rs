//! Original458200 decisions against the production owner. The corpus records
//! supplied downstream callbacks; these checks do not certify native ejection,
//! animation construction or ChangeOwner side effects. See its meta sidecar.

use super::*;
use crate::rules::{art_data::ArtRegistry, ini_parser::IniFile};
use crate::sim::building_art::set_building_anim_slot;
use crate::sim::house_state::HouseState;
use crate::sim::world::ObjectAiCtx;
#[test]
fn zero_capacity_map_garrison_abandons_without_allocated_cargo() {
    use crate::rules::process_owner::NativeRulesProcessOwner;
    use crate::rules::sound_ini::SoundRegistry;
    use std::sync::Arc;

    let root = crate::sim::arena_fixture::clear_ground_ini(
        "[Countries]\n0=Player\n1=Town\n[Player]\n[Town]\n\
         [BuildingTypes]\n0=B\n[Sides]\nAllied=Player\nCivilian=Town\n\
         [B]\nStrength=100\nTechLevel=-1\nCanBeOccupied=yes\nMaxNumberOccupants=10\n\
         [Animations]\n0=N\n[AudioVisual]\nBuildingAbandonedSound=Abandon\n",
    );
    let art_ini = IniFile::from_str("[B]\nFoundation=1x1\nActiveAnim=N\n[N]\nLoopCount=-1\n");
    let sounds = SoundRegistry::from_ini(&IniFile::from_str("[SoundList]\n0=Abandon\n"));
    let mut process = NativeRulesProcessOwner::from_cold_start_sources(
        root,
        None,
        art_ini.clone(),
        Arc::new(sounds),
        Default::default(),
    )
    .unwrap();
    let (mut rules, _, _, _) = process
        .load_scenario(
            crate::rules::process_owner::NativeScenarioRulesPrefix::NonCampaign(None),
            &IniFile::from_str("[B]\nMaxNumberOccupants=0\n"),
        )
        .unwrap()
        .into_parts();
    assert_eq!(rules.object("B").unwrap().max_number_occupants, 0);
    let mut art = ArtRegistry::from_ini(&art_ini);
    art.bind_anim_frame_count_for_test("N", 40);
    rules.install_art_data(art);
    let mut sim = Simulation::new();
    crate::sim::arena_fixture::flat_ground(&mut sim, &rules);
    for (name, human) in [("Player", true), ("Town", false)] {
        let owner = sim.interner.intern(name);
        let side = rules
            .side_index(if human { "Allied" } else { "Civilian" })
            .unwrap()
            .0;
        sim.houses
            .register(HouseState::new(owner, side, None, human, 0, 10));
        if human {
            sim.session.set_current_house_for_test(Some(owner));
        }
    }
    // Use the production constructor: unlike the corpus fixture, it represents
    // zero capacity without PassengerCargo. Native458272 tests only vector count.
    let id = sim.spawn_object("B", "Player", 10, 11, 0, &rules).unwrap();
    assert!(
        sim.substrate
            .entities
            .get(id)
            .unwrap()
            .passenger_role()
            .cargo()
            .is_none()
    );
    let old_anim = set_building_anim_slot(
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
        3,
        false,
        false,
        0,
        &rules,
    )
    .unwrap();
    sim.sound_events.clear_for_test();
    sim.object_ai_visit_one(id, Some(&rules), &mut ObjectAiCtx::default());

    let building = sim.substrate.entities.get(id).unwrap();
    assert_eq!(sim.interner.resolve(building.owner()), "Town");
    assert_ne!(building.building_art.anim_slots()[3], Some(old_anim));
    assert!(sim.sound_events.iter().any(|event| matches!(event,
        SimSoundEvent::VocCentered { sound_id } if sound_id.name_in(&rules) == "Abandon"
    )));
    assert!(sim.sound_events.iter().any(|event| matches!(event,
        SimSoundEvent::StructureAbandoned { owner, .. }
            if sim.interner.resolve(*owner) == "Player"
    )));
}
