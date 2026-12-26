//! Query the same tables that the Lua switchboard and the editor use.
use super::*;
use vera20k_core::sim::{ext_modules as host, gameplay_sdk as sdk};
use vera20k_wasm_ext as abi;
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
    db["events"]["OnProjectileUpdate"]["return"] = json!({"when":"e.canReflect","value":"reflect","limit":"once per projectile","fields":["source","target","canReflect","reflected"]});
    for (name, args) in db["signatures"].as_object_mut().unwrap() {
        let (ns, member) = name.split_once('.').unwrap();
        let phase = match (ns, member) {
            ("UI", _) => "presentation",
            ("Commands", "register")
            | ("Entity" | "Attributes" | "Resources", "define")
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
        } else if ns == "UI" {
            "local"
        } else if read || name == "Mode.score" {
            "read"
        } else {
            "mutable"
        };
        let typed = args
            .as_array()
            .unwrap()
            .iter()
            .map(|v| {
                let k = v.as_str().unwrap().trim_end_matches('?');
                let ty =
                    match k {
                        "fn" => "function",
                        "opts" | "opt" | "options" | "fields" | "values" | "data" | "context"
                        | "def" | "cost" => "table",
                        "name" | "property" | "command" | "kind" | "field" | "action"
                        | "operation" => "string",
                        "viewer" | "owner" => "houseRef",
                        "ref" if ns=="Attributes"=>"entityRef|houseRef|0",
                        "actor" | "ref" | "unit" => "entityRef",
                        "refs" => "refs[]",
                        "frames" | "delay" | "duration" | "interval" => "frames",
                        "cell" | "home" => "cellRef",
                        "radius" | "limit" | "low" | "high" | "dx" | "dy" | "x" | "y"
                        | "period" => "integer",
                        _ => "value",
                    };
                json!({"name":k,"type":ty,"optional":v.as_str().is_some_and(|s|s.ends_with('?')) || (name=="UI.send"&&k=="arg")})
            })
            .collect::<Vec<_>>();
        *args = json!({"params":typed,"signature":args,"phase":phase,"access":access,
            "deterministic":ns!="UI","requires":(ns=="Mode").then_some("data.mode"),"mayInitializeState":lazy});
    }
    db["lifecycle"] = json!({"initialize":["plugin top level","on_load()","on_start(tick)"],
        "nativeEvents":"Register engine events in on_start or later, after native refs and types exist",
        "frames":"on_frame(tick) after startup","finish":"Mode.finish calls on_stop(winner) in reverse order"});
    db["restrictions"] = json!({
        "decision":"return a decision synchronously. Do not write engine state in a read-only callback.",
        "after":"subscribe by object or type unless the event is global",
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
    fn reflects_supported_entries_without_exposing_reserved_actions() {
        let db = schema().unwrap();
        assert_eq!(db["properties"]["Health"]["id"], 3);
        assert_eq!(db["actions"]["Damage"]["id"], 1006);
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
}
