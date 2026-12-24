//! Replay of every row of `tools/ai_strategy_oracle.json` against the
//! Strategy owner, then unit tests of the anger nodes.
//!
//! The AI_TryFireSW call is compared (its body has its own replay,
//! `superweapon/ai_fire_tests.rs`). The oracle stubs Check_Build_Need with
//! each row's answer and Manage_Build_Queue; the replay gives the house the
//! economy that answers the same (`sim::ai_build_need`, whose bodies have
//! their own tests) and compares the Manage_Build_Queue calls. These legacy
//! rows record All_To_Hunt's team/garrison calls as leaves. Additional
//! Action6 and garrison controls live in trigger_runtime_all_to_hunt_tests
//! and passenger::garrison_eject::tests. The money queries read the credits;
//! every cell the search looks up is compared as the house's base origin.

use super::*;
use std::collections::BTreeSet;

use crate::map::houses::HouseAllianceMap;
use crate::rules::ini_parser::IniFile;
use crate::sim::rng::SimRng;
use crate::sim::scenario_session::ScenarioGameMode;
/// A factory (`Factory=`), a plain building and one Foot type of each kind;
/// both buildings sell (a Buildup control).
fn rules() -> RuleSet {
    let mut rules = RuleSet::from_ini(&IniFile::from_str(
        "[InfantryTypes]\n0=FOOT\n[VehicleTypes]\n0=WHEELS\n[AircraftTypes]\n0=WINGS\n\
         [BuildingTypes]\n0=FACTORY\n1=PLAIN\n\
         [FACTORY]\nFactory=UnitType\n[PLAIN]\n[FOOT]\n[WHEELS]\n[WINGS]\n",
    ))
    .unwrap();
    for building in ["FACTORY", "PLAIN"] {
        rules.set_buildup_control_for_test(building, [0, 17, 3]);
    }
    rules
}

/// Computer houses `H0..` in HouseClass::Array order.
fn houses(game_mode_nonzero: bool, count: usize) -> (Simulation, Vec<InternedId>) {
    let mut sim = Simulation::new();
    sim.session.set_game_mode(
        crate::sim::scenario_session::ScenarioGameMode::from_legacy_nonzero(game_mode_nonzero),
    );
    let names: Vec<InternedId> = (0..count)
        .map(|index| sim.interner.intern(&format!("H{index}")))
        .collect();
    for &name in &names {
        sim.houses
            .register(HouseState::new(name, 0, None, false, 0, 10));
    }
    sim.houses.reorder_for_test(&names);
    (sim, names)
}

#[test]
fn post_map_ai_hate_delays_defer_enemy_selection_across_save_load() {
    let ini = IniFile::from_str("[General]\nAIHateDelays=30,50,70\n");
    let rules = RuleSet::from_ini(&ini).unwrap();
    let overlays = crate::rules::overlay_types::OverlayTypeRegistry::from_ini(&ini, None);
    let finalize = |sim: &mut Simulation, owner| {
        sim.houses
            .get_mut(&owner)
            .unwrap()
            .set_base_center_for_test(Some((10, 10)));
        sim.session.set_binary_frame_for_test(100);
        sim.finalize_scenario_post_map(crate::sim::scenario_post_map::ScenarioPostMapInput {
            map_width: 32,
            map_height: 32,
            fill_silos: false,
            rules: &rules,
            construction_rules: crate::rules::rule_policy::RulePolicy::stock_campaign(),
            overlay_registry: &overlays,
            house_roster: &crate::map::houses::HouseRoster::default(),
            skirmish_session: None,
            campaign_map: None,
            stage_home_global: None,
        })
        .unwrap();
    };

    let (mut campaign, campaign_houses) = houses(false, 2);
    let campaign_owner = campaign_houses[0];
    finalize(&mut campaign, campaign_owner);
    assert_eq!(
        campaign.houses[&campaign_owner]
            .enemy_search_timer()
            .duration(),
        0
    );

    let (mut custom, custom_houses) = houses(false, 2);
    let custom_owner = custom_houses[0];
    let policy = RulePolicy::stock_campaign().with_runs_ai_strategy(true);
    custom
        .session
        .install_admission(ScenarioGameMode::Campaign, None, policy);
    finalize(&mut custom, custom_owner);
    assert_eq!(
        custom.houses[&custom_owner].enemy_search_timer().duration(),
        50
    );
    custom.session.set_binary_frame_for_test(150);
    pick_enemy(
        &custom.interner,
        &custom.session,
        &custom.house_alliances,
        &mut custom.houses,
        custom_owner,
        rules.ares_form(),
        None,
        false,
    );
    assert_eq!(
        custom.houses[&custom_owner].enemy_house(),
        Some(custom_houses[1])
    );

    let (mut sim, names) = houses(true, 2);
    let owner = names[0];
    finalize(&mut sim, owner);
    sim.session.set_binary_frame_for_test(149);
    pick_enemy(
        &sim.interner,
        &sim.session,
        &sim.house_alliances,
        &mut sim.houses,
        owner,
        rules.ares_form(),
        None,
        false,
    );
    assert_eq!(sim.houses[&owner].enemy_house(), None);

    // Native scenario restore reseeds this stream; keep the hash comparison
    // focused on retained state rather than that independent load effect.
    sim.scenario_rng = SimRng::new(0);
    let bytes = crate::sim::snapshot::GameSnapshot::save(&sim, 0, 0, "hate-delay", 0);
    let mut restored = crate::sim::snapshot::GameSnapshot::load(&bytes)
        .unwrap()
        .sim;
    assert_eq!(restored.state_hash(), sim.state_hash());
    restored.session.set_binary_frame_for_test(150);
    pick_enemy(
        &restored.interner,
        &restored.session,
        &restored.house_alliances,
        &mut restored.houses,
        owner,
        rules.ares_form(),
        None,
        false,
    );
    assert_eq!(restored.houses[&owner].enemy_house(), Some(names[1]));
}

/// game.exe `0x004E8C53..0x004E8CD4`: original RA2's no-factory block sells
/// off and hunts only for a house with a tracked building (`+0x230`);
/// gamemd's (`0x004FD879`) asks for none.
#[test]
fn ra2_no_factory_block_needs_a_tracked_building() {
    for (ra2, buildings, hunts) in [(false, 0, true), (true, 0, false), (true, 1, true)] {
        let mut rules = rules();
        rules.set_ra2_for_test(ra2);
        let (mut sim, names) = houses(true, 2);
        let owner = names[0];
        let tracking = sim.houses.get_mut(&owner).unwrap().tracking_mut_for_test();
        tracking.set_buildings_for_test(buildings);
        tracking.set_economy_for_test(1, 1, 0);
        // Past the 900 frames that hold a house attacked at frame 0 in state 3.
        sim.session.set_binary_frame_for_test(1000);
        sim.scenario_rng = SimRng::answering(1, 7, 1);
        building_strategy(
            &mut sim,
            &rules,
            owner,
            None,
            &mut crate::sim::world::FrameEffects::default(),
        );
        assert_eq!(
            sim.houses[&owner].strategy_emergency().all_to_hunt_bias(),
            hunts,
            "ra2 {ra2}, {buildings} buildings"
        );
    }
}

fn house(name: InternedId, side: i32) -> HouseState {
    HouseState::new(name, side, None, false, 0, 10)
}

#[test]
fn gsi_04_05_update_anger_nodes_wraps_and_selects_first_positive_eligible_peer() {
    let mut interner = StringInterner::new();
    let owner = interner.intern("OWNER");
    let allied = interner.intern("ALLIED");
    let defeated = interner.intern("DEFEATED");
    let missing = interner.intern("MISSING");
    let second = interner.intern("SECOND");
    let first = interner.intern("FIRST");
    let unregistered = interner.intern("UNREGISTERED");
    assert!(
        second < first,
        "fixture intern order must oppose the equal-score House order"
    );
    let mut defeated_house = house(defeated, 2);
    defeated_house.set_is_defeated_for_test(true);
    let mut houses = [
        house(owner, 0),
        house(allied, 1),
        defeated_house,
        house(first, 3),
        house(second, 4),
    ]
    .into_iter()
    .collect::<crate::sim::houses::Houses>();
    let alliances = HouseAlliances::new(HouseAllianceMap::from([(
        "OWNER".to_string(),
        BTreeSet::from(["ALLIED".to_string()]),
    )]));
    {
        let anger = houses.get_mut(&owner).unwrap().grudge_scores_mut_for_test();
        anger.insert(allied, 99);
        anger.insert(defeated, 98);
        anger.insert(missing, 97);
        anger.insert(first, 7);
        anger.insert(second, 7);
    }

    update_anger_nodes(
        &mut houses,
        &alliances,
        &interner,
        owner,
        first,
        0,
        RulePolicy::stock_multiplayer(),
        false,
        None,
    );
    assert_eq!(houses[&owner].enemy_house(), Some(first));

    houses
        .get_mut(&owner)
        .unwrap()
        .set_enemy_house_for_test(None);
    let missing_score = houses[&owner].grudge_scores()[&missing];
    update_anger_nodes(
        &mut houses,
        &alliances,
        &interner,
        owner,
        missing,
        5,
        RulePolicy::stock_multiplayer(),
        false,
        None,
    );
    assert_eq!(houses[&owner].grudge_scores()[&missing], missing_score);
    assert_eq!(
        houses[&owner].enemy_house(),
        Some(first),
        "a rejected in-order null peer still triggers the full ordered rescan"
    );

    houses
        .get_mut(&owner)
        .unwrap()
        .grudge_scores_mut_for_test()
        .insert(first, i32::MAX);
    houses
        .get_mut(&owner)
        .unwrap()
        .grudge_scores_mut_for_test()
        .insert(second, 1);
    update_anger_nodes(
        &mut houses,
        &alliances,
        &interner,
        owner,
        first,
        1,
        RulePolicy::stock_multiplayer(),
        false,
        None,
    );
    assert_eq!(houses[&owner].grudge_scores()[&first], i32::MIN);
    assert_eq!(houses[&owner].enemy_house(), Some(second));

    update_anger_nodes(
        &mut houses,
        &alliances,
        &interner,
        owner,
        unregistered,
        5,
        RulePolicy::stock_multiplayer(),
        false,
        None,
    );
    assert!(!houses[&owner].grudge_scores().contains_key(&unregistered));
    assert_eq!(houses[&owner].enemy_house(), Some(second));
    houses
        .get_mut(&owner)
        .unwrap()
        .grudge_scores_mut_for_test()
        .insert(second, 0);
    update_anger_nodes(
        &mut houses,
        &alliances,
        &interner,
        owner,
        owner,
        5,
        RulePolicy::stock_multiplayer(),
        false,
        None,
    );
    assert!(!houses[&owner].grudge_scores().contains_key(&owner));
    assert_eq!(houses[&owner].enemy_house(), None);
}

#[test]
fn gsi_04_05_sparse_zero_updates_preserve_representation_and_rescan() {
    let mut interner = StringInterner::new();
    let owner = interner.intern("OWNER");
    let first = interner.intern("FIRST");
    let second = interner.intern("SECOND");
    let mut houses = [house(owner, 0), house(first, 1), house(second, 2)]
        .into_iter()
        .collect::<crate::sim::houses::Houses>();
    houses
        .get_mut(&owner)
        .unwrap()
        .grudge_scores_mut_for_test()
        .insert(second, 5);
    houses
        .get_mut(&owner)
        .unwrap()
        .set_enemy_house_for_test(Some(first));

    update_anger_nodes(
        &mut houses,
        &HouseAlliances::default(),
        &interner,
        owner,
        first,
        0,
        RulePolicy::stock_multiplayer(),
        false,
        None,
    );
    assert!(!houses[&owner].grudge_scores().contains_key(&first));
    assert_eq!(houses[&owner].enemy_house(), Some(second));

    houses
        .get_mut(&owner)
        .unwrap()
        .grudge_scores_mut_for_test()
        .insert(first, 5);
    houses
        .get_mut(&owner)
        .unwrap()
        .set_enemy_house_for_test(None);
    update_anger_nodes(
        &mut houses,
        &HouseAlliances::default(),
        &interner,
        owner,
        first,
        -5,
        RulePolicy::stock_multiplayer(),
        false,
        None,
    );
    assert_eq!(houses[&owner].grudge_scores().get(&first), Some(&0));
    assert_eq!(houses[&owner].enemy_house(), Some(second));
}

#[test]
fn gsi_04_05_anger_decay_uses_signed_frame_boundaries_and_strict_score_gate() {
    let mut interner = StringInterner::new();
    let owner = interner.intern("OWNER");
    let minimum = interner.intern("MINIMUM");
    let zero = interner.intern("ZERO");
    let one = interner.intern("ONE");
    let two = interner.intern("TWO");
    let house_order = [owner, minimum, zero, one, two];
    let mut base = house(owner, 0);
    base.grudge_scores_mut_for_test().insert(minimum, i32::MIN);
    base.grudge_scores_mut_for_test().insert(zero, 0);
    base.grudge_scores_mut_for_test().insert(one, 1);
    base.grudge_scores_mut_for_test().insert(two, 2);

    for frame in [99, 101] {
        let mut unchanged = base.clone();
        unchanged.decay_anger_scores(&house_order, frame);
        assert_eq!(unchanged.grudge_scores(), base.grudge_scores());
    }
    for frame in [100, -100, 0] {
        let mut decayed = base.clone();
        decayed.decay_anger_scores(&house_order, frame);
        assert_eq!(decayed.grudge_scores()[&minimum], i32::MIN);
        assert_eq!(decayed.grudge_scores()[&zero], 0);
        assert_eq!(decayed.grudge_scores()[&one], 1);
        assert_eq!(decayed.grudge_scores()[&two], 1);
    }
}

#[test]
fn gsi_04_05_anger_decay_does_not_reselect_enemy() {
    let mut interner = StringInterner::new();
    let owner = interner.intern("OWNER");
    let selected = interner.intern("SELECTED");
    let stronger = interner.intern("STRONGER");
    let house_order = [owner, selected, stronger];
    let mut owner_house = house(owner, 0);
    owner_house.grudge_scores_mut_for_test().insert(selected, 2);
    owner_house.grudge_scores_mut_for_test().insert(stronger, 5);
    owner_house.set_enemy_house_for_test(Some(selected));

    owner_house.decay_anger_scores(&house_order, 100);

    assert_eq!(owner_house.grudge_scores()[&selected], 1);
    assert_eq!(owner_house.grudge_scores()[&stronger], 4);
    assert_eq!(owner_house.enemy_house(), Some(selected));
}

#[test]
fn all_to_hunt_override_is_persistent_and_follows_designated_enemy() {
    let owner = InternedId::from_index(1);
    let first_enemy = InternedId::from_index(2);
    let second_enemy = InternedId::from_index(3);
    let bystander = InternedId::from_index(4);
    let mut house = HouseState::new(owner, 0, None, false, 0, 10);

    house.set_enemy_house_for_test(Some(first_enemy));
    assert_eq!(all_to_hunt_score_override(&house, bystander), None);

    house.strategy_emergency_mut().set_all_to_hunt_bias();
    assert_eq!(all_to_hunt_score_override(&house, first_enemy), None);
    assert_eq!(all_to_hunt_score_override(&house, bystander), Some(1));

    house.set_enemy_house_for_test(Some(second_enemy));
    assert_eq!(all_to_hunt_score_override(&house, first_enemy), Some(1));
    assert_eq!(all_to_hunt_score_override(&house, second_enemy), None);

    house.set_enemy_house_for_test(None);
    assert_eq!(all_to_hunt_score_override(&house, bystander), None);
    assert!(house.strategy_emergency().all_to_hunt_bias());
}

/// VERA's RA2 Mode lobby teams (game.exe's lobby has none): with a
/// computer slot on a team, Computer_Paranoid stays off and game.exe's
/// search passes the house's allies, so a computer next to its teammate
/// still finds an enemy. Without teams, as in game.exe, the nearest house
/// takes the anger point, ally or not.
#[test]
fn ra2_enemy_search_passes_allies_with_lobby_teams() {
    for teams in [false, true] {
        let (mut sim, names) = houses(true, 3);
        for (&name, centre) in names.iter().zip([(10, 10), (10, 12), (20, 20)]) {
            sim.houses
                .get_mut(&name)
                .unwrap()
                .set_base_center_for_test(Some(centre));
        }
        let [owner, teammate, other] = names[..] else {
            panic!("three houses");
        };
        let key = |id| sim.interner.resolve(id).to_string();
        let (owner_key, teammate_key) = (key(owner), key(teammate));
        sim.house_alliances_mut_for_test()
            .insert(owner_key.clone(), BTreeSet::from([teammate_key.clone()]));
        sim.house_alliances_mut_for_test()
            .insert(teammate_key, BTreeSet::from([owner_key]));
        if teams {
            sim.session.set_computer_slot_has_team();
        }
        pick_enemy(
            &sim.interner,
            &sim.session,
            &sim.house_alliances,
            &mut sim.houses,
            owner,
            false,
            None,
            true,
        );
        let house = &sim.houses[&owner];
        if teams {
            assert_eq!(house.enemy_house(), Some(other));
        } else {
            assert_eq!(house.grudge_scores().get(&teammate), Some(&1));
            assert_eq!(house.enemy_house(), None);
        }
    }
}

#[test]
fn ra2_nearest_enemy_falls_back_to_the_modes_search_when_all_are_allies() {
    for teams in [false, true] {
        let (mut sim, names) = houses(true, 3);
        let [owner, far, near] = names[..] else {
            panic!("three houses")
        };
        for (&id, centre) in names.iter().zip([(10, 10), (40, 40), (10, 12)]) {
            sim.houses
                .get_mut(&id)
                .unwrap()
                .set_base_center_for_test(Some(centre));
        }
        let owner_name = sim.interner.resolve(owner).to_owned();
        let allies = [far, near].map(|id| sim.interner.resolve(id).to_owned());
        sim.house_alliances_mut_for_test()
            .insert(owner_name, BTreeSet::from(allies));
        if teams {
            sim.session.set_computer_slot_has_team();
        }
        pick_enemy(
            &sim.interner,
            &sim.session,
            &sim.house_alliances,
            &mut sim.houses,
            owner,
            false,
            Some(RA2_NEAREST),
            true,
        );
        let house = &sim.houses[&owner];
        assert_eq!(house.enemy_house(), None);
        assert_eq!(house.grudge_scores().get(&far), None);
        assert_eq!(house.grudge_scores().get(&near), (!teams).then_some(&1));
    }
}

const RA2_NEAREST: NearestEnemy<'static> = NearestEnemy {
    terrain: None,
    ra2: true,
};

/// VERA `[General] AINearestEnemy=` in RA2 mode: game.exe's centres
/// ([`HouseState::ra2_center_coord`], no alternate centre) and distances, with the
/// option's own rules: allies are left out, and equal anger goes to the
/// nearer house.
#[test]
fn ra2_ai_nearest_enemy_measures_game_exe_centres() {
    let (mut sim, names) = houses(true, 4);
    for (index, (centre, alternate)) in [
        ((10, 10), (0, 0)),
        // Nearest by its alternate centre, which RA2 has not.
        ((40, 40), (11, 11)),
        ((20, 20), (0, 0)),
        // Nearest, and an ally.
        ((10, 12), (0, 0)),
    ]
    .into_iter()
    .enumerate()
    {
        let house = sim.houses.get_mut(&names[index]).unwrap();
        house.set_base_center_for_test(Some(centre));
        house.set_alternate_base_center_for_test(alternate);
    }
    let owner = names[0];
    let owner_name = sim.interner.resolve(owner).to_string();
    let ally = sim.interner.resolve(names[3]).to_string();
    sim.house_alliances_mut_for_test()
        .insert(owner_name, BTreeSet::from([ally]));
    let origin = RA2_NEAREST.centre(&sim.houses[&owner]);
    assert_eq!(
        RA2_NEAREST.distance(origin, &sim.houses[&names[1]]),
        ra2_center_distance(origin, sim.houses[&names[1]].ra2_center_coord())
    );

    let mut searched = sim.houses.clone();
    pick_enemy(
        &sim.interner,
        &sim.session,
        &sim.house_alliances,
        &mut searched,
        owner,
        false,
        Some(RA2_NEAREST),
        true,
    );
    assert_eq!(searched[&owner].enemy_house(), Some(names[2]), "search");

    let mut tied = sim.houses.clone();
    for &peer in &names[1..] {
        tied.get_mut(&owner)
            .unwrap()
            .grudge_scores_mut_for_test()
            .insert(peer, 5);
    }
    update_anger_nodes(
        &mut tied,
        &sim.house_alliances,
        &sim.interner,
        owner,
        owner,
        0,
        RulePolicy::stock_multiplayer(),
        false,
        Some(RA2_NEAREST),
    );
    assert_eq!(tied[&owner].enemy_house(), Some(names[2]), "equal anger");

    // Without a base centre of its own (an alternate one only) the house
    // does not search.
    let mut alone = sim.houses.clone();
    let house = alone.get_mut(&owner).unwrap();
    house.set_base_center_for_test(None);
    house.set_alternate_base_center_for_test((10, 10));
    pick_enemy(
        &sim.interner,
        &sim.session,
        &sim.house_alliances,
        &mut alone,
        owner,
        false,
        Some(RA2_NEAREST),
        true,
    );
    assert_eq!(alone[&owner].enemy_house(), None, "no centre");
}

/// The enemy the rescan picked when it looked every peer up and measured
/// it before reading its anger: what [`update_anger_nodes`] must still pick.
fn enemy_by_full_rescan(
    sim: &Simulation,
    owner: InternedId,
    nearest_enemy: Option<NearestEnemy<'_>>,
) -> Option<InternedId> {
    let house = &sim.houses[&owner];
    let origin = nearest_enemy
        .filter(|nearest| nearest.has_centre(house))
        .map(|nearest| (nearest, nearest.centre(house)));
    let mut best_score = 0;
    let mut best_distance = i32::MAX;
    let mut best_house = None;
    for &candidate_id in sim.houses.order() {
        if candidate_id == owner {
            continue;
        }
        let Some(candidate) = sim.houses.get(&candidate_id) else {
            continue;
        };
        let score = house
            .grudge_scores()
            .get(&candidate_id)
            .copied()
            .unwrap_or(0);
        let distance = origin.map_or(0, |(nearest, origin)| nearest.distance(origin, candidate));
        let nearer_tie = nearest_enemy.is_some()
            && best_house.is_some()
            && score == best_score
            && distance < best_distance;
        if (score > best_score || nearer_tie)
            && !candidate.is_defeated()
            && !sim
                .house_alliances
                .is_allied(&sim.interner, owner, candidate_id)
        {
            best_score = score;
            best_distance = distance;
            best_house = Some(candidate_id);
        }
    }
    best_house
}

/// The rescan reads a peer's anger first and passes one that cannot win
/// before its lookup or before its distance's root: it picks the enemy the
/// full rescan picks, ties included, and its peers' centres stamp the
/// shared Dummy as they did, centres off the map included.
#[test]
fn anger_rescan_reading_anger_first_picks_as_the_full_rescan() {
    let grid = crate::map::resolved_terrain::test_flat_ground_grid(213);
    let dummy = grid.shared_cell_dummy();
    let yr_nearest = NearestEnemy {
        terrain: Some(&grid),
        ra2: false,
    };
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = |bound: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % bound
    };
    for case in 0..120 {
        let (mut sim, names) = houses(true, 8);
        let owner = names[0];
        let owner_name = sim.interner.resolve(owner).to_string();
        for (index, &id) in names.iter().enumerate() {
            // A centre on the map, none, or one off it (a Dummy lookup).
            let centre = match next(4) {
                0 => None,
                1 => Some((250 + next(9) as u16, 240)),
                _ => Some((1 + next(200) as u16, 1 + next(200) as u16)),
            };
            let house = sim.houses.get_mut(&id).unwrap();
            house.set_base_center_for_test(centre);
            if index == 0 {
                continue;
            }
            house.set_is_defeated_for_test(next(5) == 0);
            // Few scores, so equal anger is common; a zero may be stored.
            let score = [-3, 0, 0, 1, 2, 5, 5, 7][next(8) as usize];
            if score != 0 || next(2) == 0 {
                sim.houses
                    .get_mut(&owner)
                    .unwrap()
                    .grudge_scores_mut_for_test()
                    .insert(id, score);
            }
            if next(4) == 0 {
                let ally = sim.interner.resolve(id).to_string();
                sim.house_alliances_mut_for_test()
                    .entry(owner_name.clone())
                    .or_default()
                    .insert(ally);
            }
        }
        for nearest in [None, Some(yr_nearest), Some(RA2_NEAREST)] {
            dummy.stamp_coord(-7, -7);
            let expected = enemy_by_full_rescan(&sim, owner, nearest);
            let stamped = dummy.snapshot();
            dummy.stamp_coord(-7, -7);
            let mut rescanned = sim.houses.clone();
            update_anger_nodes(
                &mut rescanned,
                &sim.house_alliances,
                &sim.interner,
                owner,
                owner,
                0,
                RulePolicy::stock_multiplayer(),
                false,
                nearest,
            );
            assert_eq!(
                rescanned[&owner].enemy_house(),
                expected,
                "case {case}, nearest {}",
                nearest.is_some()
            );
            assert_eq!(dummy.snapshot(), stamped, "case {case}: the Dummy's stamps");
        }
    }
}
