use serde_json::Value;

use super::super::{
    TeamMember, TeamScriptDefinition, TeamTarget, TeamTaskForceDefinition, TeamTypeDefinition,
};
use crate::rules::locomotor_type::MovementZone;
use crate::rules::rule_policy::TeamLimitScope;
use crate::rules::ruleset::RuleSet;
use crate::rules::superweapon_type::SuperWeaponKind;
use crate::rules::team_ai_ini::TeamAiDefinitionSource;
use crate::sim::house_state::HouseState;
use crate::sim::power_system::PowerState;
use crate::sim::superweapon::SuperWeaponInstance;
use crate::sim::world::Simulation;
use crate::sim::world::intern_rule_type_ids;
use crate::util::fixed_math::SimFixed;
use crate::util::native_x87::NativeF32Bits;

const OWNER: &str = "Computer";
const ENEMY: &str = "Human";

/// The rows' `Type=` values (`SuperWeaponTypeClass+0xB4`), in native order.
const KINDS: [SuperWeaponKind; 6] = [
    SuperWeaponKind::MultiMissile,
    SuperWeaponKind::IronCurtain,
    SuperWeaponKind::LightningStorm,
    SuperWeaponKind::ChronoSphere,
    SuperWeaponKind::ChronoWarp,
    SuperWeaponKind::ParaDrop,
];

fn int(value: &Value) -> i32 {
    i32::try_from(value.as_i64().unwrap()).unwrap()
}

fn flag(value: &Value) -> bool {
    value.as_bool().unwrap()
}

fn rules_for_with(row: &Value, extra: &[(usize, &str)]) -> RuleSet {
    let supers = row["supers"].as_array().unwrap();
    let armed = "Strength=100\nPrimary=M60\nSpeed=4\n\
                 Locomotor={4A582744-9839-11D1-B709-00A024DDAFD1}\n";
    let mut ini = format!(
        "[BuildingTypes]\n0=PLANT\n[PLANT]\nStrength=750\nPower=100\n\
         [M60]\nDamage=15\nROF=20\nRange=4\nWarhead=SA\n[SA]\nVerses=100%\n\
         [PROBE]\n{armed}"
    );
    ini += "[InfantryTypes]\n0=PROBE\n";
    let members = row["members"].as_array().unwrap();
    for index in 0..members.len() {
        ini += &format!("{}=M{index}\n", index + 1);
    }
    for (index, member) in members.iter().enumerate() {
        let rating = int(&member["rating"]);
        let loadout = if member["unarmed"].as_bool() == Some(true) {
            "Strength=100\nSpeed=4\nLocomotor={4A582744-9839-11D1-B709-00A024DDAFD1}\n"
        } else {
            armed
        };
        ini += &format!("[M{index}]\n{loadout}LeadershipRating={rating}\n");
    }
    ini += "[SuperWeaponTypes]\n";
    for index in 0..supers.len() {
        ini += &format!("{index}=SW{index}\n");
    }
    for (index, sw) in supers.iter().enumerate() {
        ini += &format!("[SW{index}]\nType={:?}\n", KINDS[int(&sw["kind"]) as usize]);
        for (_, lines) in extra.iter().filter(|(at, _)| *at == index) {
            ini += lines;
        }
        // Authored action-56 scenes exercise the real two-click transaction;
        // the existing native-oracle rows retain their original type inputs.
        if row["paired_chrono"].as_bool() == Some(true) {
            match int(&sw["kind"]) {
                3 => ini += "PreClick=yes\n",
                4 => ini += "PostClick=yes\nPreDependent=ChronoSphere\n",
                _ => {}
            }
        }
    }
    let mut rules = RuleSet::from_ini(&crate::sim::arena_fixture::clear_ground_ini(&ini))
        .expect("fixture rules");
    for (index, sw) in supers.iter().enumerate() {
        let name = format!("SW{index}");
        rules
            .super_weapons
            .values_mut()
            .find(|ty| ty.id.eq_ignore_ascii_case(&name))
            .expect("fixture super weapon")
            .recharge_time_frames = int(&sw["recharge"]);
    }
    rules.general.ai_minor_super_ready_percent =
        NativeF32Bits::from_bits(u32::try_from(row["percent"].as_u64().unwrap()).unwrap());
    rules
}

struct Replay {
    sim: Simulation,
    rules: RuleSet,
    team: u64,
    members: Vec<u64>,
    plant: Option<u64>,
}

/// The computer house (its enemy `Human`) holding the row's Supers and
/// power, a team of the row's members from (10, 11) east whose centre is an
/// object
/// at the row's centre coordinates, and the enemy's one-cell power plant at
/// [`TARGET_CELL`] when `plant`.
fn replay(row: &Value, plant: bool) -> Replay {
    replay_with(row, plant, &[])
}

/// [`replay`] over [`rules_for_with`].
fn replay_with(row: &Value, plant: bool, extra: &[(usize, &str)]) -> Replay {
    let rules = rules_for_with(row, extra);
    let mut sim = Simulation::with_seed(0x5C57);
    crate::sim::arena_fixture::flat_ground(&mut sim, &rules);
    intern_rule_type_ids(&mut sim.interner, &rules);
    sim.resolve_type_handles(&rules);
    let owner = sim.interner.intern(OWNER);
    let enemy = sim.interner.intern(ENEMY);
    let mut computer = HouseState::new(owner, 0, None, false, 0, 10);
    computer.set_enemy_house_for_test(Some(enemy));
    sim.houses.register(computer);
    sim.houses
        .register(HouseState::new(enemy, 1, None, true, 0, 10));
    sim.session
        .set_binary_frame_for_test(u32::try_from(int(&row["frame"])).unwrap());
    let mut power = PowerState::default();
    power.set_total_output_for_test(int(&row["output"]));
    power.set_total_drain_for_test(int(&row["drain"]));
    sim.power_states.map_mut_for_test().insert(owner, power);
    for (index, sw) in row["supers"].as_array().unwrap().iter().enumerate() {
        let id = sim.interner.intern(&format!("SW{index}"));
        let mut instance = SuperWeaponInstance::new(id, owner, 0);
        instance.set_is_ready_for_test(flag(&sw["charged"]));
        instance.set_is_active_for_test(flag(&sw["granted"]));
        instance.set_charge_start_tick_for_test(int(&sw["start"]));
        instance.set_charge_duration_for_test(int(&sw["left"]));
        sim.super_weapons
            .map_mut_for_test()
            .entry(owner)
            .or_default()
            .insert(id, instance);
    }

    let mut members = Vec::new();
    for (index, member) in row["members"].as_array().unwrap().iter().enumerate() {
        let rx = 10 + u16::try_from(index).unwrap();
        let id = sim
            .spawn_object_at_height(&format!("M{index}"), OWNER, rx, 11, 0, 0, &rules)
            .expect("member spawns");
        let entity = sim.substrate.entities.get_mut(id).unwrap();
        entity
            .lifecycle
            .set_object_alive_for_test(flag(&member["live"]));
        // What_Am_I (vt+0x2C) is all the leader test asks of an aircraft.
        if flag(&member["aircraft"]) {
            entity.set_category_for_test(crate::map::entities::EntityCategory::Aircraft);
        }
        members.push(id);
    }
    let centre = row["centre"].as_array().unwrap();
    let probe = sim
        .spawn_object_at_height("PROBE", OWNER, 5, 5, 0, 0, &rules)
        .expect("centre object spawns");
    // No object stands at negative coordinates; those rows stay out of the
    // full replay.
    let (x, y) = (int(&centre[0]), int(&centre[1]));
    if x >= 0 && y >= 0 {
        let position = &mut sim.substrate.entities.get_mut(probe).unwrap().position;
        position.set_rx_for_test(u16::try_from(x / 256).unwrap());
        position.set_ry_for_test(u16::try_from(y / 256).unwrap());
        position.set_sub_x_for_test(SimFixed::from_num(x % 256));
        position.set_sub_y_for_test(SimFixed::from_num(y % 256));
    }
    let plant = plant.then(|| {
        sim.spawn_object_at_height("PLANT", ENEMY, 20, 21, 0, 0, &rules)
            .expect("plant spawns")
    });

    let script = sim.interner.intern("SCRIPT");
    let task_force = sim.interner.intern("TASKFORCE");
    let team_type = sim.interner.intern("TEAMTYPE");
    let vm = &mut sim.team_script_vm;
    vm.register_script(TeamScriptDefinition {
        id: script,
        source: TeamAiDefinitionSource::FixedAimd,
        actions: Vec::new(),
    });
    vm.register_task_force(TeamTaskForceDefinition {
        id: task_force,
        source: TeamAiDefinitionSource::FixedAimd,
        group: -1,
        entries: Vec::new(),
    });
    vm.register_team_type(TeamTypeDefinition {
        id: team_type,
        script_id: script,
        task_force_id: task_force,
        priority: 0,
        is_base_defense: false,
        suicide: false,
        aggressive: false,
        combined_movement_zone: MovementZone::Normal,
        base_zone_relation_enforced: true,
        transport_crossing_required: false,
    });
    vm.team_type_ini
        .get_mut(&team_type)
        .unwrap()
        .only_target_house_enemy = flag(&row["only_enemy"]);
    let team = vm
        .construct_team(team_type, owner, TeamLimitScope::PerHouse, 0, false, None)
        .unwrap();
    let state = vm.teams.get_mut(&team).unwrap();
    state.members = members
        .iter()
        .zip(row["members"].as_array().unwrap())
        .map(|(&id, member)| TeamMember {
            id,
            initiated: flag(&member["joined"]),
        })
        .collect();
    state.zone = Some(TeamTarget::Object(probe));
    state.advance_pending = false;
    Replay {
        sim,
        rules,
        team,
        members,
        plant,
    }
}

#[path = "chronoshift_building_tests.rs"]
mod chronoshift_building_tests;
