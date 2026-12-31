//! Compact source positions for physical entries and sparse duplicate evidence.
//! A section can become a capability provider through a later directive. The
//! position therefore travels with the selected value, even for unknown keys.
//! Neither source identity nor inheritance order is part of saved game data.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::ini_value;
use crate::rules::capability::import::CAPABILITIES_SECTION;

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
enum SourceKind {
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
    assignments: u64,
    origins: Vec<Origin>,
    sections: HashMap<Box<str>, Vec<ImportAssignment>>,
    /// Only build an index for a section used in a copy. Appending another
    /// file or writing again in the same file leaves an unindexed tail.
    visible: HashMap<Box<str>, Visible>,
}

#[derive(Debug, Clone)]
struct ImportAssignment {
    /// Stable for every copy of this physical assignment, local to the
    /// imported document. Distinct duplicates have distinct receipts.
    receipt: u64,
    // The physical write layer survives every change in copy priority.
    // Section identity comes from Origin::inherited_from (or the parent).
    declaration: u32,
    source: u32,
    field: Arc<str>,
    value: Arc<str>,
    line: u32,
    limited: bool,
}

impl ImportAssignment {
    fn tracked(section: &str, field: &str) -> bool {
        // A template can later supply a setting to [Capabilities]. All
        // catalog ids are qualified. Skip the catalog lookup for plain keys.
        ini_value::is_import_field(section, field)
            || (field.contains('.') && LogicalKey::parse(field).is_some())
    }
}

/// Forward complete input layers. Replacing just the exact spelling of
/// an alias used to delete one side of an inherited conflict. Repeated
/// paths (including self-headers) keep one highest-precedence copy per
/// physical assignment. Preserve distinct duplicates within a layer.
#[derive(Debug, Clone, Default)]
struct Visible {
    through: usize,
    fields: HashSet<LogicalKey>,
    positions: HashMap<u64, usize>,
    repeated_receipt: bool,
    bytes: usize,
    capacity: Option<usize>,
    setting: Option<usize>,
}

impl Visible {
    fn update(&mut self, rows: &[ImportAssignment], origins: &[Origin]) {
        for (index, row) in rows.iter().enumerate().skip(self.through) {
            let Some(key) = LogicalKey::parse(&row.field) else {
                continue;
            };
            self.fields.insert(key);
            let witness = match key {
                LogicalKey::Capacity => &mut self.capacity,
                LogicalKey::Setting(_) => &mut self.setting,
            };
            if row.limited {
                *witness = Some(index);
                continue;
            }
            if witness.is_none_or(|i| !rows[i].limited) {
                *witness = Some(index);
            }
            match self.positions.entry(row.receipt) {
                std::collections::hash_map::Entry::Vacant(e) => {
                    e.insert(index);
                    self.bytes = self.bytes.saturating_add(row.field.len() + row.value.len());
                }
                std::collections::hash_map::Entry::Occupied(mut e) => {
                    self.repeated_receipt = true;
                    if rank(origins, rows[*e.get()].source) < rank(origins, row.source) {
                        e.insert(index);
                    }
                }
            }
        }
        self.through = rows.len();
    }
}

/// Own the selected rows before writing the destination. In particular,
/// [A]:[A] sees only assignments that preceded its header.
#[derive(Default)]
pub(super) struct Snapshot(Vec<ImportAssignment>);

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

    fn copied(&mut self, sources: &mut ImportSources, section: &str, inputs: &[ImportAssignment]) {
        let mut fields = inputs
            .iter()
            .filter_map(|row| LogicalKey::parse(&row.field))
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

/// Physical writes and header copies interleave in application order.
/// A header opens a new explicit layer only for fields it copied.
/// The separate $Inherits pass fills gaps, preferring its first parent.
fn rank(origins: &[Origin], id: u32) -> usize {
    let count = origins.len();
    let origin = id.checked_sub(1).and_then(|i| origins.get(i as usize));
    match origin.map(|origin| origin.kind) {
        None => 0,
        Some(SourceKind::Defaults) => count + 1 - id as usize,
        Some(SourceKind::Physical | SourceKind::Header) => count + id as usize,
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

    pub(super) fn note(
        &mut self,
        source: u32,
        section: &str,
        field: &str,
        value: &str,
        line: usize,
    ) {
        if !ImportAssignment::tracked(section, field) {
            return;
        }
        self.assignments += 1;
        self.sections
            .entry(section.into())
            .or_default()
            .push(ImportAssignment {
                receipt: self.assignments,
                declaration: source,
                source,
                field: field.into(),
                value: value.into(),
                line: u32::try_from(line).unwrap_or(0),
                limited: false,
            });
    }

    pub(super) fn inputs(
        &self,
        section: &str,
    ) -> impl Iterator<Item = ini_value::CapabilityInput<'_>> {
        let settings = section == CAPABILITIES_SECTION;
        self.sections
            .get(section)
            .into_iter()
            .flatten()
            // A known switch on an ordinary template is only a potential
            // input to [Capabilities], never a shield capacity.
            .filter(move |row| {
                settings || matches!(LogicalKey::parse(&row.field), Some(LogicalKey::Capacity))
            })
            .map(move |row| {
                let origin = self.origin(row.source);
                ini_value::CapabilityInput {
                    layer: rank(&self.origins, row.source),
                    inheritance_limited: row.limited,
                    path: origin.and_then(|o| o.path.as_deref()),
                    inherited_from: origin.and_then(|o| o.inherited_from.as_deref()),
                    field: &row.field,
                    value: &row.value,
                    line: row.line as usize,
                }
            })
    }

    fn index(&mut self, section: &str) {
        if let Some(rows) = self.sections.get(section)
            && self
                .visible
                .get(section)
                .is_none_or(|index| index.through != rows.len())
        {
            self.visible
                .entry(section.into())
                .or_default()
                .update(rows, &self.origins);
        }
    }

    /// Select the logical parent independently of the physical occurrence
    /// chosen by the native CRC lookup. A header copies all current fields.
    /// Defaults rank below explicit fields. Only the native value copy
    /// skips existing spellings. The receipt stream retains losing layers
    /// so equivalent aliases give the same validation and diagnostics.
    /// Charge before visiting the retained duplicates, even for a parent
    /// shared by many children. Only new input advances each index.
    pub(super) fn snapshot(
        &mut self,
        parent: &str,
        charged: &mut usize,
        budget: usize,
    ) -> Snapshot {
        self.index(parent);
        let Some((current, rows)) = self.visible.get(parent).zip(self.sections.get(parent)) else {
            return Snapshot::default();
        };
        let next = charged.saturating_add(current.bytes);
        let limited = next > budget;
        let mut inputs = Vec::new();
        if !limited {
            *charged = next;
            let mut indices: Vec<_> = current.positions.values().copied().collect();
            // Keep input order inside every layer, independent of hash order.
            indices.sort_unstable();
            inputs.extend(indices.into_iter().map(|i| rows[i].clone()));
            if current.repeated_receipt && inputs.len() > 1 {
                self.keep_declarations_together(parent, &mut inputs);
            }
        }
        // An unregistered section can be ordinary building data. Preserve
        // its native copy and defer rejection to the actual import scope.
        // The importer must never accept a partial set or an older CRC hit.
        for i in [current.capacity, current.setting].into_iter().flatten() {
            if limited || rows[i].limited {
                let mut witness = rows[i].clone();
                witness.limited = true;
                inputs.push(witness);
            }
        }
        Snapshot(inputs)
    }

    /// A template may be copied both before and after another alias was
    /// written in the same physical section. Selecting the highest copy of
    /// each receipt alone could then split a conflicting pair across layers.
    /// Keep every distinct receipt once, using the highest surviving copy of
    /// its original section, write layer and logical field. Independent
    /// settings, sections, files and explicit overrides keep their precedence.
    fn keep_declarations_together(&self, parent: &str, inputs: &mut [ImportAssignment]) {
        let key = |row: &ImportAssignment| {
            let section = self
                .origin(row.source)
                .and_then(|o| o.inherited_from.as_deref())
                .unwrap_or(parent);
            (row.declaration, section, LogicalKey::parse(&row.field))
        };
        let mut winners = HashMap::new();
        for row in inputs.iter() {
            let best = winners.entry(key(row)).or_insert(row.source);
            if rank(&self.origins, *best) < rank(&self.origins, row.source) {
                *best = row.source;
            }
        }
        for row in inputs {
            row.source = winners[&key(row)];
        }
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

    /// Native readers keep exactly the text and slots they would have copied.
    /// Rebase both views with the same source order. The importer's snapshot
    /// takes precedence over physical candidates for a known logical key.
    pub(super) fn inherit(
        &mut self,
        parent: &str,
        child: &str,
        entries: &mut [(String, StoredIniValue)],
        snapshot: Snapshot,
        header: Option<&mut HeaderWrites>,
    ) {
        let kind = if header.is_some() {
            SourceKind::Header
        } else {
            SourceKind::Defaults
        };
        let selected = self.visible.get(parent);
        let mut inputs = snapshot.0;
        for (field, value) in entries.iter() {
            if selected.is_some_and(|current| {
                LogicalKey::parse(field).is_some_and(|k| current.fields.contains(&k))
            }) || !ImportAssignment::tracked(child, field)
            {
                continue;
            }
            // Synthetic sections and unknown switches have no indexed row.
            self.assignments += 1;
            inputs.push(ImportAssignment {
                receipt: self.assignments,
                declaration: value.source,
                source: value.source,
                field: field.as_str().into(),
                value: value.as_str().into(),
                line: value.line,
                limited: false,
            });
        }
        let sources = entries
            .iter()
            .map(|(_, value)| value.source)
            .chain(inputs.iter().map(|row| row.source));
        let Some(first) = sources.clone().next() else {
            return;
        };
        if sources.clone().all(|source| source == first) {
            let id = self.copy_origin(first, parent, kind);
            for (_, v) in entries.iter_mut() {
                v.source = id;
            }
            for row in &mut inputs {
                row.source = id;
            }
        } else {
            let mut groups = HashMap::new();
            for source in sources {
                groups.insert(source, 0u32);
            }
            let mut order: Vec<_> = groups.keys().copied().collect();
            order.sort_unstable_by_key(|id| rank(&self.origins, *id));
            if kind == SourceKind::Defaults {
                order.reverse();
            }
            for id in order {
                groups.insert(id, self.copy_origin(id, parent, kind));
            }
            for (_, value) in entries.iter_mut() {
                value.source = groups.get(&value.source).copied().unwrap_or(0);
            }
            for row in &mut inputs {
                row.source = groups.get(&row.source).copied().unwrap_or(0);
            }
        }
        if let Some(layers) = header {
            layers.copied(self, child, &inputs);
        }
        if !inputs.is_empty() {
            self.sections
                .entry(child.into())
                .or_default()
                .extend(inputs);
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn remove_field(&mut self, section: &str, key: &str) {
        self.visible.remove(section);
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
        let receipt_offset = self.import_sources.assignments;
        self.import_sources.assignments += patch.import_sources.assignments;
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
                        row.receipt += receipt_offset;
                        if row.declaration != 0 {
                            row.declaration =
                                u32::try_from(row.declaration as usize + offset).unwrap_or(0);
                        }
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
