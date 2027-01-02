//! Typed match policies. Only import code understands the historical presets.
//! Simulation tests a compact immutable mask. Diagnostic paths, text and layer
//! positions have no place in this state or in the canonical policy digest.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};
use std::hash::{Hash, Hasher};

mod bindings;
pub(crate) mod import;

pub use bindings::Capability;
pub use import::{inspect_ini_layers, inspect_layers};

pub const SCHEMA_VERSION: u16 = 1;

impl Capability {
    /// IDs are stable across changes in table order. Numeric ordinals never
    /// leave this build, even when a processed layer is saved.
    pub fn parse(raw: &str) -> Option<Self> {
        let name = raw.trim().to_ascii_lowercase();
        bindings::SPECS
            .binary_search_by_key(&name.as_str(), |spec| spec.id)
            .ok()
            .map(|i| bindings::SPECS[i].capability)
    }

    pub const fn id(self) -> &'static str {
        bindings::SPECS[self as usize].id
    }

    /// Only publish independent switches where both paths are supported by
    /// the same projected data. Exposing an index or a cleanup decision as
    /// a standalone setting would allow inconsistent worlds.
    pub const fn configurable(self) -> bool {
        bindings::SPECS[self as usize].configurable
    }

    pub const fn authoritative(self) -> bool {
        bindings::SPECS[self as usize].authoritative
    }

    pub fn iter() -> impl ExactSizeIterator<Item = Self> {
        bindings::SPECS.iter().map(|s| s.capability)
    }
}

impl Serialize for Capability {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.id())
    }
}

impl<'de> Deserialize<'de> for Capability {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Self::parse(&name).ok_or_else(|| serde::de::Error::custom("unknown capability ID"))
    }
}

const WORDS: usize = bindings::SPECS.len().div_ceil(64);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Mask([u64; WORDS]);

impl Mask {
    #[inline]
    fn test(&self, capability: Capability) -> bool {
        let index = capability as usize;
        self.0[index / 64] & (1u64 << (index % 64)) != 0
    }

    fn set(&mut self, capability: Capability, value: bool) {
        let index = capability as usize;
        let word = &mut self.0[index / 64];
        let mask = 1u64 << (index % 64);
        if value {
            *word |= mask;
        } else {
            *word &= !mask;
        }
    }
}

/// Some operations require a typed object definition, while their other
/// operations depend on an active rule. In an imported game these are not
/// interchangeable. Compilation resolves both questions before the first tick.
#[derive(Debug, Clone, Default)]
pub(crate) struct Policies {
    enabled: Mask,
    defined: Mask,
    #[cfg(any(test, feature = "test-support"))]
    overrides: Vec<(Capability, bool)>,
}

impl Policies {
    pub(crate) fn compile(
        rules: &super::ruleset::RuleSet,
        overrides: &[(Capability, bool)],
    ) -> Self {
        let mut result = Self::default();
        for spec in bindings::SPECS {
            let (enabled, defined) = spec.resolve(rules);
            result.enabled.set(spec.capability, enabled);
            result.defined.set(spec.capability, defined);
        }
        for &(key, value) in overrides {
            // Processed layer validation rejects read-only overrides as well.
            if key.configurable() {
                result.enabled.set(key, value);
                result.defined.set(key, value);
            }
        }
        #[cfg(any(test, feature = "test-support"))]
        result.overrides.extend_from_slice(overrides);
        result
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn recompile(&self, rules: &super::ruleset::RuleSet) -> Self {
        Self::compile(rules, &self.overrides)
    }

    #[inline]
    pub(crate) fn allows(&self, key: Capability) -> bool {
        self.enabled.test(key)
    }

    #[inline]
    pub(crate) fn defines(&self, key: Capability) -> bool {
        self.defined.test(key)
    }

    pub(crate) fn hash_gameplay<H: Hasher>(&self, h: &mut H) {
        b"oreo.gameplay.policies".hash(h);
        SCHEMA_VERSION.hash(h);
        // Stable lexical order, independent of aliases, their provenance,
        // overrides equal to the default, and inserted visual capabilities.
        for key in Capability::iter().filter(|k| k.authoritative()) {
            key.id().hash(h);
            (self.allows(key), self.defines(key)).hash(h);
        }
    }
}

/// The same metadata drives discovery and project inspection. No preset
/// labels are exposed as development categories.
pub fn catalog() -> Value {
    Value::Array(bindings::SPECS.iter().map(|spec| {
        let key = spec.capability;
        let mut fields = Vec::new();
        if key.configurable() {
            fields.push(json!({
                "key": key.id(), "section": import::CAPABILITIES_SECTION,
                "aliases": [], "type": "bool", "unit": "switch", "default": null,
                "priority": "last-layer", "missing": "inherit",
                "values": ["yes","no"], "phase": "definition",
                "example": format!("[{}]\n{}=yes", import::CAPABILITIES_SECTION, key.id())
            }));
        }
        if key == Capability::CombatShield {
            fields.push(json!({
                "key": import::SHIELD_CAPACITY, "section": "ShieldTypes.*",
                "aliases": [import::SHIELD_STRENGTH_ALIAS],
                "type": "i32", "unit": "hp", "default": import::SHIELD_CAPACITY_DEFAULT,
                "min": import::SHIELD_CAPACITY_MIN, "max": import::SHIELD_CAPACITY_MAX,
                "priority": "last-layer", "rounding": "exact", "phase": "definition",
                "example": format!("[ShieldTypes]\n0=Barrier\n[Barrier]\n{}=100", import::SHIELD_CAPACITY)
            }));
        }
        let (domain, _) = spec.id.split_once('.').expect("fully qualified capability");
        json!({
            "id":spec.id, "summary":spec.summary, "version":SCHEMA_VERSION,
            "owner":spec.owner, "domain":domain, "scope":"match",
            "access": if key.configurable() { "definition" } else { "read-only" },
            "authoritative":key.authoritative(), "fields":fields,
            "conflict":"disagreeing-values-in-one-layer",
            "phases":["load", if key.authoritative() { "simulation" } else { "presentation" }]
        })
    }).collect())
}

#[cfg(all(test, tests_rules_a_n))]
mod tests;
