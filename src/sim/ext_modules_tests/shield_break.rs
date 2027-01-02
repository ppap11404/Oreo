//! Use Forge's loader and a disposable copy of its training map. Only the
//! observer plugin is installed: AegisLab's scripted shield must not absorb
//! these hits. Run with RA2_DIR and VERA20K_REQUIRE_RETAIL_ASSETS=1.
use super::{HeadlessScenario, ModuleSource, sdk_field as field};
use crate::skirmish_launch::LaunchStartPosition;
use std::fs;

const MANIFEST: &str = r#"
[plugin]
id="probe"
api="1.0"
version="1.0.0"
critical=true
[runtime]
simulation="probe.lua"
"#;

// Damage runs the normal receiver with defenses enabled. The plugin observes
// committed values, never implements absorption or dispatches a synthetic event.
const PROBE: &str = r#"
local victim, owner, attacker, warhead
local step, breaks = 0, 0

local function sample(prefix)
    local shield = assert(vera.get(victim, "ShieldHP"))
    local health = assert(vera.get(victim, "Health"))
    View.set(prefix.."Shield", shield)
    View.set(prefix.."Health", health)
end

function on_start()
    owner = assert(vera.humans()[1])
    victim = assert(vera.find{owner=owner, type="AMCV"}[1], "expected the human MCV")
    warhead = assert(vera.try_lookup("Warhead", "SA"))
    View.set("victim", victim)
    View.set("breaks", breaks)
    Events.on("OnShieldBroken", function(e)
        assert(e.subject == victim and e.other == attacker, "wrong break attribution")
        breaks = breaks + 1
        View.set("breaks", breaks)
        View.set("hpBefore", e.hpBefore)
        View.set("absorbed", e.absorbed)
        View.set("overflow", e.overflow)
        View.set("reason", e.reason)
        sample("event")
    end, {target=victim})
end

function on_frame()
    step = step + 1
    if step == 2 or step == 4 then
        local enemy = vera.find{
            viewpoint=owner, where={{"Relation","==",2},{"Health",">",0}}, limit=1
        }
        attacker = assert(enemy[1], "missing enemy")
        local _, rc = vera.action("Damage", victim, {
            other=attacker, id=warhead, value=step == 2 and 60 or 70
        })
        assert(rc == 0, "damage refused")
    end
    sample("live")
end
"#;

fn check_state(scene: &HeadlessScenario, shield: i32, health: i32, embedded: bool) {
    let mut expected = vec![(ModuleSource::Mod, None)];
    if embedded {
        expected.push((ModuleSource::Map, None));
    }
    assert_eq!(scene.sim().ext_modules().status(), expected);
    let id = field(scene, "probe:victim").expect("observer started") as u64;
    let entity = scene.sim().entities().get(id).expect("MCV survived");
    let points = entity.shield().map_or(0, |state| state.hp());
    assert_eq!((points, entity.health.current()), (shield, health));
    assert_eq!(field(scene, "probe:liveShield"), Some(i64::from(shield)));
    assert_eq!(field(scene, "probe:liveHealth"), Some(i64::from(health)));
}

// Exercise the template actually embedded by the asset CLI. It must accept
// the same subscription and decode both words independently of desktop Lua.
fn embed_map_observer(map: &mut String) {
    use crate::map::ext_module_pack::{lua, pack_lines};
    use std::fmt::Write;
    let script = br#"
local n, steps = 0, 0
function on_start()
    assert(vera.supports("Event", "ShieldBroken"))
    local owner = assert(vera.humans()[1])
    local unit = assert(vera.find{owner=owner, type="AMCV"}[1])
    assert(vera.on("ShieldBroken", function(e)
        n=n+1
        assert(n==1 and e.subject==unit and e.other>0)
        assert(e.hpBefore==40 and e.absorbed==40 and e.overflow==30 and e.reason==0)
        assert(vera.get(unit, "Health")==470)
    end, {target=unit}))
end
function on_frame()
    steps=steps+1
    if steps>=6 then assert(n==1) end
end
"#;
    let bytes = lua::package(
        script,
        crate::test_fixture::bytes("wasm-ext/lua/rules.wasm"),
    )
    .unwrap();
    writeln!(
        map,
        "\n[VeraWasm]\nApi=1.0\nRulesSize={}\n[VeraWasmRulesPack]",
        bytes.len()
    )
    .unwrap();
    for (key, value) in pack_lines(&bytes) {
        writeln!(map, "{key}={value}").unwrap();
    }
}

fn run(capacity_field: &str, embedded: bool) {
    let Some((retail, _)) = crate::rules::retail_ini_fixture::retail_assets() else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Project");
    let plugin = root.join("Plugins/Probe");
    fs::create_dir_all(&plugin).unwrap();
    fs::write(root.join("mod.ini"), "[Mod]\nName=ShieldTest\n").unwrap();
    fs::write(plugin.join("plugin.toml"), MANIFEST).unwrap();
    fs::write(plugin.join("probe.lua"), PROBE).unwrap();

    // Only the registered shield may treat Strength as an alias for capacity.
    // No InitialStrength override: both aliases must seed the actual object.
    let range = crate::test_fixture::text("examples/gameplay/AegisLab/Maps/range.map");
    let mut map = format!(
        "{range}\n[ShieldTypes]\n0=ProbeShield\n\
         [ProbeShield]\n{capacity_field}=100\nArmor=none\nRespawn=0\nSelfHealing=0\n\
         [AMCV]\nStrength=500\nArmor=none\nShieldType=ProbeShield\nSelfHealing=no\n\
         [SA]\nVerses=100%,100%,100%,100%,100%,100%,100%,100%,100%,100%,100%\n"
    );
    if embedded {
        embed_map_observer(&mut map);
    }
    let path = dir.path().join("range.map");
    fs::write(&path, map).unwrap();
    let path = path.to_str().expect("UTF-8 fixture path");
    let mut launch = super::super::session_against_computer(path);
    launch.humans[0].slot.start_position = LaunchStartPosition::Position(0);
    launch.opponents[0].start_position = LaunchStartPosition::Position(1);
    launch.options.bases = true;
    launch.options.unit_count = 0;
    launch.options.short_game = false;
    launch.options.crates = false;
    let mut scene = crate::headless_scenario::load_with_mod_folder(
        &retail,
        path,
        super::super::SEED,
        launch,
        &root,
    )
    .expect("load shield range with the real SDK");
    crate::sim::runtime::configure_match_execution(&mut scene.runtime.simulation);

    scene.tick();
    check_state(&scene, 100, 500, embedded);
    assert_eq!(field(&scene, "probe:breaks"), Some(0));
    for _ in 0..2 {
        scene.tick();
        check_state(&scene, 40, 500, embedded);
        assert_eq!(field(&scene, "probe:breaks"), Some(0));
    }
    scene.tick();
    check_state(&scene, 0, 470, embedded);

    // Ordinary notifications are queued. Drain the next event phase, then
    // keep observing to catch duplicate deliveries on otherwise quiet ticks.
    for _ in 0..3 {
        scene.tick();
        check_state(&scene, 0, 470, embedded);
        assert_eq!(field(&scene, "probe:breaks"), Some(1));
    }
    assert_eq!(field(&scene, "probe:hpBefore"), Some(40));
    assert_eq!(field(&scene, "probe:absorbed"), Some(40));
    assert_eq!(field(&scene, "probe:overflow"), Some(30));
    assert_eq!(field(&scene, "probe:reason"), Some(0));
    assert_eq!(field(&scene, "probe:eventShield"), Some(0));
    assert_eq!(field(&scene, "probe:eventHealth"), Some(470));
}

#[test]
fn gameplay_kit_shield_break_capacity() {
    run("Shield.Capacity", false);
}

#[test]
fn gameplay_kit_shield_break_strength_alias() {
    run("Strength", false);
}

#[test]
fn shield_break_reaches_embedded_map_lua_and_companion_sdk() {
    run("Shield.Capacity", true);
}
