//! Original Building4456D0 attempts, joined to the existing admission owner.
//! Native pause/resume produces the supplied online input; the connected app
//! capture separately exercises the Temporal trigger and release.

use super::*;
use crate::sim::house_state::HouseState;
use crate::sim::temporal::TemporalState;
use crate::sim::world::intern_rule_type_ids;
/// One Allied yard, a type with a prerequisite, and a type at `BuildLimit=1`.
fn draw_state_world() -> (Simulation, RuleSet, InternedId, u64) {
    let rules = RuleSet::from_ini(&crate::sim::arena_fixture::clear_ground_ini(
        "[Countries]\n0=C0\n[C0]\nSide=GDI\n\
         [BuildingTypes]\n0=Yard\n1=Limit\n2=Req\n3=Needs\n4=Plain\n\
         [Yard]\nStrength=1000\nTechLevel=-1\nFactory=BuildingType\nOwner=C0\n\
         [Limit]\nStrength=100\nTechLevel=1\nBuildLimit=1\nOwner=C0\n\
         [Req]\nStrength=100\nTechLevel=1\nOwner=C0\n\
         [Needs]\nStrength=100\nTechLevel=1\nPrerequisite=Req\nOwner=C0\n\
         [Plain]\nStrength=100\nTechLevel=1\nOwner=C0\n",
    ))
    .unwrap();
    let mut sim = Simulation::new();
    intern_rule_type_ids(&mut sim.interner, &rules);
    sim.resolve_type_handles(&rules);
    crate::sim::arena_fixture::flat_ground(&mut sim, &rules);
    let country = sim.interner.intern("C0");
    let owner = sim.interner.intern("H");
    sim.houses
        .register(HouseState::new(owner, 0, Some(country), true, 1000, 10));
    sim.session.set_current_house_for_test(Some(owner));
    let yard = sim.spawn_object("Yard", "H", 8, 8, 0, &rules).unwrap();
    (sim, rules, owner, yard)
}

/// `StripClass::Draw`'s two queries are the drawn result; `Recalculate`'s
/// retention test is a separate pass and a separate answer.
#[test]
fn cameo_draw_state_darkens_where_draw_does_not_decide_retention() {
    let (mut sim, rules, owner, yard) = draw_state_world();
    let needs = rules.object("Needs").unwrap();
    let limit = rules.object("Limit").unwrap();
    let plain = rules.object("Plain").unwrap();

    // A missing `Prerequisite=` is Recalculate's refusal, not Draw's darkening:
    // the entry keeps its brightness until the membership pass drops it.
    assert_eq!(
        strip_refusal(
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
            needs
        ),
        Some(BuildDisabledReason::CannotBuild)
    );
    assert!(cameo_draw_state(&sim, &rules, owner, needs).enabled);

    assert!(cameo_draw_state(&sim, &rules, owner, limit).enabled);
    assert!(cameo_draw_state(&sim, &rules, owner, plain).enabled);

    // An offline factory keeps the entry and darkens it: Draw's
    // `FindFactory(1, 1, 1)` requires `+660`, `Recalculate`'s does not.
    sim.substrate
        .entities
        .get_mut(yard)
        .unwrap()
        .set_temporal_for_test(TemporalState::warped_by_for_test(yard));
    assert!(!sim.entities().get(yard).unwrap().building_online());
    assert!(
        strip_refusal(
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
            plain
        )
        .is_none()
    );
    let offline = cameo_draw_state(&sim, &rules, owner, plain);
    assert!(!offline.enabled);
    // Ares hook 0x50B370 (10024F80) also answers at-limit without a usable
    // factory.
    assert_eq!(offline.at_build_limit, rules.ares_form());
    // The same live query clears the overlay when the yard is back online.
    sim.substrate
        .entities
        .get_mut(yard)
        .unwrap()
        .set_temporal_for_test(TemporalState::default());
    assert!(cameo_draw_state(&sim, &rules, owner, plain).enabled);

    // `BuildLimit=1` reached: still retained, drawn dark, and the press gate
    // reports the limit independently.
    sim.spawn_object("Limit", "H", 20, 8, 0, &rules).unwrap();
    assert!(
        strip_refusal(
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
            limit
        )
        .is_none()
    );
    let at_limit = cameo_draw_state(&sim, &rules, owner, limit);
    assert!(!at_limit.enabled);
    assert!(at_limit.at_build_limit);
    // The ready-factory query asks the limit itself (`CanBuild(type, 1, 1)`),
    // so its null answer comes first; both arms draw the same overlay.
    let factories = FactoryRoster::of(
        &sim.substrate.entities,
        &sim.interner,
        &sim.houses,
        &rules,
        owner,
    );
    assert_eq!(
        sidebar_state(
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
            factories.as_ref(),
            limit
        ),
        Some(BuildDisabledReason::NoReadyFactory)
    );
}

/// The sidebar's batch asks every type's FindFactory of one roster of the
/// house's factories. Each answer is the one the type gets when asked alone,
/// with the yard online and with it offline.
#[test]
fn every_build_option_is_the_one_its_type_gets_alone() {
    let (mut sim, rules, owner, yard) = draw_state_world();
    for offline in [false, true] {
        if offline {
            sim.substrate
                .entities
                .get_mut(yard)
                .unwrap()
                .set_temporal_for_test(TemporalState::warped_by_for_test(yard));
        }
        let batch = all_build_options_for_owner(&sim, &rules, "H");
        for id in &rules.building_ids {
            let alone = build_option_for_owner(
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
                Some(owner),
                id,
            )
            .unwrap();
            assert!(batch.contains(&alone), "{id} offline={offline}: {alone:?}");
        }
        let plain = sim.interner.get("Plain").unwrap();
        let plain = batch.iter().find(|option| option.type_id == plain).unwrap();
        assert_eq!(plain.enabled, !offline);
    }
}

#[test]
fn house_pass_carries_stored_building_order_before_recalculation() {
    // House4F9280 scans House+6C; startup684C58 instead scans the global
    // constructor array. Returning an earlier building to a house makes the
    // two orders differ and exercises the actual House lifecycle handoff.
    let rules = RuleSet::from_ini(&crate::sim::arena_fixture::clear_ground_ini(
        "[Countries]\n0=C0\n[C0]\nSide=GDI\n\
         [BuildingTypes]\n0=InfFactory\n1=BuildFactory\n2=Build\n\
         [InfantryTypes]\n0=Inf\n\
         [InfFactory]\nStrength=1000\nTechLevel=-1\nFactory=InfantryType\nOwner=C0\n\
         [BuildFactory]\nStrength=1000\nTechLevel=-1\nFactory=BuildingType\nOwner=C0\n\
         [Build]\nStrength=100\nTechLevel=1\nOwner=C0\n\
         [Inf]\nStrength=100\nTechLevel=1\nOwner=C0\n",
    ))
    .unwrap();
    let mut sim = Simulation::new();
    intern_rule_type_ids(&mut sim.interner, &rules);
    sim.resolve_type_handles(&rules);
    crate::sim::arena_fixture::flat_ground(&mut sim, &rules);
    let country = sim.interner.intern("C0");
    let owner = sim.interner.intern("H");
    let other = sim.interner.intern("Other");
    for id in [owner, other] {
        sim.houses
            .register(HouseState::new(id, 0, Some(country), true, 1000, 10));
    }
    sim.session.set_current_house_for_test(Some(owner));
    let earlier = sim
        .spawn_object("InfFactory", "H", 8, 8, 0, &rules)
        .unwrap();
    let later = sim
        .spawn_object("BuildFactory", "H", 12, 12, 0, &rules)
        .unwrap();
    for id in [earlier, later] {
        sim.discover_techno(id, owner, crate::sim::world::UninitContext::new(&rules));
    }
    sim.change_owner_with_rules(earlier, other, &rules, None, &mut Default::default());
    sim.change_owner_with_rules(earlier, owner, &rules, None, &mut Default::default());
    let inf = sim.interner.get("Inf").unwrap();
    let build = sim.interner.get("Build").unwrap();
    assert_eq!(initial_construction_options(&sim, &rules), [inf, build]);
    assert_eq!(
        construction_options_for_owner(&sim, &rules, owner),
        [build, inf]
    );
    let result = sim
        .advance_app_frame(
            &[],
            &rules,
            22,
            crate::sim::world::TickLane::Ordinary,
            &mut Default::default(),
        )
        .unwrap();
    let reached: Vec<_> = result
        .lifecycle_outputs
        .iter()
        .filter_map(|output| match *output {
            crate::sim::world::LifecycleOutput::SidebarConstructionOption {
                owner: reached,
                type_id,
            } if reached == owner => Some(Some(type_id)),
            crate::sim::world::LifecycleOutput::SidebarRecalculated { owner: reached }
                if reached == owner =>
            {
                Some(None)
            }
            _ => None,
        })
        .collect();
    assert_eq!(reached, [Some(build), Some(inf), None]);
}
