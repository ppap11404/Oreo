//! The paradrops (`paradrop`, `aircraft::paradrop_mission`,
//! `aircraft::drop_payload`): their native comparisons against
//! `tools/superweapon_oracle.json` (`paradrop_launch`, `send_paradrop_planes`,
//! `paradrop_missions`, `drop_payload`, `spawn_parachuted`; `--check`
//! regenerates them), and drops on retail rules through production frames.

use super::{ParaDropKind, board_passengers, launch};
use crate::rules::ini_parser::IniFile;
use crate::rules::ruleset::RuleSet;
use crate::sim::combat::TargetKind;
use crate::sim::intern::InternedId;
use crate::sim::superweapon::chronosphere_tests::charge_super;
use crate::sim::superweapon::spy_plane_tests::{
    int, world,
};
use crate::sim::world::{PlacementEvidence, Simulation};
use serde_json::{Value, json};

const PARADROP: &str = "ParaDropSpecial";
const AMER_PARADROP: &str = "AmericanParaDropSpecial";
/// The oracle's target cell (`PD_TARGET_CELL`).
const TARGET: (u16, u16) = (40, 40);
/// The fixture theater's WaterSet base (`PD_WATER_SET`).
const WATER_SET: i32 = 50;
/// The oracle's fixture InfantryTypes by index.
const INFANTRY: [&str; 3] = ["E1", "E2", "INIT"];

const FLY: &str = "{4A582746-9839-11D1-B709-00A024DDAFD1}";

/// Retail's single list entries (`PD_RETAIL_LISTS`).
fn retail_lists() -> Value {
    json!({"amer": [[0], [8]], "ally": [[0], [6]], "sov": [[1], [9]], "yuri": [[2], [6]]})
}

/// The `[General]` keys of an oracle row's `lists`: each side's types by
/// fixture index and its counts. An empty list is left unauthored.
fn list_keys(lists: &Value) -> String {
    let mut keys = String::new();
    for (side, prefix) in [
        ("amer", "Amer"),
        ("ally", "Ally"),
        ("sov", "Sov"),
        ("yuri", "Yuri"),
    ] {
        let entries = |at: usize| lists[side][at].as_array().unwrap().iter().map(int);
        let types: Vec<&str> = entries(0)
            .map(|index| INFANTRY[usize::try_from(index).unwrap()])
            .collect();
        let nums: Vec<String> = entries(1).map(|num| num.to_string()).collect();
        if !types.is_empty() {
            keys += &format!("{prefix}ParaDropInf={}\n", types.join(","));
        }
        if !nums.is_empty() {
            keys += &format!("{prefix}ParaDropNum={}\n", nums.join(","));
        }
    }
    keys
}

/// A replay's rules: PDPLANE as retail authors it (unless `plane` is false),
/// E1, E2 and INIT, both paradrop Supers, the `[General]` list keys and
/// `ParadropRadius=radius`.
fn rules_text(lists: &str, plane: bool, radius: i32) -> String {
    let aircraft = if plane { "0=PDPLANE\n" } else { "" };
    format!(
        "[General]\n{lists}FlightLevel=1500\nParadropRadius={radius}\n\
         [InfantryTypes]\n0=E1\n1=E2\n2=INIT\n[VehicleTypes]\n[AircraftTypes]\n{aircraft}\
         [BuildingTypes]\n[SuperWeaponTypes]\n0={PARADROP}\n1={AMER_PARADROP}\n\
         [{PARADROP}]\nType=ParaDrop\n[{AMER_PARADROP}]\nType=AmerParaDrop\n\
         [E1]\nStrength=125\n[E2]\nStrength=125\n[INIT]\nStrength=125\n\
         [PDPLANE]\nStrength=400\nSpeed=15\nROT=2\nAmmo=100\nLandable=no\nSelectable=no\n\
         Spawned=yes\nSight=0\nLocomotor={FLY}\n",
    )
}

fn rules(lists: &str, plane: bool, radius: i32) -> RuleSet {
    RuleSet::from_ini(&IniFile::from_str(&rules_text(lists, plane, radius))).unwrap()
}

fn retail_list_rules(radius: i32) -> RuleSet {
    rules(&list_keys(&retail_lists()), true, radius)
}

/// `rules` on [`world`]'s map with its theater's WaterSet at [`WATER_SET`],
/// so the test grid's tile 0 is land.
fn paradrop_world(rules: RuleSet) -> (RuleSet, Simulation, InternedId) {
    let (rules, mut sim, americans) = world(rules);
    sim.map
        .resolved_terrain
        .as_mut()
        .unwrap()
        .set_projectile_water_set_base(WATER_SET);
    (rules, sim, americans)
}

/// Gives `cell` the WaterSet base's tile plus `offset`.
fn set_tile(sim: &mut Simulation, cell: (u16, u16), offset: i32) {
    sim.map
        .resolved_terrain
        .as_mut()
        .unwrap()
        .cell_mut_for_test(cell.0, cell.1)
        .unwrap()
        .final_tile_index = WATER_SET + offset;
}

/// The paradrop planes, oldest first.
fn planes(sim: &Simulation) -> Vec<u64> {
    let mut planes: Vec<u64> = sim
        .substrate
        .entities
        .values()
        .filter(|entity| {
            sim.interner.resolve(entity.type_ref()) == "PDPLANE" && !entity.death.is_dying()
        })
        .map(|entity| entity.stable_id())
        .collect();
    planes.sort_unstable();
    planes
}

/// The plane's passengers, head first.
fn cargo(sim: &Simulation, plane: u64) -> Vec<u64> {
    sim.substrate
        .entities
        .get(plane)
        .unwrap()
        .passenger_role()
        .cargo()
        .map_or_else(Vec::new, |cargo| cargo.passengers().to_vec())
}

/// A PDPLANE as SendParadropPlanes builds one (mission-only before its
/// Unlimbo) over `at`'s centre, 1500 leptons up, with `passengers` E1
/// aboard.
fn plane_at(sim: &mut Simulation, rules: &RuleSet, at: (u16, u16), passengers: u32) -> u64 {
    let id = sim
        .with_object_placement_scope(|sim| {
            sim.construct_object_limbo_at_height(
                "PDPLANE",
                "Americans",
                0,
                0,
                0,
                0,
                rules,
                &mut crate::sim::world::FrameEffects::default(),
            )
        })
        .unwrap();
    sim.substrate
        .entities
        .get_mut(id)
        .unwrap()
        .seldom
        .mission_only
        .mark();
    sim.with_object_placement_scope(|sim| {
        sim.reveal_constructed_object_at_height(
            id,
            at.0,
            at.1,
            0,
            0,
            PlacementEvidence::MarkSucceeded,
            rules,
            &mut crate::sim::world::FrameEffects::default(),
        )
    })
    .unwrap();
    board_passengers(
        sim,
        rules,
        id,
        "Americans",
        crate::rules::object_type::ObjectCategory::Infantry,
        "E1",
        passengers,
        &mut Default::default(),
    );
    sim.substrate
        .entities
        .get_mut(id)
        .unwrap()
        .position
        .set_exact_z_leptons_for_test(Some(1500));
    id
}

/// The production path of a WaterSet click (Rust integration, not a native
/// comparison: the search order is the shared Find_Nearby_Passable_Cell
/// port's own evidence). (40, 40) is water no Foot can enter, among land, so
/// Launch case 5 sends the plane to a land cell beside it.
#[test]
fn a_water_click_sends_the_plane_to_land_beside_it() {
    let (rules, mut sim, americans) = paradrop_world(retail_list_rules(1024));
    set_tile(&mut sim, TARGET, 3);
    let cell = sim
        .map
        .resolved_terrain
        .as_mut()
        .unwrap()
        .cell_mut_for_test(TARGET.0, TARGET.1)
        .unwrap();
    // Water: Foot's speed there is 0.
    cell.land_type = 2;
    cell.speed_costs.foot = Some(crate::util::native_x87::NativeF32Bits::POSITIVE_ZERO);
    cell.base_speed_costs.foot = Some(crate::util::native_x87::NativeF32Bits::POSITIVE_ZERO);
    crate::sim::arena_fixture::supply_native_map(&mut sim);
    let sw_type = charge_super(&mut sim, americans, PARADROP);

    assert!(stock_launch(
        &mut sim,
        &rules,
        americans,
        TARGET,
        ParaDropKind::Generic,
        sw_type
    ));

    let [plane] = planes(&sim)[..] else {
        panic!("one plane");
    };
    let target = sim
        .substrate
        .entities
        .get(plane)
        .unwrap()
        .attack_target
        .target();
    let Some(TargetKind::Cell(x, y)) = target else {
        panic!("a cell target: {target:?}");
    };
    assert_ne!((x, y), TARGET);
    assert!(
        x.abs_diff(TARGET.0) <= 1 && y.abs_diff(TARGET.1) <= 1,
        "{x},{y}"
    );
}

/// Launch case 5 or 6 ([`launch`]) for `owner`'s Super `sw_type` at `cell`,
/// as the Super's launch makes it: the planes it leaves fly right after.
fn stock_launch(
    sim: &mut Simulation,
    rules: &RuleSet,
    owner: InternedId,
    cell: (u16, u16),
    kind: ParaDropKind,
    sw_type: InternedId,
) -> bool {
    let charged = launch(
        sim.playfield_bounds(),
        sim.playfield_size_height(),
        &sim.substrate.occupancy,
        &sim.substrate.raw_cell_occupation,
        &sim.substrate.entities,
        &mut sim.substrate.call_follow_ups,
        &sim.terrain_objects,
        &mut sim.sound_events,
        &sim.houses,
        &sim.map,
        &sim.super_weapons,
        sim.session.binary_frame(),
        rules,
        owner,
        cell.0,
        cell.1,
        kind,
        sw_type,
    );
    sim.apply_call_follow_ups_for_test(rules);
    charged
}

/// SW_ParaDrop::Activate (Ares.dll 10073CD0) for `owner`'s Super `sw_type`
/// at [`TARGET`], as the Super's launch makes it: the planes it leaves fly
/// right after.
fn ares_launch(
    rules: &RuleSet,
    sim: &mut Simulation,
    owner: InternedId,
    sw_type: InternedId,
) -> bool {
    let name = sim.interner.resolve(sw_type).to_owned();
    let activated = super::ares_launch(
        sim.playfield_bounds(),
        sim.playfield_size_height(),
        &sim.substrate.occupancy,
        &sim.substrate.raw_cell_occupation,
        &sim.substrate.entities,
        &mut sim.substrate.call_follow_ups,
        &sim.interner,
        &sim.terrain_objects,
        &sim.houses,
        &sim.map,
        &sim.super_weapons,
        sim.session.binary_frame(),
        rules,
        owner,
        sw_type,
        rules.super_weapon(&name).unwrap(),
        TARGET,
    );
    sim.apply_call_follow_ups_for_test(rules);
    activated
}

/// Ares 3.0 `[Country] ParaDrop.Types/Num=` for the acting house's country.
/// `GetParadropContent @ 0x1001BC20` prefers it over the side's lists, and
/// SendPDPlane (100741A0) sends nothing for types without counts. The
/// country's side is the house's: the Super's list for it counts as many
/// planes as its Side's (10073F70).
fn ares_country_paradrop_rules(country: &str) -> RuleSet {
    let text = format!(
        "{}
[Sides]
GDI=x
Nod=x
ThirdSide=x
Fourth=x
         [Fourth]
ParaDrop.Types=E2
ParaDrop.Num=2
ParaDrop.Aircraft=PDPLANE
         [Countries]
0=Greece
[Greece]
Side=Fourth
{}
",
        rules_text(
            "AllyParaDropInf=E1
AllyParaDropNum=6
",
            true,
            1024
        ),
        country
    );
    let processed = crate::rules::native_processing::RulesLayerStack::new(IniFile::from_str(&text))
        .process()
        .expect("country paradrop rules process");
    RuleSet::from_processed_rules(&processed).expect("country paradrop projection")
}

fn ares_country_paradrop_world(country: &str) -> (RuleSet, Simulation, InternedId) {
    let (rules, mut sim, owner) = paradrop_world(ares_country_paradrop_rules(country));
    let country = sim.interner.intern("Greece");
    let house = sim.houses.get_mut(&owner).unwrap();
    house.set_side_index_for_test(3);
    house.set_country_for_test(Some(country));
    (rules, sim, owner)
}

#[test]
fn ares_country_types_without_counts_send_nothing() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let (rules, mut sim, owner) = ares_country_paradrop_world(
        "ParaDrop.Types=E1
",
    );
    let sw_type = charge_super(&mut sim, owner, PARADROP);
    assert!(
        ares_launch(&rules, &mut sim, owner, sw_type),
        "the launch is still consumed"
    );
    assert!(
        planes(&sim).is_empty(),
        "no side fallback after a false resolver"
    );
}

/// A passenger count past VERA's own bound boards only the bound: the loop
/// that constructs them stops there instead of running a mod's huge count.
#[test]
fn a_huge_passenger_count_boards_only_the_bound() {
    let limit = super::PARADROP_PASSENGER_LIMIT;
    let (rules, mut sim, _) = paradrop_world(retail_list_rules(1024));
    let plane = plane_at(&mut sim, &rules, TARGET, limit + 1);
    assert_eq!(cargo(&sim, plane).len(), limit as usize);
}
