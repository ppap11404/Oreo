//! Off-map counts belong to actual registrations. The lifecycle flags can
//! change earlier than a discovery callback completes and cannot stand in
//! for the registration itself.

use super::*;
use crate::sim::entity_store::EntityStore;
use crate::sim::houses::Houses;

/// Remember the exact charge. A callback can reassign, retype or retire
/// the object before Reveal commits the new placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct Claim {
    owner: InternedId,
    category: EntityCategory,
    kind: InternedId,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) struct PlacementHistory {
    has_been_placed: bool,
}

impl PlacementHistory {
    pub(crate) fn has_been_placed(self) -> bool {
        self.has_been_placed
    }

    /// Keep the one-time placement flag separate from subsequent absences.
    /// Keep the common case implicit in the entity digest.
    pub(crate) fn is_ordinary(self) -> bool {
        self.has_been_placed
    }
}

/// Only the authored map reader changes this gate. Retirement is tracked
/// per object in the existing deferred deletion queue.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct OffMapTracking {
    enabled: bool,
    /// Only objects currently charged occupy a row. Iteration and hashing
    /// are in stable id order, regardless of the order of callbacks.
    claims: std::collections::BTreeMap<u64, Claim>,
}

impl Default for OffMapTracking {
    fn default() -> Self {
        Self {
            enabled: true,
            claims: Default::default(),
        }
    }
}

impl OffMapTracking {
    pub(crate) fn hash_state(&self, hasher: &mut impl std::hash::Hasher) {
        use std::hash::Hash;
        if !self.claims.is_empty() {
            b"off-map.claims.v1".hash(hasher);
            self.claims.hash(hasher);
        }
        if !self.enabled {
            b"off-map.tracking.disabled.v1".hash(hasher);
        }
    }
}

fn category_index(category: EntityCategory) -> usize {
    match category {
        EntityCategory::Unit => 0,
        EntityCategory::Infantry => 1,
        EntityCategory::Structure => 2,
        EntityCategory::Aircraft => 3,
    }
}

impl HouseTracking {
    pub(crate) fn count_owned_present_and_limboed(
        &self,
        category: EntityCategory,
        type_id: InternedId,
    ) -> i32 {
        self.active_count(category, type_id).wrapping_add(
            self.off_map_counts[category_index(category)]
                .get(&type_id)
                .copied()
                .unwrap_or(0),
        )
    }
}

impl Claim {
    fn add(self, houses: &mut Houses) -> Option<Self> {
        let counts = &mut houses
            .get_mut(&self.owner)?
            .tracking_mut(WRITE)
            .off_map_counts[category_index(self.category)];
        *counts.entry(self.kind).or_default() += 1;
        Some(self)
    }

    fn release(self, houses: &mut Houses) {
        let Some(house) = houses.get_mut(&self.owner) else {
            return;
        };
        let counts = &mut house.tracking_mut(WRITE).off_map_counts[category_index(self.category)];
        let Some(count) = counts.get_mut(&self.kind) else {
            debug_assert!(false, "missing off-map count for {self:?}");
            return;
        };
        debug_assert!(*count > 0);
        if *count <= 1 {
            counts.remove(&self.kind);
        } else {
            *count -= 1;
        }
    }
}

impl OffMapTracking {
    fn acquire(&mut self, id: u64, entity: &GameEntity, houses: &mut Houses) {
        if !entity.tracking_facts().counts_toward_limbo_tracking() {
            return;
        }
        if let std::collections::btree_map::Entry::Vacant(entry) = self.claims.entry(id) {
            let claim = Claim {
                owner: entity.owner(),
                category: entity.category(),
                kind: entity.type_ref(),
            };
            if let Some(actual) = claim.add(houses) {
                entry.insert(actual);
            }
        }
    }
}

pub(crate) fn begin_map_tracking(control: &mut OffMapTracking, houses: &mut Houses) {
    control.enabled = false;
    control.claims.clear();
    for house in houses.values_mut() {
        house.tracking_mut(WRITE).off_map_counts = Default::default();
    }
}

/// Seed concealed foot objects after reading the map. Authored buildings
/// that never entered the map have no registration.
pub(crate) fn finish_map_tracking(
    entities: &EntityStore,
    control: &mut OffMapTracking,
    houses: &mut Houses,
    active: bool,
) {
    control.enabled = active;
    if !active {
        return;
    }
    for (id, entity) in entities.iter_sorted() {
        if entity.category().is_foot() && entity.in_limbo() && entity.is_object_alive() {
            control.acquire(id, entity, houses);
        }
    }
}

pub(crate) fn commit_placement(
    entities: &mut EntityStore,
    control: &mut OffMapTracking,
    houses: &mut Houses,
    auto_death: bool,
    auto_death_objects: &mut crate::sim::auto_death::AutoDeathRoster,
    id: u64,
) {
    if let Some(entity) = entities.get_mut(id) {
        retire_off_map(control, houses, id);
        if auto_death && !entity.seldom.placement_history.has_been_placed {
            auto_death_objects.register(id);
        }
        entity.seldom.placement_history.has_been_placed = true;
    }
}

pub(crate) fn track_off_map(
    entities: &EntityStore,
    control: &mut OffMapTracking,
    houses: &mut Houses,
    id: u64,
) {
    if control.enabled
        && let Some(entity) = entities.get(id)
    {
        control.acquire(id, entity, houses);
    }
}

pub(crate) fn retire_off_map(control: &mut OffMapTracking, houses: &mut Houses, id: u64) {
    if let Some(claim) = control.claims.remove(&id) {
        claim.release(houses);
    }
}

pub(crate) fn transfer_off_map(
    entities: &EntityStore,
    control: &mut OffMapTracking,
    houses: &mut Houses,
    id: u64,
    new_owner: InternedId,
) {
    let Some(entity) = entities.get(id) else {
        return;
    };
    if let Some(&claim) = control.claims.get(&id)
        && claim.owner != new_owner
    {
        claim.release(houses);
        let transfer = Claim {
            owner: new_owner,
            ..claim
        };
        if let Some(actual) = transfer.add(houses) {
            control.claims.insert(id, actual);
        } else {
            control.claims.remove(&id);
        }
    }
    if entity.category().is_foot() {
        let old_owner = entity.owner();
        houses.request_house_tech_tree_recheck(old_owner);
        houses.request_house_tech_tree_recheck(new_owner);
    }
}
