//! Radar availability detection and radar-event requests.
//!
//! Map `[Basic] FreeRadar` enables radar independently of buildings and power.
//! Otherwise buildings with `Radar=yes` provide the tactical
//! radar; `SpySat=yes` is handled by the separate shroud-reveal path. The
//! ordinary provider branch goes offline at negative house power balance.
//!
//! Radar events themselves are client-local: native `RadarClass` keeps one
//! event array per process beside its radar surfaces. The simulation therefore
//! only names the event it reached ([`RadarEventRequest`]);
//! `render::radar::events` owns admission, dedup, animation and the Spacebar
//! review ring.
//!
//! ## Dependency rules
//! - Part of sim/ — depends on rules/, map/ (via entity components).
//! - NEVER depends on render/, ui/, audio/, net/.

use crate::rules::ruleset::RuleSet;
use crate::sim::world::Simulation;

/// The owner's radar as its House last assessed it.
///
/// Native House `0x00508DF0` denies radar while the House's radar outage runs,
/// then grants it for Scenario+34A4 (map FreeRadar) before power and
/// providers: a building provides radar if its ObjectType has `Radar=yes` and
/// the house is not in low power. This is a house-level gate; stock Allied
/// `GAAIRC` and `AMRADR` omit `Powered=yes`. The app supplies its preferred
/// local owner.
pub fn has_radar_for_owner(sim: &Simulation, _rules: &RuleSet, owner: &str) -> bool {
    let Some(owner_id) = sim.interner.get(owner) else {
        return false;
    };
    crate::sim::power_system::has_active_radar(sim.power_states.as_map(), owner_id)
}

/// Native runtime radar event type (`CreateRadarEvent @ 0x0065FA70`'s ECX).
/// The discriminant indexes the client's compiled type table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[repr(u8)]
pub enum RadarEventType {
    Combat = 0,
    Noncombat = 1,
    Dropzone = 2,
    BaseUnderAttack = 3,
    HarvesterUnderAttack = 4,
    EnemyObjectSensed = 5,
    UnitReady = 6,
    UnitLost = 7,
    UnitRepaired = 8,
    SpyInfiltration = 9,
    BuildingCaptured = 10,
    BeaconPlaced = 11,
    ConstructionComplete = 12,
    ImpactSilent = 13,
    BridgeRepaired = 14,
    StructureAbandoned = 15,
    AllyUnderAttack = 16,
}

impl TryFrom<i32> for RadarEventType {
    type Error = ();

    /// The compiled65FA70 type-table ordinal. Invalid native array indexes
    /// are rejected rather than addressing memory outside the table.
    fn try_from(index: i32) -> Result<Self, Self::Error> {
        Ok(match index {
            0 => Self::Combat,
            1 => Self::Noncombat,
            2 => Self::Dropzone,
            3 => Self::BaseUnderAttack,
            4 => Self::HarvesterUnderAttack,
            5 => Self::EnemyObjectSensed,
            6 => Self::UnitReady,
            7 => Self::UnitLost,
            8 => Self::UnitRepaired,
            9 => Self::SpyInfiltration,
            10 => Self::BuildingCaptured,
            11 => Self::BeaconPlaced,
            12 => Self::ConstructionComplete,
            13 => Self::ImpactSilent,
            14 => Self::BridgeRepaired,
            15 => Self::StructureAbandoned,
            16 => Self::AllyUnderAttack,
            _ => return Err(()),
        })
    }
}

/// A `CreateRadarEvent(type, cell)` call the simulation reached.
///
/// It carries no acceptance result: the live event array that dedupes it is
/// the local client's, so the consumer that filters the event to the local
/// player also decides admission and any EVA line gated on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RadarEventRequest {
    pub event_type: RadarEventType,
    /// Isometric cell of the event.
    pub rx: u16,
    pub ry: u16,
}

impl RadarEventRequest {
    pub const fn new(event_type: RadarEventType, rx: u16, ry: u16) -> Self {
        Self { event_type, rx, ry }
    }
}
