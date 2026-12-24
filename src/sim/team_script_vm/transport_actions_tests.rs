//! Rust regression tests for the transport script actions 14 (load onto
//! transport), 43 (wait until fully loaded) and 8 (unload), for the team
//! join of a passenger a team's transport lets out, and the native replay of
//! action 9 (deploy), which orders Unload as action 8 does.

use super::*;
use crate::rules::ini_parser::IniFile;
use crate::rules::rule_policy::RulePolicy;
use crate::rules::team_ai_ini::TeamAiIniRegistry;
use crate::sim::house_state::HouseState;
use crate::sim::passenger::PassengerRole;
use crate::sim::pathfinding::PathGrid;
use crate::sim::team_script_vm::{TeamScriptMember, member_type_identity};
use crate::sim::trigger_runtime::install_team_ai_registry;
use crate::sim::world::ConcealOutcome;
use crate::sim::world::intern_rule_type_ids;

const RULES: &str = "\
[InfantryTypes]
0=E1
[VehicleTypes]
0=APC
[BuildingTypes]
0=GAPOWR
[E1]
Strength=125
Speed=4
Size=1
Locomotor={4A582744-9839-11D1-B709-00A024DDAFD1}
[APC]
Strength=300
Speed=6
ROT=5
Passengers=2
SizeLimit=2
Locomotor={4A582741-9839-11D1-B709-00A024DDAFD1}
[GAPOWR]
Strength=750
[Enter]
Recruitable=no
[Unload]
Recruitable=no
";

struct Fixture {
    sim: Simulation,
    rules: RuleSet,
    grid: PathGrid,
    owner: InternedId,
}

impl Fixture {
    /// The Russians on a flat arena, with one TeamType, `CARRY`: an APC
    /// (`Passengers=2`) and two E1 running `script`, with
    /// `TransportsReturnOnUnload=` as `returns`. As in retail, Enter and
    /// Unload are not `Recruitable=`, and the TeamType is `Autocreate=` with
    /// `AreTeamMembersRecruitable=no`, so a passenger rejoining it passes
    /// `Can_Add`'s mission and recruit gates.
    fn new(script: &[(i32, i32)], returns: bool) -> Self {
        let rules = RuleSet::from_ini_with_fixed_art_for_test(
            &crate::sim::arena_fixture::clear_ground_ini(RULES),
            &IniFile::from_str("[GAPOWR]\nFoundation=2x2\n"),
        )
        .expect("transport action rules");
        let mut sim = Simulation::with_seed(0x6ED200);
        let owner = sim.interner.intern("Russians");
        sim.houses
            .register(HouseState::new(owner, 1, None, false, 0, 10));
        let grid = crate::sim::arena_fixture::flat_arena(&mut sim, &rules);
        let lines: String = script
            .iter()
            .enumerate()
            .map(|(line, (action, argument))| format!("{line}={action},{argument}\n"))
            .collect();
        let aimd = IniFile::from_str(&format!(
            "[TeamTypes]\n0=CARRY\n\
             [CARRY]\nScript=CARRY_S\nTaskForce=CARRY_TF\nTransportsReturnOnUnload={}\n\
             Autocreate=yes\nAreTeamMembersRecruitable=no\n\
             [ScriptTypes]\n0=CARRY_S\n[CARRY_S]\n{lines}\
             [TaskForces]\n0=CARRY_TF\n[CARRY_TF]\n0=1,APC\n1=2,E1\n",
            if returns { "yes" } else { "no" },
        ));
        let registry = TeamAiIniRegistry::from_sources(
            &aimd,
            &IniFile::from_str(""),
            RulePolicy::stock_multiplayer(),
        );
        intern_rule_type_ids(&mut sim.interner, &rules);
        sim.resolve_type_handles(&rules);
        install_team_ai_registry(
            &mut sim.interner,
            &mut sim.team_script_vm,
            &mut sim.trigger_runtime,
            &registry,
            &rules,
        );
        Self {
            sim,
            rules,
            grid,
            owner,
        }
    }

    fn spawn(&mut self, name: &str, rx: u16, ry: u16) -> u64 {
        self.sim
            .spawn_object_at_height(name, "Russians", rx, ry, 0, 0, &self.rules)
            .unwrap_or_else(|| panic!("{name} spawns"))
    }

    /// A `CARRY` team of `members`, taken in TaskForce order (the APC first).
    fn team(&mut self, members: &[u64]) -> u64 {
        let candidates: Vec<TeamScriptMember> = members
            .iter()
            .map(|&entity_id| TeamScriptMember {
                entity_id,
                member_type: member_type_identity(
                    self.sim.substrate.entities.get(entity_id).unwrap(),
                ),
            })
            .collect();
        let team_type = self.sim.interner.intern("CARRY");
        self.sim
            .team_script_vm
            .create_team_from_type(self.owner, team_type, &candidates, 0)
    }

    /// Put `count` new E1 aboard `transport` as boarding leaves them:
    /// concealed, then at the cargo head.
    fn load(&mut self, transport: u64, count: usize) -> Vec<u64> {
        (0..count)
            .map(|index| {
                let passenger = self.spawn("E1", 2 + index as u16, 2);
                assert_eq!(
                    self.sim.techno_limbo_with_rules(passenger, &self.rules),
                    ConcealOutcome::Concealed
                );
                let entity = self.sim.substrate.entities.get_mut(transport).unwrap();
                entity
                    .passenger_role_mut_for_test()
                    .cargo_mut()
                    .expect("transport cargo")
                    .board_forced_chain(&[(passenger, 1.0)]);
                self.sim
                    .substrate
                    .entities
                    .get_mut(passenger)
                    .unwrap()
                    .set_passenger_role_for_test(PassengerRole::inside_for_test(transport, false));
                passenger
            })
            .collect()
    }

    fn tick(&mut self) {
        let commands = self.sim.take_due_commands();
        self.sim
            .advance_tick(&commands, Some(&self.rules), Some(&self.grid), None, 33);
    }

    /// Advance until team `team` is past line `line`, at most `frames`.
    fn run_past(&mut self, team: u64, line: i32, frames: usize) {
        for _ in 0..frames {
            if self.cursor(team) > line {
                return;
            }
            self.tick();
        }
    }

    fn cursor(&self, team: u64) -> i32 {
        self.sim
            .team_script_vm
            .team(team)
            .map_or(i32::MIN, |team| team.cursor())
    }

    fn members(&self, team: u64) -> Vec<u64> {
        self.sim
            .team_script_vm
            .team(team)
            .map(|team| team.members().collect())
            .unwrap_or_default()
    }

    /// `id`'s first radio contact, which an infantryman's Enter destination
    /// setter HELLOs (`0x0051ACD4`).
    fn contact(&self, id: u64) -> Option<u64> {
        self.sim
            .substrate
            .entities
            .get(id)?
            .seldom
            .radio_contacts
            .slot(0)
    }

    fn cargo(&self, transport: u64) -> Vec<u64> {
        self.sim
            .substrate
            .entities
            .get(transport)
            .and_then(|entity| entity.passenger_role().cargo())
            .map(|cargo| cargo.passengers().to_vec())
            .unwrap_or_default()
    }

    fn entity(&self, id: u64) -> &GameEntity {
        self.sim.substrate.entities.get(id).unwrap()
    }
}

/// The mission an object was last ordered: its queued one, else its current.
fn ordered(entity: &GameEntity) -> Option<MissionType> {
    let queued = entity.mission.queued();
    if queued == MissionId::NONE {
        entity.mission.current().known()
    } else {
        queued.known()
    }
}

/// Action 14 (`0x006ED200`): one member is sent aboard (Enter, the
/// transport as its destination), whose destination setter makes the
/// transport his radio contact (`0x0051AC25..0x0051AD17`); while it holds
/// that contact no one else is ordered (`0x006ED2EE..0x006ED2F5`), so the
/// next goes once the first is in and his Limbo broke it. Each passenger
/// leaves the team as it boards (Conceal's Foot `Detach_All`,
/// `0x004D9744`); once only the transport is left action 14 is finished,
/// and action 43 with the transport full.
#[test]
fn the_passengers_are_sent_aboard_one_per_update_and_leave_the_team() {
    let mut f = Fixture::new(&[(14, 0), (43, 0), (2, 0)], false);
    let apc = f.spawn("APC", 16, 10);
    let first = f.spawn("E1", 12, 10);
    let second = f.spawn("E1", 12, 12);
    assert!(crate::sim::passenger::can_enter_transport(
        f.sim.playfield_bounds(),
        &f.sim.substrate.occupancy,
        &f.sim.substrate.entities,
        &f.sim.interner,
        &f.sim.type_tech_levels,
        &f.sim.house_alliances,
        &f.sim.houses,
        f.sim.map.resolved_terrain.as_ref(),
        &f.sim.ares_tunnels,
        &f.rules,
        first,
        apc,
    ));
    let team = f.team(&[apc, first, second]);
    assert_eq!(f.members(team), [apc, first, second]);

    for _ in 0..5 {
        f.tick();
        if f.contact(first).is_some() {
            break;
        }
    }
    assert_eq!(f.contact(first), Some(apc));
    let entity = f.entity(first);
    assert_eq!(ordered(entity), Some(MissionType::Enter));
    assert_eq!(entity.navigation.nav_com(), Some(NavTargetRef::object(apc)));
    // Further updates while he walks in order no one else.
    for _ in 0..5 {
        f.tick();
    }
    assert!(f.cargo(apc).is_empty(), "the first is still walking in");
    assert_eq!(f.contact(second), None);
    assert_ne!(
        ordered(f.entity(second)),
        Some(MissionType::Enter),
        "no one else is ordered while the transport holds a contact"
    );

    f.run_past(team, 1, 900);
    assert_eq!(f.cursor(team), 2, "actions 14 and 43 are finished");
    assert_eq!(f.members(team), [apc], "the passengers left the team");
    let mut aboard = f.cargo(apc);
    aboard.sort_unstable();
    assert_eq!(aboard, [first, second]);
    assert!(f.sim.team_script_vm.team(team).unwrap().refusal().is_none());
    assert_eq!(f.entity(apc).archive_target(), None);
}

/// A team transport's Unload lets its passengers out last aboard first, and
/// each rejoins the transport's team at the head of its list
/// (`Add_Member(passenger, 0)`, `0x0073DC0C..0x0073DC19`); once none is left
/// aboard action 8 is finished, and mode 0 keeps everyone in the team.
#[test]
fn unloaded_passengers_rejoin_the_team() {
    let mut f = Fixture::new(&[(8, 0), (2, 0)], false);
    let apc = f.spawn("APC", 16, 10);
    let passengers = f.load(apc, 2);
    let team = f.team(&[apc]);
    f.run_past(team, 0, 600);
    assert_eq!(f.cursor(team), 1, "action 8 is finished");
    assert!(f.cargo(apc).is_empty());
    assert_eq!(f.members(team), [passengers[0], passengers[1], apc]);
    for &passenger in &passengers {
        assert!(!f.entity(passenger).lifecycle.in_limbo());
    }
}

/// The retail rules and AIMD through the production readers, installed in a
/// simulation; `None` without the retail INIs.
fn retail_team_ai() -> Option<(RuleSet, Simulation)> {
    use crate::rules::retail_ini_fixture::retail_ini;
    let rules = crate::rules::retail_ini_fixture::retail_unlayered_rules()?;
    let aimd = retail_ini("aimd.ini").expect("retail AIMD");
    let registry = TeamAiIniRegistry::from_sources(
        &aimd,
        &IniFile::from_str(""),
        RulePolicy::stock_multiplayer(),
    );
    let mut sim = Simulation::new();
    intern_rule_type_ids(&mut sim.interner, &rules);
    sim.resolve_type_handles(&rules);
    install_team_ai_registry(
        &mut sim.interner,
        &mut sim.team_script_vm,
        &mut sim.trigger_runtime,
        &registry,
        &rules,
    );
    Some((rules, sim))
}

/// Through the production readers: every retail AIMD TeamType whose script
/// names action 14 runs only ported actions, and none of the 163 TeamTypes'
/// scripts names an unported one.
#[test]
fn the_retail_transport_scripts_run_ported_actions() {
    let Some((_, sim)) = retail_team_ai() else {
        return;
    };
    let vm = &sim.team_script_vm;
    for ares_way in [false, true] {
        let mut transport_teams = 0;
        let mut first_unported = std::collections::BTreeMap::new();
        for team_type in vm.team_types.values() {
            let actions = &vm.scripts[&team_type.script_id].actions;
            if actions.iter().any(|action| action.action_id == 14) {
                transport_teams += 1;
                assert!(
                    actions
                        .iter()
                        .all(|action| action_is_ported(action.action_id, ares_way))
                );
            }
            if let Some(action) = actions
                .iter()
                .find(|action| !action_is_ported(action.action_id, ares_way))
            {
                *first_unported.entry(action.action_id).or_insert(0) += 1;
            }
        }
        assert_eq!(vm.team_types.len(), 163);
        assert_eq!(transport_teams, 16);
        assert!(first_unported.is_empty(), "{first_unported:?}");
    }
}

/// Through the production readers: the five retail AIMD TeamTypes whose
/// scripts name action 9 each bring members of one of its arms. The three
/// "MCV" teams carry one MCV that `DeploysInto=` a `ConstructionYard=`
/// building; the two "SChop" teams carry two `IsSimpleDeployer=` Siege
/// Choppers.
#[test]
fn the_retail_deploy_teams_bring_members_action_9_deploys() {
    let Some((rules, sim)) = retail_team_ai() else {
        return;
    };
    let vm = &sim.team_script_vm;
    let mut teams: Vec<(&str, Vec<(&str, i32, bool, bool)>)> = vm
        .team_types
        .values()
        .filter(|team_type| {
            vm.scripts[&team_type.script_id]
                .actions
                .iter()
                .any(|action| action.action_id == 9)
        })
        .map(|team_type| {
            let members = vm.task_forces[&team_type.task_force_id]
                .entries
                .iter()
                .map(|entry| {
                    let name = sim.interner.resolve(entry.member_type.id);
                    let object = rules.object(name).expect("member type");
                    let yard = object
                        .deploys_into
                        .as_deref()
                        .and_then(|building| rules.object(building))
                        .is_some_and(|building| building.construction_yard);
                    (name, entry.count, yard, object.is_simple_deployer)
                })
                .collect();
            (sim.interner.resolve(team_type.id), members)
        })
        .collect();
    teams.sort();
    assert_eq!(
        teams,
        [
            ("043F29AC-G", vec![("AMCV", 1, true, false)]),
            ("043F83EC-G", vec![("SMCV", 1, true, false)]),
            ("043F89AC-G", vec![("PCV", 1, true, false)]),
            ("07C3092C-G", vec![("SCHP", 2, false, true)]),
            ("07C460CC-G", vec![("SCHP", 2, false, true)]),
        ]
    );
}
