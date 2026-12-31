//! Presentation-only battlefield notes. A HUD replaces its own short list
//! atomically; no coordinates, visibility or handles are sent to simulation.
use serde::Deserialize;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Bubble,
    Marker,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Icon {
    #[default]
    Move,
    Guard,
    Escort,
    Rescue,
    Attack,
    Radio,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Callout {
    pub id: String,
    pub kind: Kind,
    pub text: String,
    #[serde(default)]
    pub speaker: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub icon: Icon,
    #[serde(default)]
    pub edge: bool,
    #[serde(default)]
    pub object: u64,
    /// Read a `View.object` subject directly from this plugin's own global view.
    /// A zero binding uses the authored point. An invisible object never does.
    #[serde(default)]
    pub bind: String,
    pub waypoint: Option<i32>,
    #[serde(default)]
    pub lift: i32,
    pub start: Option<u32>,
    pub frames: Option<u32>,
}

pub(super) fn validate(list: &[Callout]) -> Result<(), String> {
    if list.len() > 24 {
        return Err("expected at most 24 field callouts per HUD".into());
    }
    let mut ids = BTreeSet::new();
    for v in list {
        let bubble = v.kind == Kind::Bubble;
        let label = |s: &str, n| s.chars().count() <= n && !s.chars().any(char::is_control);
        if !super::key(&v.id) || !ids.insert(v.id.as_str()) {
            return Err("invalid or duplicate field callout id".into());
        }
        if v.text.trim().is_empty()
            || !label(&v.text, if bubble { 48 } else { 14 })
            || !label(&v.speaker, 10)
            || (!v.color.is_empty()
                && !(v.color.starts_with('#')
                    && v.color.len() == 7
                    && v.color.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)))
        {
            return Err(format!("invalid text or color for field callout {}", v.id));
        }
        if (v.object > 0 && (v.waypoint.is_some() || !v.bind.is_empty()))
            || (v.object == 0 && v.waypoint.is_none() && v.bind.is_empty())
            || v.object > i64::MAX as u64
            || v.waypoint.is_some_and(|n| n < 0)
            || !(0..=180).contains(&v.lift)
            || (!v.bind.is_empty() && !v.bind.strip_prefix("global.@").is_some_and(super::key))
        {
            return Err(format!("invalid field callout anchor {}", v.id));
        }
        if v.frames.is_some_and(|n| !(1..=5400).contains(&n))
            || (bubble && (v.edge || v.icon != Icon::Move))
            || (!bubble && !v.speaker.is_empty())
        {
            return Err(format!("invalid field callout options {}", v.id));
        }
    }
    Ok(())
}

impl Callout {
    /// Match the story clock. Age is computed from the committed frame,
    /// independent of scroll, UI refresh rate and whether the anchor is seen.
    pub fn age(&self, tick: u32) -> Option<u32> {
        let age = tick.saturating_sub(1).checked_sub(self.start?)?;
        (!self.frames.is_some_and(|frames| age >= frames)).then_some(age)
    }
}

#[cfg(all(test, tests_sim_c_g, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn gameplay_sdk_callouts_reject_ambiguous_leaky_or_unbounded_notes() {
        let marker = json!({"id":"pin","kind":"marker","waypoint":4,"text":"北门","edge":true});
        let valid =
            |data| serde_json::from_value::<Vec<Callout>>(data).is_ok_and(|v| validate(&v).is_ok());
        assert!(valid(
            json!([marker,{"id":"speaker","kind":"bubble","object":70001,"text":"快走！"}])
        ));
        assert!(valid(json!([])));
        assert!(!valid(json!([marker, marker])));
        for bad in [
            json!({"id":"bad/id"}),
            json!({"bind":"house.power"}),
            json!({"bind":"global.lead"}),
            json!({"bind":"global.@"}),
            json!({"waypoint":-1}),
            json!({"object":123}),
            json!({"frames":0}),
            json!({"frames":5401}),
            json!({"color":"#zzzzzz"}),
            json!({"kind":"bubble"}),
            json!({"text":"x\ny"}),
            json!({"lift":181}),
            json!({"text":" "}),
            json!({"icon":"file"}),
            json!({"command":"run"}),
        ] {
            let mut v = marker.clone();
            v.as_object_mut()
                .unwrap()
                .extend(bad.as_object().unwrap().clone());
            assert!(!valid(json!([v])));
        }
        let many:Vec<_>=(0..25).map(|i|json!({"id":format!("n{i}"),"kind":"marker","bind":"global.@lead","text":"车队"})).collect();
        assert!(!valid(json!(many)));
        assert!(valid(json!(&many[..24])));
    }

    #[test]
    fn gameplay_sdk_callout_lifetime_is_inclusive_at_start_exclusive_at_end() {
        let v: Callout = serde_json::from_value(json!({
            "kind":"bubble","id":"hello","start":50,"frames":40,"text":"收到","object":7
        }))
        .unwrap();
        assert_eq!(v.age(50), None);
        assert_eq!(v.age(51), Some(0));
        assert_eq!(v.age(90), Some(39));
        assert_eq!(v.age(91), None);
    }
}
