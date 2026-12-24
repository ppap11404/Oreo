//! Replay of `tools/can_build_oracle.json`: the original CanBuild and
//! CheckBuildLimit over synthetic houses, answered by [`can_build`] and
//! [`check_build_limit`] on the same fixture written as rules and house
//! state.

use super::*;
use crate::rules::ini_parser::IniFile;
use crate::sim::production::ProductionCategory;
use crate::sim::world::intern_rule_type_ids;
use serde_json::{Value, json};

fn int(value: &Value) -> i32 {
    i32::try_from(value.as_i64().unwrap()).unwrap()
}

fn names(value: &Value) -> Vec<&str> {
    value.as_array().map_or_else(Vec::new, |items| {
        items.iter().map(|v| v.as_str().unwrap()).collect()
    })
}

fn category(class: &str) -> EntityCategory {
    match class {
        "unit" => EntityCategory::Unit,
        "infantry" => EntityCategory::Infantry,
        "aircraft" => EntityCategory::Aircraft,
        "building" => EntityCategory::Structure,
        other => panic!("class {other}"),
    }
}

/// The row's house `H0` (and `H1` owning the "other" factories), with its
/// counters, docks and factories.
fn sim_for(row: &Value, rules: &RuleSet) -> (Simulation, InternedId) {
    let house = &row["house"];
    let flag = |key: &str, default: bool| house[key].as_bool().unwrap_or(default);
    let mut sim = Simulation::new();
    intern_rule_type_ids(&mut sim.interner, rules);
    sim.resolve_type_handles(rules);
    sim.session.set_game_mode(
        crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(
            house["game_mode"].as_i64().unwrap_or(1) != 0,
        ),
    );
    sim.session.game_options_mut_for_test().super_weapons = flag("super_weapons", true);
    let owner = sim.interner.intern("H0");
    let other = sim.interner.intern("H1");
    let country = sim
        .interner
        .intern(&format!("C{}", house["country"].as_i64().unwrap_or(1)));
    let human = flag("human", true);
    let tech = house["tech"].as_i64().map_or(10, |tech| tech as i32);
    let mut state = HouseState::new(owner, 0, Some(country), human, 0, tech);
    state.set_player_control_for_test(flag("control", human));
    // The stolen-tech bytes +0x2BC, +0x2BD and +0x2BE are what a spy's
    // BuildTech infiltration of an AIBasePlanningSide 2, 1 or 0 type sets.
    for (slot, side) in [2, 1, 0].into_iter().enumerate() {
        if house["stolen"]
            .as_array()
            .is_some_and(|bytes| bytes[slot].as_bool().unwrap())
        {
            state.steal_tech(side);
        }
    }
    sim.houses.register(state);
    sim.houses
        .register(HouseState::new(other, 0, Some(country), true, 0, 10));
    for factory in row["factories"].as_array().into_iter().flatten() {
        let holder = if factory["house"].as_str() == Some("other") {
            other
        } else {
            owner
        };
        let kind = match factory["kind"].as_str().unwrap() {
            "vehicle" => ProductionCategory::Vehicle,
            "ship" => ProductionCategory::Ship,
            "infantry" => ProductionCategory::Infantry,
            "aircraft" => ProductionCategory::Aircraft,
            "building" => ProductionCategory::Building,
            other => panic!("factory kind {other}"),
        };
        let object = sim
            .interner
            .get(factory["object"].as_str().unwrap())
            .unwrap();
        assert!(
            sim.production
                .factories_mut()
                .test_enqueue_kernel(holder, kind, object, 0, 0)
        );
        // The native oracle supplies +58 independently of the House slot,
        // including Infantry/Aircraft/Building held in the Ship factory.
        // Construct that declared object without claiming StartProduction
        // admits these synthetic cross-family holders.
        let object_type = rules
            .object(sim.interner.resolve(object))
            .expect("the row's unique declared object type");
        let owner_name = sim.interner.resolve(holder).to_owned();
        let entity = sim
            .construct_resolved_object_limbo_at_height(
                object_type,
                &owner_name,
                0,
                0,
                0,
                0,
                rules,
                &mut crate::sim::world::FrameEffects::default(),
            )
            .expect("the supplied factory object constructs");
        assert_eq!(
            sim.production.edit_factories().link_active_entity(
                crate::sim::production::factory::FactoryHolder::House(holder, kind),
                entity,
                0, // This supplied factory prior starts with zero debt.
            ),
            Some(entity)
        );
        for queued in names(&factory["queued"]) {
            let queued = sim.interner.get(queued).unwrap();
            sim.production
                .factories_mut()
                .test_enqueue_kernel(holder, kind, queued, 0, 0);
        }
    }
    for (index, lab) in row["secret_labs"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let id = sim
            .spawn_object(
                &format!("LAB{index}"),
                "H0",
                10 + index as u16,
                10,
                0,
                rules,
            )
            .unwrap();
        if let Some(name) = lab["fallback"].as_str() {
            let type_id = sim.interner.intern(name);
            sim.substrate
                .entities
                .get_mut(id)
                .unwrap()
                .assign_secret_lab_fallback((query(row, rules).category, type_id));
        }
    }
    // The row's counters are the house's whole count, its factories'
    // objects included.
    let mut tracking = HouseTracking::default();
    for (key, active) in [("owned", false), ("active", true)] {
        for counter in row[key].as_array().into_iter().flatten() {
            let type_id = sim.interner.get(counter[1].as_str().unwrap()).unwrap();
            let category = category(counter[0].as_str().unwrap());
            let count = int(&counter[2]);
            if active {
                tracking.set_active_for_test(category, type_id, count);
            } else {
                tracking.set_owned_for_test(category, type_id, count);
            }
        }
    }
    let state = sim.houses.get_mut(&owner).unwrap();
    state.set_tracking_for_test(tracking);
    state.add_airport_docks(house["docks"].as_i64().map_or(0, |docks| docks as i32));
    (sim, owner)
}

fn query(row: &Value, rules: &RuleSet) -> ObjectType {
    let class = match row["class"].as_str().unwrap() {
        "unit" => ObjectCategory::Vehicle,
        "infantry" => ObjectCategory::Infantry,
        "aircraft" => ObjectCategory::Aircraft,
        _ => ObjectCategory::Building,
    };
    rules.object_in_category(class, "Q").unwrap().clone()
}

fn upgrade_prerequisite_world() -> (Simulation, RuleSet, InternedId) {
    let rules = RuleSet::from_ini(&IniFile::from_str(
        "[Countries]\n0=C1\n[VehicleTypes]\n0=Q\n\
         [BuildingTypes]\n0=HOST\n1=UPGRADE\n2=OTHER\n\
         [Q]\nTechLevel=1\nPrerequisite=UPGRADE\n\
         [HOST]\nStrength=100\nUpgrades=3\n\
         [UPGRADE]\nStrength=100\nPowersUpBuilding=HOST\n\
         [OTHER]\nStrength=100\n",
    ))
    .unwrap();
    let (mut sim, owner) = sim_for(&json!({}), &rules);
    for (id, name, x) in [(1, "HOST", 10), (2, "OTHER", 14)] {
        crate::sim::production::tests::spawn_structure(&mut sim, &rules, id, "H0", name, x, 10);
    }
    let upgrade = sim.interner.get("UPGRADE").unwrap();
    sim.substrate
        .entities
        .get_mut(1)
        .unwrap()
        .set_building_upgrades_for_test(0, [None, None, Some(upgrade)]);
    (sim, rules, owner)
}

/// Steam CanBuild4F7DF8..4F7E4E stops at the last eligible House building,
/// even when an earlier host carries the prerequisite. Its fixed three-type
/// scan does not read the upgrade count or compare PowersUpBuilding's name.
#[test]
fn upgrade_prerequisite_uses_house_order_and_all_three_type_slots() {
    let (mut sim, rules, owner) = upgrade_prerequisite_world();
    let product = rules.object("Q").unwrap();
    assert_eq!(
        can_build(
            &sim.substrate.entities,
            &sim.interner,
            &sim.type_tech_levels,
            &sim.production,
            &sim.session,
            &sim.debug_tools,
            &sim.houses,
            &sim.trigger_runtime,
            &sim.ext_modules,
            &rules,
            owner,
            product,
            false,
            true
        ),
        CanBuild::No,
        "the newer unrelated building hides the earlier installed upgrade"
    );
    sim.houses
        .get_mut(&owner)
        .unwrap()
        .base_projection_mut()
        .replace_buildings_for_test(vec![2, 1]);
    assert_eq!(
        can_build(
            &sim.substrate.entities,
            &sim.interner,
            &sim.type_tech_levels,
            &sim.production,
            &sim.session,
            &sim.debug_tools,
            &sim.houses,
            &sim.trigger_runtime,
            &sim.ext_modules,
            &rules,
            owner,
            product,
            false,
            true
        ),
        CanBuild::Yes,
        "House order decides; the third type slot counts even with count zero"
    );
    let upgrade = sim.interner.get("UPGRADE").unwrap();
    sim.substrate
        .entities
        .get_mut(2)
        .unwrap()
        .set_building_upgrades_for_test(0, [None, None, Some(upgrade)]);
    sim.houses
        .get_mut(&owner)
        .unwrap()
        .base_projection_mut()
        .replace_buildings_for_test(vec![1, 2]);
    assert_eq!(
        can_build(
            &sim.substrate.entities,
            &sim.interner,
            &sim.type_tech_levels,
            &sim.production,
            &sim.session,
            &sim.debug_tools,
            &sim.houses,
            &sim.trigger_runtime,
            &sim.ext_modules,
            &rules,
            owner,
            product,
            false,
            true
        ),
        CanBuild::Yes,
        "the selected building need not match the declared host type"
    );
}

#[test]
fn upgrade_prerequisite_skips_limbo_offline_and_both_selling_missions() {
    use crate::sim::mission::MissionDispatchTimer;
    use crate::sim::mission::state::MissionTestFixture;

    let (mut sim, rules, owner) = upgrade_prerequisite_world();
    let product = rules.object("Q").unwrap();
    let guard = MissionId::from_known(MissionType::Guard);
    let selling = MissionId::from_known(MissionType::Selling);
    for (limbo, online, current, queued) in [
        (true, true, guard, MissionId::NONE),
        (false, false, guard, MissionId::NONE),
        (false, true, selling, MissionId::NONE),
        (false, true, guard, selling),
    ] {
        let latest = sim.substrate.entities.get_mut(2).unwrap();
        latest.lifecycle.set_in_limbo_for_test(limbo);
        latest.set_building_online_for_test(online);
        latest.mission.apply_test_fixture(MissionTestFixture {
            current,
            suspended: MissionId::NONE,
            queued,
            movement_bypass_latch: 0,
            handler_state: 0,
            mission_start_frame: 0,
            ai_counter: 0,
            dispatch_timer: MissionDispatchTimer::at_frame(0),
        });
        assert_eq!(
            can_build(
                &sim.substrate.entities,
                &sim.interner,
                &sim.type_tech_levels,
                &sim.production,
                &sim.session,
                &sim.debug_tools,
                &sim.houses,
                &sim.trigger_runtime,
                &sim.ext_modules,
                &rules,
                owner,
                product,
                false,
                true
            ),
            CanBuild::Yes,
            "skip latest building: limbo={limbo}, online={online}, current={current:?}, queued={queued:?}"
        );
    }
}

/// ReadOwners4750D0 clears DA0 before comma tokenization; CanBuild4F79E4
/// rejects that zero mask. The limit-only and prerequisite-override arms
/// precede this country gate in the original function.
#[test]
fn comma_only_required_houses_refuses_ordinary_can_build_but_keeps_shortcuts() {
    let make = |required: &str| {
        RuleSet::from_ini(&IniFile::from_str(&format!(
            "[Countries]\n0=C0\n1=C1\n[BuildingTypes]\n0=Q\n1=BYPASS\n\
             [Q]\nStrength=100\nTechLevel=1\nOwner=C1\nPrerequisiteOverride=BYPASS\n\
             RequiredHouses={required}\n[BYPASS]\nStrength=100\n"
        )))
        .unwrap()
    };
    let rules = make(",,,");
    let product = rules.object("Q").unwrap();
    let (mut sim, owner) = sim_for(&json!({}), &rules);
    assert_eq!(
        can_build(
            &sim.substrate.entities,
            &sim.interner,
            &sim.type_tech_levels,
            &sim.production,
            &sim.session,
            &sim.debug_tools,
            &sim.houses,
            &sim.trigger_runtime,
            &sim.ext_modules,
            &rules,
            owner,
            product,
            false,
            true
        ),
        CanBuild::No
    );
    let (ai, ai_owner) = sim_for(&json!({"house":{"human":false}}), &rules);
    assert_eq!(
        can_build(
            &ai.substrate.entities,
            &ai.interner,
            &ai.type_tech_levels,
            &ai.production,
            &ai.session,
            &ai.debug_tools,
            &ai.houses,
            &ai.trigger_runtime,
            &ai.ext_modules,
            &rules,
            ai_owner,
            product,
            false,
            true
        ),
        CanBuild::No
    );
    assert_eq!(
        can_build(
            &sim.substrate.entities,
            &sim.interner,
            &sim.type_tech_levels,
            &sim.production,
            &sim.session,
            &sim.debug_tools,
            &sim.houses,
            &sim.trigger_runtime,
            &sim.ext_modules,
            &rules,
            owner,
            product,
            true,
            true
        ),
        CanBuild::Yes
    );

    crate::sim::production::tests::spawn_structure(&mut sim, &rules, 1, "H0", "BYPASS", 10, 10);
    assert_eq!(
        can_build(
            &sim.substrate.entities,
            &sim.interner,
            &sim.type_tech_levels,
            &sim.production,
            &sim.session,
            &sim.debug_tools,
            &sim.houses,
            &sim.trigger_runtime,
            &sim.ext_modules,
            &rules,
            owner,
            product,
            false,
            true
        ),
        CanBuild::Yes
    );
    let blank = make("");
    let (sim, owner) = sim_for(&json!({}), &blank);
    assert_eq!(
        can_build(
            &sim.substrate.entities,
            &sim.interner,
            &sim.type_tech_levels,
            &sim.production,
            &sim.session,
            &sim.debug_tools,
            &sim.houses,
            &sim.trigger_runtime,
            &sim.ext_modules,
            &blank,
            owner,
            blank.object("Q").unwrap(),
            false,
            true
        ),
        CanBuild::Yes,
        "an empty ReadString keeps the unrestricted constructor default"
    );
}

// Ares hook 0x50B370 (10024F80) replaces CheckBuildLimit; its own tests are
// in can_build_ares_tests.rs.
/// House4F78E4..4F7925 consults its captured labs before TechLevel,
/// country and ordinary prerequisites, then still asks the build limit.
/// The declared SecretInfantry override isolates this gate from the separate
/// PostMap68C050 RNG assignment. Original whole CanBuild/getter controls:
/// tools/can_build_secret_lab.json (admission).
#[test]
fn captured_secret_lab_grants_before_normal_tech_admission_and_retracts_on_loss() {
    let rules = RuleSet::from_ini(
        &IniFile::from_str(
            "[Countries]\n0=C0\n[C0]\nSide=GDI\n\
             [InfantryTypes]\n0=Q\n\
             [BuildingTypes]\n0=LAB\n1=MISSING\n2=FACTORY\n\
             [Q]\nTechLevel=-1\nStrength=100\nCost=100\nOwner=C0\nPrerequisite=MISSING\n\
             [LAB]\nStrength=100\nCapturable=yes\nNeedsEngineer=yes\nSecretLab=yes\nSecretInfantry=Q\n\
             [MISSING]\nStrength=100\n[FACTORY]\nStrength=100\nFactory=InfantryType\nOwner=C0\n",
        ),
    )
    .unwrap();
    let mut sim = Simulation::new();
    intern_rule_type_ids(&mut sim.interner, &rules);
    sim.resolve_type_handles(&rules);
    let country = sim.interner.intern("C0");
    let owner = sim.interner.intern("Self");
    let other = sim.interner.intern("Other");
    for (id, human) in [(owner, true), (other, false)] {
        sim.houses
            .register(HouseState::new(id, 0, Some(country), human, 1000, 10));
    }
    if rules.ares_form() {
        crate::sim::production::tests::spawn_structure(
            &mut sim, &rules, 10000, "Self", "FACTORY", 20, 20,
        );
    }
    let lab = sim.spawn_object("LAB", "Other", 12, 5, 0, &rules).unwrap();
    let product = rules.object("Q").unwrap();
    assert_eq!(
        can_build(
            &sim.substrate.entities,
            &sim.interner,
            &sim.type_tech_levels,
            &sim.production,
            &sim.session,
            &sim.debug_tools,
            &sim.houses,
            &sim.trigger_runtime,
            &sim.ext_modules,
            &rules,
            owner,
            product,
            false,
            true
        ),
        CanBuild::No
    );
    sim.change_owner_with_rules(lab, owner, &rules, None, &mut Default::default());
    assert_eq!(
        can_build(
            &sim.substrate.entities,
            &sim.interner,
            &sim.type_tech_levels,
            &sim.production,
            &sim.session,
            &sim.debug_tools,
            &sim.houses,
            &sim.trigger_runtime,
            &sim.ext_modules,
            &rules,
            owner,
            product,
            false,
            true
        ),
        CanBuild::Yes,
        "captured lab grant bypasses TechLevel=-1 and the unmet ordinary prerequisite"
    );
    sim.change_owner_with_rules(lab, other, &rules, None, &mut Default::default());
    assert_eq!(
        can_build(
            &sim.substrate.entities,
            &sim.interner,
            &sim.type_tech_levels,
            &sim.production,
            &sim.session,
            &sim.debug_tools,
            &sim.houses,
            &sim.trigger_runtime,
            &sim.ext_modules,
            &rules,
            owner,
            product,
            false,
            true
        ),
        CanBuild::No
    );
}

/// VERA's room bans refuse the retail Spy and the stolen-tech units to every
/// house, even on the computer's limit-only FindFactory route and after a
/// spy stole the tech.
#[test]
fn retail_room_bans_refuse_the_spy_and_stolen_tech_units() {
    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
        return;
    };
    let rules = &retail.rules;
    let mut sim = Simulation::new();
    intern_rule_type_ids(&mut sim.interner, rules);
    sim.resolve_type_handles(rules);
    sim.session
        .set_game_mode(crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(true));
    let americans = sim.interner.intern("Americans");
    let mut house = HouseState::new(americans, 0, None, false, 0, 10);
    house.steal_tech(2);
    sim.houses.register(house);
    let spy = rules.object("SPY").unwrap();
    let psi_commando = rules.object("PTROOP").unwrap();
    for product in [spy, psi_commando] {
        assert_eq!(
            can_build(
                &sim.substrate.entities,
                &sim.interner,
                &sim.type_tech_levels,
                &sim.production,
                &sim.session,
                &sim.debug_tools,
                &sim.houses,
                &sim.trigger_runtime,
                &sim.ext_modules,
                rules,
                americans,
                product,
                false,
                true
            ),
            CanBuild::Yes
        );
    }

    sim.session.game_options_mut_for_test().bans.spy = true;
    assert_eq!(
        can_build(
            &sim.substrate.entities,
            &sim.interner,
            &sim.type_tech_levels,
            &sim.production,
            &sim.session,
            &sim.debug_tools,
            &sim.houses,
            &sim.trigger_runtime,
            &sim.ext_modules,
            rules,
            americans,
            spy,
            false,
            true
        ),
        CanBuild::No
    );
    assert_eq!(
        can_build(
            &sim.substrate.entities,
            &sim.interner,
            &sim.type_tech_levels,
            &sim.production,
            &sim.session,
            &sim.debug_tools,
            &sim.houses,
            &sim.trigger_runtime,
            &sim.ext_modules,
            rules,
            americans,
            spy,
            true,
            true
        ),
        CanBuild::No
    );
    assert_eq!(
        can_build(
            &sim.substrate.entities,
            &sim.interner,
            &sim.type_tech_levels,
            &sim.production,
            &sim.session,
            &sim.debug_tools,
            &sim.houses,
            &sim.trigger_runtime,
            &sim.ext_modules,
            rules,
            americans,
            psi_commando,
            false,
            true
        ),
        CanBuild::Yes
    );
    sim.session.game_options_mut_for_test().bans.stolen_tech = true;
    assert_eq!(
        can_build(
            &sim.substrate.entities,
            &sim.interner,
            &sim.type_tech_levels,
            &sim.production,
            &sim.session,
            &sim.debug_tools,
            &sim.houses,
            &sim.trigger_runtime,
            &sim.ext_modules,
            rules,
            americans,
            psi_commando,
            false,
            true
        ),
        CanBuild::No
    );
}
