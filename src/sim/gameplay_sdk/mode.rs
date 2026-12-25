//! Validate all mode switches before the match. Only the vision policy has
//! to be known before the Lua module starts (during INI processing).
use super::{Plugin, key};
use serde::Deserialize;

#[derive(Default)]
pub struct Vision {
    pub shared: Option<bool>,
    pub fog: Option<bool>,
    pub reveal: bool,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Config {
    id: String,
    shared_vision: Option<bool>,
    vision: Option<String>,
    victory: Option<String>,
    score_limit: Option<i32>,
    duration: Option<i32>,
    respawn_frames: Option<i32>,
    #[serde(rename = "autoJoin")]
    _auto_join: Option<bool>,
    #[serde(rename = "cooperative")]
    _cooperative: Option<bool>,
    #[serde(rename = "heroOnly")]
    _hero_only: Option<bool>,
    #[serde(rename = "followCamera")]
    _follow_camera: Option<bool>,
    #[serde(rename = "baseBuilding")]
    _base_building: Option<bool>,
    #[serde(rename = "production")]
    _production: Option<bool>,
    #[serde(rename = "harvest")]
    _harvest: Option<bool>,
}
pub(super) fn validate(plugins: &[Plugin]) -> Result<Vision, String> {
    let mut found = None;
    for p in plugins {
        check_ledgers(p)?;
        let Some(raw) = p.data.get("mode") else {
            continue;
        };
        if found.is_some() {
            return Err("only one plugin may declare a mode".into());
        }
        let c: Config =
            serde_json::from_value(raw.clone()).map_err(|e| format!("{} mode: {e}", p.id))?;
        if !key(&c.id) {
            return Err(format!("{} requires a valid mode id", p.id));
        }
        match c.victory.as_deref().unwrap_or("engine") {
            "engine" | "script" | "lastTeam" => {}
            "score"
                if c.score_limit
                    .is_some_and(|n| (1..=1_000_000_000).contains(&n)) => {}
            "survive" if c.duration.is_some_and(|n| (1..=100_000_000).contains(&n)) => {}
            _ => {
                return Err(format!(
                    "{} invalid victory or missing scoreLimit/duration",
                    p.id
                ));
            }
        }
        if c.respawn_frames
            .is_some_and(|v| !(0..=1_000_000).contains(&v))
        {
            return Err("invalid respawnFrames".into());
        }
        let (fog, reveal) = match c.vision.as_deref().unwrap_or("map") {
            "map" => (None, false),
            "fog" => (Some(true), false),
            "shroud" => (Some(false), false),
            "revealed" => (Some(false), true),
            _ => return Err(format!("{} invalid mode vision", p.id)),
        };
        found = Some(Vision {
            shared: c.shared_vision,
            fog,
            reveal,
        });
    }
    Ok(found.unwrap_or_default())
}
impl Vision {
    pub(super) fn line(&self) -> String {
        let flag = |v: Option<bool>| v.map_or('-', |on| if on { '1' } else { '0' });
        format!(
            "-- visibility {}{}{}\n",
            flag(self.shared),
            flag(self.fog),
            u8::from(self.reveal)
        )
    }
    pub fn read(bytes: &[u8]) -> Self {
        let Some(data) = bytes
            .strip_prefix(vera20k_wasm_ext::NATIVE_LUA_TAG)
            .and_then(|b| b.strip_prefix(vera20k_wasm_ext::GAMEPLAY_HEADER))
            .and_then(|b| b.strip_prefix(b"-- visibility "))
            .and_then(|b| b.get(..4))
            .filter(|s| s[3] == b'\n')
        else {
            return Self::default();
        };
        let flag = |c: u8| match c {
            b'1' => Some(true),
            b'0' => Some(false),
            _ => None,
        };
        Self {
            shared: flag(data[0]),
            fog: flag(data[1]),
            reveal: data[2] == b'1',
        }
    }
}

fn check_ledgers(p: &Plugin) -> Result<(), String> {
    use serde_json::Value;
    for (section, resource) in [("resources", true), ("attributes", false)] {
        let Some(source) = p.data.get(section) else {
            continue;
        };
        let defs = source
            .as_object()
            .ok_or_else(|| format!("{} {section}: expected object", p.id))?;
        if defs.len() > 128 {
            return Err(format!("{}: too many {section}", p.id));
        }
        for (name, def) in defs {
            let err = |problem: &str| format!("{} {section}.{name}: {problem}", p.id);
            if !key(name) {
                return Err(err("invalid name"));
            }
            let def = def.as_object().ok_or_else(|| err("expected object"))?;
            for (k, v) in def {
                let ok = match k.as_str() {
                    "initial" | "max" | "period" => true,
                    "min" | "regen" => !resource,
                    "income" => resource,
                    "scope"
                        if !resource && matches!(v.as_str(), Some("unit" | "global" | "house")) =>
                    {
                        continue;
                    }
                    _ => false,
                };
                if !ok
                    || !v
                        .as_i64()
                        .is_some_and(|i| (-1_000_000_000..=1_000_000_000).contains(&i))
                {
                    return Err(err(&format!("invalid field {k}")));
                }
            }
            let val = |k: &str, d: i64| def.get(k).and_then(Value::as_i64).unwrap_or(d);
            let min = val("min", 0);
            let max = val("max", if resource { 1_000_000 } else { 100 });
            if !(min..=max).contains(&val("initial", min))
                || !(1..=1_000_000).contains(&val("period", 15))
            {
                return Err(err("invalid initial, bounds or period"));
            }
        }
    }
    Ok(())
}
