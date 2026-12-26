use super::tests::plugin;
use super::*;

fn validate(data: &str) -> Result<(), String> {
    let tmp = tempfile::tempdir().unwrap();
    let p = plugin(tmp.path(), "Test", "suite", "");
    let manifest = p.join("plugin.toml");
    fs::write(
        &manifest,
        fs::read_to_string(&manifest).unwrap() + "data=\"game.json\"\n",
    )
    .unwrap();
    fs::write(p.join("game.json"), data).unwrap();
    Project::read(tmp.path())?.bundle(None)?;
    Ok(())
}

#[test]
fn gameplay_kit_preflight_rejects_bad_components() {
    for bad in [
        r#"{"components":{"Health":{"current":5}}}"#,
        r#"{"components":{"A":{"power":{"max":-1}}}}"#,
        r#"{"components":{"A":{"power":{"max":8,"initial":9}}}}"#,
        r#"{"components":{"Tank":{"power":4}},"archetypes":{"Base":{"components":{"Tank":{"typo":0}}}}}"#,
        r#"{"tags":["same","same"]}"#,
        r#"{"aiScheduler":{"maxAgents":4097}}"#,
        r#"{"aiScheduler":{"steps":0}}"#,
        r#"{"aiScheduler":{"operations":1000000}}"#,
        r#"{"aiScheduler":{"unknown":10}}"#,
        r#"{"archetypes":{"Tank":{"auto":true}}}"#,
        r#"{"archetypes":{"A":{"type":"HTNK","auto":true},"B":{"type":"htnk","auto":true}}}"#,
        r#"{"archetypes":{"A":{"behavior":"lost"}}}"#,
        r#"{"attributes":{"x":{"scope":"house"}},"archetypes":{"A":{"attributes":{"x":5}}}}"#,
        r#"{"statBindings":{"x":"Health"}}"#,
        r#"{"attributes":{"x":{"min":1,"initial":5}},"statBindings":{"x":"Typo"}}"#,
    ] {
        assert!(validate(bad).is_err(), "{bad}");
    }
    validate(r#"{"components":{"Stats":{"charge":{"min":0,"max":25,"initial":4}}},"archetypes":{"Tower":{"type":"GAPOWR","auto":true,"tags":["Static"],"components":{"Stats":{"charge":23}}}}}"#).unwrap();
}

#[test]
fn gameplay_kit_preflight_ability_references_and_geometry() {
    let base = serde_json::json!({
        "effects":{"zap":{"kind":"damage","warhead":"HE","value":50}},
        "abilities":{"arc":{"effects":["zap"],"target":"unit","shape":"chain","range":10,"radius":4,"limit":5}}
    });
    validate(&base.to_string()).unwrap();
    for (ptr, v) in [
        ("shape", serde_json::json!("unknown")),
        ("effects", serde_json::json!(["missing"])),
        ("limit", serde_json::json!(13)),
        ("range", serde_json::json!(0)),
        ("cost", serde_json::json!({"attributes":{"mana":10}})),
        ("duration", serde_json::json!(45)),
        ("target", serde_json::json!("cell")),
        ("charges", serde_json::json!(2)),
        ("cue", serde_json::json!("missing")),
        ("angle", serde_json::json!(90)),
    ] {
        let mut d = base.clone();
        d["abilities"]["arc"][ptr] = v;
        let e = validate(&d.to_string()).unwrap_err();
        assert!(e.contains("abilities.arc"), "{ptr}: {e}");
    }
    for bad in [
        r#"{"effects":{"a":{"kind":"periodic","effects":["a"],"duration":8,"period":2}}}"#,
        r#"{"effects":{"a":{"kind":"modifier","operation":"flat","value":1,"attribute":"lost","duration":10}}}"#,
        r#"{"effects":{"a":{"kind":"tag","tags":[],"duration":5}}}"#,
        r#"{"effects":{"a":{"kind":"heal","value":-10}}}"#,
    ] {
        assert!(validate(bad).is_err(), "{bad}");
    }
}

#[test]
fn gameplay_kit_channel_counts_the_initial_pulse_at_the_limit() {
    let mut data = serde_json::json!({
        "effects":{"heal":{"kind":"heal","value":5}},
        "abilities":{"aid":{"mode":"channel","effects":["heal"],"duration":2048,"period":2}}
    });
    validate(&data.to_string()).unwrap();
    data["abilities"]["aid"]["duration"] = serde_json::json!(2049);
    let why = validate(&data.to_string()).unwrap_err();
    assert!(why.contains("too many channel ticks"), "{why}");
}
