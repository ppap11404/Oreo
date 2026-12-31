//! Semantics the source scanner cannot infer from Lua parameter names.
//! Keep signatures in declaration order, including optional middle slots.
use super::*;

fn parameter(method: &str, k: &str, marked: bool) -> Value {
    let (ns, _) = method.split_once('.').unwrap();
    let selection = matches!(
        method,
        "Ability.cast" | "Ability.canCast" | "Targets.select"
    );
    let ty = match (method, k) {
        ("vera.get", "ref") => "engineRef",
        ("vera.set", "ref") => "entityRef|projectileRef|houseRef|superRef",
        ("vera.modify", "ref") => "entityRef|houseRef",
        ("Plugin.trace", "ref") => "number",
        ("Plugin.dataAt", "path") => "table",
        (_, "ref") if ns == "Attributes" => "entityRef|houseRef|0",
        (_, "actor" | "ref" | "unit" | "obj") => "entityRef",
        (_, "viewer" | "owner") | ("Resources.transfer", "from" | "to") => "houseRef",
        (_, "target") if selection => "entityRef|cellRef",
        ("vera.action", "target") => "engineRef|0",
        ("Effect.apply", "source" | "target") | ("Effect.dispel", "target") => "entityRef",
        (_, "target") | ("vera.model_frame", "refs") => "entityRef|entityRef[]",
        ("vera.apply_many" | "vera.get_many", "refs") => "engineRef[]",
        (_, "refs") | ("vera.draw_model_frame", "frame") => "entityRef[]",
        ("vera.distance", "a" | "b") | (_, "cell" | "home" | "c") => "cellRef",
        (_, "point" | "from" | "to") => "entityRef|cellRef",
        ("vera.var_get" | "vera.var_set", "scope") => "0|houseRef|entityRef",
        ("View.object", "value") => "entityRef|0",
        ("View.set" | "View.object", "scope") => "integer",
        ("vera.modify", "source") => "entityRef|0",
        ("UI.onUpdate", "period") => "integer",
        ("UI.onChange", "binding") => "string",
        ("UI.voice", "file") => "string",
        ("FX.stop", "fade") => "integer",
        (_, "options") if ns == "FX" => "table",
        ("UI.scene", "shot") | ("UI.callouts", "list") | ("UI.ground", "list") => "table",
        ("UI.bind", "binding")
        | ("State.set", "v")
        | ("State.get", "default")
        | ("UI.set", "value")
        | ("Events.emit", "data")
        | (_, "s") => "value",
        ("Entity.scan", "fields") | (_, "properties" | "names" | "required" | "blocked") => {
            "string[]"
        }
        ("Entity.setColumn", "values") => "integer[]",
        (_, "fn") => "function",
        (_, "seed" | "d") if ns == "AI" || ns == "Resources" => "table",
        (
            _,
            "opts" | "opt" | "options" | "fields" | "values" | "context" | "def" | "cost" | "o",
        ) => "table",
        (
            _,
            "name" | "property" | "type_name" | "command" | "kind" | "field" | "action"
            | "operation" | "speed" | "size" | "source" | "k",
        ) => "string",
        (_, "id") if ns == "UI" || ns == "Plugin" => "string",
        (_, "frames" | "delay" | "duration" | "interval") | ("Timer.every", "n") => "frames",
        (_, "...") => "integer|'body'",
        (
            _,
            "value" | "arg" | "delta" | "n" | "id" | "index" | "team" | "points" | "mission"
            | "after" | "limit" | "radius" | "scale" | "x" | "y" | "dx" | "dy" | "angle"
            | "to_angle" | "alpha" | "token" | "group" | "h" | "handle" | "mask" | "low" | "high"
            | "a" | "b" | "t" | "d",
        ) => "integer",
        _ => "value",
    };
    let mut p = json!({"name":k,"type":ty,"optional":marked});
    let defaults = match (method, k) {
        (_, "target") if selection => {
            p["requiredWhen"] = json!({"ability.target":["unit","cell"]});
            p["byTarget"] = json!({"self":"omit","unit":"entityRef","cell":"cellRef"});
            Some(Value::Null)
        }
        ("Events.on" | "vera.on", "opt") => {
            p["requiredWhen"] = if method == "vera.on" {
                json!({"events['vera.' .. name].optionsRequired":true})
            } else {
                json!({"events[name].optionsRequired":true})
            };
            p["see"] = json!("eventSelectors");
            Some(json!({}))
        }
        ("FX.stop", "fade") => Some(json!(0)),
        (_, "options") if ns == "FX" => Some(json!({})),
        ("Mode.join", "team") => {
            p["defaultFrom"] = json!("vera.get(owner,'Index') + 1");
            Some(Value::Null)
        }
        ("Mode.hero", "home") => {
            p["defaultFrom"] = json!("vera.get(unit,'Cell')");
            Some(Value::Null)
        }
        ("Mode.headlight", "unit") => {
            p["whenOmitted"] = json!("switch off");
            Some(Value::Null)
        }
        ("Mode.finish", "owner") => {
            p["whenOmitted"] = json!("no winning team");
            Some(Value::Null)
        }
        ("Entity.spawn" | "Mode.spawn", "mission") => Some(json!(5)),
        ("Entity.query", "after")
        | ("UI.send", "arg")
        | ("View.set" | "View.object", "scope")
        | ("Plugin.trace", "ref")
        | ("vera.attach_anim", "frames")
        | ("vera.action", "target")
        | ("vera.modify", "source" | "group") => Some(json!(0)),
        ("Entity.query", "limit") => Some(json!(64)),
        ("Tags.add" | "Tags.remove", "source") => Some(json!("base")),
        ("Tags.matches", "required" | "blocked") => Some(json!([])),
        ("Commands.register", "opts")
        | ("Entity.add", "values")
        | ("Entity.scan", "options")
        | ("Timeline.play", "context")
        | ("AI.start" | "AI.startMany", "seed")
        | ("vera.action" | "vera.apply_many", "options")
        | ("vera.find", "o") => Some(json!({})),
        ("State.get", "default")
        | ("State.set", "v")
        | ("View.set" | "View.object", "value")
        | ("UI.set", "value")
        | ("UI.bind", "binding")
        | ("Tags.add" | "Attributes.modify", "duration")
        | ("Events.emit", "data")
        | ("Effect.apply", "source")
        | ("vera.spawn_anim", "owner")
        | ("vera.supports", "name")
        | ("vera.watch_area", "frames") => Some(Value::Null),
        ("vera.terrain", "speed") => Some(json!("Foot")),
        ("vera.light", "size") => Some(json!("small")),
        ("vera.model_afterimage", "alpha") => Some(json!(65)),
        ("vera.model_rotate", "to_angle") => {
            p["defaultFrom"] = json!("angle");
            Some(Value::Null)
        }
        ("vera.watch_area", "interval")
        | (
            "vera.model_offset"
            | "vera.model_alpha"
            | "vera.model_afterimage"
            | "vera.model_rotate"
            | "vera.hide",
            "frames",
        ) => Some(json!(1)),
        ("vera.model_layers", "...") => {
            p["variadic"] = json!(true);
            Some(Value::Null)
        }
        _ => None,
    };
    if let Some(value) = defaults {
        p["optional"] = json!(true);
        if !value.is_null() {
            p["default"] = value;
        }
    }
    match (method, k) {
        ("Mode.award", "points")
        | ("Attributes.set" | "Attributes.modify", "value")
        | ("Attributes.add" | "Resources.add", "delta") => {
            p["range"] = json!([-1000000000, 1000000000])
        }
        ("Resources.transfer", "n") => p["range"] = json!([1, 1000000000]),
        ("Mode.join", "team") | ("Entity.query", "limit") => p["range"] = json!([1, 256]),
        ("Entity.query", "names") => p["maxItems"] = json!(16),
        ("Tags.add", "duration") => p["range"] = json!([1, 1000000]),
        ("Attributes.modify", "duration")
        | ("Timer.after", "delay")
        | ("Timer.every", "n")
        | ("vera.watch_area", "interval" | "frames") => p["range"] = json!([1, i32::MAX]),
        ("vera.get_many", "properties") | ("Entity.scan", "fields") => {
            p["minItems"] = json!(1);
            p["maxItems"] = json!(16);
        }
        ("Entity.setColumn", "values" | "refs") => {
            p["minItems"] = json!(1);
            p["maxItems"] = json!(128);
        }
        (_, "refs") | ("vera.draw_model_frame", "frame") => p["maxItems"] = json!(256),
        ("vera.cell", "x" | "y") => p["range"] = json!([0, 65535]),
        ("vera.light", "size") => p["enum"] = json!(["small", "medium", "large"]),
        ("vera.modify", "operation") => p["enum"] = json!(["add", "multiply", "override"]),
        ("Attributes.modify", "kind") => p["enum"] = json!(["flat", "percent", "final"]),
        ("vera.walls", "radius") => p["range"] = json!([0, 1869]),
        ("vera.walls", "scale") | (_, "alpha") => p["range"] = json!([0, 100]),
        ("vera.model_rotate", "angle" | "to_angle") => p["range"] = json!([-36000, 36000]),
        ("vera.model_offset", "x" | "y") => p["range"] = json!([-2048, 2048]),
        (
            "vera.hide"
            | "vera.model_rotate"
            | "vera.model_afterimage"
            | "vera.model_offset"
            | "vera.model_alpha",
            "frames",
        ) => p["range"] = json!([1, 3600]),
        ("vera.model_layers", "...") => p["integerRange"] = json!([0, 21]),
        ("vera.lookup" | "vera.try_lookup" | "vera.name_of", "kind") => {
            p["see"] = json!("nameKinds")
        }
        ("View.set", "value") => p["range"] = json!([-2147483647, 2147483647]),
        ("View.object", "value") => p["range"] = json!([0, 2147483647]),
        ("View.set" | "View.object", "scope") => p["range"] = json!([0, (1i64 << 48) - 1]),
        ("Commands.register", "opts") => p["see"] = json!("commandOptions"),
        ("vera.find", "o") | ("Entity.scan", "options") => p["see"] = json!("queryOptions"),
        ("vera.action", "options") | ("vera.apply_many", "options") => {
            p["see"] = json!("actionParams")
        }
        ("AI.start" | "AI.startMany", "seed") => {
            p["description"] = json!("Copied initial blackboard fields")
        }
        ("Timer.after" | "Timer.every", "fn") => p["arguments"] = json!(["timerId", "tick"]),
        ("vera.draw_model_frame", "token") | ("vera.release_effect", "handle") => {
            p["range"] = json!([1, i32::MAX])
        }
        _ => {}
    }
    // A list can be bounded and still refer to the handle documentation.
    if matches!((method, k), ("vera.get", "ref") | ("vera.get_many", "refs")) {
        p["see"] = json!("callingConvention.engineRef");
    }
    p
}

pub(super) fn parameters(name: &str, args: &[Value]) -> Vec<Value> {
    let mut required_follows = false;
    let mut out = Vec::with_capacity(args.len());
    for key in args.iter().rev() {
        let raw = key.as_str().unwrap();
        let mut p = parameter(name, raw.trim_end_matches('?'), raw.ends_with('?'));
        if p["optional"] == true && required_follows {
            p["nilPlaceholder"] = json!(true);
        }
        required_follows |= p["optional"] == false;
        out.push(p);
    }
    out.reverse();
    out
}

// Positional tuples. A native success status of zero is truthy in Lua.
pub(super) fn returns(method: &str) -> &'static [&'static str] {
    match method {
        "Ability.cast" => &["boolean", "castId|reason"],
        "Ability.canCast" | "AI.start" | "Entity.add" | "Entity.set" | "Entity.apply"
        | "Entity.setColumn" => &["boolean", "reason?"],
        "Ability.state" | "Entity.get" | "Effect.inspect" | "AI.board" => &["table|nil"],
        "AI.stats" | "Timer.stats" | "Entity.stats" | "State.snapshot" | "Attributes.inspect"
        | "Plugin.require" => &["table"],
        "Effect.apply" => &["effectId|0|nil", "reason?"],
        "Entity.spawn" | "Mode.spawn" => &["entityRef|nil", "status"],
        "Entity.query" => &["entityRef[]", "cursor"],
        "Entity.scan" => &["rows[]", "cursor", "status"],
        "Entity.column" => &["(integer|false)[]"],
        "Entity.archetype" => &["string|nil"],
        "Mode.actor" => &["entityRef|nil"],
        "Targets.select" => &["entityRef[]|nil", "cellRef|reason"],
        "Timeline.play" => &["timelineId|nil"],
        "Timeline.elapsed" | "Timer.remaining" => &["frames|nil"],
        "Timer.after" | "Timer.every" => &["timerId|nil", "reason?"],
        "Events.on" | "Events.listen" => &["listenerId"],
        "Plugin.data" | "Plugin.dataAt" | "State.get" => &["value|nil"],
        "UI.create" => &["string"],
        "UI.send" => &["intent"],
        "FX.signal" | "FX.spawn" => &["integer"],
        "FX.update" | "FX.stop" => &[],
        "AI.startMany" | "AI.stopMany" | "Attributes.get" | "Attributes.base"
        | "Attributes.add" | "Attributes.set" | "Attributes.modify" | "Resources.get"
        | "Resources.add" | "Effect.count" | "Effect.dispel" | "Mode.score" | "Mode.team"
        | "Mode.teamScore" | "Tags.count" | "vera.frame" | "vera.lookup" | "vera.lerp"
        | "vera.model_layers" => &["integer"],
        "Ability.cancel" | "Ability.revoke" | "Ability.grant" | "AI.stop" | "Attributes.remove"
        | "Effect.remove" | "Entity.alive" | "Entity.has" | "Entity.remove" | "Events.off"
        | "Mode.award" | "Mode.finish" | "Resources.canPay" | "Resources.pay"
        | "Resources.transfer" | "Tags.has" | "Tags.matches" | "Tags.add" | "Tags.remove"
        | "Timeline.stop" | "Timer.cancel" | "vera.supports" => &["boolean"],
        "vera.draw_model_frame"
        | "vera.off"
        | "vera.unmodify"
        | "vera.set"
        | "vera.var_set"
        | "vera.release_effect" => &["status"],
        "vera.get_many" => &["rows[]", "status"],
        "vera.find" | "vera.humans" => &["refs[]", "cursor", "status"],
        "vera.apply_many" => &["successCount", "rows[]"],
        "vera.on" | "vera.watch_area" => &["subscriptionId|nil", "status"],
        "vera.model_frame" => &["entityRef[]"],
        "vera.type_ref" => &["typeRef|nil", "status"],
        "vera.cell" | "vera.offset_cell" => &["cellRef|nil", "status"],
        "vera.waypoint" => &["waypointRef|nil", "status"],
        "vera.cell_xy" => &["x|nil", "y|nil"],
        "vera.terrain" => &["table|nil", "status"],
        "vera.name_of" => &["string|nil", "status"],
        "vera.modify" => &["modifierRef|nil", "status"],
        "vera.transform"
        | "vera.transform_layer"
        | "vera.model_rotate"
        | "vera.capture_model"
        | "vera.model_offset"
        | "vera.model_alpha"
        | "vera.model_afterimage"
        | "vera.hide" => &["token|nil", "status"],
        "vera.get" | "vera.action" | "vera.try_lookup" | "vera.var_get" | "vera.random"
        | "vera.distance" | "vera.overlay" | "vera.walls" | "vera.spawn_anim"
        | "vera.attach_anim" | "vera.detach_anim" | "vera.particles" | "vera.voxel_anim"
        | "vera.light" | "vera.bolt" | "vera.reduce_ore" => &["integer|nil", "status"],
        "AI.register" | "Attributes.define" | "Attributes.clear" | "Commands.register"
        | "Entity.define" | "Events.emit" | "Mode.eliminate" | "Mode.headlight" | "Mode.hero"
        | "Mode.join" | "Plugin.log" | "Plugin.trace" | "Plugin.provide" | "Resources.define"
        | "Resources.open" | "State.restore" | "State.set" | "UI.bind" | "UI.on" | "UI.set"
        | "UI.onChange" | "UI.onUpdate" | "UI.voice" | "UI.scene" | "UI.callouts" | "UI.ground"
        | "View.set" | "View.object" | "vera.log" => &[],
        _ => &["unknown"],
    }
}

pub(super) fn details(db: &mut Value) {
    db["callingConvention"] = json!({
        "params":"Lua positional arguments in declaration order. Use nil to skip an optional argument before a later argument.",
        "returns":"Positional result tuple. A trailing ? can be absent or nil. Always check status == 0. Zero is truthy in Lua.",
        "status":{"ok":abi::Status::Ok as i32,"gone":abi::Status::Gone as i32,"notFound":abi::Status::NotFound as i32,
            "refused":abi::Status::Refused as i32,"unsupported":abi::Status::Unsupported as i32},
        "errors":"Invalid arguments may raise or disable a plugin. Check names, handles and preconditions before calling.",
        "engineRef":["entityRef","projectileRef","modifierRef","houseRef","superRef","typeRef","cellRef","waypointRef","globalRef"],
        "referenceRules":"Keep integer handles intact. Zero is an absent native reference. A property must support the specific handle kind.",
        "value":"Plugin data crossing a boundary can contain nil, strings, booleans, numbers or plain tables with string/number keys. Maximum 4096 visited values and depth 16."
    });
    db["eventSelectors"] = json!({
        "none":"SDK-local event. No engine filter.",
        "global":"Omit options. No target or type.",
        "timer":{"required":["interval"],"minInterval":1,"global":true},
        "area":{"required":["area"],"optional":["interval","frames"],"area":"vera.watch_area options"},
        "targetOrType":{"oneOf":[{"target":"entityRef"},{"type":"TechnoType name"}]},
        "decisionTarget":{"oneOf":[{"target":"entityRef or suitable typeRef"},{"type":"TechnoType name"}],"see":"events[name]"},
        "productionType":{"oneOf":[{"type":"TechnoType name"},{"target":"typeRef"}]},
        "projectile":{"example":{"projectile":"Projectile type name"},"alternative":"target bound to the projectile type reference"}
    });
    let signatures = &mut db["signatures"];
    for (name, hint) in [
        (
            "Ability.cast",
            "Use a granted active ability outside decisions. Success returns true and the cast ID. Failure returns false and a reason.",
        ),
        (
            "Ability.canCast",
            "The second result is a rejection reason only on failure. Passive abilities cannot be cast manually.",
        ),
        (
            "Targets.select",
            "Checks targeting only. Returns selected units and aim cell, or nil and a reason.",
        ),
        (
            "Mode.join",
            "Join a valid house once before the match ends.",
        ),
        (
            "Mode.hero",
            "Register a live unit belonging to a participating house.",
        ),
        (
            "Mode.headlight",
            "Attach a steady local light to one owned, visible voxel vehicle. Omit unit to turn it off. This does not reveal terrain or affect detection.",
        ),
        (
            "Mode.actor",
            "The hero can be missing or waiting for respawn. Check Entity.alive before issuing orders.",
        ),
        (
            "Events.on",
            "Use the SDK event name. See events[name] and eventSelectors. Start native subscriptions in on_start or later. Unsubscribe with Events.off.",
        ),
        (
            "vera.on",
            "Use the raw event name without the vera. prefix. See events['vera.' .. name]. Unsubscribe with vera.off.",
        ),
        (
            "vera.supports",
            "One argument checks whether a function exists. Two check an Event, Scope or name kind and its entry.",
        ),
        (
            "vera.get",
            "See callingConvention.engineRef. Use vera.get(e.projectile,'X') inside a projectile callback. Check status before using the result.",
        ),
        (
            "vera.find",
            "Pass the cursor back in options.after until it is zero, even after an empty page. See queryOptions.",
        ),
        (
            "vera.watch_area",
            "Pass an object query with a cell and a radius or a width/height pair. No limit or after. Omit frames for no expiry.",
        ),
        (
            "Entity.query",
            "Intersect custom components and #tags. Keep paging until the cursor is zero, even if a page is empty.",
        ),
        (
            "Entity.scan",
            "Use vera.find options plus 1..16 property names. Each row includes ref. Check status and cursor.",
        ),
        (
            "Entity.get",
            "Returns a component snapshot or nil. Engine projections are read-only.",
        ),
        (
            "Entity.add",
            "Omitted fields start at their component defaults.",
        ),
        (
            "Entity.set",
            "Updates an existing custom component. Omitted fields keep their previous values.",
        ),
        (
            "Entity.setColumn",
            "Provide equal-length arrays with distinct references.",
        ),
        (
            "AI.board",
            "Returns the live blackboard. Changes mutate the active behavior.",
        ),
        (
            "Effect.apply",
            "Pass nil in the source slot for an unattributed effect. Instant effects can return 0.",
        ),
        (
            "View.set",
            "Publish a plain integer. Use View.object for entities. Use nil to unpublish a value. Scope defaults to 0.",
        ),
        (
            "View.object",
            "Publish an object for global.@name, house.@name or unit.@name. Clients receive a viewer-local handle or 0 outside sight. Use nil to unpublish. Scope defaults to 0.",
        ),
        (
            "UI.send",
            "Return the intent from a UI callback. The simulation validates the command again.",
        ),
        (
            "FX.spawn",
            "Start an effect at a visible position, cell, waypoint or follow ID in an observer or callback. Returns a HUD-local handle. See fx.describe.",
        ),
        ("FX.update", "Change the position, target, strength or named parameters of this HUD's effect."),
        ("FX.stop", "Cancel all branches of a local handle. Optional fade is in match ticks."),
        ("FX.signal", "Trigger manifest signal bindings by name. Returns one handle for the group."),
        (
            "UI.onChange",
            "Observe up to 24 distinct HUD bindings in registration order. Called on first sample and changes. Presentation only, cannot send commands.",
        ),
        (
            "UI.onUpdate",
            "One optional presentation clock per HUD, 20..60000 ms. Coalesces missed draws. Never use for simulation decisions.",
        ),
        (
            "Plugin.dataAt",
            "Read a copy of one subtree of this plugin's data with 1..16 string keys or positive array indices. Missing paths return nil. The copy limit applies only to the selected value.",
        ),
        (
            "UI.ground",
            "From a UI observer replace this HUD's terrain guides. Up to 24 circles, boxes or routes with id, kind, points (waypoints), color and optional opacity and animated. Only the currently visible cells are drawn. An empty list clears them.",
        ),
        (
            "UI.callouts",
            "From a UI observer replace this HUD's battlefield bubbles and markers. Up to 24 non-interactive records with id, kind, text and object, waypoint or global binding. An empty list clears them.",
        ),
        (
            "UI.scene",
            "From a UI observer, play a local movie, guide or radio track with camera keys, weather and an optional installed WGSL filter. Mode focus jumps to one waypoint or living owned subject without a track. Pass {mode=\"stop\"} to release your track.",
        ),
        (
            "UI.voice",
            "Play a local PCM16 WAV declared in game.json files, replacing the previous HUD line. An empty string stops this HUD's line. Voice volume applies.",
        ),
        (
            "vera.model_frame",
            "Returns a copy of the object handles. Model rendering is local to each viewer.",
        ),
        ("vera.distance", "Cell-center distance in 1/256 cell units."),
        (
            "vera.lookup",
            "Raises on unknown names. Use vera.try_lookup for optional entries.",
        ),
        (
            "vera.var_get",
            "Use scope 0 for stock variables and the declared scope for custom variables.",
        ),
        (
            "vera.var_set",
            "Use scope 0 for stock variables and the declared scope for custom variables.",
        ),
        (
            "vera.action",
            "See actions[name] and actionParams. Required target and options depend on the action.",
        ),
    ] {
        signatures[name]["usage"] = json!(hint);
    }
    for (name, callback) in [
        (
            "Events.on",
            "fn(event) -> decision or nil for decision events",
        ),
        ("Events.listen", "fn(copiedData)"),
        ("vera.on", "fn(event)"),
        ("vera.watch_area", "fn(event)"),
        (
            "AI.register",
            "fn(board,frame) -> success, running, failure or a boolean",
        ),
        ("Commands.register", "fn(event) -> false to decline"),
        ("Timer.after", "fn(timerId,tick)"),
        ("Timer.every", "fn(timerId,tick) -> false to stop"),
        ("UI.on", "fn(event) -> intent or nil"),
        (
            "UI.onChange",
            "fn(value, previousOrNil, {ms,frame,house,selection}) -> nil",
        ),
        ("UI.onUpdate", "fn({ms,frame,house,selection}) -> nil"),
        ("Plugin.provide", "fn(copiedValue) -> copiedValue"),
    ] {
        signatures[name]["callback"] = json!(callback);
    }
    db["commandOptions"] = json!({
        "target":{"enum":["none","unit","cell"],"default":"none"},
        "actor":{"default":false,"requiredWhen":"type or range specified"},
        "type":"TechnoType name. Implicitly sets actor=true.",
        "range":{"range":[0,512],"unit":"cells","requires":"actor and a unit or cell target"},
        "relation":{"enum":["any","friendly","own","ally","enemy","neutral"],"default":"any"},
        "min":{"default":0,"type":"i32"},"max":{"default":0,"type":"i32","atLeast":"min"},
        "cooldown":{"default":0,"range":[0,1000000],"unit":"frames"},
        "validate":"fn(event) -> true to admit",
        "event":["sender","name","actor","target","cell","arg","frame"]
    });
    db["queryOptions"] = json!({
        "scope":{"default":"objects","see":"scopes"},"type":"typeRef or name","owner":"houseRef",
        "viewpoint":"entityRef or houseRef","after":{"default":0},"limit":{"range":[1,256],"default":96},
        "area":"No area, or a cell with either a radius (1/256 cell units) or width and height (cells).",
        "where":{"maxItems":16,"row":["property","operator","integer"],"operators":["==","!=","<","<=",">",">="]}
    });
}
