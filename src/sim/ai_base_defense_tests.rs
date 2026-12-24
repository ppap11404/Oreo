//! Native comparisons for the base defense choice
//! (`tools/ai_base_defense_oracle.py`, `--check` regenerates the vectors).

use super::*;
use crate::rules::ini_parser::IniFile;
use crate::sim::base_plan::BasePlanNode;
use crate::sim::house_state::HouseState;
// The native choice fixture supplies the current country as its parent. A
// registered Country with no reached INI section instead retains ctor-empty
// ParentCountry, so initialize the same names through the production reader.

/// RA2 (`AI_ChooseNextProduction @ 0x004F1190`): no `[AI] *BaseDefenses=`
/// list, values from the weapons (`0x0045EAA0`), a third each with no threat
/// draws (`0x004F1541`), and each weight its value plus `10000 / Cost_Of`
/// the house (`0x004F197E..0x004F19BD`), here at half price. Without
/// defenses the gaps tie, so infantry is preferred; its candidates are every
/// BuildingType first to last (`0x004F2190`): PILL (60 + 40) then TESL
/// (60 + 13).
#[test]
fn ra2_choice_walks_every_building_type_and_weighs_cost() {
    let text = "[AI]\nMaximumBaseDefenseValue=60\n\
        [Countries]\n0=C0\n[C0]\nParentCountry=C0\nCostBuildingsMult=0.5\nCostDefensesMult=0.5\n\
        [InfantryTypes]\n[VehicleTypes]\n[AircraftTypes]\n\
        [BuildingTypes]\n0=POWR\n1=FLAK\n2=PILL\n3=TESL\n\
        [POWR]\nStrength=100\nOwner=C0\nTechLevel=1\n\
        [FLAK]\nStrength=100\nIsBaseDefense=yes\nOwner=C0\nTechLevel=1\nCost=1000\nPrimary=Flak\n\
        [PILL]\nStrength=100\nIsBaseDefense=yes\nOwner=C0\nTechLevel=1\nCost=500\nPrimary=Gun\n\
        [TESL]\nStrength=100\nIsBaseDefense=yes\nOwner=C0\nTechLevel=1\nCost=1500\nPrimary=Zap\n\
        [Flak]\nDamage=40\nROF=20\nProjectile=Up\nWarhead=HE\n\
        [Gun]\nDamage=30\nROF=20\nProjectile=Flat\nWarhead=HE\n\
        [Zap]\nDamage=100\nROF=20\nProjectile=Flat\nWarhead=HE\n\
        [Up]\nAA=yes\nAG=no\n[Flat]\nAA=no\nAG=yes\n\
        [HE]\nVerses=100%,100%,100%,90%,50%,100%,100%,100%,100%,100%,100%\n";
    crate::util::ra2_launch::set_override(true);
    let rules = RuleSet::from_ini(&IniFile::from_str(text));
    crate::util::ra2_launch::clear_override();
    let rules = rules.unwrap();
    let values = |id: &str| {
        let ty = rules.object(id).unwrap();
        [
            ty.anti_air_value,
            ty.anti_armor_value,
            ty.anti_infantry_value,
        ]
    };
    // base = ftol(Damage / (ROF * 0.025)): 80, 60 and 200 (capped at 60).
    assert_eq!(values("FLAK"), [60, 0, 0]);
    assert_eq!(values("PILL"), [0, 30, 60]);
    assert_eq!(values("TESL"), [0, 60, 60]);
    let choice = ra2_house_choice(&rules, "C0", 10, (5, 5), (0, 0, 10, 10), &[]);
    let mut asked = Vec::new();
    let pick = choice
        .pick(|low, high| {
            asked.push((low, high));
            101
        })
        .expect("a defense");
    assert_eq!(asked, [(1, 173)], "no threat draws, one weighted draw");
    assert_eq!(pick.defense.id, "TESL");
}

/// House `Computer` of `country` (side 0, `tech` level) as production state
/// holds it, and its choice for plan node 0 ([`DefenseChoice::of_house`]):
/// each of `buildings` (type, cell, upgrade slots) placed through Unlimbo on
/// the arena, the plan `center`, the reserved `bounds` and the country's
/// `Cost*Mult=`; no enemy.
fn ra2_house_choice<'r>(
    rules: &'r RuleSet,
    country: &str,
    tech: i32,
    center: (u16, u16),
    bounds: (i32, i32, i32, i32),
    buildings: &[(&str, (u16, u16), [Option<&str>; 3])],
) -> DefenseChoice<'r> {
    let mut sim = Simulation::new();
    crate::sim::arena_fixture::flat_ground(&mut sim, rules);
    let owner = sim.interner.intern("Computer");
    let country = sim.interner.intern(country);
    let mut house = HouseState::new(owner, 0, Some(country), false, 0, tech);
    house.set_base_plan_center_for_test(center);
    house.base_plan_mut().set_nodes_for_test(vec![BasePlanNode {
        type_or_control: -1,
        packed_cell: pack_base_plan_cell(i32::from(center.0), i32::from(center.1) + 3),
        filled: false,
        retry_count: 0,
    }]);
    house.project_country_mults(rules, &sim.interner);
    sim.houses.register(house);
    for &(name, (x, y), upgrades) in buildings {
        let id = sim
            .spawn_object(name, "Computer", x, y, 0, rules)
            .unwrap_or_else(|| panic!("{name} spawns"));
        let upgrades = upgrades.map(|upgrade| upgrade.map(|name| sim.interner.intern(name)));
        let count = upgrades.iter().flatten().count() as i8;
        if count > 0 {
            sim.substrate
                .entities
                .get_mut(id)
                .unwrap()
                .set_building_upgrades_for_test(count, upgrades);
        }
    }
    let reservation = sim.houses.get_mut(&owner).unwrap().base_reservation_mut();
    *reservation = Default::default();
    reservation.update_bounds(bounds.0, bounds.1, bounds.2, bounds.3);
    let choice = DefenseChoice::of_house(
        &sim.substrate.entities,
        &sim.interner,
        &sim.type_tech_levels,
        &sim.houses,
        rules,
        owner,
        0,
    )
    .expect("the house's choice");
    assert_eq!(
        choice.buildings.len(),
        buildings.len(),
        "every building is the house's"
    );
    choice
}
