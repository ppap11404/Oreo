//! Compact source positions for physical entries and sparse duplicate evidence.
//! A section can become a capability provider through a later directive. The
//! position therefore travels with the selected value, even for unknown keys.
//! Neither source identity nor inheritance order is part of saved game data.

use std::collections::HashMap;
use std::sync::Arc;

use super::ini_value;

/// A boxed value and two indices occupy the same space as a String on 64-bit
/// targets. Zero marks a projection without a physical input position.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub(super) struct StoredIniValue {
    text: Box<str>,
    #[serde(skip)]
    source: u32,
    #[serde(skip)]
    line: u32,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<StoredIniValue>() == std::mem::size_of::<String>());

impl PartialEq for StoredIniValue {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
    }
}
impl Eq for StoredIniValue {}

impl StoredIniValue {
    pub(super) fn new(value: &str, source: u32, line: usize) -> Self {
        Self {
            text: value.into(),
            source,
            line: u32::try_from(line).unwrap_or(0),
        }
    }

    pub(super) fn as_str(&self) -> &str {
        &self.text
    }

    /// Appending another file's source table keeps its group order intact.
    pub(super) fn relocate(&mut self, offset: usize) {
        if self.source != 0 {
            self.source = u32::try_from(self.source as usize + offset).unwrap_or(0);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SourceKind {
    Physical,
    Header,
    Defaults,
}

/// Each copied branch has its own precedence. Its diagnostic path and
/// section still identify the physical assignment in the original parent.
#[derive(Debug, Clone)]
struct Origin {
    path: Option<Arc<str>>,
    inherited_from: Option<Arc<str>>,
    kind: SourceKind,
}

/// Group by target section once. Reading a shield must not walk every
/// inheritance in the file. Duplicate history is sparse even when a map
/// has many unrelated keys.
#[derive(Debug, Clone, Default)]
pub(super) struct ImportSources {
    origins: Vec<Origin>,
    sections: HashMap<Box<str>, Vec<ImportAssignment>>,
}

#[derive(Debug, Clone)]
struct ImportAssignment {
    source: u32,
    field: Box<str>,
    value: Box<str>,
    line: u32,
}

/// During one load a header can replace a value the same file already
/// wrote. The next explicit assignment to that field overrides the copy.
/// Unrelated headers and keys cannot mask conflicting physical duplicates.
pub(super) struct HeaderWrites {
    file: u32,
    overrides: HashMap<Box<str>, HashMap<LogicalKey, u32>>,
}

#[derive(Debug, Clone, Copy, Eq, Hash, PartialEq)]
enum LogicalKey {
    Capacity,
    Setting(crate::rules::capability::Capability),
}

impl LogicalKey {
    // Parent sections need not be declared yet. Keep the same key identity
    // when their entries are later copied into a registered section.
    fn parse(field: &str) -> Option<Self> {
        use crate::rules::capability::import::{SHIELD_CAPACITY, SHIELD_STRENGTH_ALIAS};
        if field.eq_ignore_ascii_case(SHIELD_CAPACITY)
            || field.eq_ignore_ascii_case(SHIELD_STRENGTH_ALIAS)
        {
            Some(Self::Capacity)
        } else {
            crate::rules::capability::Capability::parse(field).map(Self::Setting)
        }
    }
}

impl HeaderWrites {
    pub(super) fn new(sources: &mut ImportSources, path: Option<&str>) -> Self {
        Self {
            file: sources.physical(path),
            overrides: HashMap::new(),
        }
    }

    pub(super) fn copied(
        &mut self,
        sources: &mut ImportSources,
        section: &str,
        entries: &[(String, StoredIniValue)],
    ) {
        let mut fields = entries
            .iter()
            .filter_map(|(key, _)| LogicalKey::parse(key))
            .peekable();
        if fields.peek().is_none() {
            return;
        }
        let Some(next) = sources.origin(self.file).cloned() else {
            return;
        };
        sources.origins.push(next);
        let source = u32::try_from(sources.origins.len()).unwrap_or(0);
        let writes = self.overrides.entry(section.into()).or_default();
        for field in fields {
            writes.insert(field, source);
        }
    }

    pub(super) fn at(&self, section: &str, key: &str) -> u32 {
        self.overrides
            .get(section)
            .and_then(|fields| fields.get(&LogicalKey::parse(key)?).copied())
            .unwrap_or(self.file)
    }
}

impl ImportSources {
    pub(super) fn physical(&mut self, path: Option<&str>) -> u32 {
        self.origins.push(Origin {
            path: path.map(Into::into),
            inherited_from: None,
            kind: SourceKind::Physical,
        });
        u32::try_from(self.origins.len()).unwrap_or(0)
    }

    pub(super) fn script(&mut self) -> u32 {
        if self
            .origins
            .last()
            .is_some_and(|source| source.kind == SourceKind::Physical && source.path.is_none())
        {
            u32::try_from(self.origins.len()).unwrap_or(0)
        } else {
            self.physical(None)
        }
    }

    pub(super) fn set_include_path(&mut self, path: &str) {
        let path: Arc<str> = path.into();
        for origin in &mut self.origins {
            origin.path = Some(path.clone());
        }
    }

    fn origin(&self, id: u32) -> Option<&Origin> {
        self.origins.get(id.checked_sub(1)? as usize)
    }

    /// Physical writes and header copies interleave in application order.
    /// A header opens a new explicit layer only for fields it copied.
    /// The separate $Inherits pass fills gaps, preferring its first parent.
    fn rank(&self, id: u32) -> usize {
        let count = self.origins.len();
        match self.origin(id).map(|origin| origin.kind) {
            None => 0,
            Some(SourceKind::Defaults) => count + 1 - id as usize,
            Some(SourceKind::Physical | SourceKind::Header) => count + id as usize,
        }
    }

    pub(super) fn note(
        &mut self,
        source: u32,
        section: &str,
        field: &str,
        value: &str,
        line: usize,
    ) {
        if !ini_value::is_import_field(section, field) {
            return;
        }
        self.sections
            .entry(section.into())
            .or_default()
            .push(ImportAssignment {
                source,
                field: field.into(),
                value: value.into(),
                line: u32::try_from(line).unwrap_or(0),
            });
    }

    pub(super) fn inputs(
        &self,
        section: &str,
    ) -> impl Iterator<Item = ini_value::CapabilityInput<'_>> {
        self.sections
            .get(section)
            .into_iter()
            .flatten()
            .map(move |row| {
                let origin = self.origin(row.source);
                ini_value::CapabilityInput {
                    layer: self.rank(row.source),
                    path: origin.and_then(|o| o.path.as_deref()),
                    inherited_from: origin.and_then(|o| o.inherited_from.as_deref()),
                    field: &row.field,
                    value: &row.value,
                    line: row.line as usize,
                }
            })
    }

    fn copy_origin(&mut self, source: u32, parent: &str, kind: SourceKind) -> u32 {
        let original = self.origin(source);
        let path = original.and_then(|origin| origin.path.clone());
        let section = original
            .and_then(|origin| origin.inherited_from.clone())
            .unwrap_or_else(|| parent.into());
        self.origins.push(Origin {
            path,
            inherited_from: Some(section),
            kind,
        });
        u32::try_from(self.origins.len()).unwrap_or(0)
    }

    /// Rebase only effective copied values. Preserve each parent's internal
    /// order so a local alias outranks a grandparent, even if that grandparent
    /// came from a later include. Never copy superseded physical duplicates.
    pub(super) fn inherit(
        &mut self,
        parent: &str,
        child: &str,
        entries: &mut [(String, StoredIniValue)],
        kind: SourceKind,
    ) {
        let Some((_, first)) = entries.first() else {
            return;
        };
        if entries.iter().all(|(_, v)| v.source == first.source) {
            let id = self.copy_origin(first.source, parent, kind);
            for (_, v) in entries.iter_mut() {
                v.source = id;
            }
        } else {
            let mut groups = HashMap::new();
            for (_, value) in entries.iter() {
                groups.insert(value.source, 0u32);
            }
            let mut order: Vec<_> = groups.keys().copied().collect();
            order.sort_unstable_by_key(|id| self.rank(*id));
            if kind == SourceKind::Defaults {
                order.reverse();
            }
            for id in order {
                groups.insert(id, self.copy_origin(id, parent, kind));
            }
            for (_, value) in entries.iter_mut() {
                value.source = groups.get(&value.source).copied().unwrap_or(0);
            }
        }
        for (field, value) in entries {
            self.note(
                value.source,
                child,
                field,
                value.as_str(),
                value.line as usize,
            );
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn remove_field(&mut self, section: &str, key: &str) {
        if let Some(rows) = self.sections.get_mut(section) {
            rows.retain(|row| row.field.as_ref() != key)
        }
    }
}

impl super::IniFile {
    /// Each physical position points into its file's origin table. Remap
    /// sparse history and ordinary values by the same offset when merging.
    pub(super) fn append_sources(&mut self, patch: &Self, add_sections: bool) -> usize {
        let offset = self.import_sources.origins.len();
        self.import_sources
            .origins
            .extend(patch.import_sources.origins.iter().cloned());
        for (name, rows) in &patch.import_sources.sections {
            if add_sections || self.section(name).is_some() {
                self.import_sources
                    .sections
                    .entry(name.clone())
                    .or_default()
                    .extend(rows.iter().cloned().map(|mut row| {
                        if row.source != 0 {
                            row.source = u32::try_from(row.source as usize + offset).unwrap_or(0);
                        }
                        row
                    }));
            }
        }
        offset
    }
}
