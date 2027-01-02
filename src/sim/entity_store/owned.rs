//! Derived lists for an owner's stored objects. These do not represent
//! production counts or the live order of a house's buildings. In particular,
//! limbo, construction and selling do not change membership.

use super::{EntityCategory, EntityStore, GameEntity, InternedId, LookupMap, insert_sorted};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum List {
    Category(EntityCategory),
    BuildingType(InternedId),
}

type Key = (InternedId, List);

/// Exact type lists are limited to buildings. Mobile actors can change
/// type in place; a building changes type only by removal or replacement.
fn memberships(entity: &GameEntity) -> impl Iterator<Item = Key> {
    let owner = entity.owner();
    let category = entity.category();
    std::iter::once((owner, List::Category(category))).chain(
        (category == EntityCategory::Structure)
            .then(|| (owner, List::BuildingType(entity.type_ref()))),
    )
}

#[derive(Debug, Clone, Default)]
pub(super) struct Lists {
    /// Used only for lookup. Hash order never determines a query's order.
    ids: LookupMap<Key, Vec<u64>>,
}

impl Lists {
    pub(super) fn insert(&mut self, id: u64, entity: &GameEntity) {
        for key in memberships(entity) {
            insert_sorted(self.ids.entry(key).or_default(), id);
        }
    }

    pub(super) fn remove(&mut self, id: u64, entity: &GameEntity) {
        for key in memberships(entity) {
            if let Some(ids) = self.ids.get_mut(&key)
                && let Ok(index) = ids.binary_search(&id)
            {
                ids.remove(index);
                if ids.is_empty() {
                    self.ids.remove(&key);
                }
            }
        }
    }
}

impl EntityStore {
    /// Stored IDs of the owner's objects of this category, in stable ID order.
    pub(crate) fn owned_ids(&self, owner: InternedId, category: EntityCategory) -> &[u64] {
        self.owned_list(owner, List::Category(category))
    }

    /// Stored IDs of the owner's buildings of this exact type. The caller
    /// still checks eligibility, location, visibility and its own filters.
    pub(crate) fn owned_building_ids(&self, owner: InternedId, kind: InternedId) -> &[u64] {
        self.owned_list(owner, List::BuildingType(kind))
    }

    #[inline]
    fn owned_list(&self, owner: InternedId, list: List) -> &[u64] {
        let ids = self
            .cols
            .owned
            .ids
            .get(&(owner, list))
            .map_or(&[][..], Vec::as_slice);
        debug_assert!(
            !crate::sim::touch_log::live_read_check_enabled()
                || ids
                    .iter()
                    .copied()
                    .eq(self.stored().filter_map(|(id, entity)| {
                        let matches = match list {
                            List::Category(category) => entity.category() == category,
                            List::BuildingType(kind) => {
                                entity.category() == EntityCategory::Structure
                                    && entity.type_ref() == kind
                            }
                        };
                        (entity.owner() == owner && matches).then_some(id)
                    })),
            "owner index disagrees with the stored entities of {owner:?} for {list:?}"
        );
        ids
    }
}
