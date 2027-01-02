//! Unit shields. A single owner commits absorption, forced breaks, recovery
//! and drain. The receiver consumes the residual packet exactly once.
//!
//! Pre-damage runs after the prone adjustment and before body armour.
//! Recovery runs in the object's early AI visit. Both can produce the
//! same read-only break notification, only after the transition commits.
//! Visual responses belong to the observing project.

use crate::rules::capability::Capability as Policy;
use crate::rules::phobos_shields::ShieldType;
use crate::rules::ruleset::RuleSet;
use crate::sim::combat::EntityDamageEvent;
use crate::sim::combat::damage::DefenceDivisors;
use crate::sim::entity_store::{EntitySlot, EntityStore};
use crate::sim::ext_modules::ModuleEvent;
use crate::sim::house_diplomacy::HouseAlliances;
use crate::sim::houses::Houses;
use crate::sim::intern::StringInterner;
use crate::sim::power_system::PowerStates;
use crate::sim::scenario_session::ScenarioSession;
use crate::sim::timer::CdTimer;
use vera20k_wasm_ext::triggers::ShieldBreakReason;

/// One `CDTimerClass` with the one bit [`CdTimer`] cannot carry: whether it was
/// ever started. A never-started timer is neither `Completed` nor `InProgress`;
/// a paused timer keeps its remaining frames and resumes.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub(crate) struct ShieldTimer {
    timer: CdTimer,
    started: bool,
}

impl ShieldTimer {
    fn start(&mut self, frame: i32, duration: i32) {
        self.timer.start(frame, duration);
        self.started = true;
    }

    fn stop(&mut self) {
        self.timer = CdTimer::default();
        self.started = false;
    }

    fn pause(&mut self, frame: i32) {
        if self.started {
            self.timer.pause(frame);
        }
    }

    fn resume_if_paused(&mut self, frame: i32) {
        if self.started && !timer_started(self.timer) {
            self.timer.resume(frame);
        }
    }

    fn has_started(self) -> bool {
        timer_started(self.timer)
    }

    fn completed(self, frame: i32) -> bool {
        self.has_started() && self.timer.expired(frame)
    }

    fn in_progress(self, frame: i32) -> bool {
        self.has_started() && !self.timer.expired(frame)
    }
}

/// The four `CDTimerClass` instances `ShieldClass` uses for recovery. The
/// timers are frame-anchored, so pausing stores the remaining frames and
/// resuming re-anchors, matching [`CdTimer`]'s native contract.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub(crate) struct ShieldTimers {
    pub(crate) self_healing_combat_restart: ShieldTimer,
    pub(crate) self_healing: ShieldTimer,
    pub(crate) respawn_combat_restart: ShieldTimer,
    pub(crate) respawn: ShieldTimer,
}

// Damage is staged against an immutable snapshot before commit. Share the
// immutable name across that short-lived clone and keep the wire field a string.
mod shield_name {
    use serde::{Deserialize, Deserializer, Serializer};
    use std::sync::Arc;

    pub(super) fn serialize<S: Serializer>(name: &str, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(name)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(reader: D) -> Result<Arc<str>, D::Error> {
        String::deserialize(reader).map(Arc::from)
    }
}

/// One object's shield. `type_name` is the bound `[ShieldTypes]` entry; a
/// shield whose entry disappeared from the catalog keeps no behaviour.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct ShieldState {
    #[serde(with = "shield_name")]
    type_name: std::sync::Arc<str>,
    hp: i32,
    online: bool,
    temporal: bool,
    self_healing_enabled: bool,
    /// `ShieldClass::LastBreakFrame`: retained state for the later
    /// `Shield.MinimumReplaceDelay`/idle-anim chain; the state hash reads it.
    last_break_frame: u32,
    timers: ShieldTimers,
}

impl ShieldState {
    /// `ShieldClass`'s constructor: `SetHP(InitialStrength.Get(Strength))`,
    /// `Online=true`, no timer started.
    pub(crate) fn new(type_name: &str, initial_strength: i32, strength: i32) -> Self {
        Self {
            type_name: type_name.into(),
            hp: initial_strength.min(strength),
            online: true,
            temporal: false,
            self_healing_enabled: true,
            last_break_frame: 0,
            timers: ShieldTimers::default(),
        }
    }

    /// Match the rules lookup's ASCII case fold without allocating or
    /// dropping frame anchors, online state or paused recovery timers.
    pub(crate) fn hash_state<H: std::hash::Hasher>(&self, h: &mut H) {
        use std::hash::Hash;
        let Self {
            type_name,
            hp,
            online,
            temporal,
            self_healing_enabled,
            last_break_frame,
            timers,
        } = self;
        (type_name.len() as u64).hash(h);
        for b in type_name.bytes() {
            h.write_u8(b.to_ascii_lowercase());
        }
        hp.hash(h);
        online.hash(h);
        temporal.hash(h);
        self_healing_enabled.hash(h);
        last_break_frame.hash(h);
        timers.hash(h);
    }

    pub fn type_name(&self) -> &str {
        &self.type_name
    }

    pub fn hp(&self) -> i32 {
        self.hp
    }

    pub fn is_active(&self) -> bool {
        self.hp > 0 && self.online
    }

    pub fn online(&self) -> bool {
        self.online
    }

    /// `ShieldClass::IsBrokenAndNonRespawning`: no points and no recovery.
    pub fn broken_non_respawning(&self, ty: &ShieldType) -> bool {
        self.hp <= 0 && !ty.can_respawn()
    }
}

/// `CDTimerClass::HasStarted`.
fn timer_started(timer: CdTimer) -> bool {
    timer.start_frame() != crate::sim::timer::PAUSED_START_FRAME
}

/// `Math::clamp(value, min, max)`: `value < min` first, then `value > max`.
/// Unlike `Ord::clamp`, a reversed min/max pair yields `min` instead of
/// panicking.
fn clamp_native(value: i32, min: i32, max: i32) -> i32 {
    if value < min {
        min
    } else if value > max {
        max
    } else {
        value
    }
}

/// `ShieldClass::GetArmorType`: inherit the techno armor when the shield type
/// asks for it and the type's name gates allow it, otherwise the shield type's
/// own armor.
pub(crate) fn shield_armor(
    rules: &RuleSet,
    ty: &ShieldType,
    object: Option<&crate::rules::object_type::ObjectType>,
) -> crate::rules::armor::ArmorId {
    if ty.inherit_armor_from_techno()
        && let Some(object) = object
    {
        let allowed = ty.inherit_armor_allowed().is_empty()
            || ty
                .inherit_armor_allowed()
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&object.id))
                && !ty
                    .inherit_armor_disallowed()
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&object.id));
        if allowed {
            return object.armor_id();
        }
    }
    rules.shield_armor_id(ty.armor())
}

/// `WarheadTypeExt::CanTargetHouse` (`src/Ext/WarheadType/Body.cpp:9..35`):
/// neutral, owner and ally/enemy gates in that native order. A null source
/// house passes, as native does. `HouseClass::IsNeutral` reads the house's
/// passive flag, which VERA stamps from `MultiplayPassive=`.
pub(crate) fn can_target_house(
    warhead: &crate::rules::warhead_type::WarheadType,
    source_house: Option<crate::sim::intern::InternedId>,
    target_owner: crate::sim::intern::InternedId,
    interner: &StringInterner,
    alliances: &HouseAlliances,
    houses: &Houses,
) -> bool {
    let Some(source) = source_house else {
        return true;
    };
    if !warhead.affects_neutral
        && houses
            .get(&target_owner)
            .is_some_and(|house| house.multiplay_passive())
    {
        return false;
    }
    let affects_allies = warhead.affects_allies;
    if warhead.affects_owner.unwrap_or(affects_allies) && target_owner == source {
        return true;
    }
    let allied = alliances.is_allied(interner, source, target_owner);
    if affects_allies && allied {
        return target_owner != source;
    }
    warhead.affects_enemies && !allied
}

/// The result of the shield's pre-damage stage: the damage that continues to
/// the native Techno receiver, or `None` when no shield owns this hit.
pub(crate) struct ShieldReceipt {
    pub(crate) remaining: i32,
    /// The shield took a post-clamp positive hit; Phobos `ShieldClass.cpp`
    /// 249..255 then exposes the `DecloakDamagedTargets` uncloak to the
    /// caller before the native receiver body runs.
    pub(crate) shield_damage_positive: bool,
    broken: Option<ShieldBreak>,
}

impl ShieldReceipt {
    pub(crate) fn break_event(&self, target: u64, source: Option<u64>) -> Option<ModuleEvent> {
        self.broken
            .as_ref()
            .map(|b| b.event(target, source, self.remaining))
    }
}

/// A transition, never a second damage instruction. Absorbed counts
/// points consumed from the shield, overflow is in pre-body packet units.
struct ShieldBreak {
    hp_before: i32,
    reason: ShieldBreakReason,
}

impl ShieldBreak {
    fn event(&self, target: u64, source: Option<u64>, remaining: i32) -> ModuleEvent {
        let absorbed = if matches!(self.reason, ShieldBreakReason::Damage) {
            self.hp_before
        } else {
            0
        };
        ModuleEvent::shield_broken(
            target,
            source,
            self.hp_before,
            absorbed,
            remaining.max(0),
            self.reason,
        )
    }
}

/// `ShieldClass::ReceiveDamage` (`0x701900+0x6`). `receiver_input` is the
/// value TechnoClass would otherwise receive (after InfantryClass's prone
/// adjustment); it replaces the event's raw damage on return.
pub(crate) fn pre_receive_damage(
    entities: &mut EntityStore,
    interner: &StringInterner,
    session: &ScenarioSession,
    alliances: &HouseAlliances,
    houses: &Houses,
    rules: &RuleSet,
    event: &EntityDamageEvent,
    receiver_input: i32,
    divisors: &DefenceDivisors,
) -> Option<ShieldReceipt> {
    let result = shield_stage(
        &*entities,
        interner,
        session,
        alliances,
        houses,
        rules,
        event,
        receiver_input,
        divisors,
    )?;
    let slot = &mut entities.get_mut(event.target_id)?.seldom.shield;
    if let Some(state) = slot.as_deref_mut() {
        *state = result.state;
    } else {
        *slot = Some(Box::new(result.state));
    }
    Some(result.receipt)
}

fn shield_stage(
    entities: &EntityStore,
    interner: &StringInterner,
    session: &ScenarioSession,
    alliances: &HouseAlliances,
    houses: &Houses,
    rules: &RuleSet,
    event: &EntityDamageEvent,
    receiver_input: i32,
    divisors: &DefenceDivisors,
) -> Option<ShieldStageResult> {
    // The installed hook sits inside `if (!args->IgnoreDefenses)`.
    if event.receiver_flags.ignore_defenses {
        return None;
    }
    let target = entities.get(event.target_id)?;
    let target_type = interner.object_type(target.type_ref(), rules)?;
    let warhead = interner.warhead_type(event.warhead_ref, rules)?;
    let frame = session.binary_frame() as i32;

    // A warhead replaces only a spent, non-respawning shield. The new
    // shield participates in this same damage packet, including zero HP loss.
    let mut current = target.shield().cloned();
    let mut broken = None;
    let effect = &warhead.shield;
    if (effect.break_active || effect.attach.is_some())
        && rules.allows(Policy::CombatShieldWarheads)
        && !target_type.immune
        && !target.invulnerability.as_ref().is_some_and(|invuln| {
            crate::sim::superweapon::invulnerability::is_invulnerable(
                Some(invuln),
                session.binary_frame(),
            )
        })
        && can_target_house(
            warhead,
            event
                .source_house
                .or_else(|| entities.get(event.attacker_id).map(|source| source.owner())),
            target.owner(),
            interner,
            alliances,
            houses,
        )
        && f64::from_bits(
            warhead
                .interaction(warhead_versus_armor(target, rules, warhead, target_type))
                .multiplier()
                .bits(),
        ) != 0.0
    {
        if let Some(name) = effect.attach.as_ref()
            && let Some(added) = rules.shield_type(name)
            && added.strength() > 0
            && current.as_ref().is_none_or(|old| {
                effect.replace_non_respawning
                    && rules
                        .shield_type(old.type_name())
                        .is_some_and(|ty| old.broken_non_respawning(ty))
            })
        {
            current = Some(ShieldState::new(
                name,
                added.initial_strength(),
                added.strength(),
            ));
        }
        if effect.break_active
            && let Some(old) = current.as_mut()
            && old.is_active()
            && effect.affects(old.type_name())
            && let Some(old_type) = rules.shield_type(old.type_name())
        {
            broken = break_shield(old, old_type, frame, ShieldBreakReason::Forced);
        }
    }
    let mut state = current?;
    let ty = rules.shield_type(state.type_name())?;
    let shield_was_active = state.is_active();

    // Keep ShieldClass::ReceiveDamage's early returns inside its body. The
    // enclosing hook applies the recovery policy once to the surviving packet.
    let mut shield_damage_positive = false;
    let shield_return = (|| {
        // `!health || Temporal || damage == 0` returns the damage unchanged.
        let mut remaining = receiver_input;
        if !shield_was_active || state.temporal || receiver_input == 0 {
            return remaining;
        }

        // `CanAffectInvulnerable`: an active curtain the warhead cannot penetrate
        // leaves the hit untouched (the stock IC gate owns it downstream). VERA
        // has no Ares `PenetratesIronCurtain` reader, so any active curtain blocks.
        let invulnerable = target.invulnerability.as_ref().is_some_and(|invuln| {
            crate::sim::superweapon::invulnerability::is_invulnerable(
                Some(invuln),
                session.binary_frame(),
            )
        });
        if invulnerable {
            return remaining;
        }
        // `CanBePenetrated`: a penetrating warhead passes straight through, and
        // the shield-type gate may remove types from penetration. A Psychedelic
        // warhead also penetrates unless the shield type is `ImmuneToBerserk`.
        if can_be_penetrated(&state, ty, warhead) {
            return remaining;
        }
        if target_type.immune {
            return remaining;
        }
        let type_immune = target_type.type_immune
            && entities.get(event.attacker_id).is_some_and(|source| {
                source.type_ref() == target.type_ref() && source.owner() == target.owner()
            });
        if type_immune {
            return remaining;
        }

        // Phobos ShieldClass.cpp:204..244 initializes both packet terms to
        // zero. House/Temporal gates skip their calculation, not the clamp.
        let source_house = event.source_house.or_else(|| {
            entities
                .get(event.attacker_id)
                .map(|attacker| attacker.owner())
        });
        let armor = shield_armor(rules, ty, Some(target_type));
        let arms_multiplier = warhead.interaction(armor).multiplier();
        let apply_armor_mult = ty.apply_armor_mult(rules.shield_globals.apply_armor_mult);

        let mut armor_multiplier = 1.0;
        let (shield_damage, health_damage) = if can_target_house(
            warhead,
            source_house,
            target.owner(),
            interner,
            alliances,
            houses,
        ) && !warhead.temporal
        {
            let n_damage = if receiver_input >= 0 {
                let mut n_damage = receiver_input;
                if apply_armor_mult {
                    armor_multiplier = divisor_multiplier(divisors);
                    // A zero multiplier's native divide is an infinity; its x86
                    // conversion is INT_MIN, and `Math::max(..., 0)` answers 0.
                    n_damage = if armor_multiplier == 0.0 {
                        0
                    } else {
                        ((f64::from(n_damage) / armor_multiplier) as i32).max(0)
                    };
                }
                crate::sim::combat::damage::kernel::apply_warhead_damage(
                    n_damage,
                    warhead.cell_spread_f64,
                    warhead.percent_at_max_f64,
                    arms_multiplier,
                    event.distance_leptons,
                    session.no_damage(),
                    rules.combat_damage.max_damage,
                )
            } else {
                // A negative verse or an extreme multiplier can return
                // i32::MIN from the signed damage kernel. Preserve the low
                // word (healing), never turn it into a lethal positive hit.
                crate::sim::combat::damage::kernel::apply_warhead_damage(
                    receiver_input.saturating_neg(),
                    warhead.cell_spread_f64,
                    warhead.percent_at_max_f64,
                    arms_multiplier,
                    event.distance_leptons,
                    session.no_damage(),
                    rules.combat_damage.max_damage,
                )
                .wrapping_neg()
            };
            // Phobos `ShieldClass::ReceiveDamage`, installed at `0x701900+0x6`:
            // src/New/Entity/ShieldClass.cpp (b90ab4b), applies these coefficients
            // after both signs of the damage kernel, including healing warheads.
            let affects = warhead.shield.affects(state.type_name());
            let absorb = if affects {
                warhead
                    .shield
                    .absorb_percent
                    .unwrap_or_else(|| ty.absorb_percent())
            } else {
                ty.absorb_percent()
            };
            let pass = if affects {
                warhead
                    .shield
                    .pass_percent
                    .unwrap_or_else(|| ty.pass_percent())
            } else {
                ty.pass_percent()
            };
            (
                (f64::from(n_damage) * absorb) as i32,
                (f64::from(receiver_input) * pass) as i32,
            )
        } else {
            (0, 0)
        };

        let original_shield_damage = shield_damage;
        let (min, max) = warhead.shield.damage_limits(ty);
        let shield_damage = clamp_native(shield_damage, min, max);

        if shield_damage > 0 {
            // `ShieldClass.cpp:249..255` gates the firer-visible response and
            // the `DecloakDamagedTargets` uncloak on this post-clamp value.
            shield_damage_positive = true;
            let residue = shield_damage - state.hp;
            if residue >= 0 {
                if ty.absorb_over_damage() {
                    remaining = health_damage;
                } else {
                    let verses = f64::from_bits(arms_multiplier.bits());
                    let raw_residue = (f64::from(original_shield_damage) - f64::from(state.hp))
                        * armor_multiplier
                        / verses;
                    let actual_residue = raw_residue.max(0.0) as i32;
                    remaining = actual_residue.saturating_add(health_damage);
                }
                broken = break_shield(&mut state, ty, frame, ShieldBreakReason::Damage);
            } else {
                state.hp = -residue;
                remaining = health_damage;
            }
        } else if shield_damage < 0 {
            let lost = ty.strength().wrapping_sub(state.hp);
            if lost == 0 {
                let mut result = receiver_input;
                let verses = f64::from_bits(
                    warhead
                        .interaction(target_type.armor_id())
                        .multiplier()
                        .bits(),
                );
                if f64::from(result) * verses > 0.0 {
                    result = 0;
                }
                remaining = result;
            } else {
                let remain_lost = lost.wrapping_add(shield_damage);
                if remain_lost < 0 {
                    state.hp = ty.strength();
                } else {
                    state.hp = state.hp.wrapping_sub(shield_damage);
                }
                remaining = 0;
            }
        } else {
            remaining = health_damage;
        }
        remaining
    })();

    // Phobos Hooks.ReceiveDamage.cpp:155..163 writes only nonnegative
    // shield returns into args->Damage; a negative return keeps the caller's
    // original healing packet for the ordinary receiver.
    let remaining = if shield_was_active && shield_return >= 0 {
        shield_return
    } else {
        receiver_input
    };
    let restart = restart_is_due(
        receiver_input,
        remaining,
        shield_was_active,
        warhead,
        restart_armor(rules, &state, ty, warhead, target_type),
    );
    if restart {
        restart_recovery_in_combat(&mut state, ty, frame);
    }
    Some(ShieldStageResult {
        state,
        receipt: ShieldReceipt {
            remaining,
            shield_damage_positive,
            broken,
        },
    })
}

/// `GeneralUtils::GetWarheadVersusArmor(WH, Techno, Type)` for the split
/// targeting check: the shield's armor while it is active and the warhead
/// cannot penetrate it, else the TechnoType's.
pub(crate) fn warhead_armor_for_target(
    interner: &StringInterner,
    rules: &crate::rules::ruleset::RuleSet,
    entity: &crate::sim::game_entity::GameEntity,
    warhead: &crate::rules::warhead_type::WarheadType,
) -> crate::rules::armor::ArmorId {
    let Some(object) = interner.object_type(entity.type_ref(), rules) else {
        return crate::rules::armor::ArmorId::NONE;
    };
    let Some(state) = entity.shield() else {
        return object.armor_id();
    };
    let Some(ty) = rules.shield_type(state.type_name()) else {
        return object.armor_id();
    };
    restart_armor(rules, state, ty, warhead, object)
}

/// Phobos `ShieldClass::CanBePenetrated`, used by the receive hook at
/// `0x701900+0x6`: Psychedelic selects ImmuneToBerserk before Shield.Penetrate.
/// Source: Phobos b90ab4bc, src/New/Entity/ShieldClass.cpp:379..394.
fn can_be_penetrated(
    state: &ShieldState,
    ty: &ShieldType,
    warhead: &crate::rules::warhead_type::WarheadType,
) -> bool {
    warhead
        .shield
        .penetrates(state.type_name(), ty, warhead.psychedelic)
}

/// `GeneralUtils::GetWarheadVersusArmor(WH, Techno, Type)`'s armor for a live
/// target: [`restart_armor`] when it carries a shield, else its type's armor.
pub(crate) fn warhead_versus_armor(
    target: &crate::sim::game_entity::GameEntity,
    rules: &RuleSet,
    warhead: &crate::rules::warhead_type::WarheadType,
    target_type: &crate::rules::object_type::ObjectType,
) -> crate::rules::armor::ArmorId {
    match target
        .shield()
        .and_then(|state| Some((state, rules.shield_type(state.type_name())?)))
    {
        Some((state, ty)) => restart_armor(rules, state, ty, warhead, target_type),
        None => target_type.armor_id(),
    }
}

/// `GeneralUtils::GetWarheadVersusArmor(WH, Techno, Type)`: the shield's own
/// armor while it is active and the warhead cannot penetrate it, else the
/// techno's.
fn restart_armor(
    rules: &RuleSet,
    state: &ShieldState,
    ty: &ShieldType,
    warhead: &crate::rules::warhead_type::WarheadType,
    target_type: &crate::rules::object_type::ObjectType,
) -> crate::rules::armor::ArmorId {
    if state.is_active() && !can_be_penetrated(state, ty, warhead) {
        shield_armor(rules, ty, Some(target_type))
    } else {
        target_type.armor_id()
    }
}

/// Phobos Hooks.ReceiveDamage.cpp:153..177 (b90ab4bc): an active shield's
/// nonnegative reduced return restarts both timers, including Psychedelic.
/// Independently, a positive non-Psychedelic packet restarts them when damage
/// was reduced or the effective Verses product reaches one point. Timer
/// restarts use the same frame/rate, so satisfying both branches is idempotent.
fn restart_is_due(
    receiver_input: i32,
    remaining: i32,
    shield_was_active: bool,
    warhead: &crate::rules::warhead_type::WarheadType,
    armor: crate::rules::armor::ArmorId,
) -> bool {
    if shield_was_active && remaining >= 0 && receiver_input > remaining {
        return true;
    }
    if receiver_input <= 0 || warhead.psychedelic {
        return false;
    }
    receiver_input.wrapping_sub(remaining) > 0 || {
        let verses = f64::from_bits(warhead.interaction(armor).multiplier().bits());
        verses * f64::from(receiver_input) >= 1.0
    }
}

/// The shield's receive-stage outcome: the state to write on commit and the
/// damage that continues to the native receiver.
struct ShieldStageResult {
    state: ShieldState,
    receipt: ShieldReceipt,
}

/// The techno armour multiplier `GetCurrentArmorMultiplier` reads for the
/// shield's own divide: house category float * `Techno+0x158` * STRONGER.
fn divisor_multiplier(divisors: &DefenceDivisors) -> f64 {
    let house = f64::from(f32::from_bits(divisors.house_type_armor.bits()));
    let unit = f64::from_bits(divisors.unit_armor.bits());
    let rank = divisors
        .rank_armor
        .map_or(1.0, |value| f64::from_bits(value.bits()));
    house * unit * rank
}

/// `ShieldClass::BreakShield`'s state part: clear points, start respawn when
/// configured, stop self-healing, remember the break frame.
fn break_shield(
    state: &mut ShieldState,
    ty: &ShieldType,
    frame: i32,
    reason: ShieldBreakReason,
) -> Option<ShieldBreak> {
    if state.hp <= 0 {
        return None;
    }
    let hp_before = state.hp;
    state.hp = 0;
    if ty.can_respawn() {
        state.timers.respawn.start(frame, ty.respawn_rate());
    }
    state.timers.self_healing.stop();
    state.last_break_frame = frame as u32;
    Some(ShieldBreak { hp_before, reason })
}

/// `SetRespawnRestartInCombat` / `SetSelfHealingRestartInCombat` together,
/// with no warhead-duration modifier active.
fn restart_recovery_in_combat(state: &mut ShieldState, ty: &ShieldType, frame: i32) {
    if ty.respawn_restart_in_combat() {
        let delay = ty.respawn_restart_in_combat_delay();
        if delay > 0 {
            state.timers.respawn_combat_restart.start(frame, delay);
            state.timers.respawn.stop();
        } else if state.hp <= 0 {
            let rate = ty.respawn_rate();
            if rate != 0 {
                state.timers.respawn.start(frame, rate);
            }
        }
    }
    if ty.self_healing_restart_in_combat() {
        let delay = ty.self_healing_restart_in_combat_delay();
        if delay > 0 {
            state.timers.self_healing_combat_restart.start(frame, delay);
            state.timers.self_healing.stop();
        } else if state.hp > 0 {
            let rate = ty.self_healing_rate();
            if rate != 0 {
                state.timers.self_healing.start(frame, rate);
            }
        }
    }
}

/// Phobos TemporalClass_AI (71A88D) -> TechnoExt::UpdateTemporal ->
/// ShieldClass::AI_Temporal. Pause the selected clock only on entry.
pub(crate) fn enter_temporal(
    substrate: &mut crate::sim::world::ObjectSubstrate,
    target: u64,
    frame: i32,
) {
    let Some(state) = substrate
        .entities
        .get_mut_if(target, |entity| {
            entity
                .seldom
                .shield
                .as_ref()
                .is_some_and(|shield| !shield.temporal)
        })
        .and_then(|entity| entity.seldom.shield.as_deref_mut())
    else {
        return;
    };
    state.temporal = true;
    if state.hp <= 0 {
        state.timers.respawn.pause(frame);
    } else {
        state.timers.self_healing.pause(frame);
    }
}

/// One `TechnoExt::OnEarlyUpdate -> ShieldClass::AI` visit, in the object's
/// own AI turn.
pub(crate) fn tick(
    entities: &mut EntityStore,
    interner: &StringInterner,
    power_states: &PowerStates,
    binary_frame: u32,
    slot: EntitySlot,
    rules: &RuleSet,
) -> Option<ModuleEvent> {
    let frame = binary_frame as i32;
    let entity = entities.get_slot(slot)?;
    let state = entity.shield()?;
    let id = entity.stable_id();
    if entity.lifecycle.in_limbo() || entity.chrono_warp_latch() {
        return None;
    }
    if entity.health.current() <= 0
        || !entity.lifecycle.object_alive()
        || entity.sinking.is_active()
    {
        // Losing the owner is not a break.
        entities.get_mut(id)?.seldom.shield = None;
        return None;
    }

    // A removed catalog entry stops recovery, but never prevents cleanup.
    let ty = rules.shield_type(state.type_name())?;
    let powered = ty.powered().then(|| {
        !entity.deactivated.is_offline()
            && crate::sim::power_system::is_building_powered(
                power_states.as_map(),
                rules,
                entity,
                interner,
            )
    });

    // All reads of the parent are done. Mutate the owned state in place
    // without allocating a fresh type name on every single AI visit.
    let state = entities.get_mut(id)?.seldom.shield.as_deref_mut()?;
    state.temporal = false;
    if let Some(active) = powered {
        state.online = active;
        if !active {
            if state.hp <= 0 {
                state.timers.respawn.pause(frame);
            } else {
                state.timers.self_healing.pause(frame);
            }
        }
    }
    if !state.online || !state.self_healing_enabled {
        return None;
    }

    // Resume the matching timer only. A never-started timer will be
    // initialized by the corresponding recovery routine.
    if state.hp <= 0 {
        state.timers.respawn.resume_if_paused(frame);
        respawn(state, ty, frame);
    } else {
        state.timers.self_healing.resume_if_paused(frame);
    }
    self_healing(state, ty, frame).map(|b| b.event(id, None, 0))
}

/// Positive amounts restore points. A negative amount can exhaust a
/// shield between hits, using the same transition and timer rules.
fn self_healing(state: &mut ShieldState, ty: &ShieldType, frame: i32) -> Option<ShieldBreak> {
    if state.hp <= 0 || state.timers.self_healing_combat_restart.in_progress(frame) {
        return None;
    }
    let rate = ty.self_healing_rate();
    if state.timers.self_healing_combat_restart.completed(frame) {
        state.timers.self_healing.start(frame, rate);
        state.timers.self_healing_combat_restart.stop();
    }

    let amount = ty.self_healing_points();
    if amount != 0 {
        if !state.timers.self_healing.has_started() && (state.hp < ty.strength() || amount < 0) {
            state.timers.self_healing.start(frame, rate);
        }
        if state.timers.self_healing.completed(frame) {
            let next = state.hp.saturating_add(amount);
            if next <= 0 {
                return break_shield(state, ty, frame, ShieldBreakReason::SelfDrain);
            }
            state.hp = next.min(ty.strength());
            if next > ty.strength() {
                state.timers.self_healing.stop();
            } else {
                state.timers.self_healing.start(frame, rate);
            }
        }
    }
    None
}

#[cfg(all(test, tests_sim_p_s))]
#[path = "shield_tests.rs"]
mod tests;

/// `ShieldClass::RespawnShield`.
fn respawn(state: &mut ShieldState, ty: &ShieldType, frame: i32) {
    if state.hp > 0 {
        return;
    }
    if state.timers.respawn_combat_restart.in_progress(frame) {
        return;
    }
    let rate = ty.respawn_rate();
    if state.timers.respawn_combat_restart.completed(frame) {
        state.timers.respawn.start(frame, rate);
        state.timers.respawn_combat_restart.stop();
    }
    let amount = ty.respawn_points();
    if amount > 0 {
        if !state.timers.respawn.has_started() {
            state.timers.respawn.start(frame, rate);
        }
        if state.timers.respawn.completed(frame) {
            state.timers.respawn.stop();
            state.hp = amount;
        }
    }
}
