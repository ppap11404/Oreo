//! Query the same tables that the Lua switchboard and the editor use.
use super::*;
use vera20k_core::sim::{ext_modules as host, gameplay_sdk as sdk};
use vera20k_wasm_ext as abi;
mod calls;
mod capabilities;
pub(super) use capabilities::report as capability_report;
const BINDINGS: &str = include_str!("bindings.json");
const CATALOG: &str = include_str!("../../../../studio/src/catalog.json");

fn native(db: &mut Value) {
    let mut actions = BTreeMap::new();
    for name in abi::STOCK_ACTIONS
        .iter()
        .flatten()
        .chain(abi::ATOMIC_ACTIONS)
    {
        let Some(id) = abi::action_kind_id(name) else {
            continue;
        };
        if host::supports_action(id, true) {
            actions.insert(
                *name,
                json!({"id":id,"requiresAres":!host::supports_action(id,false),
                "via":"vera.action","domain":"simulation","access":"write"}),
            );
        }
    }
    let mut props = BTreeMap::new();
    for (i, name) in abi::PROPERTIES.iter().enumerate() {
        if host::supports_property(i as i32) {
            props.insert(*name, json!({"id":i,"via":"vera.get","access":"read"}));
        }
    }
    db["actions"] = json!(actions);
    db["actions"]["CreateProjectile"]["params"] = json!({
        "target":"live launcher", "id":"weapon index", "cell":"aim cell", "arg":"height 0..8192",
        "timed":"value=2..3600 frames, value2=arc height or negative drop, arg2=ascent frames",
        "ballistic":"value=0, value2=0 for native Arcing weapons without guidance",
        "interceptor":"other=projectile, value=speed 1..2048, value2=contact points 1..65536",
        "muzzle":"ballistic/interceptor arg2 packs signed x,y in high/low i16, each -2048..2048"
    });
    db["properties"] = json!(props);
    db["actionParams"] = json!({
        "id":{"type":"i32","default":-1},
        "arg":{"type":"i32","default":0},"arg2":{"type":"i32","default":0},
        "value":"i64","value2":"i64","cell":"cellRef","house":"houseRef","other":"ref","text":"string"
    });
    db["sdk"] = json!({"api":sdk::API,"ident":"^[A-Za-z][A-Za-z0-9_.-]{0,47}$",
        "simulation":"synchronized, requests from UI are validated again by simulation",
        "presentation":"local UI and input only, no simulation authority",
        "preflight":"project.check","transaction":"project.plan","schemaSource":"python -m tools.forge_schema --check",
        "limits":{"plugins":32,"sourceBytes":super::super::LIMIT,"components":128,"fields":16,"archetypes":64,
            "tags":256,"abilities":128,"effects":128,"operations":{"min":1000,"max":500000,"default":250000}},
        "budgets":"integer operation counts, not milliseconds"});
}
fn sdk_metadata(db: &mut Value) {
    let shield = json!({
        "event": abi::triggers::EVENT_SHIELD_BROKEN,
        "recordBytes": abi::EventRecord::SIZE,
        "fields": {
            "subject": "shield bearer, bound by target or TechnoType",
            "other": "source object or 0",
            "frame": "frame of the committed transition",
            "hpBefore": "shield HP immediately before breaking",
            "absorbed": "HP absorbed by this hit, zero for forced breaks or self drain",
            "overflow": "nonnegative damage passed to the unit, including direct penetration",
            "reason": {"damage": abi::triggers::ShieldBreakReason::Damage as i32,
                       "forced": abi::triggers::ShieldBreakReason::Forced as i32,
                       "selfDrain": abi::triggers::ShieldBreakReason::SelfDrain as i32}
        },
        "wire": {"value":"hpBefore", "value2":"low u32 absorbed, high u32 overflow", "id":"reason"},
        "delivery": "one snapshot per committed break per subscription, after the change. Return values are ignored"
    });
    for name in ["OnShieldBroken", "vera.ShieldBroken"] {
        if let Some(event) = db["events"].get_mut(name) {
            event["readOnly"] = json!(true);
            event["payload"] = shield.clone();
        }
    }
    db["events"]["OnProjectileUpdate"]["return"] = json!({
        "when":"e.canReflect","value":"reflect","limit":"once per projectile",
        "fields":["subject","projectile","source","target","canReflect","reflected","age"],
        "intercept":"expire without detonation", "airburst":"detonate at the current position",
        "deflect":{"deflect":true,"dx":"i16","dy":"i16","speed":"1..1024"},
        "flight":{"velocity":"[x,y,z] leptons/frame","position":"[x,y,z] leptons",
            "data":"[int64,int64]","target":"live entity or map cell","detonate":"boolean"}
    });
    for (name, args) in db["signatures"].as_object_mut().unwrap() {
        let (ns, member) = name.split_once('.').unwrap();
        let phase = match (ns, member) {
            ("UI" | "FX", _) => "presentation",
            ("Commands", "register")
            | ("Entity", "define")
            | ("AI", "register")
            | ("Plugin", "provide") => "initialization",
            _ => "simulation",
        };
        let read = matches!(
            member,
            "get"
                | "inspect"
                | "get_many"
                | "base"
                | "alive"
                | "has"
                | "count"
                | "matches"
                | "query"
                | "column"
                | "stats"
                | "scan"
                | "archetype"
                | "canCast"
                | "state"
                | "remaining"
                | "snapshot"
                | "canPay"
                | "team"
                | "teamScore"
                | "actor"
                | "elapsed"
                | "select"
                | "supports"
                | "data"
                | "distance"
                | "type_ref"
                | "cell"
                | "cell_xy"
                | "lerp"
                | "offset_cell"
                | "find"
                | "humans"
                | "waypoint"
                | "overlay"
                | "terrain"
                | "try_lookup"
                | "name_of"
                | "frame"
                | "lookup"
                | "var_get"
                | "model_frame"
                | "model_layers"
        );
        let lazy = matches!(
            name.as_str(),
            "Attributes.get"
                | "Attributes.base"
                | "Attributes.inspect"
                | "Resources.get"
                | "Resources.canPay"
                | "Ability.canCast"
        );
        let access = if lazy {
            "read-or-initialize"
        } else if matches!(ns, "UI" | "FX") {
            "local"
        } else if read || name == "Mode.score" {
            "read"
        } else {
            "mutable"
        };
        let typed = calls::parameters(name, args.as_array().unwrap());
        *args = json!({"params":typed,"signature":args,"phase":phase,"access":access,
            "deterministic":!matches!(ns,"UI"|"FX"),"requires":(ns=="Mode").then_some("data.mode"),"mayInitializeState":lazy,
            "returns":calls::returns(name)});
    }
    calls::details(db);
    db["lifecycle"] = json!({"initialize":["plugin top level","on_load()","on_start(tick)"],
        "nativeEvents":"Register engine events in on_start or later, after native refs and types exist",
        "frames":"on_frame(tick) after startup","finish":"Mode.finish calls on_stop(winner) in reverse order"});
    db["restrictions"] = json!({
        "decision":"return a decision synchronously. Do not write engine state in a read-only callback.",
        "after":"use events[name].selector to choose a target, type, area or global subscription",
        "abilities":["non-self targets require range","chain requires unit and radius","line requires width and non-self","circle requires radius","single cannot target a cell","cone requires angle and non-self","passives require self and event, no command","channel requires period < duration, max 1024 pulses","recharge required for multiple charges","effects.length * limit <= 64","required and blocked tags must be disjoint"],
        "timers":"separate user/rule budgets, min(2048,4096/pluginSlots) each. Timer.after may return nil,quota",
        "queries":"keep radius and limit finite. Entity refs are not indices. Read in batches, do not persist handles across matches."
    });
    db["effect"] = json!({
        "damage":{"value":[0,1000000000],"warhead":"id","optional":["scale","cue"]},
        "heal":{"value":[0,1000000000],"optional":["scale","cue"]},
        "attribute":{"attribute":"unitAttribute","value":[-1000000000,1000000000]},
        "dispel":{"effect":"timedEffect"},"cue":{"cue":"timeline"},
        "modifier":{"attribute":"unitAttribute","operation":["flat","percent","final"],"value":[-1000000,1000000],"timed":true},
        "periodic":{"period":"1..duration frames","effects":"1..4 damage/heal/attribute","maxTicks":4096,"timed":true},
        "tag":{"tags":"1..8","timed":true}
    });
    db["timedEffect"] = json!({"duration":[1,1000000],"policy":["refresh","ignore","stack"],"maxStacks":[1,16],"unit":"frames"});
    db["aiScheduler"] = json!({"steps":[1,256],"operations":[1000,250000],"maxAgents":[1,4096]});
    db["mode"] = json!({"vision":["fog","map","shroud","revealed"],"victory":["engine","script","score","survive","lastTeam"],
        "requires":{"score":"scoreLimit","survive":"duration"},"instancesPerProject":1});
    db["examples"] = json!({"action":"local hp,rc=vera.get(actor,'Health')",
        "query":"local x,y=vera.cell_xy(vera.get(actor,'Cell'))",
        "cast":"local ok,why=Ability.cast(actor,'Arc',target)",
        "event":"Events.on('AfterDamage',function(e) Plugin.trace('hit',e.subject) end,{type='MTNK'})",
        "effect":{"kind":"damage","warhead":"AP","value":20},
        "ability":{"command":"zap","target":"unit","relation":"enemy","range":8,"effects":["Shock"]}});
}

fn schema() -> Result<Value> {
    let mut db: Value = serde_json::from_str(BINDINGS)?;
    sdk_metadata(&mut db);
    native(&mut db);
    db["capabilities"] = capabilities::catalog()?;
    db["capabilityInspection"] = json!({
        "method":"project.index",
        "params":{"capability":"optional canonical ID","mode":"optional managed mode INI",
                  "map":"optional project/<map> or Maps/<map>"},
        "result":"capabilityReport",
        "order":"rules, optional language rules, selected mode, selected map. Includes follow the files that load them.",
        "provenance":"Definitions list sources low to high. The last source wins only where diagnostics report no conflict.",
        "coverage":"Static project files only. Check coverage.gaps and coverage.excludes before relying on effective values."
    });
    let nodes: Vec<Value> = serde_json::from_str(CATALOG)?;
    for row in nodes {
        let section = ["behaviorNodes", "timelineKeys", "widgets"]
            [row[0].as_u64().context("catalog kind")? as usize];
        db[section][row[1].as_str().context("catalog key")?] =
            json!({"name":row[2],"description":row[4],"exampleFields":row[5]});
    }
    db["scenario"] = Workspace::trial_format();
    Ok(db)
}
pub(super) fn describe(ws: &Workspace, p: &Value) -> Result<Value> {
    let mut db = schema()?;
    if p.get("section")
        .is_some_and(|v| v == "project" || v == "all")
    {
        let doc = Document::read(&ws.root)?;
        for plugin in &doc.plugins {
            let data: Value =
                serde_json::from_str(plugin["sources"]["data"].as_str().unwrap_or("{}"))?;
            let id = field(plugin, "id")?;
            db["project"][id] = json!({"version":plugin["version"],"folder":plugin["folder"],"data":data,"roles":plugin["names"]});
        }
    }
    if p.get("section").is_none() {
        ensure!(p.get("key").is_none(), "select a section first");
        let mut fields: Vec<_> = db.as_object().unwrap().keys().map(String::as_str).collect();
        fields.extend(["project", "all"]);
        return Ok(
            json!({"sdk":sdk::API,"sections":fields,"select":{"section":"signatures","key":"Entity.get"}}),
        );
    }
    let section = field(p, "section")?;
    if section == "all" {
        ensure!(p.get("key").is_none(), "select one section for key");
        return Ok(db);
    }
    let mut part = db.get(section).context("unknown section")?;
    if p.get("key").is_some() {
        part = part.get(field(p, "key")?).context("unknown key")?;
    }
    Ok(part.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shield_break_notification_matches_raw_subscription_and_wire_kind() {
        let db = schema().unwrap();
        let sdk = &db["events"]["OnShieldBroken"];
        let raw = &db["events"]["vera.ShieldBroken"];
        assert_eq!(sdk["phase"], "after");
        assert_eq!(sdk["subscribe"], "Events.on");
        assert_eq!(sdk["via"], "ShieldBroken");
        assert_eq!(raw["phase"], "subscription");
        assert_eq!(raw["subscribe"], "vera.on");
        assert_eq!(raw["id"], abi::triggers::EVENT_SHIELD_BROKEN);
        assert_eq!(sdk["payload"], raw["payload"]);
        assert_eq!(sdk["payload"]["event"], raw["id"]);
        assert_eq!(sdk["payload"]["recordBytes"], 120);
        for entry in [sdk, raw] {
            assert_eq!(entry["readOnly"], true);
            assert_eq!(entry["selector"], "targetOrType");
            assert_eq!(entry["optionsRequired"], true);
            assert!(entry.get("return").is_none());
        }
    }
    #[test]
    fn reflects_supported_entries_without_exposing_reserved_actions() {
        let db = schema().unwrap();
        let shield = &db["capabilities"]["combat.shield"];
        assert_eq!(shield["id"], "combat.shield");
        assert!(shield["fields"].as_array().unwrap().iter().any(|field| {
            field["key"] == "Shield.Capacity"
                && field["aliases"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("Strength"))
        }));
        assert_eq!(db["capabilityInspection"]["method"], "project.index");
        assert_eq!(db["properties"]["Health"]["id"], 3);
        assert_eq!(db["actions"]["Damage"]["id"], 1006);
        assert_eq!(db["actions"]["CreateProjectile"]["id"], 1027);
        for mode in ["timed", "ballistic", "interceptor"] {
            assert!(db["actions"]["CreateProjectile"]["params"][mode].is_string());
        }
        assert!(db["properties"]["ShieldHP"]["id"].is_number());
        let reply = &db["events"]["OnProjectileUpdate"]["return"];
        assert!(reply["flight"]["target"].is_string());
        assert!(reply["intercept"].is_string());
        assert!(db["actions"].get("AttachRoutine").is_none());
        assert_eq!(db["events"]["BeforeDamage"]["phase"], "decision");
        assert_eq!(db["signatures"]["UI.send"]["phase"], "presentation");
        assert_eq!(
            db["signatures"]["Ability.cast"]["signature"],
            json!(["ref", "name", "target"])
        );
        assert_eq!(db["ability"]["charges"]["max"], 32);
        assert_eq!(db["components"]["Transform"], json!(["Cell", "Facing"]));
    }

    #[test]
    fn every_advertised_call_has_a_consistent_result_and_parameter_list() {
        let db = schema().unwrap();
        for (method, call) in db["signatures"].as_object().unwrap() {
            let params = call["params"].as_array().unwrap();
            let signature = call["signature"].as_array().unwrap();
            assert_eq!(params.len(), signature.len(), "{method}");
            assert_ne!(call["returns"], json!(["unknown"]), "{method}");
            for (arg, raw) in params.iter().zip(signature) {
                assert_eq!(
                    arg["name"],
                    raw.as_str().unwrap().trim_end_matches('?'),
                    "{method}"
                );
                assert!(
                    arg["optional"].is_boolean() && arg["type"].is_string(),
                    "{method}"
                );
                if raw.as_str().unwrap().ends_with('?') {
                    assert_eq!(arg["optional"], true, "{method}");
                }
            }
        }
        for (name, event) in db["events"].as_object().unwrap() {
            let selector = event["selector"].as_str().unwrap();
            assert!(db["eventSelectors"].get(selector).is_some(), "{name}");
            assert_eq!(
                event["optionsRequired"],
                !matches!(selector, "global" | "none"),
                "{name}"
            );
        }
    }

    #[test]
    fn optional_and_conditional_arguments_follow_lua_examples() {
        let db = schema().unwrap();
        let signatures = &db["signatures"];
        for name in ["Ability.cast", "Ability.canCast", "Targets.select"] {
            let target = &signatures[name]["params"][2];
            assert_eq!(target["optional"], true);
            assert_eq!(target["byTarget"]["self"], "omit");
            assert_eq!(target["byTarget"]["cell"], "cellRef");
            assert_eq!(
                target["requiredWhen"]["ability.target"],
                json!(["unit", "cell"])
            );
        }
        for (method, index) in [
            ("Events.on", 2usize),
            ("Mode.join", 1),
            ("Mode.hero", 2),
            ("Mode.headlight", 1),
            ("Mode.finish", 0),
            ("Entity.add", 2),
            ("Tags.add", 2),
            ("Tags.add", 3),
            ("AI.start", 2),
            ("Attributes.modify", 5),
            ("Plugin.trace", 1),
            ("Entity.query", 1),
            ("View.set", 2),
            ("View.object", 1),
            ("View.object", 2),
        ] {
            assert_eq!(
                signatures[method]["params"][index]["optional"], true,
                "{method}"
            );
        }
        assert_eq!(signatures["Entity.set"]["params"][2]["optional"], false);
        assert_eq!(signatures["Entity.query"]["params"][2]["default"], 64);
        assert_eq!(
            signatures["Commands.register"]["params"][1]["nilPlaceholder"],
            true
        );
        assert_eq!(
            signatures["Effect.apply"]["params"][1]["nilPlaceholder"],
            true
        );
        assert_eq!(
            signatures["Commands.register"]["params"][2]["optional"],
            false
        );
        assert_eq!(signatures["vera.get"]["params"][0]["type"], "engineRef");
        let refs = &signatures["vera.get_many"]["params"][0];
        assert_eq!(refs["maxItems"], 256);
        assert_eq!(refs["see"], "callingConvention.engineRef");
        assert!(
            db["callingConvention"]["engineRef"]
                .as_array()
                .unwrap()
                .contains(&json!("projectileRef"))
        );
        assert_eq!(
            signatures["vera.get"]["returns"],
            json!(["integer|nil", "status"])
        );
        assert_eq!(
            signatures["vera.model_frame"]["params"][0]["type"],
            "entityRef|entityRef[]"
        );
        assert_eq!(db["events"]["OnProjectileUpdate"]["selector"], "projectile");
        assert_eq!(db["events"]["BeforeDefeat"]["selector"], "global");
        assert_eq!(db["events"]["OnProductionComplete"]["selector"], "global");
        assert_eq!(db["events"]["OnAbilityCast"]["selector"], "none");
        assert_eq!(db["events"]["vera.Timer"]["selector"], "timer");
        assert_eq!(db["events"]["AfterDamage"]["selector"], "targetOrType");
        assert_eq!(db["events"]["OnEnterArea"]["selector"], "area");
    }
}
