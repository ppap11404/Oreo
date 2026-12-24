//! Synthetic Ares regression scenes through the existing command/combat owners.
//! Expected outcomes are behavior checks, not captured native-execution goldens.

use super::*;
use crate::rules::ini_parser::IniFile;
use crate::rules::native_processing::RulesLayerStack;
use crate::sim::command::Command;
use crate::sim::superweapon::SuperWeaponInstance;
use crate::sim::world::FrameEffects;
use crate::sim::world::intern_rule_type_ids;

const RULES: &str = "\
[SuperWeaponTypes]
0=Strike
[Strike]
Type=GenericWarhead
SW.Warhead=Payload
SW.Damage=75
RechargeTime=1
IsPowered=no
[BuildingTypes]
0=LAUNCHER
1=TARGET
[LAUNCHER]
Strength=200
Armor=wood
SuperWeapon=Strike
[TARGET]
Strength=200
Armor=wood
[Payload]
CellSpread=1.5
PercentAtMax=1
Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%
";
const ART: &str = "[LAUNCHER]\nFoundation=1x1\n[TARGET]\nFoundation=1x1\n";

fn common_presentation_layers(visibility: &str, extra_rules: &str) -> RulesLayerStack {
    let mut base = crate::sim::arena_fixture::clear_ground_ini(RULES);
    base.merge(&IniFile::from_str(&format!(
        "[Animations]\n0=INVOKE\n[Strike]\nSW.Animation=INVOKE\nSW.AnimationHeight=-9\n\
         SW.AnimationVisibility={visibility}\nSW.Sound=Launch\n"
    )));
    base.merge(&IniFile::from_str(extra_rules));
    RulesLayerStack::new(base)
}

fn common_presentation_rules(layers: &RulesLayerStack, animation_keys: &str) -> RuleSet {
    let art = IniFile::from_str(&format!("{ART}[INVOKE]\nEnd=4\nRate=900\n{animation_keys}"));
    let processed = layers.process_with_fixed_art(&art).unwrap();
    let mut rules = RuleSet::from_processed_rules(&processed).unwrap();
    let sounds = crate::rules::sound_ini::SoundRegistry::from_ini(&IniFile::from_str(
        "[SoundList]\n0=Launch\n[Launch]\nSounds=launch\n",
    ));
    rules.bind_type_sound_references(processed.ini(), &sounds);
    let mut art = crate::rules::art_data::ArtRegistry::from_ini(&art);
    art.bind_anim_frame_count_for_test("INVOKE", 4);
    rules.install_art_data(art);
    rules
}

#[test]
fn ares_common_launch_visibility_snapshots_alliances_and_uniform_writes_replace_it() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let rules = common_presentation_rules(&common_presentation_layers("team", ""), "");
    let (mut sim, rules, owner, typ, _) = fixture_with_rules(rules, "Russians");
    let enemy = sim.interner.get("Americans").unwrap();
    let ally = sim.interner.intern("ViewerAlly");
    sim.houses
        .register(crate::sim::house_state::HouseState::new(
            ally, 0, None, false, 0, 10,
        ));
    sim.house_alliances_mut_for_test().insert(
        "RUSSIANS".to_owned(),
        std::collections::BTreeSet::from(["VIEWERALLY".to_owned()]),
    );
    assert!(fire(&mut sim, &rules, owner, typ, (15, 15)));
    let id = sim
        .anims()
        .find(|(_, anim)| sim.interner.resolve(anim.type_id()) == "INVOKE")
        .map(|(id, _)| *id)
        .unwrap();
    let anim = sim.anim(id).unwrap();
    assert_eq!(anim.owner_house(), Some(owner));
    assert!(!anim.hidden_for(Some(owner)) && !anim.hidden_for(Some(ally)));
    assert!(anim.hidden_for(Some(enemy)) && anim.hidden_for(None));
    let bytes = crate::util::save_codec::serialize(anim).unwrap();
    let saved: crate::sim::anim_class::AnimObject =
        crate::util::save_codec::deserialize(&bytes).unwrap();
    assert_eq!(saved.owner_house(), Some(owner));
    assert!(!saved.hidden_for(Some(ally)) && saved.hidden_for(Some(enemy)));
    sim.house_alliances_mut_for_test().clear();
    assert!(
        !sim.anim(id).unwrap().hidden_for(Some(ally)),
        "visibility is a spawn-time snapshot"
    );
    assert!(sim.substrate.set_anim_hidden(id, false));
    assert!(!sim.anim(id).unwrap().hidden_for(Some(enemy)));
    assert!(!sim.anim(id).unwrap().hidden_for(None));
}

#[test]
fn sw_animation_make_infantry_inherits_the_firing_house_even_when_hidden() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let layers = common_presentation_layers(
        "none",
        "[General]\nAnimToInfantry=BRUTE\n[InfantryTypes]\n0=BRUTE\n\
         [BRUTE]\nStrength=200\nArmor=plate\nSpeed=4\n[Strike]\nSW.AnimationHeight=0\n",
    );
    let rules = common_presentation_rules(&layers, "MakeInfantry=0\n");
    let (mut sim, rules, owner, typ, _) = fixture_with_rules(rules, "Russians");
    assert!(fire(&mut sim, &rules, owner, typ, (12, 12)));
    let brute = sim.interner.get("BRUTE").unwrap();
    for _ in 0..16 {
        sim.advance_tick(&[], Some(&rules), None, None, 33);
    }
    let mut infantry = sim
        .entities()
        .values()
        .filter(|entity| entity.type_ref() == brute);
    let spawned = infantry.next().expect("SW.Animation completes its MakeInfantry");
    assert_eq!(spawned.owner(), owner);
    assert!(!spawned.lifecycle.in_limbo());
    assert!(infantry.next().is_none());
}

#[test]
fn configured_chronosphere_placement_animation_inherits_the_firing_house() {
    use crate::sim::superweapon::chronosphere_tests::{SOURCE, charge_super, world_with};

    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let mut base = crate::sim::arena_fixture::clear_ground_ini(RULES);
    base.merge(&IniFile::from_str(
        "[SuperWeaponTypes]\n1=Sphere\n[Sphere]\nType=ChronoSphere\nSW.Animation=INVOKE\n\
         SW.AnimationVisibility=owner\n[Animations]\n0=INVOKE\n",
    ));
    let rules = common_presentation_rules(&RulesLayerStack::new(base), "");
    let (rules, mut sim, owner) = world_with(rules, 40, &[]);
    let enemy = sim.interner.get("Russians").unwrap();
    let sphere = charge_super(&mut sim, owner, "Sphere");
    assert!(fire(&mut sim, &rules, owner, sphere, SOURCE));
    let id = sim.super_weapons[&owner][&sphere].placement_anim.unwrap();
    let anim = sim.anim(id).unwrap();
    assert_eq!(sim.interner.resolve(anim.type_id()), "INVOKE");
    assert_eq!(anim.owner_house(), Some(owner));
    assert!(!anim.hidden_for(Some(owner)));
    assert!(anim.hidden_for(Some(enemy)));
}

fn rules(extra: &str) -> RuleSet {
    let mut ini = crate::sim::arena_fixture::clear_ground_ini(RULES);
    ini.merge(&IniFile::from_str(extra));
    RuleSet::from_ini_with_fixed_art_for_test(&ini, &IniFile::from_str(ART)).unwrap()
}

fn fixture(extra: &str, owner_name: &str) -> (Simulation, RuleSet, InternedId, InternedId, u64) {
    let rules = rules(extra);
    fixture_with_rules(rules, owner_name)
}

fn fixture_with_rules(
    rules: RuleSet,
    owner_name: &str,
) -> (Simulation, RuleSet, InternedId, InternedId, u64) {
    let mut sim = crate::sim::arena_fixture::rival_arena(&rules, 17);
    intern_rule_type_ids(&mut sim.interner, &rules);
    sim.resolve_type_handles(&rules);
    let owner = sim.interner.intern(owner_name);
    let sw_type = sim.interner.intern("Strike");
    sim.spawn_object_at_height("LAUNCHER", owner_name, 6, 6, 0, 0, &rules)
        .unwrap();
    let target = sim
        .spawn_object_at_height("TARGET", "Americans", 15, 15, 0, 0, &rules)
        .unwrap();
    let mut instance = SuperWeaponInstance::new(sw_type, owner, 0);
    instance.is_active = true;
    instance.is_ready = true;
    instance.charge_start_tick = sim.session.binary_frame() as i32;
    instance.charge_duration = 900;
    sim.super_weapons
        .map_mut_for_test()
        .entry(owner)
        .or_default()
        .insert(sw_type, instance);
    (sim, rules, owner, sw_type, target)
}

fn fire(
    sim: &mut Simulation,
    rules: &RuleSet,
    owner: InternedId,
    sw_type: InternedId,
    cell: (u16, u16),
) -> bool {
    let owner_name = sim.interner.resolve(owner).to_owned();
    (sim.apply_command_with_overlays(
        crate::sim::command::CommandSender::Player(None),
        &owner_name,
        &Command::LaunchSuperWeapon {
            sw_type_id: sw_type,
            target_rx: cell.0,
            target_ry: cell.1,
        },
        rules,
        None,
        &mut FrameEffects::default(),
    ))
    .is_ok()
}

#[test]
fn ares_generic_warhead_one_time_consumption_survives_snapshot() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let (mut sim, rules, owner, sw_type, _) = fixture("", "Russians");
    sim.super_weapons
        .map_mut_for_test()
        .get_mut(&owner)
        .unwrap()
        .get_mut(&sw_type)
        .unwrap()
        .one_time = true;
    assert!(fire(&mut sim, &rules, owner, sw_type, (15, 15)));
    let bytes = crate::sim::snapshot::GameSnapshot::save(
        &sim,
        0,
        rules.simulation_config_hash(),
        "generic",
        0,
    );
    let mut restored = crate::sim::snapshot::GameSnapshot::load(&bytes)
        .unwrap()
        .sim;
    assert!(!restored.super_weapons[&owner][&sw_type].is_active);
    assert!(!restored.super_weapons[&owner][&sw_type].is_ready);
    assert!(!fire(&mut restored, &rules, owner, sw_type, (15, 15)));
}
