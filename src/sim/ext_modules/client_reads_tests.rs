//! Client reads (RFC 0001 section 10): what this player's interface may
//! show, and above all what it may not (fog, shroud, cloak, disguise,
//! allies' details, spectators).
//!
//! The arena: Americans (the player), British (its mutual ally) and
//! Russians (the enemy). The player has explored the columns x < 16.

use super::*;
use crate::rules::ruleset::RuleSet;
use crate::sim::cloak_disguise::{CloakRuntime, DisguiseRuntime};
use crate::sim::ext_modules::cell_ref;
use crate::sim::house_state::HouseState;
use crate::sim::runtime::{SimResources, SimRuntime};
use crate::sim::world::intern_rule_type_ids;
use vera20k_wasm_ext::{Area, MAX_SCAN, NAME_VARIABLE, SCOPE_HOUSES, VarDecl, VarScope};

const DRIVE: &str = "Locomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\nMovementZone=Normal\n";

fn rules() -> RuleSet {
    let ini = crate::sim::arena_fixture::clear_ground_ini(&format!(
        "[Countries]\n0=Americans\n1=Russians\n2=British\n\
         [InfantryTypes]\n0=E1\n1=SPY\n\
         [E1]\nStrength=125\n\
         [SPY]\nStrength=100\n\
         [VehicleTypes]\n0=MTNK\n1=STLTNK\n2=APC\n\
         [MTNK]\nStrength=300\nSpeed=4\n{DRIVE}\
         [STLTNK]\nStrength=200\nSpeed=4\nInvisible=yes\n{DRIVE}\
         [APC]\nStrength=400\nSpeed=4\nPassengers=3\n{DRIVE}\
         [BuildingTypes]\n0=PAD\n[PAD]\nStrength=100\n"
    ));
    let art = crate::rules::ini_parser::IniFile::from_str("[PAD]\nFoundation=2x2\n");
    RuleSet::from_ini_with_fixed_art_for_test(&ini, &art).expect("test rules")
}

/// The explored columns of the player.
const EXPLORED: u16 = 16;

struct Scene {
    runtime: SimRuntime,
    americans: usize,
    russians: usize,
    british: usize,
    own_tank: u64,
    own_gi: u64,
    /// A British tank in unexplored ground: allies are always shown.
    ally_tank: u64,
    /// An enemy tank in explored ground.
    seen_tank: u64,
    /// An enemy tank in unexplored ground.
    fogged_tank: u64,
    /// An enemy `Invisible=yes` tank in explored ground.
    stealth_tank: u64,
    /// An enemy spy in explored ground wearing the player's GI.
    spy: u64,
    /// An enemy tank in explored ground, fully cloaked.
    cloaked_tank: u64,
}

fn scene() -> Scene {
    let rules = rules();
    let mut sim = crate::sim::arena_fixture::rival_arena(&rules, 0x10C1);
    let british = sim.intern("British");
    sim.houses
        .register(HouseState::new(british, 0, None, true, 10_000, 10));
    for (from, to) in [("AMERICANS", "BRITISH"), ("BRITISH", "AMERICANS")] {
        sim.house_alliances_mut_for_test()
            .entry(from.into())
            .or_default()
            .insert(to.into());
    }
    intern_rule_type_ids(&mut sim.interner, &rules);
    sim.resolve_type_handles(&rules);
    let mut spawn = |kind: &str, house: &str, x: u16, y: u16| {
        sim.spawn_object(kind, house, x, y, 0, &rules)
            .unwrap_or_else(|| panic!("{kind} at ({x}, {y})"))
    };
    let own_tank = spawn("MTNK", "Americans", 4, 4);
    let own_gi = spawn("E1", "Americans", 4, 8);
    let ally_tank = spawn("MTNK", "British", 26, 26);
    let seen_tank = spawn("MTNK", "Russians", 10, 10);
    let fogged_tank = spawn("MTNK", "Russians", 26, 10);
    let stealth_tank = spawn("STLTNK", "Russians", 10, 14);
    let spy = spawn("SPY", "Russians", 12, 6);
    let cloaked_tank = spawn("MTNK", "Russians", 8, 20);
    sim.resolve_type_handles(&rules);
    let index = |sim: &crate::sim::world::Simulation, name: &str| {
        let id = sim.interner.get(name).expect("house");
        sim.houses.index_of(id).expect("registered")
    };
    let (americans, russians, british) = (
        index(&sim, "Americans"),
        index(&sim, "Russians"),
        index(&sim, "British"),
    );
    let player = sim.interner.get("Americans").expect("player");
    // The arena starts without a fog map; the scene's is its 32x32 cells.
    *sim.fog_mut_for_test() = crate::sim::vision::FogState::new(32, 32);
    sim.fog_mut_for_test().reveal_cells_for_owner(
        player,
        (0..32_u16).flat_map(|y| (0..EXPLORED).map(move |x| (x, y))),
    );
    let gi = sim.interner.get("E1").expect("E1");
    sim.entity_mut_for_test(spy)
        .expect("spy")
        .seldom
        .disguise
        .get_or_insert_with(|| DisguiseRuntime::new(0))
        .acquire(0, Some(gi), Some(player));
    let mut cloak = CloakRuntime::new(0);
    cloak.set_state_for_test(2);
    sim.entity_mut_for_test(cloaked_tank)
        .expect("tank")
        .install_cloak(Some(Box::new(cloak)));
    Scene {
        runtime: SimRuntime {
            simulation: sim,
            resources: std::sync::Arc::new(SimResources::new(rules)),
        },
        americans,
        russians,
        british,
        own_tank,
        own_gi,
        ally_tank,
        seen_tank,
        fogged_tank,
        stealth_tank,
        spy,
        cloaked_tank,
    }
}

impl Scene {
    fn player(&self) -> ClientView<'_> {
        self.view(Viewer {
            house: house_ref(self.americans),
            spectator: false,
            sees_whole_map: false,
        })
    }

    fn view(&self, viewer: Viewer) -> ClientView<'_> {
        ClientView::new(&self.runtime, viewer, LocalFacts::default(), Source::Mod)
    }

    fn sim_mut(&mut self) -> &mut crate::sim::world::Simulation {
        &mut self.runtime.simulation
    }

    fn techno(&self, name: &str) -> i64 {
        let handle = self.runtime.resources.rules.type_handle(name).expect(name);
        type_ref(NAME_TECHNO_TYPE, handle.0)
    }
}

fn prop(name: &str) -> i32 {
    property_id(name).unwrap_or_else(|| panic!("property {name}"))
}

fn read(view: &ClientView<'_>, reference: i64, name: &str) -> (i64, Status) {
    get(view, reference, prop(name)).expect("a valid read")
}

fn status(view: &ClientView<'_>, reference: i64, name: &str) -> Status {
    read(view, reference, name).1
}

fn query(scope: i32) -> Query {
    Query {
        scope,
        area: Area::Map,
        type_ref: 0,
        owner: 0,
        viewpoint: 0,
        after: 0,
        clauses: Vec::new(),
        max_scan: MAX_SCAN,
    }
}

fn found(view: &ClientView<'_>, query: &Query) -> Vec<i64> {
    let (page, status) = find(view, query, 64).expect("a valid find");
    assert_eq!(status, Status::Ok);
    page.found
        .into_iter()
        .map(|(_, reference)| reference)
        .collect()
}

fn objects(ids: &[u64]) -> Vec<i64> {
    ids.iter().map(|&id| id as i64).collect()
}

#[test]
fn under_fog_of_war_explored_ground_out_of_sight_hides_enemies() {
    let mut scene = scene();
    scene
        .sim_mut()
        .session_mut_for_test()
        .game_options_mut_for_test()
        .fog_of_war = true;
    let view = scene.player();
    // Explored, but nothing of the player's sees it now.
    assert!(!sees_object(&view, scene.seen_tank as i64));
    assert_eq!(status(&view, scene.seen_tank as i64, "Type"), Status::Gone);
    // Cells out of sight keep their public facts only.
    let cell = cell_ref(10, 10);
    assert_eq!(status(&view, cell, "LandType"), Status::Ok);
    assert_eq!(read(&view, cell, "Ore"), (0, Status::Refused));
    // The player's own and allied objects stay.
    assert!(sees_object(&view, scene.own_tank as i64));
    assert!(sees_object(&view, scene.ally_tank as i64));
}

#[test]
fn an_allys_objects_show_like_any_seen_object() {
    let scene = scene();
    let view = scene.player();
    let tank = scene.ally_tank as i64;
    // Outside the explored ground, yet shown: allies always are.
    assert!(sees_object(&view, tank));
    assert_eq!(
        read(&view, tank, "Owner"),
        (house_ref(scene.british), Status::Ok)
    );
    assert_eq!(read(&view, tank, "Health"), (300, Status::Ok));
    for name in ["Mission", "Target", "Ammo", "Visible"] {
        assert_eq!(read(&view, tank, name), (0, Status::Refused), "{name}");
    }
}

#[test]
fn invisible_and_cloaked_enemies_do_not_exist_unless_detected() {
    let mut scene = scene();
    {
        let view = scene.player();
        for tank in [scene.stealth_tank, scene.cloaked_tank] {
            assert!(!sees_object(&view, tank as i64));
            assert_eq!(read(&view, tank as i64, "Type"), (0, Status::Gone));
        }
    }
    // A sensor of the player's over the cloaked tank detects it.
    let player = scene.sim_mut().interner.get("Americans").expect("player");
    scene
        .sim_mut()
        .fog_mut_for_test()
        .sensors_add_at(player, (8, 20), 2);
    let view = scene.player();
    assert!(sees_object(&view, scene.cloaked_tank as i64));
    assert_eq!(
        read(&view, scene.cloaked_tank as i64, "Type"),
        (scene.techno("MTNK"), Status::Ok)
    );
    assert!(!sees_object(&view, scene.stealth_tank as i64));
}

#[test]
fn find_lists_only_what_the_player_sees() {
    let scene = scene();
    let view = scene.player();
    let listed = found(&view, &query(SCOPE_OBJECTS));
    for id in [
        scene.own_tank,
        scene.own_gi,
        scene.ally_tank,
        scene.seen_tank,
        scene.spy,
    ] {
        assert!(listed.contains(&(id as i64)), "{id} listed");
    }
    for id in [scene.fogged_tank, scene.stealth_tank, scene.cloaked_tank] {
        assert!(!listed.contains(&(id as i64)), "{id} not listed");
    }
}

#[test]
fn find_clauses_read_through_the_gate() {
    let scene = scene();
    let view = scene.player();
    // `Mission` is the owner's: no other object passes a clause on it.
    let mut missions = query(SCOPE_OBJECTS);
    missions.clauses.push(Clause {
        subject: ClauseSubject::Property(prop("Mission")),
        op: Op::Ge,
        value: 0,
    });
    assert_eq!(
        found(&view, &missions),
        objects(&[scene.own_tank, scene.own_gi])
    );
    // A viewpoint other than the player's own house is not honoured.
    let mut relation = query(SCOPE_HOUSES);
    relation.viewpoint = house_ref(scene.russians);
    relation.clauses.push(Clause {
        subject: ClauseSubject::Property(prop("Relation")),
        op: Op::Eq,
        value: 0,
    });
    assert_eq!(found(&view, &relation), vec![house_ref(scene.americans)]);
    // Houses are listed, money only for the own one.
    let mut money = query(SCOPE_HOUSES);
    money.clauses.push(Clause {
        subject: ClauseSubject::Property(prop("Money")),
        op: Op::Ge,
        value: 0,
    });
    assert_eq!(found(&view, &money), vec![house_ref(scene.americans)]);
    assert_eq!(found(&view, &query(SCOPE_HOUSES)).len(), 3);
}

/// Declared variables 1000.. in order: house private, house allies, object
/// in sight, global public, global private, object private, object public,
/// object allies.
fn declare_vars(scene: &mut Scene) {
    let decl = |name: &str, scope, visibility, default| {
        (
            ModuleSource::Mod,
            VarDecl {
                name: name.to_owned(),
                scope,
                visibility,
                default,
            },
        )
    };
    scene.sim_mut().ext_modules_mut().declare_vars_for_test(&[
        decl("HousePrivate", VarScope::House, Visibility::Private, 7),
        decl("HouseAllies", VarScope::House, Visibility::Allies, 8),
        decl("ObjectInSight", VarScope::Object, Visibility::InSight, 9),
        decl("GlobalPublic", VarScope::Global, Visibility::Public, 10),
        decl("GlobalPrivate", VarScope::Global, Visibility::Private, 11),
        decl("ObjectPrivate", VarScope::Object, Visibility::Private, 12),
        decl("ObjectPublic", VarScope::Object, Visibility::Public, 0),
        decl("ObjectAllies", VarScope::Object, Visibility::Allies, 14),
    ]);
}

#[test]
fn lookup_and_name_of_answer_the_simulations_names() {
    let mut scene = scene();
    declare_vars(&mut scene);
    let view = scene.player();
    assert_eq!(
        lookup(&view, NAME_VARIABLE, "HouseAllies").expect("valid"),
        (1001, Status::Ok)
    );
    assert_eq!(
        lookup(&view, NAME_VARIABLE, "map.HouseAllies").expect("valid"),
        (-1, Status::NotFound)
    );
    assert_eq!(
        lookup(&view, NAME_PROPERTY, "Money").expect("valid"),
        (prop("Money"), Status::Ok)
    );
    let mtnk = lookup(&view, NAME_TECHNO_TYPE, "MTNK").expect("valid");
    assert_eq!(mtnk.1, Status::Ok);
    assert_eq!(
        name_of(&view, NAME_TECHNO_TYPE, mtnk.0).expect("valid"),
        ("MTNK".to_owned(), Status::Ok)
    );
    assert_eq!(
        name_of(&view, NAME_VARIABLE, 1003).expect("valid"),
        ("GlobalPublic".to_owned(), Status::Ok)
    );
    // The glue's name kinds, and kinds past the table.
    assert_eq!(
        lookup(&view, NAME_NOTIFY, "x").expect("valid").1,
        Status::Unsupported
    );
    assert_eq!(
        lookup(&view, NAME_HOTKEY, "x").expect("valid").1,
        Status::Unsupported
    );
    assert!(lookup(&view, NAME_KINDS, "x").is_err());
    assert!(name_of(&view, -1, 0).is_err());
}

#[test]
fn has_kind_adds_the_client_tables() {
    let scene = scene();
    let view = scene.player();
    assert!(has_kind(&view, TABLE_PROPERTY, prop("Selected")));
    assert!(has_kind(&view, TABLE_PROPERTY, prop("Money")));
    for name in ["ArtFrame", "ArtFrames", "ArtSpeed", "ArtLoop"] {
        assert!(has_kind(&view, TABLE_PROPERTY, prop(name)), "{name}");
    }
    assert!(has_kind(&view, TABLE_NAME_KIND, NAME_NOTIFY));
    assert!(has_kind(&view, TABLE_NAME_KIND, NAME_HOTKEY));
    assert!(has_kind(&view, TABLE_NODE_KIND, node_kind::BAR));
    assert!(!has_kind(&view, TABLE_NODE_KIND, node_kind::BAR + 1));
    assert!(has_kind(&view, TABLE_CLIENT_EVENT, client_event::SIM_EVENT));
    assert!(has_kind(&view, TABLE_CLIENT_EVENT, client_event::ART_ENDED));
    assert!(!has_kind(
        &view,
        TABLE_CLIENT_EVENT,
        client_event::ART_ENDED + 1
    ));
    assert!(has_kind(
        &view,
        TABLE_CLIENT_ACTION,
        client_action::REGISTER_HOTKEY
    ));
    assert!(!has_kind(
        &view,
        TABLE_CLIENT_ACTION,
        client_action::HOME_CAMERA
    ));
}

#[test]
fn owned_type_queries_respect_the_worn_owner_and_type() {
    let scene = scene();
    let view = scene.player();
    let mut q = query(SCOPE_OBJECTS);
    q.owner = house_ref(scene.americans);
    q.type_ref = scene.techno("E1");
    assert_eq!(found(&view, &q), objects(&[scene.own_gi, scene.spy]));
    q.owner = house_ref(scene.russians);
    q.type_ref = scene.techno("SPY");
    assert!(found(&view, &q).is_empty());
}

fn observer(scene: &Scene, sees_whole_map: bool) -> ClientView<'_> {
    scene.view(Viewer {
        house: 0,
        spectator: true,
        sees_whole_map,
    })
}

/// This deliberately uses the ordinary target setter. The simulation can
/// retain a live target that the UI can no longer address directly.
fn aim(scene: &mut Scene, target: TargetKind) {
    let runtime = &mut scene.runtime;
    runtime
        .simulation
        .assign_target_represented(
            scene.own_tank,
            Some(target),
            &runtime.resources.rules,
            &mut crate::sim::world::FrameEffects::default(),
        )
        .expect("ordinary unit takes a target");
}

#[test]
fn owned_references_and_predicates_hide_inaccessible_objects() {
    use crate::sim::components::NavTargetRef;
    use crate::sim::passenger::PassengerRole;

    let mut scene = scene();
    let actor = scene.own_tank;
    let passenger = scene.own_gi;
    for (id, projected) in [
        (scene.seen_tank, scene.seen_tank as i64),
        (scene.fogged_tank, 0),
        (scene.stealth_tank, 0),
        (scene.cloaked_tank, 0),
        (scene.ally_tank, scene.ally_tank as i64),
    ] {
        aim(&mut scene, TargetKind::Entity(id));
        let tank = scene.sim_mut().entity_mut_for_test(actor).unwrap();
        tank.navigation
            .set_nav_com_for_test(Some(NavTargetRef::Object { id }));
        tank.parasite.set_eater_for_test(Some(id));
        scene
            .sim_mut()
            .entity_mut_for_test(passenger)
            .unwrap()
            .set_passenger_role_for_test(PassengerRole::inside_for_test(id, false));

        let view = scene.player();
        for (subject, name) in [
            (actor, "Target"),
            (actor, "Destination"),
            (actor, "Parasite"),
            (passenger, "Transport"),
        ] {
            let raw = view.reader().read(subject as i64, prop(name)).unwrap();
            assert_eq!(raw, (id as i64, Status::Ok), "simulation {name}");
            assert_eq!(
                read(&view, subject as i64, name),
                (projected, Status::Ok),
                "{name} to {id}"
            );
        }
        if projected == 0 {
            for name in ["TargetInRange", "CanFireAtTarget"] {
                assert_eq!(read(&view, actor as i64, name), (0, Status::Ok));
            }
            assert_eq!(read(&view, id as i64, "Type"), (0, Status::Gone));
        }
        let mut q = query(SCOPE_OBJECTS);
        q.clauses.push(Clause {
            subject: ClauseSubject::Property(prop("Target")),
            op: Op::Eq,
            value: id as i64,
        });
        assert_eq!(found(&view, &q).contains(&(actor as i64)), projected != 0);
    }
    aim(&mut scene, TargetKind::Cell(26, 10));
    assert_eq!(
        read(&scene.player(), actor as i64, "Target"),
        (cell_ref(26, 10), Status::Ok)
    );
}

#[test]
fn projectiles_only_publish_admitted_links() {
    use crate::sim::projectile::{
        ProjectileCollisionPolicy, ProjectileCoord, ProjectilePayload, ProjectileSpawn,
        ProjectileTarget, ProjectileTrajectory, ProjectileVelocity, ProjectileVisualState,
        TargetExpiryPolicy,
    };

    let mut scene = scene();
    let actor = scene.own_tank;
    let hidden = scene.fogged_tank;
    let visible = scene.seen_tank;
    let mut shot = |source_id, target| {
        let sim = scene.sim_mut();
        let id = sim.substrate.allocate_stable_id();
        sim.projectiles.spawn(
            id,
            ProjectileSpawn {
                native_unique_id: 0,
                line_trail: None,
                flat: false,
                source_id,
                origin: ProjectileCoord::new(4 * 256, 4 * 256, 0),
                target,
                initial_target_position: ProjectileCoord::new(26 * 256, 10 * 256, 0),
                payload: ProjectilePayload::new(10, InternedId::from_index(0), None, false),
                speed_leptons_per_frame: 64,
                velocity: ProjectileVelocity::new(64, 0, 0),
                trajectory: ProjectileTrajectory::Straight,
                guidance: None,
                visual: ProjectileVisualState::new(0, 0, 0),
                arm_frames: 0,
                fuse_frames: None,
                ranged_fuse: false,
                tracks_target: false,
                target_expiry: TargetExpiryPolicy::Expire,
                collision: ProjectileCollisionPolicy::NONE,
            },
        ) as i64
    };
    let concealed = shot(actor, ProjectileTarget::Entity(hidden));
    let contact = shot(actor, ProjectileTarget::Entity(visible));
    let ground = shot(actor, ProjectileTarget::Cell { rx: 26, ry: 10 });
    let incoming = shot(hidden, ProjectileTarget::Entity(actor));
    let view = scene.player();
    assert_eq!(read(&view, concealed, "Source"), (actor as i64, Status::Ok));
    assert_eq!(read(&view, concealed, "Target"), (0, Status::Ok));
    assert_eq!(read(&view, contact, "Target"), (visible as i64, Status::Ok));
    assert_eq!(
        read(&view, ground, "Target"),
        (cell_ref(26, 10), Status::Ok)
    );
    assert_eq!(read(&view, incoming, "Category"), (4, Status::Ok));
    for name in ["Source", "Target", "Data0"] {
        assert_eq!(read(&view, incoming, name), (0, Status::Refused));
    }
    assert_eq!(
        view.reader().read(concealed, prop("Target")).unwrap(),
        (hidden as i64, Status::Ok)
    );
}

#[test]
fn player_read_errors_do_not_disclose_raw_scopes_or_retirement_in_fog() {
    let mut scene = scene();
    declare_vars(&mut scene);
    let mut handles = crate::sim::vision::ObserverHandles::default();
    let own = handles.expose(scene.own_gi).unwrap() as i64;
    let contact = handles.expose(scene.seen_tank).unwrap() as i64;
    let hidden = handles.expose(scene.fogged_tank).unwrap() as i64;
    let view = scene.player();
    let read = |table: &crate::sim::vision::ObserverHandles, handle, var| {
        let Some(raw) = read_reference(&view, table, handle) else {
            return Ok((0, Status::Gone));
        };
        var_get(&view, raw, var)
    };
    for var in [0, 1003, 9999] {
        let expected = format!("variable {var} cannot be read with object scope");
        assert_eq!(read(&handles, own, var).unwrap_err().0, expected);
        assert_eq!(read(&handles, contact, var).unwrap_err().0, expected);
        assert_eq!(read(&handles, hidden, var).unwrap(), (0, Status::Gone));
    }
    handles.sweep_retired(32, |id| id != scene.fogged_tank);
    assert_eq!(handles.resolve(hidden as u64), None);
    for var in [0, 1003, 9999] {
        assert_eq!(read(&handles, hidden, var).unwrap(), (0, Status::Gone));
    }
    assert_eq!(read(&handles, 0, 1003).unwrap(), (10, Status::Ok));
    assert!(house_object_field("id:@escort"));
    assert!(house_object_field("id:hero"));
    assert!(!house_object_field("id:count"));
}

#[test]
fn public_variables_do_not_grant_a_hidden_holder() {
    let mut scene = scene();
    declare_vars(&mut scene);
    let hidden = scene.fogged_tank;
    let contact = scene.seen_tank;
    for id in [hidden, contact, scene.spy] {
        let vars = &mut scene.sim_mut().ext_modules_mut().vars;
        vars.set(1006, Holder::Object(id), 77);
        vars.set(1002, Holder::Object(id), 88);
    }
    let view = scene.player();
    let value = |id: u64, var| var_get(&view, id as i64, var).unwrap();
    for id in [hidden, scene.stealth_tank, scene.cloaked_tank, 999_999] {
        for var in [1002, 1005, 1006, 1007] {
            assert_eq!(value(id, var), (0, Status::Gone), "{id} / {var}");
        }
    }
    for (var, expected) in [(1006, 77), (1002, 88)] {
        assert_eq!(value(contact, var), (expected, Status::Ok));
        assert_eq!(
            var_get(&observer(&scene, true), hidden as i64, var).unwrap(),
            (expected, Status::Ok)
        );
        assert_eq!(
            var_get(&observer(&scene, false), contact as i64, var).unwrap(),
            (0, Status::Gone)
        );
    }
    assert_eq!(value(scene.own_gi, 1005), (12, Status::Ok));
    assert_eq!(value(scene.ally_tank, 1005), HIDDEN);
    assert_eq!(value(scene.ally_tank, 1007), (14, Status::Ok));
    assert_eq!(value(contact, 1007), HIDDEN);
    assert_eq!(value(scene.spy, 1005), HIDDEN);
    assert_eq!(value(scene.spy, 1007), HIDDEN);
    assert_eq!(value(scene.spy, 1002), (9, Status::Ok));
    assert_eq!(value(scene.spy, 1006), (0, Status::Ok));
    assert_eq!(var_get(&view, 0, 1003).unwrap(), (10, Status::Ok));
    assert_eq!(var_get(&view, 0, 1004).unwrap(), HIDDEN);
    assert_eq!(var_get(&view, 0, 0).unwrap(), HIDDEN);
    let allied = house_ref(scene.british);
    assert_eq!(var_get(&view, allied, 1000).unwrap(), HIDDEN);
    assert_eq!(var_get(&view, allied, 1001).unwrap(), (8, Status::Ok));
    assert!(var_get(&view, 0, 1006).is_err());
    assert!(var_get(&view, hidden as i64, 1003).is_err());
    assert!(var_get(&view, hidden as i64, 1).is_err());
    assert!(var_get(&view, hidden as i64, 9999).is_err());
    let mut q = query(SCOPE_OBJECTS);
    q.clauses.push(Clause {
        subject: ClauseSubject::Var {
            var: 1006,
            subject: true,
        },
        op: Op::Eq,
        value: 77,
    });
    assert_eq!(found(&view, &q), objects(&[contact]));
}

#[test]
fn hidden_rows_never_count_towards_an_object_page() {
    let scene = scene();
    let mut without = self::scene();
    for id in [
        without.fogged_tank,
        without.stealth_tank,
        without.cloaked_tank,
    ] {
        without.sim_mut().substrate.entities.remove(id).unwrap();
    }
    let view = scene.player();
    let control = without.player();
    assert!(view.frame.visible.get().is_none());
    assert_eq!(status(&view, scene.own_tank as i64, "Type"), Status::Ok);
    assert!(
        view.frame.visible.get().is_none(),
        "a scalar read needs no index"
    );

    let expected = [
        scene.own_tank,
        scene.own_gi,
        scene.ally_tank,
        scene.seen_tank,
        scene.spy,
    ];
    let map = view.for_source(Source::Map);
    let mut q = query(SCOPE_OBJECTS);
    q.viewpoint = house_ref(scene.russians);
    let (page, rc) = find(&map, &q, 32).unwrap();
    assert_eq!(rc, Status::Ok);
    assert_eq!((page.scanned, page.skipped, page.resume), (5, 0, None));
    assert_eq!(view.visible_ids(), &expected);
    assert!(std::ptr::eq(view.visible_ids(), map.visible_ids()));
    assert_eq!(map.source, Source::Map);
    assert_eq!(view.source, Source::Mod);
    assert!(view.frame.enemy_positions.get().is_none());

    for after in [
        0,
        scene.seen_tank as i64,
        scene.fogged_tank as i64,
        scene.stealth_tank as i64,
        scene.spy as i64,
        scene.cloaked_tank as i64,
        999_999,
    ] {
        q.after = after;
        for area in [
            Area::Map,
            Area::Rect {
                cell: cell_ref(3, 3),
                width: 2,
                height: 2,
            },
            Area::Circle {
                cell: cell_ref(12, 6),
                radius: 256,
            },
        ] {
            q.area = area;
            for limit in [0, 1, 2, MAX_SCAN] {
                q.max_scan = limit;
                for cap in [1, 8] {
                    for (owner, ty) in [
                        (0, 0),
                        (house_ref(scene.americans), scene.techno("E1")),
                        (house_ref(scene.russians), scene.techno("MTNK")),
                    ] {
                        q.owner = owner;
                        q.type_ref = ty;
                        let result = find(&view, &q, cap).unwrap();
                        assert_eq!(result, find(&control, &q, cap).unwrap(), "{q:?}");
                        assert_eq!(result.0.skipped, 0);
                        assert!(result.0.scanned <= limit);
                        if let Some(key) = result.0.resume {
                            assert!(key >= after && expected.contains(&(key as u64)));
                        }
                    }
                }
            }
        }
    }
    // No need to allocate thousands of entities or hit the physical skip
    // limit. Even at zero scan budget the first key is a visible candidate.
    let mut next = query(SCOPE_OBJECTS);
    next.after = scene.fogged_tank as i64;
    next.max_scan = 0;
    assert_eq!(
        find(&map, &next, 1).unwrap().0.resume,
        Some(scene.spy as i64)
    );
    next.after = scene.cloaked_tank as i64;
    assert_eq!(find(&map, &next, 1).unwrap().0, FindPage::default());
}

#[test]
fn selection_excludes_stale_hidden_members_without_reordering_the_rest() {
    let scene = scene();
    let mut selected = vec![
        scene.fogged_tank,
        scene.seen_tank,
        scene.own_tank,
        scene.stealth_tank,
        scene.cloaked_tank,
        999_999,
    ];
    let mut view = scene.player();
    view.set_visible_selection(&mut selected);
    let map = view.for_source(Source::Map);
    assert_eq!(map.local.selected, &[scene.seen_tank, scene.own_tank]);
    assert_eq!(
        read(&map, scene.own_tank as i64, "Selected"),
        (1, Status::Ok)
    );
    assert_eq!(
        read(&map, scene.fogged_tank as i64, "Selected"),
        (0, Status::Gone)
    );
}

#[test]
fn projections_are_scoped_to_the_viewer_and_immutable_frame() {
    let mut scene = scene();
    let q = query(SCOPE_OBJECTS);
    let enemy = scene.seen_tank as i64;
    let hidden = scene.fogged_tank as i64;
    {
        let view = scene.player();
        assert!(found(&view, &q).contains(&enemy));
        assert!(!found(&view, &q).contains(&hidden));
        assert!(found(&observer(&scene, true), &q).contains(&hidden));
        assert!(found(&observer(&scene, false), &q).is_empty());
        let opponent = scene.view(Viewer {
            house: house_ref(scene.russians),
            spectator: false,
            sees_whole_map: false,
        });
        assert!(found(&opponent, &q).contains(&hidden));
    }
    let house = scene.sim_mut().interner.get("Americans").unwrap();
    scene
        .sim_mut()
        .fog_mut_for_test()
        .set_object_fogged(house, enemy as u64, true);
    let view = scene.player();
    assert!(!view.cell_in_sight(26, 10));
    assert!(view.cell_in_sight(10, 10));
    assert_eq!(status(&view, enemy, "Type"), Status::Gone);
    assert!(!found(&view, &q).contains(&enemy));
}

#[test]
fn nearby_counts_share_the_perceived_enemy_index() {
    let mut scene = scene();
    let actor = scene.own_tank;
    scene
        .sim_mut()
        .entity_mut_for_test(actor)
        .unwrap()
        .seldom
        .sight
        .set_vision_range_for_test(25);
    {
        let view = scene.player();
        assert_eq!(
            read(&view, actor as i64, "NearbyEnemyCount"),
            (1, Status::Ok)
        );
        let map = view.for_source(Source::Map);
        assert_eq!(
            read(&map, actor as i64, "NearbyEnemyCount"),
            (1, Status::Ok)
        );
        assert!(std::ptr::eq(view.visible_enemies(), map.visible_enemies()));
        assert_eq!(view.visible_enemies().len(), 1);
        // The fogged tank, Invisible=yes tank, spy and cloaked tank are
        // also in range. The simulation may still count all five.
        assert_eq!(
            view.reader()
                .read(actor as i64, prop("NearbyEnemyCount"))
                .unwrap(),
            (5, Status::Ok)
        );
        let mut q = query(SCOPE_OBJECTS);
        q.clauses.push(Clause {
            subject: ClauseSubject::Property(prop("NearbyEnemyCount")),
            op: Op::Eq,
            value: 1,
        });
        assert!(found(&view, &q).contains(&(actor as i64)));
        assert_eq!(read(&view, scene.spy as i64, "NearbyEnemyCount"), HIDDEN);
    }
    let player = scene.sim_mut().interner.get("Americans").unwrap();
    scene
        .sim_mut()
        .fog_mut_for_test()
        .sensors_add_at(player, (8, 20), 2);
    assert_eq!(
        read(&scene.player(), actor as i64, "NearbyEnemyCount"),
        (2, Status::Ok)
    );
}

#[test]
fn a_disguise_does_not_reveal_real_property_support_or_grant_ownership() {
    let mut scene = scene();
    let spy = scene.spy;
    let actor = scene.sim_mut().interner.get("Americans").unwrap();
    let worn = scene.sim_mut().interner.get("APC").unwrap();
    scene
        .sim_mut()
        .entity_mut_for_test(spy)
        .unwrap()
        .seldom
        .disguise
        .as_mut()
        .unwrap()
        .acquire(0, Some(worn), Some(actor));
    let view = scene.player();
    let spy = spy as i64;
    assert_eq!(read(&view, spy, "Type"), (scene.techno("APC"), Status::Ok));
    assert_eq!(read(&view, spy, "Strength"), (400, Status::Ok));
    assert_eq!(read(&view, spy, "Health"), (400, Status::Ok));
    assert_eq!(read(&view, spy, "DoorOpen"), (0, Status::Ok));
    assert_eq!(
        view.reader().read(spy, prop("DoorOpen")).unwrap(),
        (0, Status::Unsupported)
    );
    assert_eq!(read(&view, spy, "Mission"), HIDDEN);
    assert_eq!(read(&view, spy, "Target"), HIDDEN);
    let mut q = query(SCOPE_OBJECTS);
    q.owner = house_ref(scene.americans);
    q.type_ref = scene.techno("APC");
    q.clauses.push(Clause {
        subject: ClauseSubject::Property(prop("DoorOpen")),
        op: Op::Eq,
        value: 0,
    });
    assert_eq!(found(&view, &q), vec![spy]);
}

#[test]
fn disguises_without_a_type_follow_the_infantry_and_unit_tooltips() {
    let mut scene = scene();
    let viewer = scene.sim_mut().interner.get("Americans").unwrap();
    for id in [scene.spy, scene.seen_tank] {
        scene
            .sim_mut()
            .entity_mut_for_test(id)
            .unwrap()
            .seldom
            .disguise
            .get_or_insert_with(|| DisguiseRuntime::new(0))
            .acquire(0, None, Some(viewer));
    }
    let view = scene.player();
    let spy = scene.spy as i64;
    let tank = scene.seen_tank as i64;
    assert_eq!(read(&view, spy, "Type"), (0, Status::Gone));
    assert!(!found(&view, &query(SCOPE_OBJECTS)).contains(&spy));
    assert_eq!(
        read(&observer(&scene, true), spy, "Type"),
        (scene.techno("SPY"), Status::Ok)
    );
    assert_eq!(
        read(&view, tank, "Type"),
        (scene.techno("MTNK"), Status::Ok)
    );
    assert_eq!(
        read(&view, tank, "Owner"),
        (house_ref(scene.americans), Status::Ok)
    );
    assert_eq!(read(&view, tank, "Target"), HIDDEN);
}

#[test]
fn a_simulation_only_handle_is_indistinguishable_from_an_absent_object() {
    use vera20k_wasm_ext::SimHost;

    let mut scene = scene();
    let actor = scene.own_tank as i64;
    let runtime = &mut scene.runtime;
    let (handle, status) =
        runtime
            .simulation
            .with_module_host(&runtime.resources.rules, ModuleSource::Mod, |host| {
                host.modify(actor, prop("SpeedMultiplier"), 1, 1 << 15, -1, 0, 0)
                    .unwrap()
            });
    assert_eq!(status, Status::Ok);
    assert_ne!(handle, 0);
    let view = scene.player();
    for name in ["Target", "Source", "Type", "Health"] {
        assert_eq!(read(&view, handle, name), (0, Status::Gone));
        assert_eq!(read(&view, handle, name), read(&view, 999_999, name));
    }
}

#[test]
fn placement_requires_current_sight_over_the_entire_footprint() {
    let mut scene = scene();
    let runtime = &mut scene.runtime;
    let id = runtime
        .simulation
        .spawn_object("PAD", "Russians", 6, 17, 0, &runtime.resources.rules)
        .expect("place test building");
    let viewer = runtime.simulation.interner.get("Americans").unwrap();
    runtime
        .simulation
        .fog_mut_for_test()
        .set_object_fogged(viewer, id, true);
    let view = scene.player();
    let at = View {
        placing: Some(
            view.frame
                .runtime
                .resources
                .rules
                .type_handle("PAD")
                .unwrap()
                .0,
        ),
        ..view.own_view()
    };
    let status_at = |x| {
        read_gated(&view, cell_ref(x, 9), prop("Placeable"), at)
            .unwrap()
            .1
    };
    assert_eq!(status_at(12), Status::Ok);
    assert_eq!(status_at(15), Status::Refused);
    let cell = cell_ref(6, 17);
    assert_eq!(
        view.reader().read(cell, prop("Obstructed")).unwrap(),
        (1, Status::Ok)
    );
    assert_eq!(read(&view, cell, "Obstructed"), (0, Status::Ok));
}

#[test]
fn encoded_finds_sort_scan_resume_and_compare_in_the_same_namespace() {
    let mut scene = scene();
    let contact = scene.seen_tank;
    aim(&mut scene, TargetKind::Entity(contact));
    declare_vars(&mut scene);
    scene
        .sim_mut()
        .ext_modules_mut()
        .vars
        .set(1006, Holder::Object(contact), 23);
    let view = scene.player();
    let map = view.for_source(Source::Map);
    // Deliberately reverse the order and leave gaps unrelated to the
    // allocation order. A physical sort followed by encoding is wrong.
    let raw = [
        scene.spy,
        contact,
        scene.ally_tank,
        scene.own_gi,
        scene.own_tank,
    ];
    let keys = [51, 63, 76, 88, 99];
    let calls = std::cell::Cell::new(0);
    let encode = |id: i64| {
        calls.set(calls.get() + 1);
        let index = raw
            .iter()
            .position(|&v| v as i64 == id)
            .expect("admitted ID");
        keys[index]
    };
    let mut q = query(SCOPE_OBJECTS);
    assert_eq!(
        found(&view, &q),
        raw.iter().rev().map(|&v| v as i64).collect::<Vec<_>>()
    );
    for key in keys {
        let (page, status) = find_as(&map, &q, 1, &encode).unwrap();
        assert_eq!(status, Status::Ok);
        assert_eq!(page.found, vec![(key, key)]);
        assert_eq!((page.scanned, page.skipped, page.resume), (1, 0, None));
        q.after = key + 1;
    }
    assert_eq!(
        find_as(&view, &q, 1, &encode).unwrap().0,
        FindPage::default()
    );
    assert_eq!(calls.get(), 5, "one index shared by both callbacks");
    q.after = 63;
    q.max_scan = 1;
    let (page, _) = find_as(&view, &q, 5, &encode).unwrap();
    assert_eq!(page.found, vec![(63, 63)]);
    assert_eq!(page.resume, Some(76));
    q.after = page.resume.unwrap();
    q.max_scan = 0;
    assert_eq!(find_as(&view, &q, 1, &encode).unwrap().0.resume, Some(76));

    q = query(SCOPE_OBJECTS);
    q.clauses.push(Clause {
        subject: ClauseSubject::Property(prop("Target")),
        op: Op::Eq,
        value: 63,
    });
    assert_eq!(
        find_as(&view, &q, 8, &encode).unwrap().0.found,
        vec![(99, 99)]
    );
    assert!(found(&view, &q).is_empty());
    q.clauses[0].value = contact as i64;
    assert!(find_as(&view, &q, 8, &encode).unwrap().0.found.is_empty());
    assert_eq!(found(&view, &q), objects(&[scene.own_tank]));
    q.clauses[0] = Clause {
        subject: ClauseSubject::Var {
            var: 1006,
            subject: true,
        },
        op: Op::Eq,
        value: 23,
    };
    assert_eq!(
        find_as(&view, &q, 8, &encode).unwrap().0.found,
        vec![(63, 63)]
    );
    q.clauses.clear();
    q.owner = house_ref(scene.americans);
    q.type_ref = scene.techno("E1");
    assert_eq!(
        find_as(&view, &q, 8, &encode).unwrap().0.found,
        vec![(51, 51), (88, 88)]
    );
}

#[test]
fn encoded_finds_never_encode_a_cell_an_absent_handle_or_a_hidden_target() {
    let mut scene = scene();
    let hidden = scene.fogged_tank;
    let actor = scene.own_tank;
    for (target, value) in [
        (TargetKind::Cell(26, 10), cell_ref(26, 10)),
        (TargetKind::Entity(hidden), 0),
    ] {
        aim(&mut scene, target);
        let view = scene.player();
        let encode = |id: i64| {
            assert!(sees_object(&view, id), "mapped {id}");
            if id == actor as i64 { 313 } else { 0 }
        };
        let mut q = query(SCOPE_OBJECTS);
        q.clauses.push(Clause {
            subject: ClauseSubject::Property(prop("Target")),
            op: Op::Eq,
            value,
        });
        let page = find_as(&view, &q, 16, &encode).unwrap().0;
        assert_eq!(page.found, vec![(313, 313)]);
        assert_eq!((page.scanned, page.skipped, page.resume), (1, 0, None));
    }
    for name in ["Source", "Target", "Destination", "Transport", "Parasite"] {
        assert!(returns_object(prop(name)), "{name}");
    }
    for name in [
        "Owner",
        "Type",
        "Cell",
        "Health",
        "Frame",
        "Waypoint",
        "Index",
        "NearbyEnemyCount",
        "TargetInRange",
        "PassengerCount",
        "Data0",
    ] {
        assert!(!returns_object(prop(name)), "{name}");
    }
    assert!(!returns_object(-1));
}

#[path = "client_reads_abi_tests.rs"]
mod abi;
