//! Secret Lab startup reward and House admission. Original gamemd.exe
//! AssignSecretLabProduction68C050, GetSecretProduction459840 and
//! CanBuild4F78E4..4F7925. Executed controls: tools/can_build_secret_lab.json.
//! When Ares plays, a lab also rolls its reward when it is placed (Ares 3.0
//! UpdateSecretLab 10013700, hook 0x445F80): docs/en/ares-reverse-engineering.md.

use crate::rules::capability::Capability as Policy;
use crate::map::entities::EntityCategory;
use crate::rules::object_type::{ObjectCategory, ObjectType};
use crate::rules::ruleset::RuleSet;
#[cfg(all(test, tests_sim_p_s))]
use crate::sim::entity_store::EntityStore;
use crate::sim::game_entity::GameEntity;
use crate::sim::house_state::HouseState;
use crate::sim::houses::Houses;
use crate::sim::intern::StringInterner;
use crate::sim::rng::SimRng;
use crate::sim::scenario_session::ScenarioSession;
use crate::sim::world::ObjectSubstrate;
use crate::sim::world::Simulation;
use crate::sim::world::TypeTechLevels;
use crate::sim::world::gated::DebugTools;

/// Type overrides have Infantry → Unit → Building priority, then Building+6F4.
/// Neither this getter nor the House list walk filters health, limbo or power.
fn production<'a>(
    interner: &'a StringInterner,
    rules: &'a RuleSet,
    lab: &GameEntity,
) -> Option<(ObjectCategory, &'a str)> {
    interner
        .object_type(lab.type_ref(), rules)?
        .secret_lab()
        .production_override()
        .or_else(|| {
            lab.secret_lab_fallback()
                .map(|(category, id)| (category, interner.resolve(id)))
        })
}

pub(crate) fn house_grants(
    entities: &crate::sim::entity_store::EntityStore,
    interner: &StringInterner,
    rules: &RuleSet,
    house: &HouseState,
    requested: &ObjectType,
) -> bool {
    house.base_projection().secret_labs().iter().any(|&id| {
        entities
            .get(id)
            .and_then(|lab| production(interner, rules, lab))
            .is_some_and(|(category, name)| {
                category == requested.category && name.eq_ignore_ascii_case(&requested.id)
            })
    })
}

impl Simulation {
    /// Fresh scenario only, after Post_Map_Init's alliances. Type initialization
    /// registers every SecretLab in global8B41E0, including limbo buildings;
    /// destruction removes it. Stored constructor IDs preserve that order.
    pub(crate) fn assign_secret_lab_production(
        interner: &mut StringInterner,
        scenario_rng: &mut SimRng,
        substrate: &mut ObjectSubstrate,
        rules: &RuleSet,
    ) {
        let labs = substrate.entities.par_select(|_, entity| {
            entity.category() == EntityCategory::Structure
                && interner
                    .object_type(entity.type_ref(), rules)
                    .is_some_and(|object| object.secret_lab().enabled())
        });
        let lists = rules.general.secret_lab_choices();
        if labs.is_empty() {
            return;
        }
        let choices: Vec<_> = [
            ObjectCategory::Infantry,
            ObjectCategory::Vehicle,
            ObjectCategory::Building,
        ]
        .into_iter()
        .zip(lists)
        .flat_map(|(category, list)| list.iter().map(move |name| (category, name)))
        .collect();
        // Native also returns when no Secret list names a type
        // (`0x0068C069..0x0068C071`).
        if choices.is_empty() {
            return;
        }
        if rules.allows(Policy::GameplayEconomySecretLab) {
            // NPATCH (NPExt bug-fix changelog item 86, issue #2933): native
            // 68C112..68C1B5 removes a slot from a temporary index vector but
            // then uses the drawn POSITION, not its value, against the
            // original type arrays, so the drawable range shrinks per lab
            // (strong early bias, duplicate grants) and a lab count above the
            // type count returns early and grants nothing. The rewrite draws
            // uniformly over the choices that remain, removes the granted
            // one, and refills the whole list once it runs out, so excess
            // labs keep granting. Override types still spend this draw.
            let mut remaining = choices.clone();
            for lab in labs {
                if remaining.is_empty() {
                    remaining = choices.clone();
                }
                let high = (remaining.len() - 1) as u32;
                let drawn = scenario_rng.next_range_u32_inclusive(0, high) as usize;
                let (category, name) = remaining.remove(drawn);
                let id = interner.intern(name);
                substrate
                    .entities
                    .get_mut(lab)
                    .expect("registered lab")
                    .assign_secret_lab_fallback((category, id));
            }
            return;
        }
        let total: usize = choices.len();
        if total < labs.len() {
            return;
        }
        // Native removes a slot from a temporary index vector but then uses
        // the drawn POSITION, not its value, against the original type arrays
        // (68C112..68C1B5). Thus only the shrinking count matters, and duplicate
        // grants are possible. Override types still spend this startup draw.
        for (index, lab) in labs.into_iter().enumerate() {
            let high =
                u32::try_from(total - index - 1).expect("secret production list fits native count");
            let drawn = scenario_rng.next_range_u32_inclusive(0, high) as usize;
            let (category, name) = choices[drawn];
            let id = interner.intern(name);
            substrate
                .entities
                .get_mut(lab)
                .expect("registered lab")
                .assign_secret_lab_fallback((category, id));
        }
    }
}

/// Ares 3.0 `BuildingExt::ExtData::UpdateSecretLab @ 10013700`, which
/// BuildingClass_Place (`100100B0`, hook `0x445F80`) calls for a
/// `SecretLab=` type at every Grand_Opening entry, captures included,
/// before it grants factory plans. The lab of a House whose Country is
/// not `MultiplayPassive`, of a type without a fixed `SecretInfantry=`,
/// `SecretUnit=` or `SecretBuilding=`, rolls while it has not rolled
/// (BuildingExt `+0x50`), or at every call with
/// `SecretLab.GenerateOnCapture`. The options are
/// `SecretLab.PossibleBoons` when set, else the Rules SecretInfantry,
/// SecretUnits and SecretBuildings in that order, each kept when its
/// `SecretLab.RequiredHouses`/`.ForbiddenHouses` admit the owner's
/// Country and RequirementsMet (`10021FF0`) answers Forbidden or
/// Incomplete (AddToOptions `10011340`). One Scenario RandomRanged(0,
/// count - 1) picks Building+6F4 and sets `+0x50`; no option draws
/// nothing and leaves the lab unrolled. The stock startup draw
/// (`68C050`) runs unchanged, so a lab opened before it is overwritten.
pub(crate) fn ares_update_secret_lab(
    entities: &mut crate::sim::entity_store::EntityStore,
    interner: &mut StringInterner,
    type_tech_levels: &TypeTechLevels,
    session: &ScenarioSession,
    debug_tools: &DebugTools,
    rng: &mut SimRng,
    houses: &Houses,
    id: u64,
    rules: &RuleSet,
) {
    use crate::sim::production::RequirementStatus;
    let Some(lab) = entities.get(id) else {
        return;
    };
    if lab.category() != EntityCategory::Structure {
        return;
    }
    let Some(object) = interner.object_type(lab.type_ref(), rules) else {
        return;
    };
    if !object.secret_lab().enabled() {
        return;
    }
    let owner = lab.owner();
    let Some(house) = houses.get(&owner) else {
        return;
    };
    if house.multiplay_passive() || object.secret_lab().production_override().is_some() {
        return;
    }
    let ext = object.building_type_ext();
    if lab.ares_secret_lab_placed() && !ext.secret_lab_generate_on_capture() {
        return;
    }
    let house_bit =
        crate::sim::ai_buildable::house_country_bit(rules, interner.resolve(house.house_type_id()));
    let candidates: Vec<&ObjectType> = match ext.secret_lab_possible_boons() {
        Some(boons) => boons
            .iter()
            .filter_map(|boon| rules.object_in_category(boon.category, &boon.id))
            .collect(),
        None => [
            ObjectCategory::Infantry,
            ObjectCategory::Vehicle,
            ObjectCategory::Building,
        ]
        .into_iter()
        .zip(rules.general.secret_lab_choices())
        .flat_map(|(category, list)| {
            list.iter()
                .filter_map(move |name| rules.object_in_category(category, name))
        })
        .collect(),
    };
    let options: Vec<&ObjectType> = candidates
        .into_iter()
        .filter(|option| {
            option
                .techno_combat()
                .secret_lab_houses()
                .admit(rules, house_bit)
                && matches!(
                    crate::sim::production::requirements_met(
                        &*entities,
                        &*interner,
                        type_tech_levels,
                        session,
                        debug_tools,
                        houses,
                        rules,
                        owner,
                        house,
                        option
                    ),
                    RequirementStatus::Forbidden | RequirementStatus::Incomplete
                )
        })
        .collect();
    let Some(high) = options.len().checked_sub(1) else {
        return;
    };
    let high = u32::try_from(high).expect("secret lab options fit native count");
    let boon = options[rng.next_range_u32_inclusive(0, high) as usize];
    let boon = (boon.category, interner.intern(&boon.id));
    let lab = entities.get_mut(id).expect("rolled lab");
    lab.assign_secret_lab_fallback(boon);
    lab.mark_ares_secret_lab_placed();
}

#[cfg(all(test, tests_sim_p_s))]
mod tests {
    use super::*;
    use crate::rules::ini_parser::IniFile;
    use crate::sim::rng::trace_draws;

    fn world(rules: &RuleSet, earlier_names: &[&str]) -> Simulation {
        let mut sim = Simulation::new();
        for name in earlier_names {
            sim.interner.intern(name);
        }
        crate::sim::world::intern_rule_type_ids(&mut sim.interner, rules);
        sim.resolve_type_handles(rules);
        let owner = sim.interner.intern("H");
        sim.houses
            .register(HouseState::new(owner, 0, None, true, 1000, 10));
        sim
    }

    /// Authored map strings can enter the interner before canonical rule IDs.
    /// Original pointer comparison4F791B is independent of that display spelling;
    /// native case-insensitive factory lookup is executed by the reader corpus.
    #[test]
    fn secret_lab_fallback_grants_after_an_earlier_lowercase_map_identity() {
        let rules = RuleSet::from_ini(&IniFile::from_str(
            "[General]\nSecretInfantry=Q\n[InfantryTypes]\n0=Q\n[Q]\nTechLevel=-1\n\
             [BuildingTypes]\n0=LAB\n[LAB]\nStrength=100\nSecretLab=yes\n",
        ))
        .unwrap();
        let mut sim = world(&rules, &["q"]);
        sim.spawn_object("LAB", "H", 10, 10, 0, &rules).unwrap();
        Simulation::assign_secret_lab_production(
            &mut sim.interner,
            &mut sim.scenario_rng,
            &mut sim.substrate,
            &rules,
        );
        let owner = sim.interner.get("H").unwrap();
        assert!(house_grants(
            &sim.substrate.entities,
            &sim.interner,
            &rules,
            &sim.houses[&owner],
            rules.object("Q").unwrap()
        ));
    }

    /// A human House `H` of Country `C0` (tech level 10) beside `C1`, and
    /// boon candidates: OK and TANK (TechLevel -1, Incomplete for a human),
    /// BUILT (Complete), RH (Forbidden by the stock RequiredHouses), NOTC0
    /// and FORB (refused by the Secret Lab house lists).
    fn country_world(lab: &str, extra: &str) -> (Simulation, RuleSet) {
        let rules = RuleSet::from_ini(&IniFile::from_str(&format!(
            "[Countries]\n0=C0\n1=C1\n\
             [InfantryTypes]\n0=OK\n1=BUILT\n2=NOTC0\n3=FORB\n4=RH\n\
             [VehicleTypes]\n0=TANK\n[BuildingTypes]\n0=LAB\n\
             [LAB]\nStrength=100\nSecretLab=yes\n{lab}\n\
             [OK]\nTechLevel=-1\n[TANK]\nTechLevel=-1\n[BUILT]\nTechLevel=1\n\
             [NOTC0]\nTechLevel=-1\nSecretLab.RequiredHouses=C1\n\
             [FORB]\nTechLevel=-1\nSecretLab.ForbiddenHouses=C0\n\
             [RH]\nTechLevel=1\nRequiredHouses=C1\n{extra}"
        )))
        .unwrap();
        let mut sim = Simulation::new();
        crate::sim::world::intern_rule_type_ids(&mut sim.interner, &rules);
        sim.resolve_type_handles(&rules);
        let owner = sim.interner.intern("H");
        let country = sim.interner.intern("C0");
        sim.houses
            .register(HouseState::new(owner, 0, Some(country), true, 0, 10));
        (sim, rules)
    }

    /// A constructed lab marked placed: Grand_Opening runs its entry hooks,
    /// then the stock ActuallyPlaced return.
    fn placed_limbo_lab(sim: &mut Simulation, rules: &RuleSet) -> u64 {
        let lab = sim
            .construct_object_limbo_at_height(
                "LAB",
                "H",
                8,
                8,
                0,
                0,
                rules,
                &mut crate::sim::world::FrameEffects::default(),
            )
            .unwrap();
        sim.substrate
            .entities
            .get_mut(lab)
            .unwrap()
            .building_art
            .set_actually_placed_for_test(true);
        lab
    }

    /// Grand_Opening (`captured` for ChangeOwnership's call), counting draws.
    fn open(sim: &mut Simulation, rules: &RuleSet, lab: u64, captured: bool) -> usize {
        trace_draws(|| {
            sim.grand_opening(
                lab,
                captured,
                false,
                rules,
                None,
                &mut crate::sim::world::FrameEffects::default(),
            )
        })
        .1
        .len()
    }

    fn boon<'w>(
        entities: &'w EntityStore,
        interner: &'w StringInterner,
        lab: u64,
    ) -> Option<&'w str> {
        entities
            .get(lab)
            .unwrap()
            .secret_lab_fallback()
            .map(|(_, name)| interner.resolve(name))
    }

    /// AddToOptions (10011340) keeps the PossibleBoons its owner's Country
    /// passes and RequirementsMet (10021FF0) answers Forbidden (RH) or
    /// Incomplete (OK); a Complete type (BUILT), the house lists and an
    /// unknown name drop out, and the Rules lists are not asked. One
    /// Scenario RandomRanged(0, 1) picks.
    #[test]
    fn ares_placement_rolls_among_possible_boons_the_owner_cannot_build() {
        let _ares = crate::rules::ares_switch::read_ares_way(true);
        let (mut sim, rules) = country_world(
            "SecretLab.PossibleBoons=OK,BUILT,NOTC0,Missing,FORB,RH",
            "[General]\nSecretUnits=TANK\n",
        );
        let lab = placed_limbo_lab(&mut sim, &rules);
        let mut expected = sim.scenario_rng.clone();
        let pick = ["OK", "RH"][expected.next_range_u32_inclusive(0, 1) as usize];
        assert_eq!(open(&mut sim, &rules, lab, false), 1);
        assert_eq!(
            boon(&sim.substrate.entities, &sim.interner, lab),
            Some(pick)
        );
        assert_eq!(
            sim.scenario_rng.native_state_hex(),
            expected.native_state_hex()
        );
        assert!(
            sim.substrate
                .entities
                .get(lab)
                .unwrap()
                .ares_secret_lab_placed()
        );
    }

}
