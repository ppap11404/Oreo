//! Canonical combat projection. The structural Hash of a shield record also
//! carries HUD and animation data and is unsuitable for this fold.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};

use super::{Policy, RuleSet};
use crate::rules::phobos_shields::{ShieldType, ShieldWarheadRules};
use crate::util::state_hasher::StateHasher;

#[cfg(all(test, tests_rules_o_z))]
mod tests;

impl RuleSet {
    /// Shield combat definition, excluding source text and presentation.
    /// For comparing imports and attributing a mismatch. Match admission still
    /// uses the full simulation configuration, including its input identity.
    pub fn shield_definition_hash(&self) -> u64 {
        let mut h = StateHasher::new();
        self.allows(Policy::CombatShield).hash(&mut h);
        self.hash_active_shields(&mut h);
        h.finish()
    }

    pub(super) fn hash_active_shields(&self, h: &mut impl Hasher) {
        if !self.allows(Policy::CombatShield) || self.shield_types.is_empty() {
            return;
        }
        let mut types = BTreeMap::new();
        for (name, ty) in self.shield_types.entries() {
            // Match entry(): first registration wins even if that first type
            // has no capacity and cannot be equipped or attached.
            types.entry(name.to_ascii_uppercase()).or_insert(ty);
        }
        types.retain(|_, ty| ty.strength() > 0);
        if types.is_empty() {
            return;
        }

        b"combat.shield.definitions.v1".hash(h);
        let effects = self.allows(Policy::CombatShieldWarheads);
        effects.hash(h);
        types.len().hash(h);
        for (name, ty) in &types {
            name.hash(h);
            self.hash_shield_type(ty, h);
        }
        let mut bindings: Vec<_> = self
            .object_list
            .iter()
            .filter_map(|obj| {
                let name = obj.shield_type()?.to_ascii_uppercase();
                types
                    .contains_key(&name)
                    .then(|| (obj.category, obj.id.to_ascii_uppercase(), name))
            })
            .collect();
        bindings.sort_unstable();
        bindings.hash(h);

        // Only explicitly configured or psychedelic warheads can change the
        // response. Type filters are resolved against actual shield names, so
        // order, duplicate names and inactive overrides contribute no bytes.
        let default = ShieldWarheadRules::default();
        for (id, wh) in Self::by_upper_id(
            self.warhead_entries()
                .filter(|(_, wh)| wh.psychedelic || wh.shield != default),
        ) {
            let rules = &wh.shield;
            let attachment = rules
                .attach
                .as_ref()
                .filter(|_| effects)
                .map(|id| id.to_ascii_uppercase())
                .filter(|id| types.contains_key(id))
                .map(|id| (id, rules.replace_non_respawning));
            let mut changes = Vec::new();
            for (name, ty) in &types {
                let affects = rules.affects(name);
                let breaks = effects && rules.break_active && affects;
                let penetrates = rules.penetrates(name, ty, wh.psychedelic);
                let limits = rules.damage_limits(ty);
                let absorb = rules
                    .absorb_percent
                    .filter(|_| affects)
                    .unwrap_or_else(|| ty.absorb_percent());
                let pass = rules
                    .pass_percent
                    .filter(|_| affects)
                    .unwrap_or_else(|| ty.pass_percent());
                if breaks
                    || penetrates
                    || limits != (ty.received_damage_minimum(), ty.received_damage_maximum())
                    || scalar(absorb) != scalar(ty.absorb_percent())
                    || scalar(pass) != scalar(ty.pass_percent())
                {
                    changes.push((
                        name,
                        breaks,
                        penetrates,
                        limits,
                        scalar(absorb),
                        scalar(pass),
                    ));
                }
            }
            if attachment.is_some() || !changes.is_empty() {
                b"combat.shield.hit.v1".hash(h);
                (id, attachment, changes).hash(h);
            }
        }
        b"combat.shield.end.v1".hash(h);
    }

    fn hash_shield_type(&self, ty: &ShieldType, h: &mut impl Hasher) {
        ty.strength().hash(h);
        ty.initial_strength().min(ty.strength()).hash(h);
        self.shield_armor_id(ty.armor()).hash(h);
        ty.inherit_armor_from_techno().hash(h);
        if ty.inherit_armor_from_techno() {
            // An empty allow-list takes precedence in the armor resolver.
            let allowed = ty.inherit_armor_allowed();
            allowed.is_empty().hash(h);
            if !allowed.is_empty() {
                let mut ids: BTreeSet<_> = allowed.iter().map(|s| s.to_ascii_uppercase()).collect();
                for denied in ty.inherit_armor_disallowed() {
                    ids.remove(&denied.to_ascii_uppercase());
                }
                ids.hash(h);
            }
        }
        ty.apply_armor_mult(self.shield_globals.apply_armor_mult())
            .hash(h);
        ty.powered().hash(h);
        ty.absorb_over_damage().hash(h);
        ty.immune_to_berserk().hash(h);
        ty.immune_to_crit().hash(h);
        scalar(ty.absorb_percent()).hash(h);
        scalar(ty.pass_percent()).hash(h);
        ty.received_damage_minimum().hash(h);
        ty.received_damage_maximum().hash(h);

        // Restart timers can be armed even when the recovery amount is zero.
        // A nonpositive delay follows the same immediate-restart path.
        ty.can_respawn().hash(h);
        for (amount, rate, restart, delay) in [
            (
                ty.respawn_points(),
                ty.respawn_rate(),
                ty.respawn_restart_in_combat(),
                ty.respawn_restart_in_combat_delay(),
            ),
            (
                ty.self_healing_points(),
                ty.self_healing_rate(),
                ty.self_healing_restart_in_combat(),
                ty.self_healing_restart_in_combat_delay(),
            ),
        ] {
            amount.hash(h);
            rate.hash(h);
            restart.then_some(delay.max(0)).hash(h);
        }
    }
}

// The damage and recovery kernels treat both signed zeros alike.
fn scalar(value: f64) -> u64 {
    if value == 0.0 { 0 } else { value.to_bits() }
}
