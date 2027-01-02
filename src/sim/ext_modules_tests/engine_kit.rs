//! End-to-end SDK tests use a real game scenario, no mocked property table.
//! Run with RA2_DIR and VERA20K_REQUIRE_RETAIL_ASSETS=1 so missing data fails.
use super::{HeadlessScenario, ModuleSource, gameplay_sdk_scenario, sdk_mode_scene};

#[path = "engine_kit_boundaries.rs"]
mod boundaries;
#[path = "shield_break.rs"]
mod shield_break;

fn assert_healthy(s: &HeadlessScenario) {
    let modules = s.sim().ext_modules();
    assert_eq!(
        modules.status(),
        [(ModuleSource::Mod, None)],
        "gameplay faults: {:?}",
        modules
            .gameplay_view()
            .map(|v| v.faults().collect::<Vec<_>>())
    );
}
fn field(scene: &HeadlessScenario, key: &str) -> Option<i64> {
    assert_healthy(scene);
    sdk_field(scene, key)
}

fn sdk_field(scene: &HeadlessScenario, key: &str) -> Option<i64> {
    let view = scene.sim().ext_modules().gameplay_view().unwrap();
    let faults = view.faults().collect::<Vec<_>>();
    assert!(faults.is_empty(), "{faults:?}");
    view.get(0, key)
}

#[test]
fn gameplay_kit_composition_queries_tags_and_engine_fields() {
    let Some(mut s) = sdk_mode_scene(
        r##"{
        "components":{"Battery":{"charge":{"min":0,"max":12,"initial":5},"phase":-1},"Scout":{"level":1}},
        "attributes":{"drive":{"min":100,"max":20000,"initial":10000}},
        "statBindings":{"drive":"SpeedMultiplier"},
        "archetypes":{"Tank":{"components":{"Battery":{"charge":8},"Scout":{}},"attributes":{"drive":12500},"tags":["Heavy"]}}
    }"##,
        r##"
local actor
function on_start()
    local refs=vera.find{where={{"Health",">",0}},limit=2}
    actor=assert(refs[1])
    assert(Entity.apply(actor,"Tank") and not Entity.apply(actor,"Tank"))
    assert(Entity.archetype(actor)=="Tank" and Entity.get(actor,"Battery").phase==-1)
    local hp=Entity.get(actor,"Health")
    assert(hp.Health==vera.get(actor,"Health") and hp.Strength>=hp.Health)
    assert(Entity.get(actor,"Transform").Cell==vera.get(actor,"Cell"))
    local localCopy=Entity.get(actor,"Battery")
    localCopy.charge=4
    assert(Entity.get(actor,"Battery").charge==8 and Entity.set(actor,"Battery",{charge=6}))
    local values=Entity.column(refs,"Battery","charge")
    assert(values[1]==6 and values[2]==false and Entity.get(actor,"Battery").phase==-1)
    local units,after=Entity.query({"Battery","Scout","#Heavy"})
    assert(#units==1 and units[1]==actor and after==0)
    local rows,_,rc=Entity.scan({limit=2,where={{"Health",">",0}}},{"Health","Cell"})
    assert(rc==0 and #rows==2 and rows[1].ref==actor and rows[1].Health==hp.Health)
    assert(Entity.remove(actor,"Scout") and not Entity.has(actor,"Scout"))
    assert(not Entity.setColumn(refs,"Battery","charge",{2,3}))
    assert(Entity.get(actor,"Battery").charge==6)
    assert(Entity.add(refs[2],"Battery"))
    assert(not Entity.setColumn(refs,"Battery","charge",{7,13}))
    assert(not Entity.setColumn({actor,actor},"Battery","charge",{1,2}))
    assert(Entity.get(actor,"Battery").charge==6)
    assert(Entity.setColumn(refs,"Battery","charge",{6,10}))
    assert(Entity.get(refs[2],"Battery").charge==10)
    assert(Entity.remove(refs[2],"Battery"))
    assert(Tags.add(actor,"Heavy","ice",2))
    assert(Tags.add(actor,"Heavy","ice",5) and Tags.count(actor,"Heavy")==2)
    assert(Tags.add(actor,"Silence","ice",3))
    assert(not Tags.matches(actor,{"Heavy"},{"Silence"}))
    assert(Attributes.get(actor,"drive")==12500)
    Timer.after(4,function()
        assert(Tags.matches(actor,{"Heavy"},{"Silence"}) and Tags.count(actor,"Heavy")==2)
        View.set("mid",1)
    end)
    Timer.after(7,function()
        assert(Tags.count(actor,"Heavy")==1)
        assert(Tags.remove(actor,"Heavy","archetype") and not Tags.has(actor,"Heavy"))
        assert(Entity.stats().entities==1)
        View.set("done",Entity.get(actor,"Battery").charge)
    end)
end
"##,
    ) else {
        return;
    };
    for _ in 0..11 {
        s.tick();
    }
    assert_eq!(field(&s, "arena:mid"), Some(1));
    assert_eq!(field(&s, "arena:done"), Some(6));
}

#[test]
fn gameplay_kit_private_components_for_same_unit() {
    let Some(mut s) = gameplay_sdk_scenario(&[
        (
            "Plugins/First/plugin.toml",
            "[plugin]\nid=\"left\"\nversion=\"1.0.0\"\napi=\"1.0\"\n[runtime]\nsimulation=\"logic.lua\"\n",
        ),
        (
            "Plugins/First/logic.lua",
            r#"
Entity.define("Stats",{points=6})
function on_start()
    local ref=vera.find{where={{"Health",">",0}}}[1]
    assert(Entity.add(ref,"Stats") and Tags.add(ref,"Locked"))
    View.set("points",Entity.get(ref,"Stats").points)
end"#,
        ),
        (
            "Plugins/Second/plugin.toml",
            "[plugin]\nid=\"right\"\nversion=\"1.0.0\"\napi=\"1.0\"\n[runtime]\nsimulation=\"logic.lua\"\n",
        ),
        (
            "Plugins/Second/logic.lua",
            r#"
Entity.define("Stats",{points=90})
function on_start()
    local ref=vera.find{where={{"Health",">",0}}}[1]
    assert(not Entity.has(ref,"Stats") and not Tags.has(ref,"Locked"))
    assert(Entity.add(ref,"Stats"))
    View.set("points",Entity.get(ref,"Stats").points)
end"#,
        ),
    ]) else {
        return;
    };
    s.tick();
    assert_eq!(field(&s, "left:points"), Some(6));
    assert_eq!(field(&s, "right:points"), Some(90));
}

#[test]
fn gameplay_kit_charges_costs_buffs_channels_and_passives() {
    let Some(mut s) = sdk_mode_scene(
        r#"{
 "attributes":{"power":{"initial":40,"max":160},"mana":{"initial":45,"max":45}},
 "resources":{"energy":{"initial":100,"max":100}},
 "effects":{
   "boost":{"kind":"modifier","attribute":"power","operation":"flat","value":10,"duration":8,"policy":"stack","maxStacks":2,"tags":["Haste"]},
   "gain":{"kind":"attribute","attribute":"power","value":1},
   "overTime":{"kind":"periodic","duration":6,"period":2,"effects":["gain"]},
   "silence":{"kind":"tag","duration":15,"tags":["Muted"]},
   "cleanse":{"kind":"dispel","effect":"silence"},
   "hit":{"kind":"damage","value":5,"warhead":"HE"}
 },
 "abilities":{
   "Stim":{"required":["Armed"],"blocked":["Muted"],"charges":2,"recharge":5,"cost":{"attributes":{"mana":20},"resources":{"energy":25}},"effects":["boost"]},
   "Pulse":{"mode":"channel","duration":6,"period":2,"cooldown":20,"effects":["gain"]},
   "Cast":{"castTime":4,"effects":["silence"]},
   "React":{"mode":"passive","event":"AfterDamage","cooldown":10,"effects":["gain"]}
 }
}"#,
        r#"
local ref
function on_start()
    ref=assert(vera.find{where={{"Health",">",100}}}[1])
    local h=vera.get(ref,"Owner")
    assert(not Ability.cast(ref,"Stim"))
    for _,name in ipairs({"Stim","Cast","Pulse","React"}) do assert(Ability.grant(ref,name)) end
    assert(not Ability.cast(ref,"Stim"))
    Tags.add(ref,"Armed")
    Effect.apply("silence",ref,ref)
    assert(not Ability.canCast(ref,"Stim"))
    Effect.apply("cleanse",ref,ref)
    assert(Ability.cast(ref,"Stim"))
    assert(Ability.cast(ref,"Stim"))
    local ok,why=Ability.cast(ref,"Stim")
    assert(not ok and why=="charges")
    assert(Resources.get(h,"energy")==50 and Attributes.get(ref,"mana")==5)
    assert(Tags.count(ref,"Haste")==2 and Attributes.get(ref,"power")==60)
    assert(Effect.apply("boost",ref,ref))
    assert(Tags.count(ref,"Haste")==2 and Attributes.get(ref,"power")==60)
    assert(Ability.cast(ref,"Cast") and Ability.cancel(ref,"Cast"))
    assert(not Ability.cast(ref,"React"))
    assert(Ability.cast(ref,"Pulse") and not Ability.cast(ref,"Pulse"))
    assert(Effect.apply("overTime",ref,ref))
    Timer.after(7,function()
        assert(not Tags.has(ref,"Muted") and not Ability.state(ref,"Pulse").casting)
        assert(Ability.state(ref,"Stim").charges==1)
        local paid,reason=Ability.cast(ref,"Stim")
        assert(not paid and reason=="attribute.mana" and Resources.get(h,"energy")==50)
        assert(Attributes.get(ref,"power")==66)
        View.set("mid",1)
    end)
    Timer.after(11,function()
        assert(Ability.state(ref,"Stim").charges==2)
        assert(not Tags.has(ref,"Haste") and Attributes.get(ref,"power")==46)
        assert(not Ability.canCast(ref,"Pulse"))
        assert(Effect.apply("hit",ref,ref))
    end)
    Timer.after(17,function()
        assert(Ability.revoke(ref,"Stim") and not Ability.state(ref,"Stim"))
        View.set("done",Attributes.get(ref,"power"))
    end)
end
"#,
    ) else {
        return;
    };
    for _ in 0..21 {
        s.tick();
    }
    assert_eq!(field(&s, "arena:mid"), Some(1));
    assert_eq!(field(&s, "arena:done"), Some(47));
}

#[test]
fn gameplay_kit_command_cost_debited_only_for_accepted_sender() {
    use crate::sim::gameplay_sdk::presentation::packet;
    let Some(mut s) = sdk_mode_scene(
        r#"{
        "attributes":{"points":{"initial":10}},
        "effects":{"give":{"kind":"attribute","attribute":"points","value":5}},
        "abilities":{"gain":{"command":"gain","cooldown":40,"cost":{"money":20},"effects":["give"]}}
    }"#,
        r#"
function on_start()
    local house=vera.humans()[1]
    local actor=vera.find{owner=house,where={{"Health",">",0}}}[1]
    assert(Ability.grant(actor,"gain"))
    View.set("actor",actor)
    View.set("initial",vera.get(house,"Money"))
end
Events.on("OnAbilityCast",function(e)
    View.set("money",vera.get(e.owner,"Money"))
    View.set("points",Attributes.get(e.subject,"points"))
end)
Events.on("OnCommandRejected",function(e) View.set("rejected",1) end)
"#,
    ) else {
        return;
    };
    s.tick();
    let actor = field(&s, "arena:actor").unwrap();
    let player = s.sim().entities().get(actor as u64).unwrap().owner();
    let foreign = s
        .sim()
        .entities()
        .iter_sorted()
        .find(|(_, unit)| {
            unit.owner() != player && !unit.lifecycle.in_limbo() && unit.health.current() > 0
        })
        .expect("a live object belonging to another owner")
        .0;
    let msg = |a| packet(1, "gain", a, 0, 0, 0).unwrap();
    super::sdk_send(&mut s, player, &msg(foreign as i64));
    assert_eq!(field(&s, "arena:points"), None);
    assert_eq!(field(&s, "arena:rejected"), Some(1));
    super::sdk_send(&mut s, player, &msg(0));
    assert_eq!(field(&s, "arena:points"), None);
    assert_eq!(field(&s, "arena:rejected"), Some(1));
    super::sdk_send(&mut s, player, &msg(actor));
    super::sdk_send(&mut s, player, &msg(actor));
    assert_eq!(field(&s, "arena:points"), Some(15));
    assert_eq!(
        field(&s, "arena:money").unwrap(),
        field(&s, "arena:initial").unwrap() - 20
    );
}

#[test]
fn gameplay_kit_runaway_and_errors_are_quarantined_but_unrelated_plugins_live() {
    let Some(mut scene) = gameplay_sdk_scenario(&[
        (
            "Plugins/Bug/plugin.toml",
            "[plugin]\nid=\"bug\"\nversion=\"1.0.0\"\napi=\"1.0\"\n[runtime]\nsimulation=\"test.lua\"",
        ),
        (
            "Plugins/Bug/test.lua",
            r#"
function on_start()
    Timer.every(2,function() error("timer went wrong") end)
    Timer.after(4,function() View.set("bad",1) end)
end"#,
        ),
        (
            "Plugins/Run/plugin.toml",
            "[plugin]\nid=\"runaway\"\nversion=\"1.0.0\"\napi=\"1.0\"\nbudget=1500\n[runtime]\nsimulation=\"test.lua\"",
        ),
        (
            "Plugins/Run/test.lua",
            r#"
function on_frame(n)
    while true do end
end"#,
        ),
        (
            "Plugins/Dependent/plugin.toml",
            "[plugin]\nid=\"usesbug\"\nversion=\"1.0.0\"\napi=\"1.0\"\n[dependencies]\nbug=\"1.0\"\n[runtime]\nsimulation=\"test.lua\"",
        ),
        (
            "Plugins/Dependent/test.lua",
            "function on_frame(n) View.set('last',n) end",
        ),
        (
            "Plugins/Ok/plugin.toml",
            "[plugin]\nid=\"healthy\"\nversion=\"1.0.0\"\napi=\"1.0\"\n[runtime]\nsimulation=\"test.lua\"",
        ),
        (
            "Plugins/Ok/test.lua",
            r#"
function on_start()
    Timer.after(7,function() View.set("timer",7) end)
end
function on_frame(n) View.set("last",n) end"#,
        ),
    ]) else {
        return;
    };
    for _ in 0..16 {
        scene.tick();
    }
    assert_healthy(&scene);
    let view = scene.sim().ext_modules().gameplay_view().unwrap();
    assert_eq!(view.get(-1, "bug:disabled"), Some(1));
    assert_eq!(view.get(-1, "runaway:disabled"), Some(2));
    assert_eq!(view.get(-1, "usesbug:disabled"), Some(3));
    assert_eq!(view.get(-1, "healthy:disabled"), None);
    assert_eq!(view.get(0, "bug:bad"), None);
    assert!(view.get(0, "usesbug:last").unwrap_or(0) <= 2);
    assert_eq!(view.get(0, "healthy:timer"), Some(7));
    assert!(view.get(0, "healthy:last").unwrap() > 12);
    assert!(view.get(-1, "healthy:maxFrame").unwrap() > 0);
    assert!(
        view.faults()
            .any(|(_, text)| text.contains("timer went wrong"))
    );
    assert!(
        view.faults()
            .any(|(_, text)| text.contains("instruction limit"))
    );
}

#[test]
fn gameplay_kit_mandatory_gameplay_fails_closed() {
    let Some(mut scene) = gameplay_sdk_scenario(&[
        (
            "Plugins/Test/plugin.toml",
            "[plugin]\nid=\"must\"\nversion=\"1.0.0\"\napi=\"1.0\"\ncritical=true\n[runtime]\nsimulation=\"test.lua\"",
        ),
        (
            "Plugins/Test/test.lua",
            "function on_frame() error('required') end",
        ),
    ]) else {
        return;
    };
    for _ in 0..3 {
        scene.tick();
    }
    let status = scene.sim().ext_modules().status();
    assert!(
        status[0]
            .1
            .as_ref()
            .is_some_and(|s| s.contains("mandatory gameplay failed")),
        "{status:?}"
    );
}

#[test]
fn gameplay_kit_targeting_falloff_cast_time_and_interruptions() {
    let Some(mut scene) = sdk_mode_scene(
        r#"{
        "mode":{"id":"targets","victory":"script","vision":"revealed"},
        "attributes":{"mark":{"max":1000}},
        "effects":{"mark":{"kind":"attribute","attribute":"mark","value":1},"light":{"kind":"damage","value":10,"warhead":"HE"}},
        "abilities":{
            "Chain":{"target":"unit","relation":"own","shape":"chain","limit":3,"range":12,"radius":3,"falloff":5000,"targetRequired":["Probe"],"effects":["mark"]},
            "Ring":{"target":"cell","relation":"own","shape":"circle","radius":2,"range":12,"targetRequired":["Probe"],"effects":["mark"]},
            "Beam":{"target":"cell","relation":"own","shape":"line","width":1,"range":12,"targetRequired":["Probe"],"effects":["mark"]},
            "Cone":{"target":"cell","relation":"own","shape":"cone","angle":90,"range":12,"targetRequired":["Probe"],"effects":["mark"]},
            "Channel":{"target":"unit","relation":"own","mode":"channel","castTime":2,"duration":18,"period":3,"range":12,"blocked":["Stunned"],"effects":["mark"]}
        },
        "archetypes":{"Probe":{"type":"MTNK","tags":["Probe"]}}
    }"#,
        r#"
local order={}
Events.on("OnAbilityEnd",function(e) if e.name=="Channel" and e.reason=="tags" then View.set("ended",1) end end)
function on_start()
    local us=vera.humans()[1]
    local actor=assert(vera.find{owner=us,where={{"Health",">",1}}}[1])
    local base=vera.get(actor,"Cell")
    local function put(x,y)
        local at=vera.offset_cell(base,x,y)
        local id,rc=Entity.spawn("Probe",us,at)
        assert(id and rc==0 and vera.get(id,"Cell")==at,"probe "..x..","..y)
        return id
    end
    local a,b,c,side=put(3,0),put(5,0),put(7,0),put(5,3)
    local endCell=vera.offset_cell(base,8,0)
    local t=assert(Targets.select(actor,"Chain",a))
    assert(#t==3 and t[1]==a and t[2]==b and t[3]==c)
    t=assert(Targets.select(actor,"Ring",vera.get(b,"Cell")))
    assert(#t==3 and t[1]==b and t[2]==a and t[3]==c)
    t=assert(Targets.select(actor,"Beam",endCell))
    assert(#t==3 and t[1]==a and t[2]==b and t[3]==c)
    t=assert(Targets.select(actor,"Cone",endCell))
    assert(#t==4 and t[3]==side and t[4]==c)
    assert(not Targets.select(actor,"Beam",base))
    assert(not Targets.select(actor,"Beam",vera.offset_cell(base,13,0)))
    Ability.grant(actor,"Channel")
    assert(Ability.cast(actor,"Channel",a))
    assert(Attributes.get(a,"mark")==0)
    Timer.after(4,function()
        assert(Attributes.get(a,"mark")==1)
        Tags.add(actor,"Stunned","test")
    end)
    Timer.after(10,function()
        assert(not Ability.state(actor,"Channel").casting)
        View.set("pulses",Attributes.get(a,"mark"))
    end)
    View.set("hits",#t)
end"#,
    ) else {
        return;
    };
    for _ in 0..15 {
        scene.tick();
    }
    assert_eq!(field(&scene, "arena:hits"), Some(4));
    assert_eq!(field(&scene, "arena:pulses"), Some(1));
    assert_eq!(field(&scene, "arena:ended"), Some(1));
}

#[test]
fn gameplay_kit_many_actors_native_budget_and_spatial_parity() {
    let Some(mut scene) = sdk_mode_scene(
        r#"{
        "mode":{"id":"squad","victory":"script","vision":"revealed"},
        "aiScheduler":{"maxAgents":160,"steps":7,"operations":60000},
        "behaviors":{"test":{"root":"step","interval":1,"nodes":[{"id":"step","kind":"action","name":"checked"}]}}
    }"#,
        r#"
local units,seen={},{}
local count=0
AI.register("checked",function(b)
    if not seen[b.actor] then seen[b.actor]=true count=count+1 end
    return true
end)
local function verify(centre,shape)
    local x,y=vera.cell_xy(centre)
    local q={cell=centre,limit=9,type="MTNK"}
    if shape=="rect" then q.width,q.height=8,6 else q.radius=6*256 end
    local ids={}
    repeat
        local page,after,rc=vera.find(q)
        assert(rc==0)
        for _,id in ipairs(page) do
            assert(not ids[id])
            ids[id]=true
        end
        q.after=after
    until q.after==0
    for _,id in ipairs(units) do
        local a,b=vera.cell_xy(vera.get(id,"Cell"))
        local dx,dy=a-x,b-y
        local wanted
        if shape=="rect" then wanted=dx>=0 and dx<8 and dy>=0 and dy<6
        else wanted=dx*dx+dy*dy<=36 end
        assert(wanted==not not ids[id],"bad spatial candidate")
    end
end
function on_start()
    local us=vera.humans()[1]
    local first=vera.find{owner=us,where={{"Health",">",1}}}[1]
    local base=vera.get(first,"Cell")
    local kind=assert(vera.try_lookup("TechnoType","MTNK"))
    local index=0
    Timer.every(1,function()
        for n=1,18 do
            local at=vera.offset_cell(base,index%23-10,index//23-7)
            index=index+1
            if at and vera.get(at,"LandType") then
                local id,rc=vera.action("CreateObject",at,{id=kind,house=us,arg=5})
                if id and id>0 and rc==0 then units[#units+1]=id end
            end
            if #units==145 then break end
        end
        if #units<145 then return true end
        verify(base,"rect")
        verify(base,"circle")
        local _,rc=vera.action("Teleport",units[1],{cell=base})
        assert(rc==0)
        verify(base,"rect")
        assert(AI.startMany(units,"test")==145)
        assert(AI.stopMany({units[1],units[1],units[2]})==2)
        assert(AI.startMany({units[1],units[2],units[2]},"test")==2)
        View.set("active",AI.stats().active)
        return false
    end)
end
function on_frame(n)
    local s=AI.stats()
    assert(s.steps<=7)
    if count==145 then
        View.set("seen",count)
        View.set("late",s.peakLag)
    end
end"#,
    ) else {
        return;
    };
    for _ in 0..60 {
        scene.tick();
    }
    assert_eq!(field(&scene, "arena:active"), Some(145));
    assert_eq!(field(&scene, "arena:seen"), Some(145));
    assert!(field(&scene, "arena:late").unwrap() > 10);
    let view = scene.sim().ext_modules().gameplay_view().unwrap();
    assert_eq!(view.get(-1, "arena:ai.active"), Some(145));
    assert!(view.get(-1, "arena:ai.total").unwrap() >= 145);
}

#[test]
fn gameplay_kit_nested_mandatory_error_escapes_optional_guard() {
    let Some(mut scene) = gameplay_sdk_scenario(&[
        (
            "Plugins/Required/plugin.toml",
            "[plugin]\nid=\"required\"\ncritical=true\nversion=\"1.0.0\"\napi=\"1.0\"\n[runtime]\nsimulation=\"logic.lua\"",
        ),
        (
            "Plugins/Required/logic.lua",
            "Plugin.provide('test',function() error('mandatory export broke') end)",
        ),
        (
            "Plugins/Optional/plugin.toml",
            "[plugin]\nid=\"optional\"\nversion=\"1.0.0\"\napi=\"1.0\"\n[dependencies]\nrequired=\"1.0\"\n[runtime]\nsimulation=\"logic.lua\"",
        ),
        (
            "Plugins/Optional/logic.lua",
            "local r=Plugin.require('required')\nfunction on_frame(n) r.test(n) end",
        ),
    ]) else {
        return;
    };
    for _ in 0..3 {
        scene.tick();
    }
    let status = scene.sim().ext_modules().status();
    assert!(
        status[0]
            .1
            .as_ref()
            .is_some_and(|s| s.contains("required mandatory gameplay failed")),
        "{status:?}"
    );
}

#[test]
fn gameplay_kit_read_only_decision_fault_disposes_only_its_owner() {
    use super::super::decide_tests::{health, hit};
    let Some(mut scene) = gameplay_sdk_scenario(&[
        (
            "Plugins/Fault/plugin.toml",
            "[plugin]\nid=\"fault\"\nversion=\"1.0.0\"\napi=\"1.0\"\n[runtime]\nsimulation=\"logic.lua\"",
        ),
        (
            "Plugins/Fault/logic.lua",
            r#"
Commands.register("stale",{},function(e) return true end)
function on_start()
    local unit=assert(vera.find{where={{"Health",">",100}}}[1])
    View.set("victim",unit)
    View.set("before",1,unit)
    Events.on("BeforeDamage",function()
        vera.action("AddAmmo",unit,{value=1})
        return 0
    end,{target=unit})
end"#,
        ),
        (
            "Plugins/Other/plugin.toml",
            "[plugin]\nid=\"other\"\nversion=\"1.0.0\"\napi=\"1.0\"\n[runtime]\nsimulation=\"logic.lua\"",
        ),
        (
            "Plugins/Other/logic.lua",
            "function on_frame(n) View.set('alive',n) end",
        ),
    ]) else {
        return;
    };
    scene.tick();
    let victim = field(&scene, "fault:victim").unwrap();
    let before = health(&scene, victim as u64);
    hit(&mut scene, victim as u64, 10);
    assert_eq!(health(&scene, victim as u64), before - 10);
    for _ in 0..6 {
        scene.tick();
    }
    assert_healthy(&scene);
    let view = scene.sim().ext_modules().gameplay_view().unwrap();
    assert_eq!(view.get(-1, "fault:disabled"), Some(1));
    assert_eq!(view.get(0, "fault:victim"), None);
    assert_eq!(view.get(victim, "fault:before"), None);
    assert_eq!(view.get(-1, "fault:cmd.stale"), None);
    assert!(view.faults().any(|(_, v)| v.contains("read-only decision")));
    assert!(view.get(0, "other:alive").unwrap() > 4);
}

#[test]
fn gameplay_kit_frame_budget_spans_timers_and_leaves_capacity_for_peers() {
    let Some(mut scene) = gameplay_sdk_scenario(&[
        (
            "Plugins/A/plugin.toml",
            "[plugin]\nid=\"a\"\nversion=\"1.0.0\"\napi=\"1.0\"\nbudget=500000\n[runtime]\nsimulation=\"logic.lua\"",
        ),
        (
            "Plugins/A/logic.lua",
            "function on_frame(n) if n==1 then while true do end end end",
        ),
        (
            "Plugins/B/plugin.toml",
            "[plugin]\nid=\"b\"\nversion=\"1.0.0\"\napi=\"1.0\"\nbudget=9000\n[runtime]\nsimulation=\"logic.lua\"",
        ),
        (
            "Plugins/B/logic.lua",
            r#"
function on_start()
    for i=1,48 do
        Timer.after(3,function()
            local sum=0
            for n=1,230 do sum=sum+n end
            assert(sum==26565)
        end)
    end
end"#,
        ),
        (
            "Plugins/C/plugin.toml",
            "[plugin]\nid=\"c\"\nversion=\"1.0.0\"\napi=\"1.0\"\n[runtime]\nsimulation=\"logic.lua\"",
        ),
        (
            "Plugins/C/logic.lua",
            r#"
function on_start()
    Timer.after(3,function() View.set("timer",1) end)
end
function on_frame(n)
    local sum=0
    for k=1,12500 do sum=sum+k end
    assert(sum==78131250)
    View.set("alive",n)
end"#,
        ),
    ]) else {
        return;
    };
    for _ in 0..9 {
        scene.tick();
    }
    assert_healthy(&scene);
    let view = scene.sim().ext_modules().gameplay_view().unwrap();
    assert_eq!(view.get(-1, "a:disabled"), Some(2));
    assert_eq!(view.get(-1, "b:disabled"), Some(2));
    assert_eq!(view.get(-1, "c:disabled"), None);
    assert!(view.get(0, "c:alive").unwrap() > 6);
    assert_eq!(view.get(0, "c:timer"), Some(1));
}

#[test]
fn gameplay_kit_ai_nodes_use_normal_cast_admission_and_visuals_are_non_damaging() {
    let Some(mut scene) = sdk_mode_scene(
        r#"{
      "components":{"Stats":{"casts":0}},
      "attributes":{"power":{"max":40,"initial":40}},
      "abilities":{"Focus":{"cooldown":40,"cost":{"attributes":{"power":15}},"effects":["Mark"]}},
      "effects":{"Mark":{"kind":"tag","tags":["Focused"],"duration":25}},
      "behaviors":{"UseSkill":{"root":"go","interval":2,"nodes":[
        {"id":"go","kind":"sequence","children":["tag","ok","use"]},
        {"id":"tag","kind":"hasTag","name":"Caster"},
        {"id":"ok","kind":"canCast","name":"Focus"},
        {"id":"use","kind":"cast","name":"Focus"}
      ]}},
      "timelines":{"Contact":{"duration":3,"keys":[
        {"at":0,"kind":"bolt","anchor":"target"},
        {"at":1,"kind":"light","anchor":"cell","size":"small"},
        {"at":2,"kind":"light","anchor":"target","size":"large"}
      ]}}
    }"#,
        r#"
local keys,ref,target,before=0
Events.on("OnTimelineKey",function(e)
    assert(e.status==0,e.kind.." failed "..e.status)
    keys=keys+1
end)
Events.on("OnAbilityPulse",function(e)
    local stats=Entity.get(e.subject,"Stats")
    assert(Entity.set(e.subject,"Stats",{casts=stats.casts+1}))
end)
function on_start()
    local ids=vera.find{where={{"Health",">",100}},limit=48}
    ref=assert(ids[1])
    for _,v in ipairs(ids) do if vera.get(v,"Cell")~=vera.get(ref,"Cell") then target=v break end end
    before=assert(vera.get(assert(target),"Health"))
    assert(vera.supports("ActionKind","GameplayBolt") and vera.supports("ActionKind","GameplayLight"))
    assert(Timeline.play("Contact",{actor=ref,target=target,cell=vera.get(target,"Cell")}))
    local _,rc=vera.bolt(ref,ref)
    assert(rc~=0)
    assert(Entity.add(ref,"Stats"))
    assert(Tags.add(ref,"Caster") and Ability.grant(ref,"Focus"))
    assert(AI.start(ref,"UseSkill"))
    Timer.after(10,function()
        assert(keys==3 and vera.get(target,"Health")==before)
        assert(Tags.has(ref,"Focused") and Attributes.get(ref,"power")==25)
        assert(Entity.get(ref,"Stats").casts==1 and AI.stats().total>=3)
        View.set("tested",keys)
    end)
end"#,
    ) else {
        return;
    };
    for _ in 0..15 {
        scene.tick();
    }
    assert_eq!(field(&scene, "arena:tested"), Some(3));
}

#[test]
fn gameplay_kit_saturated_cues_preserve_gameplay_and_later_recover() {
    let Some(mut scene) = sdk_mode_scene(
        r#"{
          "attributes":{"charge":{"initial":0}},
          "effects":{"gain":{"kind":"attribute","attribute":"charge","value":1,"cue":"Spark"}},
          "abilities":{"Pulse":{"effects":["gain"],"cooldown":2}},
          "timelines":{"Spark":{"duration":12,"keys":[{"kind":"event","at":0,"name":"pulse"}]}}
        }"#,
        r#"
local keys=0
Events.on("OnTimelineKey",function() keys=keys+1 end)
function on_start()
    local id=assert(vera.find{where={{"Health",">",0}},limit=1}[1])
    for i=1,128 do assert(Timeline.play("Spark",{actor=id})) end
    assert(Ability.grant(id,"Pulse") and Ability.cast(id,"Pulse"))
    assert(keys==128 and Attributes.get(id,"charge")==1)
    assert(Timer.stats().timelines==128 and Timer.stats().internal==1)
    Timer.after(16,function()
        assert(Timer.stats().timelines==0 and Timer.stats().internal==0)
        assert(Ability.cast(id,"Pulse") and Attributes.get(id,"charge")==2)
        View.set("keys",keys)
    end)
end"#,
    ) else {
        return;
    };
    for _ in 0..21 {
        scene.tick();
    }
    assert_eq!(field(&scene, "arena:keys"), Some(129));
    assert_eq!(
        scene
            .sim()
            .ext_modules()
            .gameplay_view()
            .unwrap()
            .get(-1, "arena:skippedCues"),
        Some(1)
    );
}

#[test]
fn gameplay_kit_removed_unit_does_not_receive_queued_recharge() {
    let Some(mut scene) = sdk_mode_scene(
        r#"{
            "attributes":{"charge":{"initial":0}},
            "effects":{"gain":{"kind":"attribute","attribute":"charge","value":1}},
            "abilities":{"Pulse":{"effects":["gain"],"cooldown":2}}
        }"#,
        r#"
local count=0
Events.on("OnChargeRestored",function() count=count+1 end)
function on_start()
    local id=assert(vera.find{where={{"Health",">",0}},limit=1}[1])
    Timer.after(2,function()
        assert(Ability.grant(id,"Pulse") and Ability.cast(id,"Pulse"))
        local _,rc=vera.action("Remove",id)
        assert(rc==0)
    end)
    Timer.after(8,function()
        assert(not Entity.alive(id) and not Ability.state(id,"Pulse"))
        View.set("restored",count)
    end)
end"#,
    ) else {
        return;
    };
    for _ in 0..12 {
        scene.tick();
    }
    assert_eq!(field(&scene, "arena:restored"), Some(0));
}

#[test]
fn gameplay_kit_agent_quota_refuses_composition_before_applying_any_columns() {
    let Some(mut scene) = sdk_mode_scene(
        r#"{
            "aiScheduler":{"maxAgents":1},
            "behaviors":{"idle":{"interval":1,"root":"w","nodes":[{"id":"w","kind":"wait","frames":2}]}},
            "archetypes":{"Watcher":{"behavior":"idle","tags":["Awake"]}}
        }"#,
        r#"
function on_start()
    local ids=vera.find{where={{"Health",">",0}},limit=2}
    assert(Entity.apply(ids[1],"Watcher"))
    local ok,why=Entity.apply(ids[2],"Watcher")
    assert(not ok and why=="quota" and not Tags.has(ids[2],"Awake") and not Entity.archetype(ids[2]))
    assert(AI.stop(ids[1]) and Entity.apply(ids[2],"Watcher"))
    local original=AI.stats
    AI.stats=function() error("a private measurement invoked user code") end
    Timer.after(13,function()
        local s=original()
        assert(s.active==1 and s.total>0)
        View.set("alive",1)
    end)
end"#,
    ) else {
        return;
    };
    for _ in 0..16 {
        scene.tick();
    }
    assert_eq!(field(&scene, "arena:alive"), Some(1));
}

#[test]
fn gameplay_kit_full_timer_queue_cannot_starve_peers_or_consume_recharge_slots() {
    let Some(mut scene) = gameplay_sdk_scenario(&[
        (
            "Plugins/A/plugin.toml",
            "[plugin]\nid=\"a\"\nversion=\"1.0.0\"\napi=\"1.0\"\nbudget=500000\n[runtime]\nsimulation=\"logic.lua\"\ndata=\"game.json\"",
        ),
        (
            "Plugins/A/game.json",
            r#"{
            "attributes":{"power":{"min":0,"max":100,"initial":0}},
            "effects":{"give":{"kind":"attribute","attribute":"power","value":2}},
            "abilities":{"Load":{"cooldown":6,"effects":["give"]}}
        }"#,
        ),
        (
            "Plugins/A/logic.lua",
            r#"
local unit,last
local function idle() end
function on_start()
    unit=assert(vera.find{where={{"Health",">",0}}}[1])
    assert(Ability.grant(unit,"Load"))
    assert(Timer.stats().limit==2048)
    for i=1,2048 do last=assert(Timer.after(120,idle)) end
    local id,why=Timer.after(1,idle)
    assert(id==nil and why=="quota" and Timer.stats().rejected==1)
    assert(Ability.cast(unit,"Load"))
    assert(Ability.state(unit,"Load").charges==0 and Timer.stats().internal==1)
    assert(not Timer.cancel(last+1) and not Timer.remaining(last+1))
    assert(Timer.cancel(last) and not Timer.cancel(last))
    assert(Timer.after(1,function()
        assert(Timer.stats().available==1)
        assert(Timer.every(1,function(handle)
            assert(Timer.stats().available==0)
            assert(not Timer.after(1,idle))
            assert(Timer.cancel(handle))
            assert(Timer.stats().available==1)
            assert(Timer.every(1,function() return false end))
        end))
    end))
end
function on_frame(n)
    if n==9 then
        local stats=Timer.stats()
        assert(stats.user==2047 and stats.available==1 and stats.internal==0)
        assert(stats.rejected==2 and stats.peak==2049)
        View.set("charge",Ability.state(unit,"Load").charges)
    end
end"#,
        ),
        (
            "Plugins/B/plugin.toml",
            "[plugin]\nid=\"b\"\nversion=\"1.0.0\"\napi=\"1.0\"\n[runtime]\nsimulation=\"logic.lua\"",
        ),
        (
            "Plugins/B/logic.lua",
            r#"
function on_start()
    assert(not Timer.cancel(1) and not Timer.remaining(1))
    local seen=0
    for i=1,4 do
        assert(Timer.after(3,function()
            assert(i==seen+1)
            seen=i
            View.set("seen",seen)
        end))
    end
end"#,
        ),
    ]) else {
        return;
    };
    for _ in 0..13 {
        scene.tick();
    }
    assert_eq!(field(&scene, "a:charge"), Some(1));
    assert_eq!(field(&scene, "b:seen"), Some(4));
}

#[test]
fn gameplay_kit_burst_yields_without_losing_callbacks_or_delaying_other_owners() {
    let Some(mut scene) = gameplay_sdk_scenario(&[
        (
            "Plugins/A/plugin.toml",
            "[plugin]\nid=\"a\"\nversion=\"1.0.0\"\napi=\"1.0\"\nbudget=500000\n[runtime]\nsimulation=\"logic.lua\"\ndata=\"game.json\"",
        ),
        (
            "Plugins/A/game.json",
            r#"{"attributes":{"power":{"min":0,"max":100,"initial":7}},
                "effects":{"gain":{"kind":"attribute","attribute":"power","value":1}},
                "abilities":{"Load":{"cooldown":10,"effects":["gain"]}}}"#,
        ),
        (
            "Plugins/A/logic.lua",
            r#"
local hits,last,unit=0
function on_start()
    unit=assert(vera.find{where={{"Health",">",0}},limit=1}[1])
    for n=1,2048 do
        last=assert(Timer.after(10,function(_,tick)
            hits=hits+1
            assert(hits==n and tick>=10)
        end))
    end
    assert(Ability.grant(unit,"Load") and Ability.cast(unit,"Load"))
end
function on_frame(n)
    if n==10 then
        assert(Ability.state(unit,"Load").charges==1)
        assert(hits>0 and hits<2048 and Timer.remaining(last)==0)
        View.set("protected",1)
    elseif n==60 then
        local s=Timer.stats()
        assert(s.user==0 and s.lag==0 and s.peakLag>0 and s.late>0)
        assert(not Timer.remaining(last))
        View.set("hits",hits)
    end
end"#,
        ),
        (
            "Plugins/B/plugin.toml",
            "[plugin]\nid=\"b\"\nversion=\"1.0.0\"\napi=\"1.0\"\n[runtime]\nsimulation=\"logic.lua\"",
        ),
        (
            "Plugins/B/logic.lua",
            r#"
function on_start()
    Timer.after(10,function(_,tick) View.set("when",tick) end)
end"#,
        ),
    ]) else {
        return;
    };
    for _ in 0..65 {
        scene.tick();
    }
    assert_healthy(&scene);
    assert_eq!(field(&scene, "a:protected"), Some(1));
    assert_eq!(field(&scene, "a:hits"), Some(2048));
    assert_eq!(field(&scene, "b:when"), Some(10));
}
