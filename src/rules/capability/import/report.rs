//! Structured offline receipts for the same importer used by live passes.

use std::{collections::BTreeMap, fmt};

use super::{CapabilityInput, Field, IniFile, Overrides, Value, import_pass};

#[derive(serde::Serialize)]
struct Source {
    path: String,
    section: String,
    field: String,
    value: String,
    line: usize,
}

fn sources<'a>(
    path: &'a str,
    section: &'a str,
    rows: &'a [CapabilityInput<'a>],
) -> impl Iterator<Item = Source> + 'a {
    rows.iter().map(move |row| Source {
        path: row.path.unwrap_or(path).to_owned(),
        section: row.inherited_from.unwrap_or(section).to_owned(),
        field: row.field.to_owned(),
        value: row.value.to_owned(),
        line: row.line,
    })
}

pub(super) enum Problem {
    InheritanceLimit,
    Conflict,
    Unknown,
    ReadOnly,
    Boolean,
    Capacity,
}

impl Problem {
    fn code(&self) -> &'static str {
        match self {
            Self::InheritanceLimit => "inheritance-work-limit",
            Self::Conflict => "same-layer-conflict",
            Self::Unknown => "unknown-capability",
            Self::ReadOnly => "read-only",
            Self::Boolean | Self::Capacity => "invalid-value",
        }
    }

    fn message(&self) -> String {
        match self {
            Self::InheritanceLimit => {
                "inherited assignments exceed the capability copy limit".into()
            }
            Self::Conflict => "conflicting assignments within one physical layer".into(),
            Self::Unknown => "unknown capability ID".into(),
            Self::ReadOnly => "read-only capability, cannot be set explicitly".into(),
            Self::Boolean => "expected yes/no, true/false, on/off or 1/0".into(),
            Self::Capacity => format!(
                "expected decimal or hexadecimal ($64 or 64h) in {}..={}",
                super::SHIELD_CAPACITY_MIN,
                super::SHIELD_CAPACITY_MAX
            ),
        }
    }
}

#[derive(serde::Serialize)]
pub(super) struct Diagnostic {
    id: String,
    code: &'static str,
    message: String,
    sources: Vec<Source>,
}

impl Diagnostic {
    pub(super) fn new(
        path: &str,
        field: Field<'_>,
        problem: Problem,
        rows: &[CapabilityInput<'_>],
    ) -> Self {
        Self {
            id: field.id().to_owned(),
            code: problem.code(),
            message: format!("{}: {}", field.name(), problem.message()),
            sources: sources(path, field.section(), rows).collect(),
        }
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}: {}", self.id, self.message)?;
        for source in &self.sources {
            write!(
                out,
                " ({}:{} [{}] {}={})",
                source.path, source.line, source.section, source.field, source.value
            )?;
        }
        Ok(())
    }
}

#[derive(serde::Serialize)]
struct Definition {
    id: String,
    section: String,
    field: String,
    value: Value,
    sources: Vec<Source>,
}

#[derive(Default)]
pub(super) struct Definitions(BTreeMap<(String, String), Definition>);

impl Definitions {
    pub(super) fn record(
        &mut self,
        path: &str,
        field: Field<'_>,
        value: Value,
        rows: &[CapabilityInput<'_>],
    ) {
        let key = (field.section().to_owned(), field.name().to_owned());
        let definition = self
            .0
            .entry(key)
            .or_insert_with_key(|(section, name)| Definition {
                id: field.id().to_owned(),
                section: section.clone(),
                field: name.clone(),
                value,
                sources: Vec::new(),
            });
        definition.value = value;
        definition
            .sources
            .extend(sources(path, field.section(), rows));
    }
}

/// Inspect complete INI text in actual processing order, lowest priority
/// first. The final line is part of the supplied text even without a newline.
/// As in live processing, the first rejected pass stops the stack. The result
/// then has diagnostics for that pass and no effective definitions.
pub fn inspect_layers(layers: &[(&str, &str)]) -> serde_json::Value {
    let mut report = Report::default();
    for &(path, text) in layers {
        if !report.add(path, &IniFile::from_str(text)) {
            break;
        }
    }
    report.finish()
}

/// Inspect already loaded layers, including the engine's include order,
/// byte-loader rules and inherited values. Supply each composed pass once.
/// Rejected stacks have no effective definitions, as in [`inspect_layers`].
pub fn inspect_ini_layers(layers: &[(&str, &IniFile)]) -> serde_json::Value {
    let mut report = Report::default();
    for &(path, ini) in layers {
        if !report.add(path, ini) {
            break;
        }
    }
    report.finish()
}

#[derive(Default)]
struct Report {
    shields: Option<crate::rules::phobos_shields::ShieldTypeCatalog>,
    overrides: Overrides,
    definitions: Definitions,
    diagnostics: Vec<Diagnostic>,
}

impl Report {
    fn add(&mut self, path: &str, pass: &IniFile) -> bool {
        if let Err(errors) = import_pass(
            pass,
            path,
            &mut self.shields,
            &mut self.overrides,
            Some(&mut self.definitions),
        ) {
            // A failed pass can already have registered names and recorded
            // individual assignments. They cannot authorize later layers or
            // make any prefix of a rejected stack look like a loaded game.
            self.diagnostics = errors;
            self.definitions = Definitions::default();
            return false;
        }
        true
    }

    fn finish(self) -> serde_json::Value {
        serde_json::json!({
            "valid": self.diagnostics.is_empty(),
            "definitions": self.definitions.0.into_values().collect::<Vec<_>>(),
            "diagnostics": self.diagnostics,
        })
    }
}
