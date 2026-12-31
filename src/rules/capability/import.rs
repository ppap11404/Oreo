//! Import policy at the real Process boundary. An include can override the
//! root and a subsequent pass can override either, but two spellings in the
//! same physical source must agree. Simulation consumes only the winners.

use std::collections::BTreeMap;

use super::Capability;
use crate::rules::error::RulesError;
use crate::rules::ini_parser::{IniFile, ini_value::CapabilityInput};
use crate::rules::phobos_shields::ShieldTypeCatalog;

mod report;
use report::{Definitions, Diagnostic, Problem};
pub use report::{inspect_ini_layers, inspect_layers};

#[cfg(all(test, tests_rules_a_n))]
mod tests;

pub(crate) const CAPABILITIES_SECTION: &str = "Capabilities";
pub(crate) const SHIELD_CAPACITY: &str = "Shield.Capacity";
pub(crate) const SHIELD_STRENGTH_ALIAS: &str = "Strength";
pub(crate) const SHIELD_CAPACITY_MIN: i32 = 0;
pub(crate) const SHIELD_CAPACITY_MAX: i32 = i32::MAX;
pub(crate) const SHIELD_CAPACITY_DEFAULT: i32 = 0;

/// Internal indices are never a wire format. This sorted, normally empty
/// list is also the entire persisted state of explicit capability choices.
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "Vec<(String, bool)>", into = "Vec<(String, bool)>")]
pub(crate) struct Overrides(Vec<(Capability, bool)>);

impl Overrides {
    pub(crate) fn as_slice(&self) -> &[(Capability, bool)] {
        &self.0
    }

    fn set(&mut self, cap: Capability, enabled: bool) -> bool {
        match self.0.binary_search_by_key(&cap.id(), |(key, _)| key.id()) {
            Ok(index) => {
                self.0[index].1 = enabled;
                false
            }
            Err(index) => {
                self.0.insert(index, (cap, enabled));
                true
            }
        }
    }
}

impl From<Overrides> for Vec<(String, bool)> {
    fn from(value: Overrides) -> Self {
        value
            .0
            .into_iter()
            .map(|(cap, enabled)| (cap.id().to_owned(), enabled))
            .collect()
    }
}

impl TryFrom<Vec<(String, bool)>> for Overrides {
    type Error = String;

    fn try_from(raw: Vec<(String, bool)>) -> Result<Self, String> {
        // The layout tracer has consumed the wire shape and supplied an
        // empty string as its synthetic list member. Real decodes must
        // still validate canonical IDs, write access and uniqueness.
        if crate::util::save_codec::layout::describing() {
            return Ok(Self::default());
        }
        let mut result = Self::default();
        for (id, enabled) in raw {
            let Some(cap) =
                Capability::parse(&id).filter(|key| key.id() == id && key.configurable())
            else {
                return Err(format!("Invalid saved capability override: {id}"));
            };
            if !result.set(cap, enabled) {
                return Err(format!("Duplicate saved capability override: {id}"));
            }
        }
        Ok(result)
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
enum Field<'a> {
    Capacity(&'a str),
    Setting(Capability),
    Unknown(&'a str),
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, serde::Serialize)]
#[serde(untagged)]
enum Value {
    Capacity(i32),
    Enabled(bool),
}

impl<'a> Field<'a> {
    fn id(self) -> &'a str {
        match self {
            Self::Capacity(_) => Capability::CombatShield.id(),
            Self::Setting(cap) => cap.id(),
            Self::Unknown(id) => id,
        }
    }

    fn section(self) -> &'a str {
        match self {
            Self::Capacity(section) => section,
            _ => CAPABILITIES_SECTION,
        }
    }

    fn name(self) -> &'a str {
        match self {
            Self::Capacity(_) => SHIELD_CAPACITY,
            _ => self.id(),
        }
    }

    fn resolve(self, row: CapabilityInput<'_>) -> Result<Value, Problem> {
        if row.inheritance_limited {
            return Err(Problem::InheritanceLimit);
        }
        match self {
            Self::Unknown(_) => Err(Problem::Unknown),
            Self::Setting(cap) if !cap.configurable() => Err(Problem::ReadOnly),
            Self::Setting(_) => row.enabled().map(Value::Enabled).ok_or(Problem::Boolean),
            Self::Capacity(_) => row.capacity().map(Value::Capacity).ok_or(Problem::Capacity),
        }
    }
}

type Groups<'a> = BTreeMap<(usize, Field<'a>), Vec<CapabilityInput<'a>>>;

/// Only declared names participate. An ordinary unit's Strength never gains
/// shield semantics, even if a later pass declares some other shield.
fn collect<'a>(pass: &'a IniFile, catalog: Option<&'a ShieldTypeCatalog>) -> Groups<'a> {
    let mut groups = Groups::new();
    for row in pass.read_capability_inputs(CAPABILITIES_SECTION) {
        let field = Capability::parse(row.field).map_or(Field::Unknown(row.field), Field::Setting);
        groups.entry((row.layer, field)).or_default().push(row);
    }
    if let Some(catalog) = catalog {
        crate::rules::phobos_switch::phobos_read(|| {
            // The historical registry permits multiple truncated names.
            // Resolve each section once, then update every matching slot.
            let mut seen = std::collections::HashSet::new();
            for section in catalog.names() {
                if section == CAPABILITIES_SECTION || !seen.insert(section) {
                    continue;
                }
                for row in pass.read_capability_inputs(section) {
                    groups
                        .entry((row.layer, Field::Capacity(section)))
                        .or_default()
                        .push(row);
                }
            }
        });
    }
    groups
}

/// An inspector can opt into source receipts. Live loading materializes
/// sources only on error and never keeps raw assignments on the registry.
fn import_pass(
    pass: &IniFile,
    path: &str,
    shields: &mut Option<ShieldTypeCatalog>,
    overrides: &mut Overrides,
    mut definitions: Option<&mut Definitions>,
) -> Result<(), Vec<Diagnostic>> {
    if pass.section("ShieldTypes").is_some() {
        shields
            .get_or_insert_with(ShieldTypeCatalog::default)
            .register_pass(pass);
    }
    let mut capacities = BTreeMap::new();
    let mut settings = BTreeMap::new();
    let mut errors = Vec::new();
    for ((_, field), rows) in collect(pass, shields.as_ref()) {
        let mut winner = None;
        let mut problem = None;
        for row in &rows {
            match field.resolve(*row) {
                Ok(current) if winner.is_some_and(|previous| previous != current) => {
                    problem = Some(Problem::Conflict);
                }
                Ok(current) => winner = Some(current),
                Err(message) => {
                    problem = Some(message);
                    break;
                }
            }
        }
        if let Some(message) = problem {
            errors.push(Diagnostic::new(path, field, message, &rows));
            continue;
        }
        let Some(value) = winner else { continue };
        if let Some(definitions) = definitions.as_deref_mut() {
            definitions.record(path, field, value, &rows);
        }
        match (field, value) {
            (Field::Capacity(section), Value::Capacity(capacity)) => {
                capacities.insert(section.to_owned(), capacity);
            }
            (Field::Setting(cap), Value::Enabled(enabled)) => {
                settings.insert(cap, enabled);
            }
            _ => {}
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    for (cap, enabled) in settings {
        overrides.set(cap, enabled);
    }
    if let Some(catalog) = shields.as_mut() {
        catalog.apply_registered_pass(pass, &capacities);
    }
    Ok(())
}

pub(crate) fn apply_pass(
    pass: &IniFile,
    path: &str,
    shields: &mut Option<ShieldTypeCatalog>,
    overrides: &mut Overrides,
) -> Result<(), RulesError> {
    import_pass(pass, path, shields, overrides, None).map_err(|errors| {
        RulesError::CapabilityImport(
            errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
        )
    })
}
