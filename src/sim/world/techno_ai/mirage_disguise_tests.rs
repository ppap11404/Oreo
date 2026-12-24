//! Standing Mirage lifecycle through the shared post-Foot disguise owner.

use super::*;
use crate::rules::ini_parser::IniFile;
use crate::rules::locomotor_type::LocomotorKind;
use crate::sim::cloak_disguise::update_unit_disguise;
use crate::sim::components::DriveCoord;
use crate::sim::game_entity::GameEntity;
use crate::sim::movement::locomotor::LocomotorState;
fn mirage(destination: Option<DriveCoord>) -> (Simulation, RuleSet) {
    let mut rules = RuleSet::from_ini(&IniFile::from_str(
        "[VehicleTypes]\n0=MGTK\n[MGTK]\nStrength=400\nSpeed=6\nCanDisguise=yes\nDisguiseWhenStill=yes\n",
    ))
    .expect("rules");
    rules.general.default_mirage_disguises = vec!["TREE01".to_string()];
    let mut sim = Simulation::new();
    sim.map.resolved_terrain = Some(crate::map::resolved_terrain::test_flat_ground_grid(16));
    let mut entity = GameEntity::test_default(1, "MGTK", "Americans", 5, 5);
    entity.set_category_for_test(EntityCategory::Unit);
    entity.locomotor = Some(LocomotorState::for_test_kind(LocomotorKind::Drive));
    assert!(
        entity
            .locomotor
            .as_mut()
            .unwrap()
            .install_drive_state_for_test(Some(
                crate::sim::movement::DriveLocomotionRuntime::default()
                    .with_destination_for_test(destination)
            ))
    );
    sim.substrate.entities.insert(entity);
    sim.interner = crate::sim::intern::test_interner();
    (sim, rules)
}

fn disguised(sim: &Simulation) -> bool {
    sim.substrate
        .entities
        .get(1)
        .and_then(|entity| entity.seldom.disguise.as_ref())
        .is_some_and(|disguise| disguise.is_disguised())
}

/// Original7468CD tests IsDisguised before setting the acquisition flag;
/// a retained idle disguise therefore cannot spend another Scenario pick.
/// Use the retail layered list, not the singleton authored motion fixture.
#[test]
#[ignore = "slow; run when changing what it covers"]
fn an_idle_retail_mirage_retains_its_disguise_without_another_scenario_draw() {
    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
        return;
    };
    assert!(retail.rules.general.default_mirage_disguises.len() > 1);
    let (mut sim, _) = mirage(None);
    sim.session.set_binary_frame_for_test(100);
    update_unit_disguise(
        &mut sim.substrate,
        &mut sim.interner,
        &sim.session,
        &mut sim.scenario_rng,
        &sim.house_alliances,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        1,
        &retail.rules,
    )
    .unwrap();
    assert!(disguised(&sim));
    let initial = sim
        .substrate
        .entities
        .get(1)
        .unwrap()
        .seldom
        .disguise
        .clone();
    let scenario = sim.scenario_rng.logical_state();
    sim.session.set_binary_frame_for_test(101);
    update_unit_disguise(
        &mut sim.substrate,
        &mut sim.interner,
        &sim.session,
        &mut sim.scenario_rng,
        &sim.house_alliances,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        1,
        &retail.rules,
    )
    .unwrap();
    assert_eq!(
        sim.scenario_rng.logical_state(),
        scenario,
        "an already-disguised idle visit must not choose another tree"
    );
    assert_eq!(
        sim.substrate.entities.get(1).unwrap().seldom.disguise,
        initial
    );
}

/// Original746A72/746A78 acquire a terrain type and NULL disguise house;
/// Unit746750 accepts that NULL house for an ordinary enemy observer.
#[test]
fn an_idle_retail_mirage_hides_from_an_ordinary_enemy_observer() {
    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
        return;
    };
    let (mut sim, _) = mirage(None);
    let enemy = sim.interner.intern("Russians");
    update_unit_disguise(
        &mut sim.substrate,
        &mut sim.interner,
        &sim.session,
        &mut sim.scenario_rng,
        &sim.house_alliances,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        1,
        &retail.rules,
    )
    .unwrap();
    let entity = sim.substrate.entities.get(1).unwrap();
    assert!(entity.is_disguised_to(enemy, None, None, &sim.interner,));
}

/// A Mirage whose Drive has a destination is moving, so UpdateDisguise takes
/// its clear arm (Is_Moving at `0x0074693D`, then ClearDisguise at
/// `0x00746AFF`) even without an order.
#[test]
fn a_disguised_mirage_whose_drive_has_a_destination_drops_its_disguise() {
    let (mut sim, rules) = mirage(Some(DriveCoord::cell(9, 5, 0)));
    let tree = sim.interner.intern("TREE01");
    let entity = sim.substrate.entities.get_mut(1).expect("mirage");
    entity
        .seldom
        .disguise
        .get_or_insert_with(Default::default)
        .acquire(0, Some(tree), None);
    assert!(disguised(&sim));
    update_unit_disguise(
        &mut sim.substrate,
        &mut sim.interner,
        &sim.session,
        &mut sim.scenario_rng,
        &sim.house_alliances,
        &sim.houses,
        sim.map.resolved_terrain.as_ref(),
        1,
        &rules,
    )
    .unwrap();
    assert!(!disguised(&sim));
}
