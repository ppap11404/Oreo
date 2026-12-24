use super::*;
use std::collections::HashMap;

use crate::map::entities::EntityCategory;
use crate::map::waypoints::Waypoint;
use crate::rules::rule_policy::RulePolicy;
use crate::sim::game_entity::GameEntity;
use crate::sim::projectile::{
    ProjectileCollisionPolicy, ProjectileCoord, ProjectilePayload, ProjectileSpawn,
    ProjectileTarget, TargetExpiryPolicy,
};
use crate::sim::replay::{ReplayHeader, ReplayLog, ReplayRunner};
use crate::sim::snapshot::GameSnapshot;
use crate::sim::trigger_runtime::dispatch::trigger_action_context;
use crate::sim::trigger_runtime::lifecycle::construct_trigger_tag;
#[cfg(any(test, feature = "test-support"))]
use crate::sim::world::rebuild_zone_grid;
use crate::sim::world::{FrameEffects, Simulation, TickLane};

#[test]
fn local_retention_reaches_incoming_trigger_and_saved_world() {
    let mut outgoing = Simulation::new();
    install_map_triggers(
        &mut outgoing,
        &trigger_fixture_map("[VariableNames]\n7=MissionFlag,1\n"),
    );
    let mut incoming = Simulation::new();
    inherit_local_variables_for_fresh_load(
        &mut incoming.trigger_runtime,
        retain_local_variables_for_fresh_load(&outgoing.trigger_runtime),
    );
    install_map_triggers(
        &mut incoming,
        &trigger_fixture_map(
            "[VariableNames]\n7=Renamed\n\
             [Triggers]\nT=<none>,<none>,Retained,0,1,1,1,0\n\
             [Events]\nT=2,13,0,0,36,0,7\n\
             [Actions]\nT=1,28,0,12,0,0,0,0,A\n\
             [Tags]\nTAG=0,Retained,T\n",
        ),
    );
    classify_map_triggers(
        &incoming.interner,
        &incoming.session,
        &mut incoming.scenario_rng,
        &mut incoming.houses,
        &mut incoming.trigger_runtime,
        crate::rules::ruleset::RuleSet::empty_for_test(),
    );
    ordinary_master_frame(&mut incoming, None, None, true);
    assert!(
        global_variables(&incoming.trigger_runtime)[12],
        "retained local admits the incoming trigger"
    );
    let bytes = GameSnapshot::save_validated(&incoming, 0, 0, "local retention", 0);
    let saved = GameSnapshot::load(&bytes).unwrap();
    assert!(trigger_local_is_set_for_test(&saved.sim.trigger_runtime, 7));
    assert!(global_variables(&saved.sim.trigger_runtime)[12]);
}

#[path = "trigger_runtime_mind_control_callback_tests.rs"]
mod mind_control_callbacks;
#[path = "trigger_runtime_mind_control_tests.rs"]
mod mind_control_campaign;
#[path = "trigger_runtime_visible_map_area_tests.rs"]
mod visible_map_area;
#[path = "trigger_runtime_waypoint_action_tests.rs"]
mod waypoint_actions;

/// The registry index of TriggerType `id`, without registering a missing one.
fn trigger_type_index(sim: &Simulation, id: &str) -> usize {
    sim.trigger_runtime
        .definitions
        .trigger_types
        .iter()
        .position(|typ| typ.id == id)
        .unwrap()
}

/// The first live Trigger instance of TriggerType `type_index`.
fn live_trigger_of_type(sim: &Simulation, type_index: usize) -> usize {
    sim.trigger_runtime
        .triggers
        .iter()
        .position(|trigger| {
            trigger
                .as_ref()
                .is_some_and(|trigger| trigger.type_index == type_index)
        })
        .unwrap()
}

/// Shared native-shaped arena for synchronous Object and cell-entry consumers.
/// Rules, object construction and owner tracking use production ingress; the
/// three Houses deliberately include two different instances of Country0.
pub(super) fn event_ingress_fixture() -> (
    Simulation,
    crate::rules::ruleset::RuleSet,
    crate::rules::overlay_types::OverlayTypeRegistry,
    [crate::sim::intern::InternedId; 3],
) {
    event_ingress_fixture_with_rules("")
}

pub(super) fn event_ingress_fixture_with_rules(
    extra_rules: &str,
) -> (
    Simulation,
    crate::rules::ruleset::RuleSet,
    crate::rules::overlay_types::OverlayTypeRegistry,
    [crate::sim::intern::InternedId; 3],
) {
    let mut countries = String::from("[Countries]\n");
    for index in 0..8 {
        countries.push_str(&format!("{index}=Country{index}\n"));
    }
    for index in 0..8 {
        countries.push_str(&format!("[Country{index}]\n"));
    }
    countries.push_str(
        "[VehicleTypes]\n0=TAGUNIT\n[TAGUNIT]\nStrength=100\nSpeed=5\nSpeedType=Track\nMovementZone=Normal\nLocomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\n",
    );
    countries.push_str(extra_rules);
    let (mut sim, rules, overlays) =
        crate::sim::world::entry_test_fixture::fixture_with_rules(&countries);
    let houses = std::array::from_fn(|index| {
        let house = sim.interner.intern(&format!("House{index}"));
        let country = sim
            .interner
            .intern(if index == 1 { "Country7" } else { "Country0" });
        sim.houses
            .register(crate::sim::house_state::HouseState::new(
                house,
                index as u8,
                Some(country),
                false,
                0,
                10,
            ));
        house
    });
    (sim, rules, overlays, houses)
}

pub(super) fn install_event_ingress_map(
    sim: &mut Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    body: &str,
) -> crate::map::map_file::MapFile {
    let map = trigger_fixture_map(body);
    install_map_triggers(sim, &map);
    install_authored_cell_trigger_tags(
        &sim.session,
        &mut sim.scenario_rng,
        &sim.map.resolved_terrain,
        &mut sim.trigger_runtime,
        &map,
    );
    classify_map_triggers(
        &sim.interner,
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.houses,
        &mut sim.trigger_runtime,
        rules,
    );
    map
}

pub(super) fn spawn_event_ingress_unit(
    sim: &mut Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    house: crate::sim::intern::InternedId,
    cell: (u16, u16),
) -> u64 {
    let owner = sim.interner.resolve(house).to_owned();
    sim.spawn_object_at_height("TAGUNIT", &owner, cell.0, cell.1, 0, 0, rules)
        .expect("fixture cell admits the normal production Unit constructor")
}

pub(super) fn event_ingress_damage(
    sim: &mut Simulation,
    rules: &crate::rules::ruleset::RuleSet,
    overlays: &crate::rules::overlay_types::OverlayTypeRegistry,
    victim: u64,
    source: u64,
    damage: i32,
    effects: &mut FrameEffects<'_>,
) {
    let warhead = sim.interner.intern("SA");
    sim.commit_direct_damage_receiver(
        rules,
        Some(overlays),
        crate::sim::combat::EntityDamageEvent::direct_receiver(
            victim,
            damage,
            0,
            source,
            None,
            warhead,
            crate::sim::combat::ReceiverCallFlags {
                ignore_defenses: true,
                arg6: false,
            },
        ),
        effects,
    );
}

const MIND_CONTROL_TAG_RULES: &str = "\
[InfantryTypes]
2=TAGYURI
[TAGYURI]
Strength=100
Speed=4
SpeedType=Foot
Locomotor={4A582744-9839-11D1-B709-00A024DDAFD1}
Primary=TagMindControl
ImmuneToPsionics=yes
[TagMindControl]
Damage=1
ROF=200
Range=7
Speed=100
Projectile=TagPsychicControl
Warhead=TagController
[TagPsychicControl]
Inviso=yes
[Warheads]
2=TagController
[TagController]
MindControl=yes
Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%
";

const MIND_CONTROL_TAG_MAP: &str = "\
[Triggers]
ATTACKED=Country0,SOURCE,Attacked,0,1,1,1,0
SOURCE=Country0,<none>,Source,0,1,1,1,0
[Tags]
TAG=2,Attacked,ATTACKED
[Events]
ATTACKED=1,6,0,0
SOURCE=1,44,0,0
[Actions]
ATTACKED=1,28,0,6,0,0,0,0,A
SOURCE=1,28,0,44,0,0,0,0,A
";

#[test]
fn object_damage_tags_spring_before_techno_and_reread_the_source_house_index() {
    let (mut sim, rules, overlays, houses) = event_ingress_fixture();
    let victim = spawn_event_ingress_unit(&mut sim, &rules, houses[0], (15, 15));
    let source = spawn_event_ingress_unit(&mut sim, &rules, houses[0], (17, 15));
    sim.substrate
        .entities
        .get_mut(victim)
        .unwrap()
        .health
        .set_for_test(80);
    install_event_ingress_map(
        &mut sim,
        &rules,
        "[Triggers]\nDAMAGE=Country0,SOURCE,Damage,0,1,1,1,0\nSOURCE=Country0,<none>,Source,0,1,1,1,0\n\
         [Tags]\nTAG=2,Damage,DAMAGE\n\
         [Events]\nDAMAGE=1,6,0,0\nSOURCE=1,44,0,1\n\
         [Actions]\nDAMAGE=2,14,0,7,0,0,0,0,A,28,0,6,0,0,0,0,A\nSOURCE=1,28,0,44,0,0,0,0,A\n",
    );
    attach_object_trigger_tag(
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.trigger_runtime,
        victim,
        Some("TAG"),
    );
    attach_object_trigger_tag(
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.trigger_runtime,
        source,
        Some("TAG"),
    );
    let tag = sim.trigger_runtime.attachments[&TagAttachment::Object(victim)];
    event_ingress_damage(
        &mut sim,
        &rules,
        &overlays,
        victim,
        source,
        1,
        &mut FrameEffects::default(),
    );
    assert_eq!(
        sim.substrate.entities.get(victim).unwrap().health.current(),
        79
    );
    assert_eq!(
        sim.substrate.entities.get(victim).unwrap().owner(),
        houses[1]
    );
    assert_eq!(
        sim.substrate.entities.get(source).unwrap().owner(),
        houses[1]
    );
    // Event6's Action14 changes both owners. Each Unit E0(null-killer)
    // reaches original744720's48/29 prefix before the later damage44. Ares
    // (hook 0x5F57B5) then raises 84 and 83 on the surviving object.
    let mut expected = vec![
        (tag, 6),
        (tag, 48),
        (tag, 29),
        (tag, 48),
        (tag, 29),
        (tag, 44),
    ];
    if rules.ares() {
        expected.extend([(tag, 84), (tag, 83)]);
    }
    assert_eq!(sim.trigger_runtime.dispatch_trace, expected);
    assert_eq!(sim.trigger_runtime.globals_set, BTreeSet::from([6, 44]));
    assert!(
        !sim.substrate
            .entities
            .get(victim)
            .unwrap()
            .seldom
            .ai_sell_repair
            .was_attacked_by_enemy(),
        "the Techno continuation must consume the changed, now-allied owners"
    );
}

/// Drive the production dispatch owner at a chosen native frame without
/// advancing unrelated simulation phases in focused action tests.
fn advance_trigger_frame(
    sim: &mut Simulation,
    current_frame: u32,
    rules: Option<&crate::rules::ruleset::RuleSet>,
    waypoints: &HashMap<u32, Waypoint>,
) -> Vec<TriggerEffect> {
    sim.session.set_binary_frame_for_test(current_frame);
    sim.session.install_waypoints(waypoints);
    if sim.map.resolved_terrain.is_none()
        && sim
            .trigger_runtime
            .definitions
            .trigger_types
            .iter()
            .any(|typ| {
                typ.actions
                    .iter()
                    .any(|action| matches!(action.entry.kind, 48 | 112))
            })
    {
        // Supply native Cell storage for camera actions. Unset valid waypoints
        // retain the original(0,0) cell; no diagnostic waypoint shadow is used.
        sim.map.resolved_terrain = Some(flat_trigger_playfield_terrain(32, 32));
    }
    sim.advance_triggers(
        rules.unwrap_or(crate::rules::ruleset::RuleSet::empty_for_test()),
        None,
        &mut FrameEffects::default(),
    )
}

fn flat_trigger_playfield_terrain(
    width: u16,
    height: u16,
) -> crate::map::resolved_terrain::ResolvedTerrainGrid {
    crate::map::resolved_terrain::test_grid(
        width,
        height,
        crate::map::resolved_terrain::test_clear_cell,
    )
}

/// One fixture INI body behind a minimal map header, read by the production
/// map reader.
pub(super) fn trigger_fixture_map(body: &str) -> crate::map::map_file::MapFile {
    let text = format!(
        "[Map]\nTheater=TEMPERATE\nSize=0,0,2,1\nLocalSize=0,0,2,1\n\
         [IsoMapPack5]\n1=DwALABwBAAIA/////wAAABEAAA==\n\
         [Basic]\nNewINIFormat=4\n{body}"
    );
    crate::map::map_file::MapFile::from_bytes(text.as_bytes()).unwrap()
}

/// Install the map's trigger definitions through the production scenario-init
/// reader, including authored Teams but no fixed AIMD, EVA or sound tables.
/// Fill (`classify_map_triggers`) stays the caller's next step.
fn install_map_triggers(sim: &mut Simulation, map: &crate::map::map_file::MapFile) {
    initialize_trigger_definitions(
        &sim.session,
        &mut sim.trigger_runtime,
        map,
        &crate::rules::team_ai_ini::TeamAiIniRegistry::from_sources(
            &crate::rules::ini_parser::IniFile::empty(),
            &map.ini,
            RulePolicy::stock_multiplayer(),
        ),
        None,
        None,
        None,
    );
}

/// One ordinary production master frame: no commands, the 67 ms tick and
/// default frame effects. With `poll_triggers` the frame polls the installed
/// triggers with the same `rules`.
fn ordinary_master_frame(
    sim: &mut Simulation,
    rules: Option<&crate::rules::ruleset::RuleSet>,
    overlays: Option<&crate::rules::overlay_types::OverlayTypeRegistry>,
    poll_triggers: bool,
) -> crate::sim::world::TickResult {
    sim.advance_master_frame(
        &[],
        rules.unwrap_or(crate::rules::ruleset::RuleSet::empty_for_test()),
        overlays,
        67,
        TickLane::Ordinary,
        poll_triggers,
        &mut FrameEffects::default(),
    )
    .expect("the ordinary fixture frame completes")
    .into_tick()
}

/// A waypoint table holding only `index` at `(rx, ry)`.
fn waypoint_map(index: u32, (rx, ry): (u16, u16)) -> HashMap<u32, Waypoint> {
    HashMap::from([(index, Waypoint { index, rx, ry })])
}

fn spawn_type(sim: &mut Simulation, type_id: &str) -> u64 {
    let sid = sim.substrate.allocate_stable_id();
    let owner_id = sim.interner.intern("Neutral");
    let type_id_interned = sim.interner.intern(type_id);
    let ge = GameEntity::new_at_frame_zero_for_test(
        sid,
        0,
        0,
        0,
        0,
        owner_id,
        crate::sim::combat::Health::new(100),
        type_id_interned,
        EntityCategory::Unit,
        0,
        5,
        false,
    );
    sim.substrate.entities.insert(ge);
    sid
}

#[test]
fn parsed_map_trigger_flags_gate_production_frames_and_survive_restore() {
    // Use actual map text, not hand-built MapTrigger booleans. The enabled
    // and difficulty expectations are established by trigger_type_flags.json.
    let map = trigger_fixture_map(
        "[Triggers]\n\
         ACTIVE=Neutral,<none>,Active,0,1,1,1,0\n\
         DISABLED=Neutral,<none>,Disabled,1,1,1,1,0\n\
         NO_MEDIUM=Neutral,<none>,Other difficulty,0,1,0,1,0\n\
         MISSING=Neutral,<none>,Missing flags\n\
         SHIFTED=Neutral,<none>,Empty token,,0,0,-2,0,0\n\
         [Events]\n\
         ACTIVE=1,47,0,0\nDISABLED=1,47,0,0\nNO_MEDIUM=1,47,0,0\n\
         MISSING=1,47,0,0\nSHIFTED=1,47,0,0\n\
         [Actions]\n\
         ACTIVE=1,112,0,0,0,0,0,0,A\n\
         DISABLED=1,112,0,0,0,0,0,0,B\n\
         NO_MEDIUM=1,112,0,0,0,0,0,0,C\n\
         MISSING=1,112,0,0,0,0,0,0,D\n\
         SHIFTED=1,112,0,0,0,0,0,0,E\n\
         [Tags]\n\
         ACTIVE_TAG=0,Active,ACTIVE\nDISABLED_TAG=0,Disabled,DISABLED\n\
         NO_MEDIUM_TAG=0,Other difficulty,NO_MEDIUM\n\
         MISSING_TAG=0,Missing flags,MISSING\nSHIFTED_TAG=0,Empty token,SHIFTED\n",
    );
    let mut original = Simulation::new();
    install_map_triggers(&mut original, &map);
    original.map.resolved_terrain = Some(flat_trigger_playfield_terrain(32, 32));
    // Classify before saving.
    classify_map_triggers(
        &original.interner,
        &original.session,
        &mut original.scenario_rng,
        &mut original.houses,
        &mut original.trigger_runtime,
        crate::rules::ruleset::RuleSet::empty_for_test(),
    );
    // TriggerTypes are allocated in [Triggers] key order.
    assert!(
        original
            .trigger_runtime
            .definitions
            .trigger_types
            .iter()
            .filter(|t| !t.enabled || !t.admits_difficulty(1))
            .map(|t| t.id.as_str())
            .eq(["DISABLED", "NO_MEDIUM", "MISSING"])
    );
    let bytes = GameSnapshot::save(&original, 0, 0, "trigger_flags", 0);
    let mut restored = GameSnapshot::load(&bytes).unwrap().sim;
    restored.restore_after_snapshot_load().unwrap();
    for sim in [&mut original, &mut restored] {
        // Terrain is a resource-derived authority restored separately from
        // GameSnapshot. Supply the same canonical fixture to both candidates.
        sim.map.resolved_terrain = Some(flat_trigger_playfield_terrain(32, 32));
        let frame = sim
            .advance_app_frame(
                &[],
                crate::rules::ruleset::RuleSet::empty_for_test(),
                67,
                TickLane::Ordinary,
                &mut crate::sim::world::FrameEffects::default(),
            )
            .expect("production frame completes");
        assert!(frame.tick.frame_committed);
        assert_eq!(
            frame.trigger_effects,
            vec![
                TriggerEffect::CameraAtCoord {
                    coord: [128, 128, 0],
                    velocity: None
                },
                TriggerEffect::CameraAtCoord {
                    coord: [128, 128, 0],
                    velocity: None
                },
            ]
        );
    }
    assert_eq!(original.trigger_runtime, restored.trigger_runtime);
}

const ACTION40_GROWN: [i32; 4] = [2, 2, 76, 48];

#[test]
fn master_frame_save_load_continues_trigger_projectile_and_delete_state() {
    let map = trigger_fixture_map(
        "[Triggers]\nTRIG_A=Neutral,<none>,Set Global,0,1,1,1,0\n\
         [Events]\nTRIG_A=1,47,0,0\n[Actions]\nTRIG_A=1,28,0,13,0,0,0,0,A\n\
         [Tags]\nTRIG_A_TAG=0,Set Global,TRIG_A\n",
    );
    let mut original = Simulation::new();
    original.hash_state_every(std::num::NonZeroU64::MIN);
    install_map_triggers(&mut original, &map);
    classify_map_triggers(
        &original.interner,
        &original.session,
        &mut original.scenario_rng,
        &mut original.houses,
        &mut original.trigger_runtime,
        crate::rules::ruleset::RuleSet::empty_for_test(),
    );
    ordinary_master_frame(&mut original, None, None, true);
    assert!(original.trigger_runtime.globals_set.contains(&13));

    let projectile_id = original.substrate.allocate_stable_id();
    original.admit_projectile(
        projectile_id,
        ProjectileSpawn {
            native_unique_id: 0,
            line_trail: None,
            flat: false,
            source_id: crate::sim::combat::RAD_NO_ATTACKER,
            origin: ProjectileCoord::new(0, 0, 0),
            target: ProjectileTarget::Cell { rx: 4, ry: 0 },
            initial_target_position: ProjectileCoord::new(1024, 0, 0),
            payload: ProjectilePayload::new(
                40,
                crate::sim::intern::InternedId::from_index(0),
                None,
                false,
            ),
            speed_leptons_per_frame: 64,
            velocity: crate::sim::projectile::ProjectileVelocity::new(64, 0, 0),
            trajectory: crate::sim::projectile::ProjectileTrajectory::Straight,
            guidance: None,
            visual: crate::sim::projectile::ProjectileVisualState::new(0, 0, 0),
            arm_frames: 0,
            fuse_frames: None,
            ranged_fuse: false,
            tracks_target: false,
            target_expiry: TargetExpiryPolicy::Expire,
            collision: ProjectileCollisionPolicy::NONE,
        },
    );
    let deleted_id = spawn_type(&mut original, "GAPOWR");
    original.uninit(deleted_id);
    assert_eq!(original.projectiles.len(), 1);
    assert!(
        original
            .substrate
            .pending_delete
            .contains_object(&deleted_id)
    );

    // Native in-scenario load restarts Scenario RNG from Seed0. Continue both
    // branches from that cursor while testing unrelated trigger/lifecycle state.
    original.scenario_rng = crate::sim::rng::SimRng::new(0);
    let hash_before_save = original.state_hash();
    let bytes = GameSnapshot::save(&original, 0, 0, "test_map", 0);
    let mut restored = GameSnapshot::load(&bytes).expect("snapshot loads").sim;
    restored
        .restore_after_snapshot_load()
        .expect("snapshot references and Logic membership restore");
    assert_eq!(restored.state_hash(), hash_before_save);
    assert!(restored.trigger_runtime.globals_set.contains(&13));
    assert_eq!(restored.projectiles.len(), 1);
    assert!(
        restored
            .substrate
            .pending_delete
            .contains_object(&deleted_id)
    );

    let original_tick = ordinary_master_frame(&mut original, None, None, true);
    let mut replay_log = ReplayLog::new(ReplayHeader {
        pixel_conversion_bounds: Default::default(),
        version: 1,
        tick_hz: 15,
        seed: original.session.seed(),
        map_name: original.session.map_name().to_owned(),
        rules_hash: 0,
    });
    replay_log.record_tick(original_tick.tick, Vec::new(), original_tick.state_hash);
    let restored_tick = ordinary_master_frame(&mut restored, None, None, true);

    assert!(original_tick.frame_committed);
    assert!(restored_tick.frame_committed);
    assert_eq!(original.state_hash(), restored.state_hash());
    assert_eq!(original.projectiles.len(), 1);
    assert!(original.substrate.pending_delete.is_empty());

    let mut replayed = GameSnapshot::load(&bytes).expect("snapshot reloads").sim;
    replayed
        .restore_after_snapshot_load()
        .expect("replay snapshot references and Logic membership restore");
    assert_eq!(
        ReplayRunner::run_fixture_master_frame(
            &mut replayed,
            &replay_log,
            None,
            None,
            None,
            67,
            true,
        ),
        vec![original_tick.state_hash],
    );
}

#[test]
fn trigger_runtime_latches_participate_in_state_hash() {
    let mut sim = Simulation::new();
    let before = sim.state_hash();

    sim.trigger_runtime.globals_set.insert(13);

    assert_ne!(sim.state_hash(), before);
}

/// Exercise the existing action dispatcher with the production TAction reader.
/// The original Read6DD5B0 puts a type2 token3 reference at +50; token2 is
/// metadata, even when a TriggerType named "2" happens to exist.
fn dispatch_typed_trigger_reference(kind: i32, target_enabled: bool) -> Simulation {
    let disabled = u8::from(!target_enabled);
    let map = trigger_fixture_map(&format!(
        "[Triggers]\nSOURCE=Neutral,<none>,Source,0,1,1,1,0\n\
         0DD8E18C=Neutral,<none>,Intro,{disabled},1,1,1,0\n\
         2=Neutral,<none>,Metadata decoy,{disabled},1,1,1,0\n\
         [Actions]\nSOURCE=1,{kind},2,0DD8E18C,0,0,0,0,A\n\
         0DD8E18C=1,28,0,7,0,0,0,0,A\n2=1,28,0,8,0,0,0,0,A\n\
         [Tags]\nSOURCE_TAG=0,Source,SOURCE\n0DD8E18C_TAG=0,Intro,0DD8E18C\n\
         2_TAG=0,Metadata decoy,2\n"
    ));
    let mut sim = Simulation::new();
    install_map_triggers(&mut sim, &map);
    for tag in 0..sim.trigger_runtime.definitions.tag_types.len() {
        construct_trigger_tag(
            &sim.session,
            &mut sim.scenario_rng,
            &mut sim.trigger_runtime,
            tag,
        );
    }
    let source = trigger_type_index(&sim, "SOURCE");
    let action = sim.trigger_runtime.definitions.trigger_types[source].actions[0].clone();
    sim.apply_live_trigger_action(
        &action,
        trigger_action_context(
            &sim.interner,
            &sim.houses,
            &sim.trigger_runtime,
            source,
            None,
            TagEventInput::default(),
            crate::rules::ruleset::RuleSet::empty_for_test(),
        ),
        &mut Vec::new(),
        crate::rules::ruleset::RuleSet::empty_for_test(),
        None,
        &mut FrameEffects::default(),
    );
    sim
}

#[test]
fn typed_trigger_reference_force_uses_operand_instead_of_metadata() {
    let sim = dispatch_typed_trigger_reference(22, true);
    assert_eq!(sim.trigger_runtime.globals_set, [7].into_iter().collect());
}

// ALL02S puts its Chapel failure (57) and French capture (32) on House tags.
// Neither may hear event 23 when the just-consumed Engineer's empty Team dissolves.
// Their state predicates otherwise accept *any* raised kind once the owner has changed.
#[test]
fn all02_empty_team_only_notifies_logic_tags() {
    for order in [TeamTagOrder::Forward, TeamTagOrder::Reverse] {
        let (mut sim, rules, overlay, houses) = event_ingress_fixture_with_rules(
            "[BuildingTypes]\n1=CACOLO01\n[CACOLO01]\nStrength=500\nCapturable=yes\n",
        );
        let neutral = sim.interner.intern("Country2");
        sim.houses
            .get_mut(&houses[2])
            .unwrap()
            .set_country_for_test(Some(neutral));
        let building = sim
            .spawn_object("CACOLO01", "House2", 16, 16, 0, &rules)
            .unwrap();
        let b = rules
            .building_ids
            .iter()
            .position(|s| s == "CACOLO01")
            .unwrap();
        let body = format!(
            "[Triggers]\nCAP=Country7,<none>,Chapel Captured,0,1,1,1,0\nLOSE=Country2,<none>,Chapel Destroyed,0,1,1,1,0\nAM=Country0,CAP,American Captures 1st,0,1,1,1,0\nLOGIC=Country0,<none>,Any event control,0,1,1,1,0\n[Events]\nCAP=1,32,0,{b}\nLOSE=1,57,0,{b}\nAM=1,1,0,0\nLOGIC=1,8,0,0\n[Actions]\nCAP=2,12,2,LOSE,0,0,0,0,A,28,0,7,0,0,0,0,A\nLOSE=1,28,0,8,0,0,0,0,A\nAM=1,12,2,LOSE,0,0,0,0,A\nLOGIC=1,28,0,9,0,0,0,0,A\n[Tags]\nCAPTAG=0,Capture,AM\nLOSETAG=0,Destroyed,LOSE\nLOGICTAG=0,Control,LOGIC\n"
        );
        install_event_ingress_map(&mut sim, &rules, &body);
        attach_object_trigger_tag(
            &sim.session,
            &mut sim.scenario_rng,
            &mut sim.trigger_runtime,
            building,
            Some("CAPTAG"),
        );
        sim.change_owner_with_rules(
            building,
            houses[1],
            &rules,
            Some(&overlay),
            &mut FrameEffects::default(),
        );
        sim.raise_team_left_map_tags(order, &rules, Some(&overlay), &mut FrameEffects::default());
        assert!(
            global_variables(&sim.trigger_runtime)[9],
            "the registered Logic Tag must receive the broadcast"
        );
        assert!(
            !global_variables(&sim.trigger_runtime)[8],
            "event 23 wrongly reached the Chapel's House-only lose Tag"
        );
        assert!(
            !global_variables(&sim.trigger_runtime)[7],
            "event 23 wrongly reached the House/object capture Tag"
        );
        sim.session.set_binary_frame_for_test(8);
        for house in houses {
            sim.raise_house_tags(house, &rules, Some(&overlay), &mut FrameEffects::default());
        }
        assert!(
            global_variables(&sim.trigger_runtime)[7],
            "French capture guard must delete lose on the real House poll"
        );
        assert!(
            !global_variables(&sim.trigger_runtime)[8],
            "capturing the living Chapel must not lose"
        );
    }
}

#[test]
fn fullscreen_mission_movies_hold_the_spring_and_its_callers_in_the_same_frame() {
    use crate::sim::runtime::SimRuntime;

    let map = trigger_fixture_map(
        "[VariableNames]\n9=Ready,1\n\
         [Triggers]\nOUTER=Neutral,<none>,Outer,0,1,1,1,0\n\
         MOVIES=Neutral,<none>,Movies,0,1,1,1,0\n\
         FOLLOW=Neutral,<none>,Follow,1,1,1,1,0\n\
         BLOCK=Neutral,<none>,Block,0,1,1,1,0\n\
         [Tags]\nTOP=0,Outer,OUTER\nCLIPS=0,Movies,MOVIES\n\
         AFTER=0,Follow,FOLLOW\nSTOP=0,Block,BLOCK\n\
         [Events]\nOUTER=1,36,0,9\nMOVIES=1,47,0,9999\nFOLLOW=1,36,0,9\nBLOCK=1,36,0,9\n\
         [Actions]\nOUTER=3,28,0,1,0,0,0,0,A,22,2,MOVIES,0,0,0,0,A,28,0,4,0,0,0,0,A\n\
         MOVIES=6,10,0,5,0,0,0,0,A,53,2,FOLLOW,0,0,0,0,A,54,2,BLOCK,0,0,0,0,A,\
         28,0,2,0,0,0,0,A,10,0,9,0,0,0,0,A,28,0,3,0,0,0,0,A\n\
         FOLLOW=1,28,0,5,0,0,0,0,A\nBLOCK=1,28,0,6,0,0,0,0,A\n",
    );
    let mut sim = Simulation::new();
    install_map_triggers(&mut sim, &map);
    sim.classify_map_triggers(crate::rules::ruleset::RuleSet::empty_for_test());
    let mut headless = SimRuntime::from_simulation(sim.clone());
    let mut client = SimRuntime::from_simulation(sim);
    let mut effects = FrameEffects::default().with_trigger_movie_hold(true);
    let before = client.simulation.session().binary_frame();

    let prefix = client
        .advance_frame(&[], 67, TickLane::Ordinary, &mut effects)
        .unwrap();
    assert!(prefix.trigger_movie_waiting);
    // The display can disappear with this movie still on screen. Recovery
    // finishes even the second clip's suffix before writing a normal save.
    let mut recovery = SimRuntime::from_simulation(client.simulation.clone());
    recovery.finish_trigger_movie_for_recovery().unwrap();
    recovery.finish_trigger_movie_for_recovery().unwrap();
    let bytes = GameSnapshot::save_validated(&recovery.simulation, 0, 0, "Movie recovery", 0);
    let saved = GameSnapshot::load(&bytes).unwrap();
    assert_eq!(saved.sim.session().binary_frame(), before.wrapping_add(1));
    assert_eq!(
        saved.sim.trigger_runtime.globals_set,
        BTreeSet::from([1, 2, 3, 4, 5])
    );
    assert_eq!(
        prefix.trigger_effects,
        [TriggerEffect::FullscreenMovie { index: 5 }]
    );
    assert_eq!(
        client.simulation.trigger_runtime.globals_set,
        BTreeSet::from([1])
    );
    assert_eq!(client.simulation.session().binary_frame(), before);
    assert!(!prefix.tick.frame_committed);
    assert!(
        client
            .advance_frame(&[], 67, TickLane::Ordinary, &mut effects)
            .is_err()
    );

    let second = client.resume_after_trigger_movie(&mut effects).unwrap();
    assert!(second.trigger_movie_waiting);
    assert_eq!(
        second.trigger_effects,
        [TriggerEffect::FullscreenMovie { index: 9 }]
    );
    assert_eq!(
        client.simulation.trigger_runtime.globals_set,
        BTreeSet::from([1, 2])
    );
    assert_eq!(client.simulation.session().binary_frame(), before);

    let suffix = client.resume_after_trigger_movie(&mut effects).unwrap();
    assert!(!suffix.trigger_movie_waiting);
    assert!(suffix.tick.frame_committed);
    assert_eq!(
        client.simulation.session().binary_frame(),
        before.wrapping_add(1)
    );
    assert_eq!(
        client.simulation.trigger_runtime.globals_set,
        BTreeSet::from([1, 2, 3, 4, 5])
    );
    assert!(client.resume_after_trigger_movie(&mut effects).is_err());
    headless
        .advance_frame(&[], 67, TickLane::Ordinary, &mut FrameEffects::default())
        .unwrap();
    assert_eq!(
        client.simulation.state_hash(),
        headless.simulation.state_hash()
    );
}

#[test]
fn fullscreen_mission_movies_resume_superweapon_orders_and_pending_deletion() {
    use crate::sim::command::{Command, CommandEnvelope};
    use crate::sim::runtime::{SimResources, SimRuntime};
    use crate::sim::world::LifecycleTestEvent;

    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let (mut sim, rules, _, houses) = event_ingress_fixture_with_rules(
        "[SuperWeaponTypes]\n0=Power\n[Power]\nType=Battery\nIsPowered=no\nRechargeTime=10\n\
         [BuildingTypes]\n1=SUPPLIER\n[SUPPLIER]\nStrength=100\nSight=0\nSuperWeapon=Power\n",
    );
    let owner = houses[1];
    sim.session.set_current_house_for_test(Some(owner));
    sim.houses
        .get_mut(&owner)
        .unwrap()
        .set_player_control_for_test(true);
    crate::sim::superweapon::construct_house_supers(
        &mut sim.interner,
        &mut sim.native_unique_ids,
        &mut sim.super_weapons,
        sim.session.binary_frame(),
        &rules,
        owner,
        false,
    );
    let provider = sim
        .spawn_object("SUPPLIER", "House1", 15, 15, 0, &rules)
        .unwrap();
    let enemy = sim
        .spawn_object("TAGUNIT", "House0", 17, 15, 0, &rules)
        .unwrap();
    let map = install_event_ingress_map(
        &mut sim,
        &rules,
        "[Waypoints]\n0=15017\n\
         [Triggers]\nON=Country7,<none>,Activate,0,1,1,1,0\nOFF=Country7,<none>,Deactivate,0,1,1,1,0\nSEEN=Country0,<none>,Discovered,0,1,1,1,0\n\
         [Tags]\nON_TAG=0,On,ON\nOFF_TAG=0,Off,OFF\nSEEN_TAG=0,Seen,SEEN\n\
         [Events]\nON=1,75,0,0\nOFF=1,76,0,0\nSEEN=1,4,0,0\n\
         [Actions]\nON=2,10,0,5,0,0,0,0,A,17,0,0,0,0,0,0,A\n\
         OFF=2,10,0,9,0,0,0,0,A,28,0,2,0,0,0,0,A\n\
         SEEN=1,28,0,1,0,0,0,0,A\n",
    );
    sim.install_waypoints(&map.waypoints);
    attach_object_trigger_tag(
        &sim.session,
        &mut sim.scenario_rng,
        &mut sim.trigger_runtime,
        enemy,
        Some("SEEN_TAG"),
    );
    let battery = sim.interner.get("Power").unwrap();
    let power = sim.super_weapons.instance_mut(&owner, &battery).unwrap();
    power.set_is_active_for_test(true);
    power.set_is_ready_for_test(true);
    power.set_charge_drain_state_for_test(1);
    let order = CommandEnvelope::new(
        owner,
        sim.session.tick() + 1,
        Command::LaunchSuperWeapon {
            sw_type_id: battery,
            target_rx: 15,
            target_ry: 15,
        },
    );
    let mut runtime = SimRuntime {
        simulation: sim,
        resources: std::sync::Arc::new(SimResources::new(rules)),
    };
    let mut effects = FrameEffects::empty().with_trigger_movie_hold(true);
    let before = runtime.simulation.session().binary_frame();
    let activation = runtime
        .advance_frame(&[order], 67, TickLane::Ordinary, &mut effects)
        .unwrap();
    assert!(
        activation.trigger_movie_waiting,
        "the player's order opens the activation movie"
    );
    assert_eq!(runtime.simulation.session().binary_frame(), before);
    assert!(!runtime.simulation.global_variables()[1]);
    let activated = runtime.resume_after_trigger_movie(&mut effects).unwrap();
    assert!(activated.tick.frame_committed);
    assert!(
        runtime.simulation.global_variables()[1],
        "reveal delivers the enemy's discovery tag before commit"
    );

    runtime
        .simulation
        .uninit_with_rules(provider, &runtime.resources.rules);
    // Isolate the destructor's own grant recheck from the earlier House
    // update. Its battery is still draining when the delete ticket is taken.
    runtime
        .simulation
        .houses
        .get_mut(&owner)
        .unwrap()
        .take_tech_recheck();
    let power = runtime
        .simulation
        .super_weapons
        .instance_mut(&owner, &battery)
        .unwrap();
    assert_eq!(power.charge_drain_state(), 2);
    power.set_charge_duration_for_test(900);
    runtime.simulation.clear_lifecycle_test_events_for_test();
    let before = runtime.simulation.session().binary_frame();
    let tick = runtime.simulation.session().tick();
    let loss = runtime
        .advance_frame(&[], 67, TickLane::Ordinary, &mut effects)
        .unwrap();
    assert!(
        loss.trigger_movie_waiting,
        "the supplier destructor opens the deactivation movie"
    );
    assert_eq!(
        runtime.simulation.session().binary_frame(),
        before.wrapping_add(1)
    );
    assert_eq!(runtime.simulation.session().tick(), tick);
    assert!(!runtime.simulation.global_variables()[2]);
    let deleted = runtime.resume_after_trigger_movie(&mut effects).unwrap();
    assert!(deleted.tick.frame_committed);
    assert!(runtime.simulation.global_variables()[2]);
    assert_eq!(
        runtime.simulation.session().binary_frame(),
        before.wrapping_add(1)
    );
    assert_eq!(runtime.simulation.session().tick(), tick + 1);
    assert_eq!(
        runtime
            .simulation
            .lifecycle_test_events_for_test()
            .iter()
            .filter(|e| matches!(e, LifecycleTestEvent::PendingDeleteDrainStarted))
            .count(),
        1
    );
}
