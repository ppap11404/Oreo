//! Per-(house, category) factories and their deterministic registry: the
//! authoritative production state.
//!
//! This module owns production charging and the queue-of-record: a build
//! starts owing its house's Cost_Of without a money check, `step_all` steps
//! each build once per rate and charges `balance/steps_left` per step, a
//! shortfall rewinds the step onto on-hold, a user hold sets suspension across
//! rate refreshes until same-type Resume, and an abandoned build reports the Balance
//! it still owed for the lifecycle owner's refund. State here is serialized
//! and folded into the lockstep hash.
//!
//! Determinism: `BTreeMap<(InternedId, ProductionCategory), Factory>` (both key
//! components derive `Ord`) gives sorted iteration for replay/lockstep; no
//! `HashMap`, no fixed-size player array, no `1<<idx` bitmask — satisfies the
//! 30-player scale target. No RNG. Charges are integer math; `time_to_build`
//! reproduces gamemd's x87 arithmetic through `util::native_x87`.
//!
//! Depends on: `sim/intern`, `sim/production/production_types` (ProductionCategory,
//! BuildQueueState), `sim/economy` (the house wallet), `rules` (type cost and
//! build-time factors), and `sim/world::Simulation` (read-only) for the inputs.
//! NEVER on render/ui/audio/net (sim invariant #1).

use crate::rules::capability::Capability as Policy;
mod state;
pub use state::ProductionState;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::hash::{Hash, Hasher};

use crate::rules::object_type::{BuildCategory, FactoryType, ObjectType};
use crate::rules::ruleset::RuleSet;
use crate::sim::economy::Economy;
use crate::sim::entity_store::EntityStore;
use crate::sim::house_tracking::FactorySlot;
use crate::sim::intern::InternedId;
use crate::sim::intern::StringInterner;
use crate::sim::power_system::PowerStates;
use crate::sim::production::production_tech::production_category_for_object;
use crate::sim::production::production_types::ProductionCategory;
use crate::sim::timer::CdTimer;
use crate::sim::world::entity_object_type;
use crate::util::native_x87::{NativeF32Bits, NativeF64Bits};

/// Build completes at exactly this many progress steps (the engine's step count).
pub const PRODUCTION_STEPS: u16 = 54;
/// Per-step frame-rate clamp (the engine clamps `total/54` into `[1, 255]`).
pub const STEP_RATE_MIN: u16 = 1;
pub const STEP_RATE_MAX: u16 = 255;

/// The object a factory holds from start through delivery. Active-retail
/// `FactoryClass::StartProduction @ 0x004C9C70` calls the type's create-instance
/// virtual immediately and stores that constructed Techno at `Factory+0x58`.
/// Therefore every live active build has one limbo `entity_id` from production
/// start; completion, delivery retries, and cancellation operate on that same
/// identity rather than constructing at completion.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "SavedPendingObject", into = "SavedPendingObject")]
pub struct PendingObject {
    pub type_id: InternedId,
    pub entity_id: Option<u64>,
    /// Local completion notification belongs to the held object, not to each
    /// delivery attempt. A refused Unlimbo keeps this serialized latch; the next
    /// promoted object starts clear. Delivered score/history has its own owner.
    pub completion_accounted: bool,
    /// The commander places only products it ordered. A module uses the
    /// same house queue and may claim or release production mid-build.
    pub(in crate::sim) commander_order: bool,
}

/// Older saves stored the completion bool in one byte. Its low bit keeps
/// that meaning. The next bit records who will deliver this product.
#[derive(serde::Serialize, serde::Deserialize)]
struct SavedPendingObject {
    type_id: InternedId,
    entity_id: Option<u64>,
    delivery_flags: u8,
}

impl From<PendingObject> for SavedPendingObject {
    fn from(object: PendingObject) -> Self {
        Self {
            type_id: object.type_id,
            entity_id: object.entity_id,
            delivery_flags: u8::from(object.completion_accounted)
                | (u8::from(object.commander_order) << 1),
        }
    }
}

impl TryFrom<SavedPendingObject> for PendingObject {
    type Error = &'static str;

    fn try_from(saved: SavedPendingObject) -> Result<Self, Self::Error> {
        if saved.delivery_flags > 3 {
            return Err("invalid factory product delivery flags");
        }
        Ok(Self {
            type_id: saved.type_id,
            entity_id: saved.entity_id,
            completion_accounted: saved.delivery_flags & 1 != 0,
            commander_order: saved.delivery_flags & 2 != 0,
        })
    }
}

/// One queued (not-yet-active) build waiting behind the active object — the
/// queue-of-record element: the type and its enqueue stamp. State, progress and
/// balance belong only to the active build (the `Factory` head fields).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct QueueEntry {
    pub type_id: InternedId,
    /// The monotonic temporal stamp minted at enqueue (`next_enqueue_order`).
    pub enqueue_order: u64,
}

/// One authoritative production state machine per (house, category), owned by
/// `FactoryRegistry`. The factory retains its unpaid obligation; Economy owns cash.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Factory {
    owner: InternedId,
    category: ProductionCategory,
    /// `0..=54`; completion at `PRODUCTION_STEPS`.
    progress: u16,
    /// Frames per step, `clamp(Time_To_Build / 54, 1, 255)` (Factory `+0x38`);
    /// `0` before the build starts and after Suspend/completion, until the
    /// House's rate-only reassessment may rewrite it independently of +70.
    step_rate_frames: u16,
    /// The step timer (Factory `+0x2C`), anchored to the native frame: a step
    /// comes once `step_rate_frames` frames have passed since the last one.
    step_timer: CdTimer,
    /// Remaining cost still owed (Factory `+0x60`), charged down per step:
    /// StartProduction seeds it with the type's Cost_Of for the owner
    /// (`0x004C9DE1..0x004C9DEA`).
    balance: i32,
    /// Factory `+0x58`. `FactoryClass::SetObject @ 0x004C9E10` has no caller
    /// or data reference in gamemd (only YRpp names it), so nothing outside
    /// StartProduction stores a held object and it has no port.
    object: Option<PendingObject>,
    /// The last step could not be afforded (Factory `+0x5C`); the step was
    /// rewound and the next one retries at the same rate.
    on_hold: bool,
    /// Factory `+0x70`, shared by Suspend4C9E60 and completion4C9C06.
    /// The rate-only House power pass4CA6E0 preserves this authority even
    /// when it restores a nonzero rate on a user-held or completed factory.
    /// Native evidence: tools/sidebar_oracle/factory_hold_resume.md.
    suspended: bool,
    /// Factory+71: blocks House50927C's automatic recovery while +70 is set.
    /// Constructor4C98F7 and affordable Resume4C9F6C set it; accepted
    /// Suspend4C9E71 writes its argument. It is not a second pause flag.
    /// Only this owner mutates it; save/hash retain the distinction.
    auto_resume_blocked: bool,
    /// FIFO queue-of-record waiting behind the active object (Factory `+0x40`).
    queue: VecDeque<QueueEntry>,
    /// The factory's construction order: gamemd appends each new FactoryClass
    /// to the global Factories vector (ctor `0x004C9974..0x004C9989`), and
    /// `LogicClass` runs `FactoryClass::AI` in that order (`0x0055B66A..`).
    /// Set from the build's enqueue stamp when the factory is created. A
    /// promotion or NULL-product rearm keeps this identity and charge order:
    /// original Begin4FA350 reuses the live Factory after PointerExpired.
    /// Source: cameo_order.md, same-category rearm history.
    insertion_seq: u64,
    /// Factory+5D. StartProduction/Abandon/CompletedProduction and an actual
    /// stage advance set this; StripAI consumes it through4C9C60, even when
    /// the object is unfinished. Completion accounting and +71 are separate.
    /// Native: basic-factory-output-event-admission-research (active gamemd).
    #[serde(default)]
    changed: bool,
}

impl Default for Factory {
    fn default() -> Self {
        Self {
            owner: Default::default(),
            category: Default::default(),
            progress: 0,
            step_rate_frames: 0,
            step_timer: Default::default(),
            balance: 0,
            object: None,
            on_hold: false,
            suspended: false,
            auto_resume_blocked: true,
            queue: Default::default(),
            insertion_seq: 0,
            changed: false,
        }
    }
}

impl Factory {
    /// The owning house (Factory `+0x6C`).
    pub fn owner(&self) -> InternedId {
        self.owner
    }

    pub fn category(&self) -> ProductionCategory {
        self.category
    }

    pub fn progress(&self) -> u16 {
        self.progress
    }

    pub fn step_rate_frames(&self) -> u16 {
        self.step_rate_frames
    }

    pub fn step_timer(&self) -> &CdTimer {
        &self.step_timer
    }

    pub fn balance(&self) -> i32 {
        self.balance
    }

    pub fn object(&self) -> Option<&PendingObject> {
        self.object.as_ref()
    }

    /// `FactoryClass::IsWaitingForFunds @ 0x004C9C50` (+5C), read by
    /// StripAI6A8F99 to stop the cameo's predicted clock.
    pub fn on_hold(&self) -> bool {
        self.on_hold
    }

    pub fn suspended(&self) -> bool {
        self.suspended
    }

    pub fn queue(&self) -> &VecDeque<QueueEntry> {
        &self.queue
    }

    pub fn insertion_seq(&self) -> u64 {
        self.insertion_seq
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_owner_for_test(&mut self, value: InternedId) {
        self.owner = value;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_category_for_test(&mut self, value: ProductionCategory) {
        self.category = value;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_object_for_test(&mut self, value: Option<PendingObject>) {
        self.object = value;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_balance_for_test(&mut self, value: i32) {
        self.balance = value;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_on_hold_for_test(&mut self, value: bool) {
        self.on_hold = value;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_progress_for_test(&mut self, value: u16) {
        self.progress = value;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_step_rate_frames_for_test(&mut self, value: u16) {
        self.step_rate_frames = value;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_step_timer_for_test(&mut self, value: CdTimer) {
        self.step_timer = value;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_suspended_for_test(&mut self, value: bool) {
        self.suspended = value;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn object_mut_for_test(&mut self) -> &mut Option<PendingObject> {
        &mut self.object
    }

    /// The world chooses registry holder order;
    /// this owner folds shared Factory state. Strip HasChanged4C9C60 and its
    /// completion notification are process-local, just like current_house;
    /// visiting different local sidebars must not change a shared state hash.
    pub(crate) fn hash_state(&self, hasher: &mut impl Hasher) {
        self.owner.hash(hasher);
        (self.category as u8).hash(hasher);
        self.insertion_seq.hash(hasher);
        self.progress.hash(hasher);
        self.step_rate_frames.hash(hasher);
        self.step_timer.start_frame().hash(hasher);
        self.step_timer.duration().hash(hasher);
        self.balance.hash(hasher);
        match &self.object {
            Some(object) => {
                1u8.hash(hasher);
                object.type_id.hash(hasher);
                if object.commander_order {
                    b"commander-order".hash(hasher);
                }
                match object.entity_id {
                    Some(entity) => {
                        1u8.hash(hasher);
                        entity.hash(hasher);
                    }
                    None => 0u8.hash(hasher),
                }
            }
            None => 0u8.hash(hasher),
        }
        self.on_hold.hash(hasher);
        self.suspended.hash(hasher);
        self.auto_resume_blocked.hash(hasher);
        (self.queue.len() as u64).hash(hasher);
        for entry in &self.queue {
            entry.type_id.hash(hasher);
            entry.enqueue_order.hash(hasher);
        }
    }

    /// One read-only projection for House and Building holders. All queue,
    /// sidebar and input consumers share FactoryView's native running test.
    pub(super) fn view(&self) -> FactoryView<'_> {
        FactoryView {
            construction_order: self.insertion_seq,
            step_rate_frames: self.step_rate_frames,
            progress: self.progress,
            on_hold: self.on_hold,
            suspended: self.suspended,
            object: self.object.as_ref(),
            queue: &self.queue,
        }
    }

    /// The step rate for a build of `time_to_build` frames: `clamp(total / 54,
    /// 1, 255)`, the division truncating. The build start
    /// `FactoryClass::ResumeProduction @ 0x004C9EA0`
    /// computes it at `0x004C9EEF..0x004C9F28`; the house power pass
    /// (`0x004CA6E0`, from `0x00508D88`) rewrites only this rate.
    fn set_rate(&mut self, time_to_build: i32) {
        self.step_rate_frames = build_step_rate(time_to_build);
    }

    /// FactoryResume4C9EA0 for represented Techno-held builds. Admission
    /// precedes every write. An admitted resume clears +70 and restarts its
    /// interval BEFORE checking AvailableMoney. A short wallet returns false
    /// with those effects and the previous +71 intact. Only affordability
    /// sets +71 and permits the held-start re-suspension4C9F74..4C9F99.
    /// Special non-Techno Factory+68 products are not represented here.
    fn resume(
        &mut self,
        time_to_build: i32,
        frame: u32,
        held_start: bool,
        available_money: i32,
    ) -> bool {
        if self.object.is_none() || !self.suspended || self.progress == PRODUCTION_STEPS {
            return false;
        }
        self.suspended = false;
        self.set_rate(time_to_build);
        self.step_timer = CdTimer::started(frame as i32, i32::from(self.step_rate_frames));
        // The represented held-Techno guard above excludes stage54;
        // native4C9F3E..4C9F4D divides by the current remaining stages.
        let charge = self.balance / (i32::from(PRODUCTION_STEPS) - i32::from(self.progress));
        if available_money < charge {
            return false;
        }
        self.auto_resume_blocked = true;
        if held_start {
            self.suspend(true, frame);
        }
        true
    }

    /// `FactoryClass::Suspend @ 0x004C9E60`: refused when
    /// the factory is already stopped (`+0x70`, which completion sets too);
    /// otherwise the rate clears and the step timer restarts empty at `frame`.
    /// The progress, balance and a cash stall are kept.
    fn suspend(&mut self, user: bool, frame: u32) -> bool {
        if self.suspended {
            return false;
        }
        self.auto_resume_blocked = user;
        self.suspended = true;
        self.step_rate_frames = 0;
        self.step_timer = CdTimer::started(frame as i32, 0);
        true
    }

    /// Advance one step against the supplied economy (C2/C3/C4/C12/C15).
    /// Production borrows the house wallet; conservation tests supply a fixture.
    ///
    /// One step per call. The step:
    ///   * increments `progress` first, then reads stepsLeft = 54 - progress;
    ///   * charges `balance / stepsLeft` (the `stepsLeft == 1` step at value 53 thus
    ///     charges `balance/1` = the whole remaining balance; the final
    ///     `stepsLeft == 0` step at value 54 skips the divide (div-by-zero guard) and
    ///     charges 0 — conservation depends on the `/1` step, not the guard step);
    ///   * on a shortfall: rewinds the step, sets `on_hold`, spends nothing;
    ///   * on reaching 54: suspends with the object STILL attached and balance 0
    ///     (delivery, a later slice, clears the object and advances the queue).
    pub fn advance_one_step(&mut self, economy: &mut Economy) -> StepOutcome {
        // ARMED GATE: not stepping this call -> Idle. No object, or suspended
        // (complete-held / paused), or a latched on_hold.
        if self.object.is_none() || self.suspended || self.on_hold {
            return StepOutcome::Idle;
        }
        // Defensive: a settled factory is suspended (caught above); guard anyway.
        if self.progress >= PRODUCTION_STEPS {
            return StepOutcome::Idle;
        }

        // Take one tentative step; the charge reads stepsLeft = 54 - the NEW value.
        self.progress += 1;
        //4C9B9F precedes the credit gate: even a rewound shortfall changes it.
        self.changed = true;
        let steps_left = PRODUCTION_STEPS - self.progress; // 54 - new progress

        // Per-step charge, signed-truncate toward zero (= floor for a non-negative
        // balance). The final step (steps_left == 0) skips the divide (div-by-zero
        // guard) and charges 0; the balance is already drained on the steps_left == 1
        // step (value 53, charge = balance/1).
        let charge = if steps_left == 0 {
            self.balance // 0 here: the balance was drained on the steps_left==1 step
        } else {
            self.balance / (steps_left as i32)
        };

        // The house's Available_Money (`0x004C9BDE`) against the charge: an
        // exactly affordable charge proceeds; a stall spends nothing.
        if economy.available_money() < charge {
            self.progress -= 1; // rewind the tentative step (net-zero advance)
            self.on_hold = true; // UI "On Hold"
            return StepOutcome::Stalled; // nothing spent, balance unchanged
        }

        // Spend_Money(charge) (`0x004C9BF5`), and the balance drops by the same.
        self.on_hold = false; // a successful step clears a prior hold
        economy.spend_money(charge);
        self.balance -= charge; // charge <= balance always (stepsLeft >= 1) -> no underflow

        // Completion settlement on reaching 54. The steps_left==1 charge already
        // zeroed the balance, so there is NO second charge here (the engine's
        // completion spend runs as spend(0); charging the remainder twice double-spends).
        if self.progress >= PRODUCTION_STEPS {
            debug_assert_eq!(
                self.balance, 0,
                "the steps_left==1 step must have zeroed the balance"
            );
            self.balance = 0; // idempotent; the contract value
            self.suspended = true; // complete-but-not-delivered
            // `object` STAYS Some(..); delivery (a later slice) clears it + advances the queue.
            return StepOutcome::Completed;
        }

        StepOutcome::Stepped
    }

    /// `FactoryClass::AbandonProduction @ 0x004C9FF0`: the active object goes
    /// whether or not it is finished (`0x004CA0FC`) and the factory is left
    /// idle with its queue intact. Its refund, `Cost_Of(owner) - Balance` at
    /// cancel time (`0x004CA037..0x004CA046`), needs the owner's live cost, so
    /// the returned object carries the Balance for the lifecycle owner to
    /// credit. `None` without an active object.
    fn pending_abandonment(&self) -> Option<AbandonedObject> {
        let object = self.object.as_ref()?;
        Some(AbandonedObject {
            type_id: object.type_id,
            balance: self.balance,
            entity_id: object.entity_id,
        })
    }

    ///4CA053..4CA07E follows the refund. Keep held identity visible through
    /// the destructor; PointerExpired/4CA0FF clears it afterward. Native+71
    /// automatic-recovery latch+71 and cash-stall+5C are untouched.
    /// NULL held performs no reset.
    fn abandon_production(&mut self, frame: u32) -> Option<AbandonedObject> {
        let abandoned = self.pending_abandonment()?;
        self.balance = 0;
        self.step_rate_frames = 0;
        self.step_timer.start(frame as i32, 0);
        self.progress = 0;
        self.suspended = true;
        self.changed = true;
        Some(abandoned)
    }

    /// Queue-pop kernel of StartNextQueued4CA5A0. The caller must pass the
    /// popped type through HouseBeginProduction(force=1) before constructing
    /// anything (4CA60A). Rejection consumes the entry without a new object,
    /// timer, balance, identity or RNG draw. StartNext never deletes Factory.
    pub(crate) fn start_next_queued(&mut self) -> Option<InternedId> {
        if self.object.is_some() || (self.step_rate_frames != 0 && !self.suspended) {
            return None;
        }
        self.queue.pop_front().map(|entry| entry.type_id)
    }
}

/// The inputs `TechnoClass::Time_To_Build @ 0x006F47A0` reads, as the native
/// fields hold them. The caller resolves them for the object under
/// construction; the port is a pure function of these values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeToBuildInputs {
    /// The type's `Cost=` (TechnoType `+0x610`).
    pub cost: i32,
    /// `[General] BuildSpeed=` (Rules `+0x1748`).
    pub build_speed: NativeF64Bits,
    /// The owner's country `BuildTime*Mult=` for the type's class
    /// (`HouseClass @ 0x0050C0A0`).
    pub country_multiplier: NativeF32Bits,
    /// The type's `BuildTimeMultiplier=` (TechnoType `+0x608`).
    pub build_time_multiplier: NativeF32Bits,
    /// The owner's power output and drain (House `+0x53A4`, `+0x53A8`).
    pub power_output: i32,
    pub power_drain: i32,
    /// `[General] LowPowerPenaltyModifier=`, `MinLowPowerProductionSpeed=` and
    /// `MaxLowPowerProductionSpeed=` (Rules `+0x578`, `+0x570`, `+0x574`).
    pub low_power_penalty: NativeF32Bits,
    pub min_low_power_speed: NativeF32Bits,
    pub max_low_power_speed: NativeF32Bits,
    /// The owner's factory count for the object's class (`0x00500910`).
    pub factory_count: i32,
    /// `[General] MultipleFactory=` (Rules `+0x57C`).
    pub multiple_factory: NativeF32Bits,
    /// A wall building (BuildingType `+0x1571`), and
    /// `[General] WallBuildSpeedCoefficient=` (Rules `+0x758`).
    pub wall: bool,
    pub wall_coefficient: NativeF64Bits,
}

/// `0.9` at `0x007F4E80`: 900 frames per minute at 15 fps over 1000 credits,
/// so `BuildSpeed=` is the minutes a 1000-credit object takes.
const BUILD_TIME_SCALE: NativeF64Bits = NativeF64Bits::from_bits(0x3FEC_CCCC_CCCC_CCCD);
/// `0.01f` at `0x007F4E34`: the low-power speed when it would be zero.
const LOW_POWER_SPEED_FLOOR: NativeF32Bits = NativeF32Bits::from_bits(0x3C23_D70A);

/// `TechnoTypeClass::Time_To_Build @ 0x00711EE0`, virtual +0x88:
/// Cost x BuildSpeed x 0.9, truncated under the process's 53-bit chop
/// control word. Both the real Techno duration and Select6AB8A3's initial
/// sidebar prediction call this type-level kernel.
/// Native executable controls: tools/sidebar_oracle/pending_production.json.
pub fn type_base_build_time(cost: i32, build_speed: NativeF64Bits) -> i32 {
    use crate::util::native_x87::MaskedX87Chop53 as X87;

    X87::ftol_i32_low_masked(X87::mul(
        X87::mul(X87::load_i32(cost), X87::load_f64(build_speed)),
        X87::load_f64(BUILD_TIME_SCALE),
    ))
}

/// Ares `TechnoTypeClass_GetBuildSpeed` (`10041D40`, hook `0x00711EE0`):
/// `BuildTime.Speed` (else `[General] BuildSpeed=`) times `BuildTime.Cost`
/// (else `Cost=`), over 1000.0 (`1009E580`), times 900.0 (`10095ED0`),
/// truncated by ftol `100772B0` under the process's 53-bit chop word.
pub fn ares_type_build_time(cost: i32, build_speed: NativeF64Bits) -> i32 {
    use crate::util::native_x87::MaskedX87Chop53 as X87;

    X87::ftol_i32_low_masked(X87::mul(
        X87::div(
            X87::mul(X87::load_f64(build_speed), X87::load_i32(cost)),
            X87::load_f64(NativeF64Bits::from_bits(0x408F_4000_0000_0000)),
        ),
        X87::load_f64(NativeF64Bits::from_bits(0x408C_2000_0000_0000)),
    ))
}

/// TechnoType vt+0x88 for `obj`: [`type_base_build_time`], or when Ares plays
/// [`ares_type_build_time`] over its `BuildTime.Cost`/`BuildTime.Speed`.
/// `live` holds the `BuildSpeed=` in force (`live_rules`).
pub fn type_build_time(
    obj: &ObjectType,
    rules: &RuleSet,
    live: &crate::sim::production::LiveProductionRules,
) -> i32 {
    let build_speed = live.build_speed(rules);
    if rules.allows(Policy::GameplayEconomyBuildTime) {
        let ext = obj.ares_production();
        ares_type_build_time(
            ext.build_time_cost().unwrap_or(obj.cost),
            ext.build_time_speed().unwrap_or(build_speed),
        )
    } else {
        type_base_build_time(obj.cost, build_speed)
    }
}

/// A factory category's bit in a Wasm module's factory-kind mask, the
/// `Factory.<Kind>` order of [`vera20k_wasm_ext::FACTORY_KINDS`] (Building,
/// Defense, Infantry, Vehicle, Naval, Aircraft).
pub(crate) const fn factory_kind_bit(category: ProductionCategory) -> u8 {
    1 << match category {
        ProductionCategory::Building => 0,
        ProductionCategory::Defense => 1,
        ProductionCategory::Infantry => 2,
        ProductionCategory::Vehicle => 3,
        ProductionCategory::Ship => 4,
        ProductionCategory::Aircraft => 5,
    }
}

/// Every factory kind: [`FactoryEdit::complete_now`] for all of a house's
/// builds.
pub(crate) const ALL_FACTORY_KINDS: u8 = 0b11_1111;

/// Resume4C9EEF and GetRate4C9FC0 share the signed total/54 clamp.
fn build_step_rate(time_to_build: i32) -> u16 {
    let per_step = time_to_build / i32::from(PRODUCTION_STEPS);
    per_step.clamp(i32::from(STEP_RATE_MIN), i32::from(STEP_RATE_MAX)) as u16
}

/// `TechnoClass::Time_To_Build @ 0x006F47A0`: the frames an object takes to
/// build, before the build start (`0x004C9EA0`) divides it into 54 steps. Each stage
/// truncates (`_ftol`) under the process's 53-bit chop control word.
pub fn time_to_build(inputs: &TimeToBuildInputs) -> i32 {
    use crate::util::native_x87::{MaskedX87Chop53 as X87, MaskedX87Ordering as Order};

    // TechnoType vt+0x88 (`0x00711EE0`): Cost x BuildSpeed x 0.9.
    let base = type_base_build_time(inputs.cost, inputs.build_speed);
    // `0x006F47CE..0x006F47D7`: the country multiplier times that (FIMUL).
    let mut time = X87::ftol_i32_low_masked(X87::mul(
        X87::load_f32(inputs.country_multiplier),
        X87::load_i32(base),
    ));
    // `0x006F47E4..0x006F47F4`: the type's BuildTimeMultiplier.
    time = X87::ftol_i32_low_masked(X87::mul(
        X87::load_i32(time),
        X87::load_f32(inputs.build_time_multiplier),
    ));
    // `0x006F4803..0x006F4886`: divide by the low-power speed. The power ratio
    // is spilled as a float (`0x006F4808`).
    let ratio = X87::load_f32(X87::store_f32_masked_chop(
        crate::sim::power_system::native_power_ratio(inputs.power_output, inputs.power_drain),
    ));
    let one = X87::load_f32(NativeF32Bits::ONE);
    let mut speed = X87::sub(
        one,
        X87::mul(
            X87::sub(one, ratio),
            X87::load_f32(inputs.low_power_penalty),
        ),
    );
    let min_speed = X87::load_f32(inputs.min_low_power_speed);
    if X87::compare(speed, min_speed) != Order::Greater {
        speed = min_speed;
    }
    // The upper clamp applies only below full power (`0x006F4841..0x006F4869`).
    if matches!(X87::compare(ratio, one), Order::Less | Order::Unordered) {
        let max_speed = X87::load_f32(inputs.max_low_power_speed);
        if !matches!(
            X87::compare(speed, max_speed),
            Order::Less | Order::Unordered
        ) {
            speed = max_speed;
        }
    }
    if matches!(
        X87::compare(speed, X87::load_f32(NativeF32Bits::POSITIVE_ZERO)),
        Order::Equal | Order::Unordered
    ) {
        speed = X87::load_f32(LOW_POWER_SPEED_FLOOR);
    }
    time = X87::ftol_i32_low_masked(X87::div(X87::load_i32(time), speed));
    // `0x006F48E1..0x006F4916`: once more per extra factory, when the
    // multiplier is positive.
    let multiple_factory = X87::load_f32(inputs.multiple_factory);
    if X87::compare(
        multiple_factory,
        X87::load_f32(NativeF32Bits::POSITIVE_ZERO),
    ) == Order::Greater
    {
        for _ in 0..inputs.factory_count.wrapping_sub(1).max(0) {
            time = X87::ftol_i32_low_masked(X87::mul(X87::load_i32(time), multiple_factory));
        }
    }
    // `0x006F4917..0x006F4943`: a wall building's coefficient comes last.
    if inputs.wall {
        time = X87::ftol_i32_low_masked(X87::mul(
            X87::load_i32(time),
            X87::load_f64(inputs.wall_coefficient),
        ));
    }
    time
}

/// Ares `TechnoClass_GetBuildTime` (`10041AB0`, hook `0x006F47A0`, resuming
/// at `0x006F4955`), which replaces [`time_to_build`]'s body:
/// - the base is [`ares_type_build_time`], times the country multiplier
///   (`0x0050C0A0`), then the type's BuildTimeMultiplier times the time
///   stored as a float (`10041B46..10041B4E`);
/// - the power ratio (`0x004FCE30`) stays binary64 (no float spill);
///   `BuildTime.LowPowerPenalty`, `.MinLowPower` and `.MaxLowPower` replace
///   the `[General]` floats; any speed below 0.01 (`1009E578`, binary64)
///   becomes 0.01, not only zero;
/// - `BuildTime.MultipleFactory` replaces `MultipleFactory=`;
/// - the wall coefficient applies only while `BuildTime.Speed` is unset,
///   which `inputs.wall` already holds ([`ObjectType::wall_build_speed_applies`]).
pub fn ares_time_to_build(
    inputs: &TimeToBuildInputs,
    ext: &crate::rules::ares_production::ProductionTypeRules,
) -> i32 {
    use crate::util::native_x87::{MaskedX87Chop53 as X87, MaskedX87Ordering as Order};

    let base = ares_type_build_time(
        ext.build_time_cost().unwrap_or(inputs.cost),
        ext.build_time_speed().unwrap_or(inputs.build_speed),
    );
    let mut time = X87::ftol_i32_low_masked(X87::mul(
        X87::load_f32(inputs.country_multiplier),
        X87::load_i32(base),
    ));
    time = X87::ftol_i32_low_masked(X87::mul(
        X87::load_f32(inputs.build_time_multiplier),
        X87::load_f32(X87::store_f32_masked_chop(X87::load_i32(time))),
    ));
    let power =
        crate::sim::power_system::native_power_ratio(inputs.power_output, inputs.power_drain);
    let read = |value: Option<NativeF64Bits>, general: NativeF32Bits| {
        value.map_or_else(|| X87::load_f32(general), X87::load_f64)
    };
    let penalty = read(ext.build_time_low_power_penalty(), inputs.low_power_penalty);
    let min_speed = read(ext.build_time_min_low_power(), inputs.min_low_power_speed);
    let max_speed = read(ext.build_time_max_low_power(), inputs.max_low_power_speed);
    let one = X87::load_f64(NativeF64Bits::ONE);
    let mut speed = X87::sub(one, X87::mul(X87::sub(one, power), penalty));
    // 10041BC1..10041BDB: `fcomi` + `jbe`, so only a strict excess clamps.
    if X87::compare(min_speed, speed) == Order::Greater {
        speed = min_speed;
    }
    if X87::compare(one, power) == Order::Greater
        && X87::compare(speed, max_speed) == Order::Greater
    {
        speed = max_speed;
    }
    let floor = X87::load_f64(NativeF64Bits::from_bits(0x3F84_7AE1_47AE_147B));
    if X87::compare(floor, speed) == Order::Greater {
        speed = floor;
    }
    time = X87::ftol_i32_low_masked(X87::div(X87::load_i32(time), speed));
    let multiple_factory = read(ext.build_time_multiple_factory(), inputs.multiple_factory);
    if X87::compare(
        multiple_factory,
        X87::load_f64(NativeF64Bits::POSITIVE_ZERO),
    ) == Order::Greater
    {
        for _ in 0..inputs.factory_count.wrapping_sub(1).max(0) {
            time = X87::ftol_i32_low_masked(X87::mul(X87::load_i32(time), multiple_factory));
        }
    }
    if inputs.wall {
        time = X87::ftol_i32_low_masked(X87::mul(
            X87::load_i32(time),
            X87::load_f64(inputs.wall_coefficient),
        ));
    }
    time
}

/// `TechnoClass::Time_To_Build @ 0x006F47A0` for `owner` building `obj`:
/// [`time_to_build`], or when Ares plays its replacement [`ares_time_to_build`].
pub(super) fn object_time_to_build(
    interner: &StringInterner,
    houses: &crate::sim::houses::Houses,
    power_states: &PowerStates,
    live: &crate::sim::production::LiveProductionRules,
    rules: &RuleSet,
    owner: InternedId,
    obj: &ObjectType,
) -> i32 {
    let inputs = time_to_build_inputs(interner, houses, power_states, live, rules, owner, obj);
    let time = if rules.allows(Policy::GameplayEconomyBuildTime) {
        ares_time_to_build(&inputs, obj.ares_production())
    } else {
        time_to_build(&inputs)
    };
    // VERA extension, RFC 0001 0.3.0: the owner's Wasm module
    // `BuildTimeMultiplier` (Q16.16) scales the finished time, truncated
    // (the 54-step rate clamp still makes one frame per step the fastest);
    // without a modifier the native time is kept bit for bit.
    let factor = houses
        .get(&owner)
        .map_or(1 << 16, |house| house.module_build_time_factor());
    if factor == 1 << 16 {
        time
    } else {
        (i64::from(time) * factor >> 16).clamp(0, i64::from(i32::MAX)) as i32
    }
}

/// Resolve [`time_to_build`]'s inputs for `owner` building `obj`: the rules
/// and type fields, the owner's country multiplier (`0x0050C0A0`), power
/// (House `+0x53A4`/`+0x53A8`) and factory count (`GetFactoryCount @
/// 0x00500910`, called at `0x006F48CF` with the object's class and, for a
/// unit, its type's `Naval=`). `BuildSpeed=` and `BuildTimeMultiplier=`
/// are the values in force (`live_rules`).
pub(super) fn time_to_build_inputs(
    interner: &StringInterner,
    houses: &crate::sim::houses::Houses,
    power_states: &PowerStates,
    live: &crate::sim::production::LiveProductionRules,
    rules: &RuleSet,
    owner: InternedId,
    obj: &ObjectType,
) -> TimeToBuildInputs {
    let country_multiplier = houses.get(&owner).map_or(NativeF32Bits::ONE, |house| {
        rules.country_build_time_mult_for_type(interner.resolve(house.house_type_id()), obj)
    });
    let (power_output, power_drain) = power_states
        .get(&owner)
        .map_or((0, 0), |power| power.effective_totals());
    let slot = FactorySlot::of(FactoryType::for_category(obj.category), obj.naval);
    let factory_count = houses
        .get(&owner)
        .map_or(0, |house| house.tracking().factory_count(slot));
    TimeToBuildInputs {
        cost: obj.cost,
        build_speed: live.build_speed(rules),
        country_multiplier,
        build_time_multiplier: live.build_time_multiplier(obj),
        power_output,
        power_drain,
        low_power_penalty: rules.production.low_power_penalty_modifier,
        min_low_power_speed: rules.production.min_low_power_production_speed,
        max_low_power_speed: rules.production.max_low_power_production_speed,
        factory_count,
        multiple_factory: rules.production.multiple_factory,
        wall: obj.wall_build_speed_applies(),
        wall_coefficient: rules.production.wall_build_speed_coefficient,
    }
}

/// Techno6F47A0 reads the held object's owner (+21C), independently of the
/// Factory's owner (+6C). Action36 can transfer a limbo product while its
/// original House retains the Factory and a producer. Both GetRate4C9FB0
/// and Resume4C9EEF/UpdateBuildRate4CA705 call this same Techno receiver.
pub(super) fn held_time_to_build(
    entities: &EntityStore,
    interner: &StringInterner,
    houses: &crate::sim::houses::Houses,
    power_states: &PowerStates,
    live: &crate::sim::production::LiveProductionRules,
    rules: &RuleSet,
    held: &PendingObject,
) -> i32 {
    held.entity_id
        .and_then(|id| entities.get(id))
        .and_then(|entity| {
            entity_object_type(interner, entity, rules).map(|object| {
                object_time_to_build(
                    interner,
                    houses,
                    power_states,
                    live,
                    rules,
                    entity.owner(),
                    object,
                )
            })
        })
        .unwrap_or(0)
}

/// Map an object type to the `ProductionCategory` whose factory produces it — the Rust
/// analog of the engine's begin-production factory-slot resolution. A thin tested
/// delegate over `production_category_for_object`: ONE routing source, not a fork. Its
/// value is being the single call site the authority-flip registry sweep will use, and
/// the place the native Vehicle/Ship slot split is pinned by tests. Naval Units route
/// to HouseClass Primary_ForShips (+0x53B8); land Units retain Primary_ForVehicles
/// (+0x53B4), so their active builds, temporal sweep entries, and producer bindings are
/// independent.
pub fn category_for_object(obj: &ObjectType) -> ProductionCategory {
    production_category_for_object(obj)
}

/// Outcome of a single factory step (consumer is the P3 charge stepper + the
/// conservation assert). Derives are serde-free (the no-hash contract).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepOutcome {
    Idle,
    Stepped,
    Stalled,
    Completed,
}

/// The object `FactoryClass::AbandonProduction @ 0x004C9FF0` let go: its type,
/// the Balance still unpaid and its limbo identity, which the Simulation owner
/// destroys without rewinding RNG.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AbandonedObject {
    pub type_id: InternedId,
    pub balance: i32,
    pub entity_id: Option<u64>,
}

/// StartProduction stores the Cost_Of as the Balance unclamped
/// (`0x004C9DEA`) and on the object (`+0x300`, `0x004C9DED`).
///
/// RESIDUAL: VERA seeds a negative Cost_Of as 0, since its step charge and
/// wallet assume a non-negative Balance. Trigger: a type whose Cost_Of is
/// negative; no retail type has one. Effect: such a build is free instead of
/// paying the house, and its cancel refund (Cost_Of less that Balance) takes
/// the Cost_Of instead of nothing.
///
fn seeded_balance(cost: i32) -> i32 {
    cost.max(0)
}

/// Outcome of a `FactoryEdit::cancel_one`. Serde-free — the same no-hash
/// discipline as `StepOutcome`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)] // NO serde
pub enum CancelOutcome {
    /// No factory for (owner, category), or the type matched neither a queued
    /// copy nor the active object. A true no-op.
    NoMatch,
    /// Queued copies of `type_id` were removed and the active object kept. No
    /// refund — a queued item was never charged.
    QueuedRemoved,
    /// Wildcard -1 or nonzero Building BuildCat admitted NULL-held cleanup.
    /// No object exists to refund; HouseAbandon's later queue test decides
    /// StartNext versus Factory deletion.
    AdmittedEmpty,
    /// The active object was admitted for abandonment; the lifecycle owner
    /// credits its refund and destroys it (`FactoryClass::AbandonProduction @ 0x004C9FF0`
    /// deletes the object stored at `Factory+0x58`).
    AbandonedActive(AbandonedObject),
}

/// Outcome of a House production admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EnqueueOutcome {
    /// A new active object was armed; its Techno still has to be constructed.
    Started,
    /// The build joined the queue behind the active object.
    Queued,
    /// The append was refused: the queue already holds `[General]
    /// MaximumQueuedObjects=` builds (`FactoryClass::StartProduction
    /// 0x004C9CD8..0x004C9CDE`), or the house is at the type's build limit
    /// (`0x004C9CEA`).
    AppendRefused,
}

/// Borrow-only read view of one factory, for the lifecycle and delivery code and
/// tests. Never mutates or owns state; suspension covers user hold and completion.
/// Queue, sidebar and input share its native rate/+70/IsComplete decision.
pub struct FactoryView<'a> {
    construction_order: u64,
    step_rate_frames: u16,
    pub progress: u16,
    pub on_hold: bool,
    pub suspended: bool,
    pub object: Option<&'a PendingObject>,
    pub queue: &'a VecDeque<QueueEntry>,
}

impl<'a> FactoryView<'a> {
    pub fn construction_order(&self) -> u64 {
        self.construction_order
    }

    /// `FactoryClass::CalcRate @ 0x004C9FB0` recomputes the held Techno's
    /// current duration; it does not read the stored (possibly suspended)
    /// rate. Select6AB5B3 adds one when resuming its presentation clock.
    /// An empty Factory supplies zero duration, which the shared clamp maps
    /// to one. Evidence: tools/sidebar_oracle/pending_production.md.
    pub fn build_step_rate(&self, sim: &crate::sim::world::Simulation, rules: &RuleSet) -> u16 {
        let duration = self.object.map_or(0, |held| {
            held_time_to_build(
                &sim.substrate.entities,
                &sim.interner,
                &sim.houses,
                &sim.power_states,
                sim.production.live_rules(),
                rules,
                held,
            )
        });
        build_step_rate(duration)
    }

    /// Select6AAE01/6AAE0D and6AB2A9/6AB2B5, plus Draw6A9E9C/6A9EB0,
    /// read rate and suspension
    /// independently of IsComplete. A cash stall retains a running rate.
    pub fn is_running(&self) -> bool {
        self.step_rate_frames != 0 && !self.suspended
    }

    /// Select6AAE01/6AB2A9 reads the linked Factory, independently of the
    /// currently held object's type. Stopped Left then calls IsComplete at
    ///6AB2BD; stopped Right abandons without that query.
    pub fn cameo_state(&self) -> super::BuildQueueState {
        if self.is_running() {
            super::BuildQueueState::Building
        } else if self.complete_object().is_some() {
            super::BuildQueueState::Done
        } else {
            super::BuildQueueState::Paused
        }
    }

    /// `FactoryClass::IsComplete @ 0x004CA130`: the held object once it has
    /// reached exactly the last stage (`0x36`, CMP4CA13C).
    /// Rate and suspension are caller guards, not part of IsComplete.
    /// Its special-item arm (`+0x68`) is
    /// dormant: FactoryClass's own writers store only -1 there (`0x004C990D`,
    /// `0x004CA058`, `0x004CA1F0`), so `FactoryClass::GetSpecialItem @
    /// 0x004CA170`, read by Select6AB2D9 only after IsComplete with no held
    /// object, is never reached and has no port.
    pub fn complete_object(&self) -> Option<&'a PendingObject> {
        self.object.filter(|_| self.progress == PRODUCTION_STEPS)
    }
}

/// Who holds a factory. gamemd keeps every FactoryClass in one vector,
/// stepped in construction order, and points at each from one holder: the
/// House's slot for the category, which a player's production fills
/// (`HouseClass::Begin_Production @ 0x004FA350`), or the building that
/// produces for a computer house (`BuildingClass+0x524`, filled by
/// `BuildingClass::Factory_AI @ 0x004500F0`).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum FactoryHolder {
    House(InternedId, ProductionCategory),
    Building(u64),
}

/// Deterministic registry of all factories, keyed by their holder rather
/// than gamemd's global factory array, so it needs no fixed-size player array.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(from = "SavedFactoryRegistry")]
pub struct FactoryRegistry {
    factories: BTreeMap<FactoryHolder, Factory>,
    /// gamemd's Factories vector order: each factory's construction order
    /// (`insertion_seq`) with its holder, in the order `LogicClass` runs
    /// `FactoryClass::AI`. An index derived from `factories`: only
    /// [`Self::insert`] and [`Self::remove`] change either, a load rebuilds
    /// it ([`SavedFactoryRegistry`]), and saves and the state hash leave it
    /// out. Two factories of one construction order (the strictly increasing
    /// enqueue stamp never makes them) follow holder order.
    #[serde(skip)]
    construction_order: BTreeSet<(u64, FactoryHolder)>,
}

/// A saved [`FactoryRegistry`]: its factories, from which a load rebuilds the
/// construction-order index.
#[derive(serde::Deserialize)]
#[serde(rename = "FactoryRegistry")]
struct SavedFactoryRegistry {
    factories: BTreeMap<FactoryHolder, Factory>,
}

impl From<SavedFactoryRegistry> for FactoryRegistry {
    fn from(saved: SavedFactoryRegistry) -> Self {
        let mut registry = Self::default();
        for (holder, factory) in saved.factories {
            registry.insert(holder, factory);
        }
        registry
    }
}

/// An edit of existing factories cannot replace the registry or create a
/// factory with a caller-supplied construction order.
pub(super) struct FactoryEdit<'a> {
    registry: &'a mut FactoryRegistry,
}

impl FactoryRegistry {
    fn edit(&mut self) -> FactoryEdit<'_> {
        FactoryEdit { registry: self }
    }

    /// Register `factory` under `holder`, in its construction order. A
    /// factory it replaces leaves the order with it.
    fn insert(&mut self, holder: FactoryHolder, factory: Factory) {
        let order = factory.insertion_seq;
        if let Some(replaced) = self.factories.insert(holder, factory) {
            self.construction_order
                .remove(&(replaced.insertion_seq, holder));
        }
        self.construction_order.insert((order, holder));
    }

    fn remove(&mut self, holder: FactoryHolder) -> Option<Factory> {
        let factory = self.factories.remove(&holder)?;
        self.construction_order
            .remove(&(factory.insertion_seq, holder));
        Some(factory)
    }

    /// Supply a specific construction order to attachment and placement fixtures.
    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn create_building_factory_for_test(
        &mut self,
        building: u64,
        owner: InternedId,
        category: ProductionCategory,
        type_id: InternedId,
        order: u64,
        cost: i32,
    ) {
        self.create_building_factory(building, owner, category, type_id, order, cost);
    }

    /// Saved keys participate in factory identity; restoration must validate
    /// them against the embedded values before accepting world relationships.
    pub(super) fn keyed_factories(&self) -> impl Iterator<Item = (&FactoryHolder, &Factory)> {
        self.factories.iter()
    }

    /// Seed the queue kernel without constructing a world object. External
    /// fixtures explicitly finish construction when their scenario requires it.
    #[cfg(any(test, feature = "test-support"))]
    pub fn test_enqueue_kernel(
        &mut self,
        owner: InternedId,
        category: ProductionCategory,
        type_id: InternedId,
        enqueue_order: u64,
        cost: i32,
    ) -> bool {
        self.enqueue(
            owner,
            category,
            type_id,
            enqueue_order,
            cost,
            i32::MAX,
            false,
            false,
        ) == EnqueueOutcome::Started
    }

    /// Read-only sidebar projection. Never mutates.
    pub fn view(&self, owner: InternedId, category: ProductionCategory) -> Option<FactoryView<'_>> {
        self.factories
            .get(&FactoryHolder::House(owner, category))
            .map(Factory::view)
    }

    /// The factory producing `category` for `owner`: its House slot (a
    /// player's production), else the first factory a building of that
    /// owner holds for the category in construction order (a computer
    /// house's, `BuildingClass+0x524`).
    pub(crate) fn owner_view(
        &self,
        owner: InternedId,
        category: ProductionCategory,
    ) -> Option<FactoryView<'_>> {
        self.view(owner, category).or_else(|| {
            self.holders_insertion_ordered()
                .find(|(holder, factory)| {
                    matches!(holder, FactoryHolder::Building(_))
                        && factory.owner() == owner
                        && factory.category() == category
                })
                .map(|(_, factory)| factory.view())
        })
    }

    /// FactoryClass::PointerExpired4CA580, called by Dispatch725957 for
    /// either expiry control: only a matching held product (+58) is cleared.
    /// The factory, queue, stage, balance, rates and timers remain intact.
    /// Source: cameo_order.md current/saved product-expiry histories.
    /// Answers whether any factory held `entity_id`.
    fn pointer_expired(&mut self, entity_id: u64) -> bool {
        let mut held = false;
        for factory in self.factories.values_mut() {
            if factory
                .object
                .as_ref()
                .is_some_and(|object| object.entity_id == Some(entity_id))
            {
                held = true;
                factory.object = None;
            }
        }
        held
    }

    /// `FactoryClass::CountTotal @ 0x004CA670` on `owner`'s factory for
    /// `category`: one for its object if that is `type_id`, finished or not,
    /// and one per queued copy; zero without that factory.
    pub(crate) fn count_total(
        &self,
        owner: InternedId,
        category: ProductionCategory,
        type_id: InternedId,
    ) -> i32 {
        self.factories
            .get(&FactoryHolder::House(owner, category))
            .map_or(0, |f| {
                let object = f.object.as_ref().is_some_and(|o| o.type_id == type_id);
                let queued = f.queue.iter().filter(|e| e.type_id == type_id).count();
                i32::from(object).wrapping_add(queued as i32)
            })
    }

    /// Number of registered factories (test helper).
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.factories.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.factories.is_empty()
    }

    /// The factories in construction (`insertion_seq`) order, the order
    /// `LogicClass` runs `FactoryClass::AI` in (not the BTreeMap key order),
    /// as a list for validation and diagnostics; a walk takes
    /// [`Self::holders_insertion_ordered`], which allocates nothing.
    pub fn iter_insertion_ordered(&self) -> Vec<&Factory> {
        self.holders_insertion_ordered().map(|(_, f)| f).collect()
    }

    /// [`Self::iter_insertion_ordered`] with each factory's holder, read from
    /// the stored construction order.
    pub(crate) fn holders_insertion_ordered(
        &self,
    ) -> impl DoubleEndedIterator<Item = (FactoryHolder, &Factory)> {
        debug_assert_eq!(self.construction_order.len(), self.factories.len());
        self.construction_order
            .iter()
            .filter_map(|&(_, holder)| Some((holder, self.factories.get(&holder)?)))
    }

    /// Each of `owner`'s House-slot factories (a player's production, which
    /// the house revalidates and delivers), in construction order, with its
    /// category and types: the object's, then each queued one not yet listed.
    pub(super) fn house_build_types(
        &self,
        owner: InternedId,
    ) -> impl Iterator<Item = (ProductionCategory, impl Iterator<Item = InternedId>)> {
        self.holders_insertion_ordered()
            .filter_map(move |(holder, f)| {
                (matches!(holder, FactoryHolder::House(..)) && f.owner == owner).then_some(f)
            })
            .map(|f| {
                let types = move || {
                    let held = f.object.iter().map(|o| o.type_id);
                    held.chain(f.queue.iter().map(|e| e.type_id))
                };
                let first_listings = types()
                    .enumerate()
                    .filter(move |&(index, type_id)| !types().take(index).any(|t| t == type_id))
                    .map(|(_, type_id)| type_id);
                (f.category, first_listings)
            })
    }

    pub(super) fn factory(&self, holder: FactoryHolder) -> Option<&Factory> {
        self.factories.get(&holder)
    }

    /// Whether a running factory is building `entity`: its object
    /// (`FactoryClass::GetObject @ 0x004CA160`, `+0x58`) is that Techno, its
    /// rate (`+0x38`) is set and `+0x70` (completion or the user's hold) is
    /// clear. `HouseClass::AI_FindBestRallyTarget`'s test for a Hard house
    /// (`0x0050CCA2..0x0050CCDC`, every factory).
    pub(crate) fn is_building(&self, entity: u64) -> bool {
        self.factories.values().any(|factory| {
            factory
                .object
                .as_ref()
                .is_some_and(|object| object.entity_id == Some(entity))
                && factory.view().is_running()
        })
    }

    /// The factory `BuildingClass+0x524` holds for building `building`.
    pub fn building_factory(&self, building: u64) -> Option<&Factory> {
        self.factories.get(&FactoryHolder::Building(building))
    }

    /// `new FactoryClass` for building `building` (`0x0045036C..0x00450387`,
    /// ctor `0x004C98B0` appending it to the factory vector) and the create
    /// path of `FactoryClass::StartProduction @ 0x004C9C70` for `type_id`
    /// (`0x004C9D6E..0x004C9DEA`): the object is held with no rate yet and
    /// the Balance seeded from `cost`, the owner's Cost_Of. The caller
    /// constructs the object and starts its rate.
    fn create_building_factory(
        &mut self,
        building: u64,
        owner: InternedId,
        category: ProductionCategory,
        type_id: InternedId,
        insertion_seq: u64,
        cost: i32,
    ) {
        self.insert(
            FactoryHolder::Building(building),
            Factory {
                owner,
                category,
                balance: seeded_balance(cost),
                object: Some(PendingObject {
                    type_id,
                    entity_id: None,
                    ..PendingObject::default()
                }),
                insertion_seq,
                changed: true,
                suspended: true,
                ..Factory::default()
            },
        );
    }

    pub(super) fn pending_abandonment(&self, holder: FactoryHolder) -> Option<AbandonedObject> {
        self.factories.get(&holder)?.pending_abandonment()
    }

    /// The holders of the factories house `owner` owns (`Factory+0x6C`),
    /// from the last in construction order to the first.
    pub(super) fn owner_holders_last_first(&self, owner: InternedId) -> Vec<FactoryHolder> {
        self.holders_insertion_ordered()
            .rev()
            .filter(|(_, factory)| factory.owner == owner)
            .map(|(holder, _)| holder)
            .collect()
    }

    /// Test-only mutable access to the first factory in sweep order (the `factories`
    /// map is private). Used by the authoritative-hash + progress-persist tests, which
    /// live in the `world` module and so cannot reach the private map directly.
    #[cfg(any(test, feature = "test-support"))]
    pub fn test_first_mut(&mut self) -> Option<&mut Factory> {
        self.factories.values_mut().min_by_key(|f| f.insertion_seq)
    }

    /// Test-only mutable access to a specific (owner, category) factory (the map is
    /// private). Lets the production-pipeline integration tests drive the registry
    /// (now the completion authority) without running the full charge sweep.
    #[cfg(any(test, feature = "test-support"))]
    pub fn test_factory_mut(
        &mut self,
        owner: InternedId,
        category: ProductionCategory,
    ) -> Option<&mut Factory> {
        self.factories
            .get_mut(&FactoryHolder::House(owner, category))
    }

    /// Test-only mutable access to building `building`'s factory.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn test_building_factory_mut(&mut self, building: u64) -> Option<&mut Factory> {
        self.factories.get_mut(&FactoryHolder::Building(building))
    }

    /// Test-only: force a (owner, category) factory to the completed-and-held state
    /// (progress == `PRODUCTION_STEPS`, balance drained, suspended) — the exact state
    /// `step_all` leaves on completion, so changed-output publication
    /// fires. Returns `false` when no such (object-holding) factory exists. Reconcile
    /// the registry first so the factory exists.
    #[cfg(any(test, feature = "test-support"))]
    pub fn test_arm_ready(&mut self, owner: InternedId, category: ProductionCategory) -> bool {
        match self
            .factories
            .get_mut(&FactoryHolder::House(owner, category))
        {
            Some(f) if f.object.is_some() => {
                f.progress = PRODUCTION_STEPS;
                f.balance = 0;
                f.suspended = true;
                f.changed = true;
                true
            }
            _ => false,
        }
    }

    /// `FactoryClass::StartProduction @ 0x004C9C70` for a PRODUCE that is not
    /// a resume. With no factory for `(owner, category)` or an idle one, arm
    /// the active build (object held, progress 0, balance seeded from `cost`).
    /// Otherwise append a `QueueEntry` unless the queue already holds
    /// `max_queued` builds (`0x004C9CD5..0x004C9CE4`) or `at_build_limit`
    /// (the caller's `HouseClass::CheckBuildLimit`, `0x004C9CEA`, asked
    /// before the append).
    ///
    /// The limit is asked on the start arm too, not only on the append: native
    /// `StartProduction` reads `CheckBuildLimit` at `0x004C9CEA` before it
    /// arms anything, and an idle factory is the case where the limit binds
    /// hardest — a house at its `AirportDocks=` keeps an empty aircraft line,
    /// and every frame's PRODUCE would start another. `force` is
    /// StartNextQueued's own reissue of a type the house already paid for, and
    /// it does not waive the limit.
    ///
    /// Idle means `0x004C9C95..0x004C9CCF`: no held object, rate clear or
    /// +70 set, and an empty queue, unless `force` (StartNextQueued's
    /// Begin_Production, `0x004CA60A`, passes it as `shouldQueue`). So a
    /// PRODUCE reaching a Factory that holds nothing but still has a queue
    /// (a forced promotion that Begin_Production refused) joins that queue's
    /// tail rather than jumping it. Two native create arms are left out:
    /// a BuildingType always creates (`0x004C9C95`), which the caller covers
    /// by abandoning first while building strips never queue, and Phobos
    /// `BuildingProductionQueue` jumps past it (hook `0x4C9C7B` ->
    /// `0x004C9C9E`) to this test; and a held, unsuspended object at rate 0
    /// creates over itself, unreachable since a held build's rate is at least
    /// 1. The create path leaves +5C alone: a cash
    /// stall from an abandoned build stays until the new build's first step.
    ///
    /// A freshly-armed build has no rate yet; the caller constructs its Techno
    /// and [`Factory::resume`] arms it. `cost` is resolved by the caller
    /// (which holds `&rules`) so this stays `&sim`-free.
    fn enqueue(
        &mut self,
        owner: InternedId,
        category: ProductionCategory,
        type_id: InternedId,
        enqueue_order: u64,
        cost: i32,
        max_queued: i32,
        at_build_limit: bool,
        force: bool,
    ) -> EnqueueOutcome {
        let holder = FactoryHolder::House(owner, category);
        if let Some(f) = self.factories.get_mut(&holder) {
            let idle = f.object.is_none()
                && (force || (f.queue.is_empty() && (f.step_rate_frames == 0 || f.suspended)));
            // 0x004C9CEA reads CheckBuildLimit before either arm. An idle line
            // is where it binds hardest: nothing is building, so the house asks
            // again every frame, and an AirportBound aircraft at its
            // AirportDocks would otherwise start one more each time.
            if idle && at_build_limit {
                return EnqueueOutcome::AppendRefused;
            }
            if !idle {
                if i32::try_from(f.queue.len()).unwrap_or(i32::MAX) >= max_queued || at_build_limit
                {
                    return EnqueueOutcome::AppendRefused;
                }
                f.queue.push_back(QueueEntry {
                    type_id,
                    enqueue_order,
                });
                return EnqueueOutcome::Queued;
            }
            // Idle-but-registered -> re-arm the active build (4C9CD5..4C9DEA).
            f.progress = 0;
            f.step_rate_frames = 0;
            f.step_timer = CdTimer::default();
            f.balance = seeded_balance(cost);
            f.object = Some(PendingObject {
                type_id,
                entity_id: None,
                ..PendingObject::default()
            });
            // StartProduction4C9D72 stops the new head until Resume.
            f.suspended = true;
            f.changed = true;
            return EnqueueOutcome::Started;
        }
        // No factory yet -> create one with the active build armed, under the
        // same 0x004C9CEA limit. Native StartProduction reads CheckBuildLimit
        // before its create arm too, so a house at its limit keeps its line
        // from being armed even though FindFactory answered.
        if at_build_limit {
            return EnqueueOutcome::AppendRefused;
        }
        self.insert(
            holder,
            Factory {
                owner,
                category,
                progress: 0,
                step_rate_frames: 0,
                step_timer: CdTimer::default(),
                balance: seeded_balance(cost),
                object: Some(PendingObject {
                    type_id,
                    entity_id: None,
                    ..PendingObject::default()
                }),
                on_hold: false,
                suspended: true,
                auto_resume_blocked: true,
                queue: VecDeque::new(),
                insertion_seq: enqueue_order,
                changed: true,
            },
        );
        EnqueueOutcome::Started
    }

    /// House509275..509287 only recovers a system-held head. A user hold,
    /// completion or poor-wallet resume keeps its own native latch history.
    pub(super) fn automatic_resume_pending(
        &self,
        owner: InternedId,
        category: ProductionCategory,
    ) -> bool {
        self.factories
            .get(&FactoryHolder::House(owner, category))
            .is_some_and(|factory| factory.suspended && !factory.auto_resume_blocked)
    }

    /// The type and +70 suspension of the category's held object. Completion
    /// and user hold take the same native Begin_Production branch.
    pub(super) fn active_object(
        &self,
        owner: InternedId,
        category: ProductionCategory,
    ) -> Option<(InternedId, bool)> {
        let f = self.factories.get(&FactoryHolder::House(owner, category))?;
        let object = f.object.as_ref()?;
        Some((object.type_id, f.suspended))
    }

    /// Headless fixtures explicitly supply a strip; ordinary frame effects
    /// never infer one from Factory state. Fixture ordering is category order.
    #[cfg(any(test, feature = "test-support"))]
    pub fn strip_visits_for_test(&self, owner: InternedId) -> Vec<super::ProductionFactoryVisit> {
        let mut visits: Vec<_> = self
            .factories
            .iter()
            .filter_map(|(holder, factory)| {
                if !matches!(holder, FactoryHolder::House(house, _) if *house == owner) {
                    return None;
                }
                Some(super::ProductionFactoryVisit {
                    type_id: factory.object.as_ref()?.type_id,
                    category: factory.category,
                    construction_order: factory.insertion_seq,
                })
            })
            .collect();
        visits.sort_by_key(|visit| visit.category);
        visits
    }
}

impl FactoryEdit<'_> {
    pub(super) fn set_build_rate(&mut self, holder: FactoryHolder, time_to_build: i32) {
        if let Some(factory) = self.registry.factories.get_mut(&holder) {
            factory.set_rate(time_to_build);
        }
    }

    /// Move the existing Building+524 attachment to an empty building slot.
    /// ExitObject44451F..444552 temporarily lends the selected factory to its
    /// alternate receiver, then restores it after that receiver's ExitObject.
    /// The Factory itself, its insertion order, held object and accounting do
    /// not change. An absent source or occupied destination leaves both intact.
    pub(super) fn transfer_building_factory_attachment(&mut self, from: u64, to: u64) -> bool {
        let destination = FactoryHolder::Building(to);
        if self.registry.factories.contains_key(&destination) {
            return false;
        }
        let Some(factory) = self.registry.remove(FactoryHolder::Building(from)) else {
            return false;
        };
        self.registry.insert(destination, factory);
        true
    }

    /// Delete building `building`'s factory without abandoning it: the
    /// failed StartProduction (`0x004503A7 -> 0x004502DC`, no object held)
    /// and the placed object's release (`FactoryClass::CompletedProduction
    /// @ 0x004CA1A0` lets the object go before the delete at `0x004501C6`).
    pub(super) fn remove_building_factory(&mut self, building: u64) -> Option<Factory> {
        self.registry.remove(FactoryHolder::Building(building))
    }

    pub(super) fn reset_for_abandon(&mut self, holder: FactoryHolder, frame: u32) {
        if let Some(factory) = self.registry.factories.get_mut(&holder) {
            let _ = factory.abandon_production(frame);
        }
    }

    /// Explicit held=NULL4CA0FF follows the product destructor, within the
    /// caller's ScenarioInit depth. PointerExpired may already have cleared it.
    pub(super) fn finish_abandon(&mut self, holder: FactoryHolder) {
        if let Some(factory) = self.registry.factories.get_mut(&holder) {
            factory.object = None;
        }
    }

    /// The Factory delete (`vt+0x20`, `FactoryClass::ScalarDeletingDestructor
    /// @ 0x004CA770` around `FactoryClass::Destructor @ 0x004C9A10`). Its
    /// in-game AbandonProduction (`0x004C9A8A`) finds no object here: every
    /// caller has already abandoned or released the held product.
    pub(super) fn remove_factory(&mut self, holder: FactoryHolder) {
        self.registry.remove(holder);
    }

    /// The SUSPEND event: `HouseClass::Suspend_Production @ 0x004FA910` holds
    /// whatever the category's factory is building (`Suspend(1)` at
    /// `0x004FA9A5`; the event's type is not checked). Returns whether a
    /// running build was put on hold.
    pub(super) fn suspend(
        &mut self,
        owner: InternedId,
        category: ProductionCategory,
        frame: u32,
        user: bool,
    ) -> bool {
        self.registry
            .factories
            .get_mut(&FactoryHolder::House(owner, category))
            .is_some_and(|f| f.suspend(user, frame))
    }

    /// The sole registry entry to FactoryResume4C9EA0 for both House and
    /// Building holders. Callers supply the existing TimeToBuild and
    /// AvailableMoney owners; the Factory owns admission and every write.
    pub(super) fn resume(
        &mut self,
        holder: FactoryHolder,
        time_to_build: i32,
        frame: u32,
        held_start: bool,
        available_money: i32,
    ) -> bool {
        self.registry
            .factories
            .get_mut(&holder)
            .is_some_and(|factory| {
                factory.resume(time_to_build, frame, held_start, available_money)
            })
    }

    /// CompletedProduction4CA1A0 releases a stage54 product without
    /// removing its House slot or queue. Balance retains its value;
    /// stage/rate/timer/suspension follow4CA1BA..4CA1DB. The +71 latch is
    /// preserved; this body does not read or write it.
    pub(super) fn complete_production(
        &mut self,
        owner: InternedId,
        category: ProductionCategory,
        frame: u32,
    ) -> bool {
        let Some(factory) = self
            .registry
            .factories
            .get_mut(&FactoryHolder::House(owner, category))
        else {
            return false;
        };
        if factory.progress != PRODUCTION_STEPS {
            return false;
        }
        factory.object = None;
        factory.suspended = true;
        factory.changed = true;
        factory.progress = 0;
        factory.step_rate_frames = 0;
        factory.step_timer.start(frame as i32, 0);
        true
    }

    pub(super) fn start_next_queued(
        &mut self,
        owner: InternedId,
        category: ProductionCategory,
    ) -> Option<InternedId> {
        self.registry
            .factories
            .get_mut(&FactoryHolder::House(owner, category))?
            .start_next_queued()
    }

    pub(super) fn remove_queued(
        &mut self,
        owner: InternedId,
        category: ProductionCategory,
        index: usize,
    ) {
        if let Some(factory) = self
            .registry
            .factories
            .get_mut(&FactoryHolder::House(owner, category))
        {
            factory.queue.remove(index);
        }
    }

    /// Link the EntityStore identity created at StartProduction to the active
    /// factory object. The link is established at progress zero and is retained
    /// through completion and every delivery retry.
    pub(super) fn link_active_entity(
        &mut self,
        holder: FactoryHolder,
        entity_id: u64,
        start_price: i32,
    ) -> Option<u64> {
        let factory = self.registry.factories.get_mut(&holder)?;
        let object = factory.object.as_mut()?;
        if object.entity_id.is_none() {
            object.entity_id = Some(entity_id);
            // StartProduction4C9DEA samples Cost_Of after CreateInstance.
            // The same quote is retained separately on that Techno at4C9DED.
            factory.balance = seeded_balance(start_price);
        }
        object.entity_id
    }

    pub(super) fn mark_commander_order(&mut self, owner: InternedId, category: ProductionCategory) {
        if let Some(object) = self
            .registry
            .factories
            .get_mut(&FactoryHolder::House(owner, category))
            .and_then(|factory| factory.object.as_mut())
        {
            object.commander_order = true;
        }
    }

    /// Claim the local completion notification edge for the one active,
    /// completed object. Delivery refusal does not clear the object, so later
    /// retries observe `false`; StartProduction constructs the next head with
    /// a fresh `false` latch.
    pub(super) fn account_completed_object_once(
        &mut self,
        owner: InternedId,
        category: ProductionCategory,
    ) -> bool {
        let Some(factory) = self
            .registry
            .factories
            .get_mut(&FactoryHolder::House(owner, category))
        else {
            return false;
        };
        if factory.progress < PRODUCTION_STEPS {
            return false;
        }
        let Some(object) = factory.object.as_mut() else {
            return false;
        };
        if object.completion_accounted {
            return false;
        }
        object.completion_accounted = true;
        true
    }

    /// Strip6A8DD3 calls HasChanged4C9C60 before IsComplete4CA130. Validate
    /// the borrowed foreign identity before consuming +5D, even for an
    /// unfinished head. Repeated/stale cameo links cannot consume a new Factory.
    pub(super) fn take_changed_complete(
        &mut self,
        owner: InternedId,
        visit: super::ProductionFactoryVisit,
    ) -> bool {
        let Some(factory) = self
            .registry
            .factories
            .get_mut(&FactoryHolder::House(owner, visit.category))
        else {
            return false;
        };
        factory.insertion_seq == visit.construction_order
            && std::mem::take(&mut factory.changed)
            && factory.progress >= PRODUCTION_STEPS
            && factory.object.is_some()
    }

    /// The authoritative per-tick factory sweep (the charge flip). Walks the registry in
    /// construction (`insertion_seq`) order — the SAME order the hash folds in, and the
    /// order `LogicClass` runs `FactoryClass::AI` in — and, for each armed factory whose
    /// per-step cadence timer has expired, charges ONE step against the
    /// owner's REAL wallet (`house.economy.credits`) at its retained rate.
    /// Reproduces the engine's per-tick factory loop (C1), walked before the house tail.
    ///
    /// Borrow the house's sole economy directly, charging cash and accumulating
    /// spent credits together. Rate changes belong to the build-start and
    /// reached House power-assessment receivers, after this global sweep.
    pub(super) fn step_all(&mut self, houses: &mut crate::sim::houses::Houses, frame: u32) {
        // Sweep order = construction order (a strictly monotonic enqueue stamp at each
        // creation -> no ties -> total order -> deterministic). The sweep
        // creates and removes no factory, so it walks the stored order.
        let registry = &mut *self.registry;
        for (_, holder) in &registry.construction_order {
            let Some(f) = registry.factories.get_mut(holder) else {
                continue;
            };
            let owner = f.owner;
            // Only an armed, in-flight build steps: object held, not complete
            // (held for delivery), with the one suspension authority clear.
            // RESIDUAL: AI4C9B20 also steps a running Factory whose held
            // product PointerExpired4CA580 cleared, charging 0 per stage and
            // the whole Balance at stage 54. Trigger: a running product's
            // expiry; VERA destroys a product only through Abandon, which
            // suspends first, so no path reaches it. Effect if reached: the
            // build would freeze instead of finishing empty and charging.
            if f.object.is_none() || f.suspended || f.progress >= PRODUCTION_STEPS {
                continue;
            }
            let Some(house) = houses.get_mut(&owner) else {
                continue; // a vanished house is skipped (NEVER auto-create)
            };

            // (Cadence) `FactoryClass::AI @ 0x004C9B20` steps once the timer has run
            // out and a rate is set (`0x004C9B63..0x004C9B76`), restarting the timer
            // with the rate before it charges (`0x004C9B78..0x004C9B97`).
            if f.step_rate_frames == 0 || !f.step_timer.expired(frame as i32) {
                continue;
            }
            f.step_timer
                .start(frame as i32, i32::from(f.step_rate_frames));

            // (Charge) one authoritative step against the house's economy.
            // Clear the latched on-hold first so an under-funded build RE-ATTEMPTS this
            // cadence (gamemd re-checks affordability each step; advance_one_step's
            // on_hold gate exists for the off-path clone callers).
            f.on_hold = false;
            let outcome = f.advance_one_step(house.economy_mut());

            // Completion clears the rate and restarts the timer empty
            // (`0x004C9C0C..0x004C9C25`); the object is held for delivery.
            if matches!(outcome, StepOutcome::Completed) {
                f.step_rate_frames = 0;
                f.step_timer.start(frame as i32, 0);
            }
        }
    }

    /// Instant production, VERA-only (the developer trainer's Instant Build
    /// and a Wasm module's `InstantProduction`, RFC 0001 appendix 7.5): the
    /// owner's running builds of the factory kinds in `kinds` (bits in
    /// [`vera20k_wasm_ext::FACTORY_KINDS`] order, [`factory_kind_bit`])
    /// finish this frame, every remaining step paid through the existing
    /// payment/completion owner (`advance_one_step`). Held/paused factories
    /// stay held, a short wallet puts the build on hold as a step would, and
    /// delivery still runs normally.
    pub(super) fn complete_now(
        &mut self,
        houses: &mut crate::sim::houses::Houses,
        frame: u32,
        owner: InternedId,
        kinds: u8,
    ) {
        let registry = &mut *self.registry;
        for (_, holder) in &registry.construction_order {
            let Some(factory) = registry.factories.get_mut(holder) else {
                continue;
            };
            if factory.owner != owner
                || factory.object.is_none()
                || factory.suspended
                || kinds & factory_kind_bit(factory.category) == 0
            {
                continue;
            }
            let Some(house) = houses.get_mut(&owner) else {
                continue;
            };
            for _ in 0..PRODUCTION_STEPS {
                if factory.progress >= PRODUCTION_STEPS {
                    break;
                }
                factory.on_hold = false;
                if !matches!(
                    factory.advance_one_step(house.economy_mut()),
                    StepOutcome::Stepped
                ) {
                    break;
                }
            }
            if factory.progress >= PRODUCTION_STEPS {
                factory.step_rate_frames = 0;
                factory.step_timer.start(frame as i32, 0);
            }
        }
    }

    /// The ABANDON / ABANDON_ALL events for `type_id` in (owner, category):
    /// `HouseClass::Abandon_Production @ 0x004FAA10`. A single abandon removes
    /// the first queued copy and stops there (`0x004FAAEE`, `0x004FAB29`); with
    /// no queued copy, or for ABANDON_ALL once every copy is gone
    /// (`0x004FAB01..0x004FAB0B`), the active object goes if it is this type,
    /// finished or not (`0x004FAB3D..0x004FAB5E`), for the lifecycle owner to
    /// refund/destruction (`0x004FABA6`). The held pointer remains visible
    /// until that synchronous lifecycle owner finishes. The caller promotes
    /// the next queued build.
    pub(super) fn cancel_one(
        &mut self,
        owner: InternedId,
        category: ProductionCategory,
        type_id: Option<InternedId>,
        all: bool,
        build_cat: Option<BuildCategory>,
        building_queue: bool,
    ) -> CancelOutcome {
        let Some(f) = self
            .registry
            .factories
            .get_mut(&FactoryHolder::House(owner, category))
        else {
            return CancelOutcome::NoMatch;
        };
        // Indexed BuildCat0 first removes matching queued types. Nonzero
        // Building BuildCat and the -1 wildcard skip this arm4FAAC4..4FAB0B.
        // Phobos' `HouseClass_AbandonProduction_RewriteForBuilding @
        // 0x004FAAD8` replaces the 8-byte `test ecx,ecx / jne 0x004FABF6` at
        // the head of that arm, so a structure cancel removes one queued copy
        // before the held-product match. The compared value is computed here,
        // not passed in: `0x004FAA3A..0x004FAA58` loads the type's own
        // BuildCat (`[pType+0xE08]`) only for the two building RTTIs and
        // stores 0 otherwise, as it does for a negative index at
        // `0x004FAA29`. A `BuildingType` with no `BuildCat=` is 0 too
        // (constructor `0x0045DD9A`/`0x0045DDC7`), which is VERA's `None`.
        // The rewrite is unconditional in Phobos. VERA's own building queue
        // option reproduces it in a default build: with a multi-copy structure
        // queue, ABANDON_ALL must drain every queued copy of the clicked type
        // before abandoning the active build. Without either, a nonzero
        // BuildCat skips the arm and only the held product goes (`0x004FABF6`).
        let structure_abandon = cfg!(feature = "phobos") || building_queue;
        // Phobos' own guard inside that rewrite: a single cancel on a structure
        // strip holding no product skips the removal and takes the null-held
        // admit at `0x004FAB64`.
        let null_held_structure_skip = build_cat.is_some() && !all && f.object.is_none();
        let removes_queued_copies =
            build_cat.is_none() || (structure_abandon && !null_held_structure_skip);
        // The rewrite is only reached past `0x004FAAC5..0x004FAAD2` (a queued
        // entry and an index). Its structure ABANDON_ALL ends at CheckSame
        // (`0x004FAB3D`), whose null-held test (`0x004FAB45`) returns at
        // `0x004FAC9B`, so with nothing held it never reaches the admit.
        let rewrite_returns_null_held = structure_abandon
            && build_cat.is_some()
            && all
            && f.object.is_none()
            && type_id.is_some()
            && !f.queue.is_empty();
        let mut removed = false;
        // `FactoryClass::RemoveFromQueue @ 0x004CA620` (4FAAEE, and 4FAB04 per
        // copy for ABANDON_ALL) removes the first queued copy, keeping order.
        if let Some(type_id) = type_id
            && removes_queued_copies
        {
            while let Some(index) = f.queue.iter().position(|entry| entry.type_id == type_id) {
                f.queue.remove(index);
                removed = true;
                if !all {
                    return CancelOutcome::QueuedRemoved;
                }
            }
        }
        if f.object
            .as_ref()
            .is_some_and(|object| type_id.is_none_or(|type_id| object.type_id == type_id))
        {
            return CancelOutcome::AbandonedActive(f.pending_abandonment().unwrap());
        }
        //4FAB45 NULL-held indexed BuildCat0 refuses. Wildcard and nonzero
        //BuildCat proceed to the ordinary prefix and queue-count policy.
        if f.object.is_none()
            && (type_id.is_none() || build_cat.is_some())
            && !rewrite_returns_null_held
        {
            return CancelOutcome::AdmittedEmpty;
        }
        if removed {
            CancelOutcome::QueuedRemoved
        } else {
            CancelOutcome::NoMatch
        }
    }
}

#[cfg(all(test, tests_sim_production))]
#[path = "ares_build_time_tests.rs"]
mod ares_build_time_tests;

#[cfg(all(test, tests_sim_production))]
mod tests {
    use super::*;

    // ---- P3 set_rate / charge tests ----

    // ---- P4 cancel / refund / FIFO tests ----

    /// Insert a factory at (owner, category) into a registry (test helper; the
    /// `factories` map is private but in-module).
    fn reg_with(owner: InternedId, category: ProductionCategory, f: Factory) -> FactoryRegistry {
        let mut reg = FactoryRegistry::default();
        reg.insert(
            FactoryHolder::House(owner, category),
            Factory {
                owner,
                category,
                ..f
            },
        );
        reg
    }

    /// Test queue entry of `ty` (stamp/ETA irrelevant to these direct-call unit tests).
    fn qe(ty: InternedId) -> QueueEntry {
        QueueEntry {
            type_id: ty,
            enqueue_order: 0,
        }
    }

    /// ABANDON_ALL on a structure under that rewrite drains every queued copy
    /// and then falls to the held-product match, as the mobile arm already does.
    #[test]
    fn cancel_all_structures_drain_the_queue_then_the_held_product() {
        let owner = InternedId::default();
        let a = InternedId::from_index(1);
        let b = InternedId::from_index(2);
        let f = Factory {
            owner,
            category: ProductionCategory::Building,
            object: Some(PendingObject {
                type_id: a,
                entity_id: None,
                ..PendingObject::default()
            }),
            balance: 600,
            progress: 20,
            queue: std::collections::VecDeque::from(vec![qe(a), qe(b), qe(a)]),
            ..Factory::default()
        };
        let mut reg = reg_with(owner, ProductionCategory::Building, f);
        let outcome = reg.edit().cancel_one(
            owner,
            ProductionCategory::Building,
            Some(a),
            true,
            Some(BuildCategory::Power),
            false,
        );
        let queue: Vec<InternedId> = reg
            .view(owner, ProductionCategory::Building)
            .unwrap()
            .queue
            .iter()
            .map(|e| e.type_id)
            .collect();
        if cfg!(feature = "phobos") {
            assert!(matches!(outcome, CancelOutcome::AbandonedActive(_)));
            assert_eq!(queue, vec![b], "both queued copies drain, B stays");
        } else {
            assert!(matches!(outcome, CancelOutcome::AbandonedActive(_)));
            assert_eq!(queue, vec![a, b, a], "vanilla leaves the queue intact");
        }
    }

    /// VERA's Building Production Queue is a player option available in a
    /// default build. Shift + right-click sends ABANDON_ALL for the clicked
    /// type, which must drain every queued copy of that type before the held
    /// product, exactly as Phobos' unconditional rewrite does. Without the
    /// option the default build keeps vanilla's queue-intact behavior.
    #[test]
    fn building_queue_option_drains_copies_in_a_default_build() {
        let owner = InternedId::default();
        let a = InternedId::from_index(1);
        let b = InternedId::from_index(2);
        let factory = || Factory {
            owner,
            category: ProductionCategory::Building,
            object: Some(PendingObject {
                type_id: a,
                entity_id: None,
                ..PendingObject::default()
            }),
            balance: 600,
            progress: 20,
            queue: std::collections::VecDeque::from(vec![qe(a), qe(b), qe(a)]),
            ..Factory::default()
        };
        let drain = |building_queue: bool| {
            let mut reg = reg_with(owner, ProductionCategory::Building, factory());
            let outcome = reg.edit().cancel_one(
                owner,
                ProductionCategory::Building,
                Some(a),
                true,
                Some(BuildCategory::Power),
                building_queue,
            );
            let queue: Vec<InternedId> = reg
                .view(owner, ProductionCategory::Building)
                .unwrap()
                .queue
                .iter()
                .map(|e| e.type_id)
                .collect();
            (outcome, queue)
        };

        // With the option on, both A copies drain before the active A is
        // abandoned, and B stays — in every build, Phobos or default.
        let (outcome, queue) = drain(true);
        assert!(matches!(outcome, CancelOutcome::AbandonedActive(_)));
        assert_eq!(queue, vec![b], "all copies of the clicked type drain");

        // With it off, only a default build keeps vanilla's queue intact;
        // Phobos drains regardless because its rewrite is unconditional.
        let (_, queue) = drain(false);
        if cfg!(feature = "phobos") {
            assert_eq!(queue, vec![b]);
        } else {
            assert_eq!(queue, vec![a, b, a], "no option keeps vanilla behavior");
        }
    }

    // ---- P5a category_for_object routing delegate ----
}
