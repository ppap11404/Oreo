//! Bounded original HasOccurred71E940/StateA71F950/StateB71F9C0 and
//! Register7264C0 comparisons. Object damage emission is tested by its owner.

use super::tests::{event_ingress_fixture, install_event_ingress_map, spawn_event_ingress_unit};
use super::*;
use crate::sim::movement::ground_pose::set_object_height;
use crate::sim::rng::SimRng;
/// DamageArea 75F423 passes the same damage pointer to every occupant. A
/// surviving tagged hit raises event 6 at 5F57D9; action 37 allies the Houses
/// before the next receiver checks its live attacker at 701CB9.
#[test]
fn a_wave_hit_can_ally_the_next_receiver_before_it_writes_the_shared_damage() {
    use crate::sim::combat::TargetKind;
    use crate::sim::projectile::ProjectileCoord;
    use crate::sim::wave::{Wave, WaveRecordedCell};

    let _stock = crate::rules::ares_switch::read_ares_way(false);
    let (mut sim, rules, _, houses) = super::tests::event_ingress_fixture_with_rules(
        "[SONIC]\nDamage=1\nIsSonic=yes\nAmbientDamage=20\nWarhead=SA\n\
         [SA]\nAffectsAllies=no\n[InfantryTypes]\n2=E1\n3=E2\n\
         [E1]\nStrength=100\nArmor=none\nSpeed=0\nSpeedType=Foot\nFearless=yes\n\
         Locomotor={4A582744-9839-11d1-B709-00A024DDAFD1}\n\
         [E2]\nStrength=100\nArmor=none\nPrimary=SONIC\nSpeed=0\nSpeedType=Foot\nFearless=yes\n\
         Locomotor={4A582744-9839-11d1-B709-00A024DDAFD1}\n\
         [ENGINEER]\nStrength=100\nArmor=none\nSpeed=0\nFearless=yes\n",
    );
    let map = install_event_ingress_map(
        &mut sim,
        &rules,
        "[Triggers]\nALLY=Country7,<none>,Ally on hit,0,1,1,1,0\n\
         [Tags]\nHIT=0,Ally on hit,ALLY\n[Events]\nALLY=1,6,0,0\n\
         [Actions]\nALLY=1,37,0,0,0,0,0,0,A\n[Infantry]\n\
         0=House2,ENGINEER,256,17,15,1,Sleep,0,None,0,-1,0,1,1\n\
         1=House1,E1,256,17,15,2,Sleep,0,None,0,-1,0,1,1\n\
         2=House1,E2,256,17,15,3,Sleep,0,HIT,0,-1,0,1,1\n",
    );
    assert_eq!(sim.spawn_from_map(&map.entities, Some(&rules)), 3);
    let firer = sim.spawn_object("E2", "House0", 15, 15, 0, &rules).unwrap();
    assert_eq!(rules.object("E2").unwrap().primary(), Some("SONIC"));
    assert!(
        !sim.house_alliances()
            .is_allied(sim.interner(), houses[0], houses[1])
    );

    let occupants: Vec<_> = sim
        .occupancy()
        .get(17, 15)
        .unwrap()
        .iter()
        .map(|slot| slot.entity_id)
        .collect();
    let types: Vec<_> = occupants
        .iter()
        .map(|&id| sim.resolve(sim.entities().get(id).unwrap().type_ref()))
        .collect();
    assert_eq!(types, ["E2", "E1", "ENGINEER"]);

    let mut wave = Wave::new_owned(
        0,
        firer,
        TargetKind::Cell(17, 15),
        ProjectileCoord::new(15 * 256, 15 * 256, 0),
        ProjectileCoord::new(17 * 256, 15 * 256, 0),
    );
    wave.set_active_geometry_for_test(false);
    wave.set_decaying_for_test(true);
    wave.replace_recorded_cells(vec![WaveRecordedCell::real(17, 15)]);
    let id = sim.substrate.allocate_stable_id();
    sim.admit_wave(id, wave);
    assert!(sim.object_ai_visit_one(id, Some(&rules), &mut Default::default()));

    assert!(
        sim.house_alliances()
            .is_allied(sim.interner(), houses[0], houses[1])
    );
    let health: Vec<_> = occupants
        .iter()
        .map(|&id| sim.entities().get(id).unwrap().health.current())
        .collect();
    assert_eq!(health, [80, 100, 99]);
}

#[test]
fn explosion_damage_tag_chain_respects_depth_and_recovers_on_a_small_stack() {
    // Fix the stack size so a larger RUST_MIN_STACK cannot hide recursive
    // Execute -> AreaDamage -> ObjectHealth -> Tag -> Spring frames.
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            let (mut sim, rules, overlays, houses) = super::tests::event_ingress_fixture_with_rules(
                // This fixture appends rules inside TAGUNIT's section. Root
                // the weapon before the production WeaponType reading pass.
                "Primary=ChainBlast\n\
             [ChainBlast]\nDamage=1\nROF=1\nRange=1\nProjectile=ChainInviso\nWarhead=ChainWH\n\
             [ChainInviso]\nInviso=yes\n\
             [ChainWH]\nCellSpread=0\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n",
            );
            assert_eq!(rules.weapon_by_array_index(0).unwrap().id, "ChainBlast");
            assert_eq!(rules.weapon_by_array_index(0).unwrap().warhead.as_deref(), Some("ChainWH"));
            let count = MAX_TRIGGER_SPRING_DEPTH + 1;
            let (mut triggers, mut tags, mut events, mut actions, mut waypoints) = (
                String::from("[Triggers]\n"),
                String::from("[Tags]\n"),
                String::from("[Events]\n"),
                String::from("[Actions]\n"),
                String::from("[Waypoints]\n"),
            );
            let mut targets = Vec::new();
            for index in 0..=count {
                let cell = (10 + 2 * (index % 6) as u16, 10 + 2 * (index / 6) as u16);
                targets.push(spawn_event_ingress_unit(&mut sim, &rules, houses[0], cell));
                triggers.push_str(&format!("TR{index:02}=Country0,<none>,Chain,0,1,1,1,0\n"));
                // One-shot Tags avoid latched callbacks springing again on the
                // same receiver's later events while the first chain unwinds.
                tags.push_str(&format!("TAG{index:02}=0,Chain,TR{index:02}\n"));
                events.push_str(&format!("TR{index:02}=1,41,0,0\n"));
                waypoints.push_str(&format!(
                    "{}={}\n",
                    26 + index,
                    u32::from(cell.1) * 1000 + u32::from(cell.0)
                ));
                if index + 1 < count {
                    // Two-letter tokens AA.. begin at waypoint 26.
                    let next = (index + 1) as u8;
                    let token = format!(
                        "{}{}",
                        char::from(b'A' + next / 26),
                        char::from(b'A' + next % 26)
                    );
                    actions.push_str(&format!("TR{index:02}=1,42,0,0,0,0,0,0,{token}\n"));
                } else {
                    let marker = if index == count { 10 } else { 9 };
                    actions.push_str(&format!("TR{index:02}=1,28,0,{marker},0,0,0,0,A\n"));
                }
            }
            let map = install_event_ingress_map(
                &mut sim,
                &rules,
                &format!("{triggers}{tags}{events}{actions}{waypoints}"),
            );
            sim.session.install_waypoints(&map.waypoints);
            for (index, &target) in targets.iter().enumerate() {
                attach_object_trigger_tag(&sim.session, &mut sim.scenario_rng, &mut sim.trigger_runtime, target, Some(&format!("TAG{index:02}")));
            }
            super::tests::event_ingress_damage(
                &mut sim,
                &rules,
                &overlays,
                targets[0],
                crate::sim::combat::RAD_NO_ATTACKER,
                1,
                &mut FrameEffects::default(),
            );
            assert_eq!(
                sim.trigger_runtime
                    .action_trace
                    .iter()
                    .filter(|row| row.0 == 42)
                    .count(),
                MAX_TRIGGER_SPRING_DEPTH,
            );
            assert_eq!(
                sim.entities()
                    .get(targets[count - 1])
                    .unwrap()
                    .health
                    .current(),
                99,
                "real damage reaches the refused Tag"
            );
            assert!(
                !global_variables(&sim.trigger_runtime)[9],
                "the next nested Spring is refused"
            );
            sim.trigger_runtime.action_trace.clear();
            super::tests::event_ingress_damage(
                &mut sim,
                &rules,
                &overlays,
                targets[count],
                crate::sim::combat::RAD_NO_ATTACKER,
                1,
                &mut FrameEffects::default(),
            );
            assert!(
                global_variables(&sim.trigger_runtime)[10],
                "the next production damage dispatch recovers"
            );
            assert_eq!(sim.trigger_runtime.action_trace, [(28, 10)]);
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn retail_no_dock_crash_springs_41_before_record_kill() {
    use crate::sim::world::LifecycleTestEvent;

    let Some(retail) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
        return;
    };
    let rules = retail.rules;
    let object = rules.object("ORCA").unwrap();
    assert!(object.airport_bound && !object.dock.is_empty());
    let mut sim = crate::sim::arena_fixture::rival_arena(&rules, 5);
    sim.session
        .set_game_mode(crate::sim::scenario_session::ScenarioGameMode::Skirmish);
    let aircraft = sim
        .spawn_object("ORCA", "Americans", 15, 15, 0, &rules)
        .unwrap();
    let owner = sim.entities().get(aircraft).unwrap().owner();
    sim.houses
        .get_mut(&owner)
        .unwrap()
        .set_country_for_test(Some(owner));
    // Supplied airborne idle-entry boundary; the separate game replay uses
    // ordinary Move from the ground to reach this no-dock caller naturally.
    set_object_height(
        sim.playfield_bounds(),
        sim.object_placement_scope_depth(),
        &mut sim.substrate,
        &sim.interner,
        &sim.building_upgrade_art_names,
        &sim.session,
        &sim.fog,
        &mut sim.lifecycle_test_events,
        &mut sim.houses,
        &mut sim.map.zone_grid,
        &mut sim.map.path_grid,
        &mut sim.map.structure_navigation_cells,
        &mut sim.map.resolved_terrain,
        sim.map.bridge_state.as_ref(),
        &mut sim.map.overlay_grid,
        &mut sim.map.smudge_grid,
        &mut sim.dirty_cells,
        &mut sim.power_states,
        &sim.trigger_runtime,
        aircraft,
        object.flight_level(rules.general.flight_level),
        &rules,
        &mut FrameEffects::default(),
    );
    assert_eq!(
        sim.entities().get(aircraft).unwrap().health.current(),
        object.strength
    );
    install_event_ingress_map(
        &mut sim,
        &rules,
        "[Triggers]\nFIRST=Americans,DEATH,Crash,0,1,1,1,0\n\
         DEATH=Americans,<none>,Kill,0,1,1,1,0\n\
         [Tags]\nTAG=1,Crash,FIRST\n\
         [Events]\nFIRST=1,41,0,0\nDEATH=1,29,0,0\n\
         [Actions]\nFIRST=1,28,0,41,0,0,0,0,A\n\
         DEATH=1,28,0,29,0,0,0,0,A\n",
    );
    assert_eq!(
        resolve_trigger_house(&sim.interner, &sim.houses, Some("Americans"), &rules),
        Some(owner)
    );
    attach_object_trigger_tag(
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.trigger_runtime,
        aircraft,
        Some("TAG"),
    );
    let tag = sim.trigger_runtime.attachments[&TagAttachment::Object(aircraft)];
    sim.trigger_runtime.dispatch_trace.clear();
    sim.clear_lifecycle_test_events_for_test();
    sim.scenario_rng = SimRng::new(5);
    let (_, draws) = crate::sim::rng::trace_draws(|| {
        crate::sim::aircraft::enter_idle_mode_for(
            &mut sim,
            aircraft,
            &rules,
            &mut FrameEffects::default(),
        );
    });
    // Crash4DEC0F raises41 before RecordKill4DEC51 can raise29. The sole
    // Repeat1 attachment must detach on41, excluding the linked29 action.
    assert!(global_variables(&sim.trigger_runtime)[41]);
    assert!(!global_variables(&sim.trigger_runtime)[29]);
    assert_eq!(sim.trigger_runtime.dispatch_trace, [(tag, 41)]);
    assert!(!object_has_trigger_tag(&sim.trigger_runtime, aircraft));
    assert_eq!(sim.houses[&owner].stats().units_lost(), 1);
    assert_eq!(sim.lifecycle_test_events_for_test().iter().filter(|event| {
        matches!(event, LifecycleTestEvent::RecordKillBookkeeping { stable_id } if *stable_id == aircraft)
    }).count(), 1);
    let plane = sim.entities().get(aircraft).unwrap();
    assert_eq!(plane.health.current(), 0);
    assert!(plane.lifecycle.object_alive() && plane.crash.is_crashing());
    assert_eq!(
        draws.len(),
        3,
        "the seed5 spin boundary adds no Trigger RNG draws"
    );
}

#[test]
fn live_crash_with_attacker_keeps_both_41_visits() {
    let (mut sim, rules, _overlays, houses) = event_ingress_fixture();
    let victim = spawn_event_ingress_unit(&mut sim, &rules, houses[0], (15, 15));
    let attacker = spawn_event_ingress_unit(&mut sim, &rules, houses[1], (17, 15));
    set_object_height(
        sim.playfield_bounds(),
        sim.object_placement_scope_depth(),
        &mut sim.substrate,
        &sim.interner,
        &sim.building_upgrade_art_names,
        &sim.session,
        &sim.fog,
        &mut sim.lifecycle_test_events,
        &mut sim.houses,
        &mut sim.map.zone_grid,
        &mut sim.map.path_grid,
        &mut sim.map.structure_navigation_cells,
        &mut sim.map.resolved_terrain,
        sim.map.bridge_state.as_ref(),
        &mut sim.map.overlay_grid,
        &mut sim.map.smudge_grid,
        &mut sim.dirty_cells,
        &mut sim.power_states,
        &sim.trigger_runtime,
        victim,
        512,
        &rules,
        &mut FrameEffects::default(),
    );
    install_event_ingress_map(
        &mut sim,
        &rules,
        "[Triggers]\nHIT=Country0,FIRST,Hit,0,1,1,1,0\n\
         FIRST=Country0,<none>,First,0,1,1,1,0\n\
         [Events]\nHIT=1,38,0,0\nFIRST=1,41,0,0\n\
         [Actions]\nHIT=1,28,0,38,0,0,0,0,A\nFIRST=1,28,0,41,0,0,0,0,A\n\
         [Tags]\nTAG=2,Crash,HIT\n",
    );
    attach_object_trigger_tag(
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.trigger_runtime,
        victim,
        Some("TAG"),
    );
    sim.trigger_runtime.dispatch_trace.clear();
    assert!(sim.foot_crash(victim, Some(attacker), &rules, &mut FrameEffects::default(),));
    // Crash4DEBEC/4DEC0F/4DEC36: the persistent Tag survives all three
    // visits, including the second41 carrying the retained attacker.
    assert_eq!(
        sim.trigger_runtime
            .dispatch_trace
            .iter()
            .take(3)
            .map(|row| row.1)
            .collect::<Vec<_>>(),
        [38, 41, 41],
    );
    // ResetTimers726400 clears only13/51 completion bits. These discrete
    // nodes remain latched and may spring again during later RecordKill visits.
    assert!(
        global_variables(&sim.trigger_runtime)[38] && global_variables(&sim.trigger_runtime)[41]
    );
    assert!(object_has_trigger_tag(&sim.trigger_runtime, victim));
}

#[test]
fn crash_stops_when_a_real_tag_action_uninits_before_or_during_record_kill() {
    for kind in [41, 29] {
        let (mut sim, rules, _overlays, houses) = event_ingress_fixture();
        let victim = spawn_event_ingress_unit(&mut sim, &rules, houses[0], (15, 15));
        assert!(!rules.object("TAGUNIT").unwrap().crashable);
        // Supplied shared-Foot boundary: C4 on this non-Crashable Unit
        // reaches UnInit, rather than an Aircraft's nested dead-HP Crash.
        set_object_height(
            sim.playfield_bounds(),
            sim.object_placement_scope_depth(),
            &mut sim.substrate,
            &sim.interner,
            &sim.building_upgrade_art_names,
            &sim.session,
            &sim.fog,
            &mut sim.lifecycle_test_events,
            &mut sim.houses,
            &mut sim.map.zone_grid,
            &mut sim.map.path_grid,
            &mut sim.map.structure_navigation_cells,
            &mut sim.map.resolved_terrain,
            sim.map.bridge_state.as_ref(),
            &mut sim.map.overlay_grid,
            &mut sim.map.smudge_grid,
            &mut sim.dirty_cells,
            &mut sim.power_states,
            &sim.trigger_runtime,
            victim,
            512,
            &rules,
            &mut FrameEffects::default(),
        );
        install_event_ingress_map(
            &mut sim,
            &rules,
            &format!(
                "[Triggers]\nKILL=Country0,<none>,Kill,0,1,1,1,0\n\
                 [Events]\nKILL=1,{kind},0,0\n\
                 [Actions]\nKILL=1,32,0,0,0,0,0,0,A\n[Tags]\nTAG=2,Kill,KILL\n",
            ),
        );
        attach_object_trigger_tag(
            &sim.session,
            &mut sim.scenario_rng,
            &mut sim.trigger_runtime,
            victim,
            Some("TAG"),
        );
        let (accepted, draws) = crate::sim::rng::trace_draws(|| {
            sim.foot_crash(victim, None, &rules, &mut FrameEffects::default())
        });
        assert!(
            accepted,
            "event{kind}: a callback removal still accepts Crash"
        );
        let entity = sim.entities().get(victim).unwrap();
        assert!(!entity.is_object_alive(), "event{kind}: real C4/UnInit");
        assert_eq!(entity.health.current(), 0);
        assert!(
            !entity.crash.is_crashing(),
            "event{kind}: no outer crash tail"
        );
        assert!(entity.rocking.is_none());
        if kind == 41 {
            assert_eq!(
                sim.houses[&houses[0]].stats().units_lost(),
                1,
                "the prefix callback's kill is not booked again by outer Crash"
            );
        }
        assert!(
            draws.is_empty(),
            "event{kind}: this minimal death adds no spin draws"
        );
    }
}

/// RecordTheKill(NULL) can synchronously run a tag action on the very
/// vehicle being captured. A retained record is not a transferable actor.
fn check_transfer_retirement(kind: u8, capture: bool) {
    let (mut sim, rules, overlays, houses) =
        super::tests::event_ingress_fixture_with_rules("Cost=440\n");
    let (old, new) = (houses[0], houses[1]);
    assert_eq!(
        sim.cost_of(old, rules.object("TAGUNIT").unwrap(), &rules),
        440,
        "fixture price"
    );
    let victim = spawn_event_ingress_unit(&mut sim, &rules, old, (15, 15));
    let vehicle = sim.entities().get(victim).unwrap();
    let category = vehicle.category();
    let ty = vehicle.type_ref();
    assert_eq!(sim.houses[&old].tracking().active_count(category, ty), 1);
    assert_eq!(sim.houses[&new].tracking().active_count(category, ty), 0);
    let score = sim.houses[&new].economy().score();
    let owned = sim.houses[&new].tracking().owned_count(category, ty);
    if kind != 0 {
        let action = if capture { "14,0,7" } else { "32,0,0" };
        install_event_ingress_map(
            &mut sim,
            &rules,
            &format!(
                "[Triggers]\nKILL=Country0,<none>,Kill,0,1,1,1,0\n\
                 [Events]\nKILL=1,{kind},0,0\n\
                 [Actions]\nKILL=1,{action},0,0,0,0,A\n[Tags]\nTAG=2,Kill,KILL\n",
            ),
        );
        attach_object_trigger_tag(
            &sim.session,
            &mut sim.scenario_rng,
            &mut sim.trigger_runtime,
            victim,
            Some("TAG"),
        );
    }
    sim.change_owner_with_rules(
        victim,
        new,
        &rules,
        Some(&overlays),
        &mut FrameEffects::default(),
    );
    let vehicle = sim.entities().get(victim).unwrap();
    if kind == 0 || capture {
        assert_eq!(vehicle.owner(), new);
        assert!(vehicle.is_object_alive());
        assert_eq!(sim.houses[&new].economy().score(), score + 440);
        assert_eq!(sim.houses[&new].tracking().active_count(category, ty), 1);
        assert_eq!(sim.houses[&old].tracking().active_count(category, ty), 0);
        assert_eq!(
            sim.houses[&new].tracking().owned_count(category, ty),
            owned + 1
        );
        assert!(sim.substrate.occupancy.contains_entity(15, 15, victim));
        return;
    }
    assert!(
        !vehicle.is_object_alive() && vehicle.death.is_dying(),
        "event {kind} must dispatch action 32"
    );
    assert_eq!(vehicle.owner(), old, "event {kind} retired before transfer");
    assert_eq!(
        sim.houses[&new].economy().score(),
        score,
        "event {kind} price"
    );
    assert_eq!(sim.houses[&new].tracking().owned_count(category, ty), owned);
    assert!(!sim.substrate.occupancy.contains_entity(15, 15, victim));
    sim.process_pending_delete();
    assert!(sim.entities().get(victim).is_none());
    for owner in [old, new] {
        assert_eq!(sim.houses[&owner].tracking().owned_count(category, ty), 0);
        assert_eq!(
            sim.houses[&owner].tracking().active_count(category, ty),
            0,
            "active registration"
        );
    }
}

#[test]
fn transfer_retirement_stops_at_event29_before_price_or_tracking() {
    check_transfer_retirement(29, false);
}

#[test]
fn transfer_retirement_stops_at_event48_before_price_or_tracking() {
    check_transfer_retirement(48, false);
}

#[test]
fn transfer_retirement_without_a_callback_charges_and_tracks_once() {
    check_transfer_retirement(0, false);
}

#[test]
fn transfer_retirement_reentrant_capture_has_one_owner_and_one_active_registration() {
    check_transfer_retirement(29, true);
}
