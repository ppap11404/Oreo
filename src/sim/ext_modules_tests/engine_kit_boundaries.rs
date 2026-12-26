//! Exercise failure and visibility boundaries against an actual simulation.
use super::{assert_healthy, field, gameplay_sdk_scenario, sdk_mode_scene};

const PEER: &str =
    "[plugin]\nid=\"peer\"\nversion=\"1.0.0\"\napi=\"1.0\"\n[runtime]\nsimulation=\"run.lua\"";

#[test]
fn gameplay_kit_boundary_isolates_bad_area_and_snapshots_nested_filters() {
    let Some(mut scene) = gameplay_sdk_scenario(&[
        (
            "Plugins/Bad/plugin.toml",
            "[plugin]\nid=\"bad\"\nversion=\"1.0.0\"\napi=\"1.0\"\n[runtime]\nsimulation=\"run.lua\"",
        ),
        (
            "Plugins/Bad/run.lua",
            r#"
function on_start()
    vera.watch_area({cell=vera.cell(2,2),radius=-1},function() error("bad sample") end)
end"#,
        ),
        ("Plugins/Peer/plugin.toml", PEER),
        (
            "Plugins/Peer/run.lua",
            r#"
function on_start()
    local actor=assert(vera.find{where={{"Health",">",1}}}[1])
    local area={cell=vera.get(actor,"Cell"),width=1,height=1,where={{"Health",">",0}}}
    local function enter(e)
        if e.subject==actor then View.set(e.name,1) end
    end
    assert(vera.watch_area(area,enter))
    Events.on("OnEnterArea",enter,{area=area})
    area.where[1][2]="invalid"
end
function on_frame(n) View.set("alive",n) end"#,
        ),
    ]) else {
        return;
    };
    for _ in 0..5 {
        scene.tick();
    }
    assert_healthy(&scene);
    let v = scene.sim().ext_modules().gameplay_view().unwrap();
    assert_eq!(v.get(-1, "bad:disabled"), Some(1));
    assert_eq!(v.get(0, "peer:AreaEnter"), Some(1));
    assert_eq!(v.get(0, "peer:OnEnterArea"), Some(1));
    assert!(v.get(0, "peer:alive").unwrap() > 2);
}

#[test]
fn gameplay_kit_boundary_budget_interrupt_cannot_leak_native_handles() {
    // Sweep both sides of a host call and Lua's instruction hook. Use
    // several owners of each kind in a single match to check owner isolation
    // without relying on an exact, compiler-specific instruction count.
    let mut files = Vec::new();
    for (group, op) in [
        (
            "speed",
            "assert(vera.modify(actor,'SpeedMultiplier','multiply',131072,-1))",
        ),
        ("action", "assert(vera.action('Modify',actor,args))"),
        (
            "batch",
            "assert(vera.apply_many({actor,actor},'Modify',args)==2)",
        ),
        (
            "event",
            "assert(vera.on('Fire',function() end,{target=actor}))",
        ),
        (
            "decision",
            "Events.on('BeforeDamage',function() end,{target=actor})",
        ),
    ] {
        for n in 0..6 {
            let id = format!("{group}{n}");
            let budget = 1200 + n * 79;
            let manifest = format!(
                r#"[plugin]
id="{id}"
version="1.0.0"
api="1.0"
budget={budget}
[runtime]
simulation="run.lua""#
            );
            files.push((format!("Plugins/{id}/plugin.toml"), manifest));
            files.push((
                format!("Plugins/{id}/run.lua"),
                format!(
                    r#"
local actor,args
function on_start()
    args={{id=assert(vera.try_lookup("Property","SpeedMultiplier")),arg=1,value=131072,value2=-1}}
    actor=assert(vera.find{{where={{{{"Health",">",1}}}}}}[1])
end
function on_frame()
    while true do {op} end
end"#
                ),
            ));
        }
    }
    let mut refs = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect::<Vec<_>>();
    refs.extend([
        ("Plugins/Peer/plugin.toml", PEER),
        (
            "Plugins/Peer/run.lua",
            "function on_frame(n) View.set('alive',n) end",
        ),
    ]);
    let Some(mut scene) = gameplay_sdk_scenario(&refs) else {
        return;
    };
    for _ in 0..6 {
        scene.tick();
    }
    assert_healthy(&scene);
    let v = scene.sim().ext_modules().gameplay_view().unwrap();
    for group in ["speed", "action", "batch", "event", "decision"] {
        for n in 0..6 {
            let key = format!("{group}{n}:disabled");
            assert_eq!(
                v.get(-1, &key),
                Some(2),
                "{key}: {:?}",
                v.faults().collect::<Vec<_>>()
            );
        }
    }
    assert!(v.get(0, "peer:alive").unwrap() > 3);
    assert!(
        scene.sim().ext_modules().modifiers().is_empty(),
        "leaked modifier"
    );
    assert!(
        scene.sim().trigger_runtime.module_triggers().is_empty(),
        "leaked trigger"
    );
}

#[test]
fn gameplay_kit_boundary_decision_can_unsubscribe_before_next_hit() {
    use super::super::super::decide_tests::{health, hit};
    let Some(mut scene) = sdk_mode_scene(
        "{}",
        r#"
function on_start()
    local unit=assert(vera.find{where={{"Health",">",100}}}[1])
    View.set("victim",unit)
    local id
    id=Events.on("BeforeDamage",function()
        assert(Events.off(id))
        return 0
    end,{target=unit})
end"#,
    ) else {
        return;
    };
    scene.tick();
    let victim = field(&scene, "arena:victim").unwrap() as u64;
    let before = health(&scene, victim);
    assert!(scene.sim().trigger_runtime.module_triggers().decides(1000));
    hit(&mut scene, victim, 10);
    assert_eq!(health(&scene, victim), before);
    hit(&mut scene, victim, 10);
    assert_eq!(health(&scene, victim), before - 10);
    for _ in 0..3 {
        scene.tick();
    }
    assert_eq!(field(&scene, "arena:victim"), Some(victim as i64));
    assert!(scene.sim().trigger_runtime.module_triggers().is_empty());
}

#[test]
fn gameplay_kit_boundary_computer_can_cast_only_within_actor_sight() {
    let Some(mut scene) = sdk_mode_scene(
        r#"{
      "mode":{"id":"fog","victory":"script"},
      "behaviors":{"Cast":{"root":"go","interval":1,"nodes":[
        {"id":"go","kind":"sequence","children":["scan","ok","touch","ring"]},
        {"id":"scan","kind":"findEnemy","radius":40},
        {"id":"ok","kind":"canCast","name":"Touch"},
        {"id":"touch","kind":"cast","name":"Touch"},
        {"id":"ring","kind":"cast","name":"Ring"}
      ]}},
      "abilities":{
        "Touch":{"target":"unit","range":50,"cooldown":40,"effects":["Stamp"]},
        "Ring":{"target":"cell","shape":"circle","range":50,"radius":2,"cooldown":40,"effects":["Stamp"]}
      },
      "effects":{"Stamp":{"kind":"tag","tags":["Seen"],"duration":30}}
    }"#,
        r#"
Events.on("OnAbilityPulse",function(e)
    assert(vera.get(e.targets[1],"Owner")==vera.humans()[1])
    View.set(e.name,e.targets[1])
end)
function on_start()
    local us=vera.humans()[1]
    local ours=assert(vera.find{owner=us,where={{"Health",">",1}}}[1])
    local enemy=assert(vera.find{viewpoint=us,where={{"Relation","==",2},{"Health",">",1}}}[1])
    local foe=vera.get(enemy,"Owner")
    local src=vera.get(ours,"Cell")
    local ai=assert(Mode.spawn(foe,"MTNK",vera.offset_cell(src,3,0)))
    local far
    for x=-20,20,40 do
        local at=vera.offset_cell(src,x,0)
        if at and vera.get(at,"LandType") then
            far=Mode.spawn(us,"MTNK",at)
            if far and far>0 then break end
        end
    end
    assert(ai>0 and far and far>0)
    assert(Ability.grant(ai,"Touch") and Ability.grant(ai,"Ring"))
    local ok,why=Ability.canCast(ai,"Touch",far)
    assert(not ok and why=="unit","out of sight unit")
    ok,why=Ability.canCast(ai,"Ring",vera.get(far,"Cell"))
    assert(not ok and why=="empty","out of sight area")
    assert(AI.start(ai,"Cast"))
end"#,
    ) else {
        return;
    };
    for _ in 0..5 {
        scene.tick();
    }
    let target =
        field(&scene, "arena:Touch").expect("computer must be able to cast on a visible enemy");
    assert_eq!(field(&scene, "arena:Ring"), Some(target));
    assert!(target > 0);
}

#[test]
fn gameplay_kit_boundary_full_final_target_page_is_not_overflow() {
    let Some(mut scene) = sdk_mode_scene(
        r#"{
        "mode":{"id":"pages","victory":"script","vision":"revealed"},
        "behaviors":{"Find":{"root":"pick","interval":1,"nodes":[
            {"id":"pick","kind":"findEnemy","radius":32}
        ]}},
        "abilities":{"Area":{"shape":"circle","radius":32,"limit":1,"effects":["Stamp"]}},
        "effects":{"Stamp":{"kind":"tag","tags":["Seen"],"duration":30}}
    }"#,
        r#"
local actor,origin,foe,kind
local n,i,checked=0,0,0
Events.on("OnBehaviorStep",function(e)
    assert((e.status=="success")== (n<=512),"AI selection at "..n)
    assert((e.target>0)==(n<=512))
    View.set("ai"..n,e.target)
    checked=n
end)
function on_start()
    local us=vera.humans()[1]
    actor=assert(vera.find{owner=us,where={{"Health",">",1}}}[1])
    origin=vera.get(actor,"Cell")
    local other=assert(vera.find{viewpoint=us,where={{"Relation","==",2},{"Health",">",1}}}[1])
    foe=vera.get(other,"Owner")
    kind=assert(vera.try_lookup("TechnoType","MTNK"))
end
function on_frame()
    if checked==513 then AI.stop(actor) return end
    local goal=checked==0 and 511 or checked+1
    if n==goal then return end
    for _=1,32 do
        local at=vera.offset_cell(origin,i%41-20,i//41-20)
        i=i+1
        assert(i<=41*41,"not enough cells")
        if at and vera.get(at,"LandType") then
            local id,rc=vera.action("CreateObject",at,{id=kind,house=foe,arg=5})
            if id and id>0 and rc==0 then n=n+1 end
        end
        if n==goal then break end
    end
    if n==goal then
        local rows,why=Targets.select(actor,"Area")
        if n==513 then assert(not rows and why=="dense","must not select a partial result")
        else assert(rows and #rows==1,"area selection at "..n.." "..tostring(why)) end
        View.set("area"..n,rows and rows[1] or 0)
        if n==511 then assert(AI.start(actor,"Find")) end
    end
end"#,
    ) else {
        return;
    };
    for _ in 0..56 {
        scene.tick();
    }
    for n in [511, 512, 513] {
        let selected = field(&scene, &format!("arena:area{n}")).unwrap();
        assert_eq!(selected > 0, n <= 512);
        assert_eq!(field(&scene, &format!("arena:ai{n}")), Some(selected));
    }
}

#[test]
fn gameplay_kit_boundary_caller_quota_and_cleanup_do_not_cross_exports() {
    let Some(mut scene) = gameplay_sdk_scenario(&[
        (
            "Plugins/Required/plugin.toml",
            r#"[plugin]
id="required"
version="1.0.0"
api="1.0"
critical=true
[runtime]
simulation="run.lua""#,
        ),
        (
            "Plugins/Required/run.lua",
            r#"
local h
Plugin.provide("test",function(unit)
    -- More work than the caller's entire 1000-operation budget.
    local count=0
    for i=1,1000 do count=count+1 end
    h=assert(vera.modify(unit,"SpeedMultiplier","multiply",131072,-1))
    return {count=count,handle=h}
end)
function on_frame(n)
    if n==5 then
        assert(vera.unmodify(h)==0)
        View.set("cleaned",n)
    end
end"#,
        ),
        (
            "Plugins/Optional/plugin.toml",
            r#"[plugin]
id="optional"
version="1.0.0"
api="1.0"
budget=1000
[dependencies]
required="1.0"
[runtime]
simulation="run.lua""#,
        ),
        (
            "Plugins/Optional/run.lua",
            r#"
local api=Plugin.require("required")
local actor
function on_start() actor=assert(vera.find{where={{"Health",">",1}}}[1]) end
function on_frame(n)
    if n==1 then
        local result=api.test(actor)
        assert(result.count==1000 and vera.unmodify(result.handle)==1)
        View.set("received",1)
    elseif n==2 then
        assert(vera.modify(actor,"SpeedMultiplier","multiply",131072,-1))
        while true do end
    end
end"#,
        ),
    ]) else {
        return;
    };
    let mut received = false;
    for _ in 0..7 {
        scene.tick();
        assert_healthy(&scene);
        let m = scene.sim().ext_modules();
        let view = m.gameplay_view().unwrap();
        if view.get(0, "optional:received") == Some(1) {
            received = true;
            assert!(!m.modifiers().is_empty());
        }
    }
    let m = scene.sim().ext_modules();
    let v = m.gameplay_view().unwrap();
    assert!(received);
    assert_eq!(v.get(-1, "required:disabled"), None);
    assert_eq!(v.get(-1, "optional:failedAt"), Some(2));
    assert_eq!(v.get(-1, "optional:disabled"), Some(2));
    assert_eq!(v.get(0, "required:cleaned"), Some(5));
    assert!(m.modifiers().is_empty());
}

#[test]
fn gameplay_kit_boundary_generic_modify_is_revocable_and_dropped_after_fault() {
    let Some(mut scene) = sdk_mode_scene(
        "{}",
        r#"
function on_frame(n)
    if n==1 then
        local actor=assert(vera.find{where={{"Health",">",1}}}[1])
        local args={id=assert(vera.try_lookup("Property","SpeedMultiplier")),arg=1,value=131072,value2=-1}
        local h=assert(vera.action("Modify",actor,args))
        local n,rows=vera.apply_many({actor,actor},"Modify",args)
        assert(n==2 and vera.unmodify(h)==0 and vera.unmodify(rows[1].value)==0)
        assert(vera.unmodify(rows[1].value)==1)
        View.set("accepted",#vera.find{scope="modifiers"})
    elseif n==3 then error("script failure after successful allocation") end
end"#,
    ) else {
        return;
    };
    let mut seen = false;
    for _ in 0..7 {
        scene.tick();
        assert_healthy(&scene);
        if scene
            .sim()
            .ext_modules()
            .gameplay_view()
            .unwrap()
            .get(0, "arena:accepted")
            == Some(1)
        {
            seen = true;
        }
    }
    assert!(seen);
    let m = scene.sim().ext_modules();
    let v = m.gameplay_view().unwrap();
    assert_eq!(v.get(-1, "arena:disabled"), Some(1));
    assert_eq!(v.get(-1, "arena:failedAt"), Some(3));
    assert!(m.modifiers().is_empty());
}

#[test]
fn gameplay_kit_boundary_reentered_plugin_uses_original_quota() {
    let Some(mut scene) = sdk_mode_scene(
        "{}",
        r#"
Events.listen(Plugin.id,"nested",function()
    local t=0
    for i=1,90000 do t=t+1 end
    View.set("finished",t)
end)
function on_frame(n)
    if n~=1 then return end
    local t=0
    for i=1,90000 do t=t+1 end
    Events.emit("nested",{count=t})
end"#,
    ) else {
        return;
    };
    for _ in 0..5 {
        scene.tick();
    }
    assert_healthy(&scene);
    let view = scene.sim().ext_modules().gameplay_view().unwrap();
    assert_eq!(view.get(-1, "arena:disabled"), Some(2));
    assert_eq!(view.get(-1, "arena:failedAt"), Some(1));
}

#[test]
fn gameplay_kit_boundary_bootstrap_tracks_modifiers_before_on_start() {
    use crate::rules::ini_parser::IniFile;
    use crate::sim::ext_modules::PreparedExtModules;
    use crate::sim::gameplay_sdk::Project;

    // Campaigns have houses when the module is installed. Stage an existing
    // roster here, without depending on one particular campaign's map.
    let Some(mut scene) = super::super::scenario() else {
        return;
    };
    let root = tempfile::tempdir().unwrap();
    let peer = root.path().join("Plugins/Peer");
    std::fs::create_dir_all(&peer).unwrap();
    std::fs::write(peer.join("plugin.toml"), PEER).unwrap();
    std::fs::write(
        peer.join("run.lua"),
        r#"
local house=assert(vera.find{scope="houses"}[1])
local h=assert(vera.modify(house,"BuildTimeMultiplier","multiply",131072,-1))
local args={id=assert(vera.try_lookup("Property","BuildTimeMultiplier")),arg=1,value=131072,value2=-1}
function on_load()
    assert(vera.unmodify(h)==0)
    local mod=assert(vera.action("Modify",house,args))
    local count,rows=vera.apply_many({house,house},"Modify",args)
    assert(count==2 and vera.unmodify(mod)==0)
    assert(vera.unmodify(rows[1].value)==0)
    h=rows[2].value
end
function on_start()
    assert(vera.unmodify(h)==0)
    View.set("cleaned",1)
end"#,
    )
    .unwrap();
    let bytes = Project::read(root.path())
        .unwrap()
        .bundle(None)
        .unwrap()
        .unwrap();
    let ini = IniFile::empty();
    let modules = PreparedExtModules::load(&ini, Some(&bytes), &ini, 0, 0).unwrap();
    scene
        .runtime
        .simulation
        .install_scenario_ext_modules(&scene.runtime.resources.rules, modules, ini)
        .expect("bootstrap can revoke its own modifiers");
    assert_eq!(scene.sim().ext_modules().modifiers().iter().count(), 1);
    for _ in 0..3 {
        scene.tick();
    }
    assert_eq!(field(&scene, "peer:cleaned"), Some(1));
    assert!(scene.sim().ext_modules().modifiers().is_empty());
}
