//! Ares `Type=EMPulse` through the ordered Rules reader, the launch command
//! and the cannons' Missile mission, and the `Type=DropPod` readers.

use super::*;
use crate::rules::ini_parser::IniFile;
use crate::rules::superweapon_type::SuperWeaponKind;

const RULES: &str = "\
[SuperWeaponTypes]
0=Pulse
1=Volley
[Pulse]
Type=EMPulse
RechargeTime=1
IsPowered=no
SW.MaxCount=2
EMPulse.PulseDelay=7
EMPulse.PulseBall=BALL
[Volley]
Type=EMPulse
RechargeTime=1
IsPowered=no
EMPulse.Cannons=GUN,NOSUCHTYPE
[BuildingTypes]
0=CANNON
1=GUN
2=DEPOT
[CANNON]
Strength=500
EMPulseCannon=yes
SuperWeapon=Pulse
SuperWeapon2=Volley
CanPassiveAquire=no
Primary=PulseGun
[GUN]
Strength=500
Primary=GunShot
[DEPOT]
Strength=500
SuperWeapon=Pulse
[PulseGun]
Damage=50
Range=10
Speed=40
Projectile=PulseShell
Warhead=PulseWH
Report=PulseSound
[PulseShell]
Arcing=yes
[GunShot]
Damage=50
Range=10
Speed=40
Projectile=GunShell
Warhead=PulseWH
[GunShell]
Speed=40
[Warheads]
0=PulseWH
[PulseWH]
CellSpread=2
PercentAtMax=1
Verses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%
[Animations]
0=BALL
1=ELECTRO
2=PULSBALL
3=TARGETFLARE
";
const ART: &str = "[CANNON]\nFoundation=1x1\n[GUN]\nFoundation=1x1\n[DEPOT]\nFoundation=1x1\n\
    [BALL]\n[PULSBALL]\n[TARGETFLARE]\nImage=FLARESPRITE\n";

fn rules(extra: &str) -> RuleSet {
    let mut ini = crate::sim::arena_fixture::clear_ground_ini(RULES);
    ini.merge(&IniFile::from_str(extra));
    let art = IniFile::from_str(ART);
    let mut rules = RuleSet::from_ini_with_fixed_art_for_test(&ini, &art).unwrap();
    rules.install_art_data(crate::rules::art_data::ArtRegistry::from_ini(&art));
    rules
}

/// SW_EMPulse's Initialize (10071440) and LoadFromINI (10071510): MaxCount
/// 1 and ranges (0, -1) until read, PulseDelay 32, Find-only references
/// (an unknown cannon name is skipped), and Action none under TargetSelf.
#[test]
fn ares_emp_pulse_reads_its_handler_keys() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let rules = rules("[Volley]\nEMPulse.TargetSelf=yes\nEMPulse.PulseBall=NOSUCHANIM\n");
    let pulse = rules.super_weapon("Pulse").unwrap();
    assert_eq!(pulse.kind, SuperWeaponKind::EMPulse);
    assert_eq!(pulse.action.as_deref(), Some("Attack"));
    let launch = rules.super_weapon_metadata("Pulse").unwrap().launch();
    let emp = launch.emp_pulse();
    assert_eq!(
        (emp.max_count, emp.pulse_delay, emp.pulse_ball.clone()),
        (2, 7, Some(Some("BALL".to_owned())))
    );
    let volley = rules.super_weapon_metadata("Volley").unwrap();
    let emp = volley.launch().emp_pulse();
    assert_eq!(
        (emp.max_count, emp.pulse_delay, emp.pulse_ball.clone()),
        (1, 32, None)
    );
    assert_eq!(emp.cannons, ["GUN"]);
    assert!(emp.target_self);
    assert_eq!(volley.targeting().range(), (0.0, -1.0));
    assert!(rules.super_weapon("Volley").unwrap().action.is_none());
}

#[test]
fn ares_emp_pulse_binds_animations_and_waits_before_firing() {
    let _ares = crate::rules::ares_switch::read_ares_way(true);
    let assets_dir = tempfile::tempdir().unwrap();
    for image in ["BALL", "PULSBALL", "FLARESPRITE"] {
        let frames = 24_u16;
        let mut shp = vec![0_u8; 8 + usize::from(frames) * 24];
        shp[6..8].copy_from_slice(&frames.to_le_bytes());
        std::fs::write(assets_dir.path().join(format!("{image}.SHP")), shp).unwrap();
    }
    let assets =
        crate::assets::asset_manager::AssetManager::from_loose_root_for_test(assets_dir.path());
    for (sw_name, override_pulse, charge_anim, delay) in [
        ("Pulse", "", Some("BALL"), 7),
        ("Volley", "", Some("PULSBALL"), 32),
        ("Pulse", "EMPulse.PulseBall=none", None, 7),
    ] {
        let cannons = if sw_name == "Volley" {
            "EMPulse.Cannons=CANNON"
        } else {
            ""
        };
        let mut rules = rules(&format!(
            "[{sw_name}]\nSW.Animation=TARGETFLARE\nSW.AnimationHeight=30\n\
             SW.FireIntoShroud=yes\n{override_pulse}\n{cannons}\n"
        ));
        let roots = crate::rules::effect_asset_catalog::tolerant_anim_class_roots(&rules);
        if charge_anim.is_none() {
            assert!(!roots.iter().any(|root| root == "BALL"));
        }
        rules.bind_anim_class_assets(&roots, &assets, "TEM", "TEMPERATE");
        let mut sim = crate::sim::arena_fixture::rival_arena(&rules, 17);
        crate::sim::world::intern_rule_type_ids(&mut sim.interner, &rules);
        sim.resolve_type_handles(&rules);
        let owner = sim.interner.intern("Americans");
        let typ = sim.interner.intern(sw_name);
        let cannon = sim
            .spawn_object_at_height("CANNON", "Americans", 6, 6, 0, 0, &rules)
            .unwrap();
        let mut instance = SuperWeaponInstance::new(typ, owner, 0);
        instance.is_active = true;
        instance.is_ready = true;
        sim.super_weapons
            .map_mut_for_test()
            .entry(owner)
            .or_default()
            .insert(typ, instance);
        let target = (12, 6);
        sim.apply_command_with_overlays(
            crate::sim::command::CommandSender::Player(None),
            "Americans",
            &crate::sim::command::Command::LaunchSuperWeapon {
                sw_type_id: typ,
                target_rx: target.0,
                target_ry: target.1,
            },
            &rules,
            None,
            &mut FrameEffects::default(),
        )
        .unwrap();
        assert!(sim.projectiles().is_empty());
        let (_, flare) = sim
            .anims()
            .find(|(_, anim)| sim.interner.resolve(anim.type_id()) == "TARGETFLARE")
            .expect("SW.Animation is created when accepting the target");
        assert_eq!(flare.owner_house(), Some(owner));
        assert!(!flare.hidden_for(Some(owner)));
        assert_eq!(
            flare.world_coord(),
            crate::sim::anim_class::AnimWorldCoord {
                x: i32::from(target.0) * 256 + 128,
                y: i32::from(target.1) * 256 + 128,
                z: 30,
            }
        );

        let mut charge_frame = None;
        let mut shot_frame = None;
        for _ in 0..90 {
            sim.advance_tick(&[], Some(&rules), None, None, 33);
            let now = sim.session.binary_frame();
            let status = sim.entities().get(cannon).unwrap().mission.handler_state();
            if status == 2 && charge_frame.is_none() {
                charge_frame = Some(now);
                let ball = sim.anims().find(|(_, anim)| {
                    matches!(sim.interner.resolve(anim.type_id()), "BALL" | "PULSBALL")
                });
                assert_eq!(
                    ball.map(|(_, anim)| sim.interner.resolve(anim.type_id())),
                    charge_anim
                );
                if let Some((_, anim)) = ball {
                    let coord = anim.world_coord();
                    assert_eq!((coord.x / 256, coord.y / 256), (6, 6));
                }
            }
            // Status 3 is written only after the shot is admitted. A short-lived
            // projectile may already have detonated in this frame's Bullet AI.
            if status == 3 {
                shot_frame = Some(now);
                break;
            }
        }
        assert_eq!(
            shot_frame.expect("the primary projectile was fired")
                - charge_frame.expect("the cannon entered its charging phase"),
            delay
        );
    }
}
