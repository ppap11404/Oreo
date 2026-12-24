//! Original RadSite/Cell operation and store boundaries, including the
//! overlap threshold that changes a stock DOG's first-pulse survival.

use super::*;
use crate::util::save_codec;

#[test]
fn restore_rejects_missing_or_duplicate_radiation_update_slots() {
    use crate::sim::snapshot::SnapshotRestoreError;
    let mut sim = crate::sim::world::Simulation::new();
    sim.radiation.apply_detonation(
        RadDetonation {
            rx: 10,
            ry: 10,
            rad_level: 500,
            spread: 2,
            rad_type: None,
            firing_house: None,
            invoker: None,
        },
        0,
        &sim.session.theater(),
        RuleSet::empty_for_test(),
        None,
        &mut crate::sim::light_sources::LightingSources::default(),
    );
    sim.radiation.creation_order.push((10, 10));
    assert_eq!(
        sim.restore_after_snapshot_load(),
        Err(SnapshotRestoreError::InvalidRadiationSiteOrder(
            "duplicate radiation site in update order"
        ))
    );
    sim.radiation.creation_order.clear();
    assert_eq!(
        sim.restore_after_snapshot_load(),
        Err(SnapshotRestoreError::InvalidRadiationSiteOrder(
            "radiation site is missing from update order"
        ))
    );
}

#[test]
fn equal_current_fields_with_different_update_order_hash_differently() {
    let mut forward = crate::sim::world::Simulation::new();
    let mut reverse = crate::sim::world::Simulation::new();
    let centers = [(17, 24), (31, 24)];
    for (world, order) in [
        (&mut forward, centers),
        (&mut reverse, [centers[1], centers[0]]),
    ] {
        for (rx, ry) in order {
            world.radiation.apply_detonation(
                RadDetonation {
                    rx,
                    ry,
                    rad_level: 500,
                    spread: 10,
                    rad_type: None,
                    firing_house: None,
                    invoker: None,
                },
                0,
                &world.session.theater(),
                RuleSet::empty_for_test(),
                None,
                &mut crate::sim::light_sources::LightingSources::default(),
            );
        }
    }
    let bits = |state: &RadiationState| {
        state
            .iter_cells()
            .map(|(cell, level)| (cell, level.to_bits()))
            .collect::<Vec<_>>()
    };
    assert_eq!(bits(&forward.radiation), bits(&reverse.radiation));
    assert_ne!(
        forward.state_hash(),
        reverse.state_hash(),
        "equal current levels must not hide a different future subtraction order"
    );
}

#[test]
fn serialized_radius_that_changes_future_decay_is_hash_relevant() {
    let mut original = crate::sim::world::Simulation::new();
    original.radiation.apply_detonation(
        RadDetonation {
            rx: 17,
            ry: 24,
            rad_level: 500,
            spread: 10,
            rad_type: None,
            firing_house: None,
            invoker: None,
        },
        0,
        &original.session.theater(),
        RuleSet::empty_for_test(),
        None,
        &mut crate::sim::light_sources::LightingSources::default(),
    );
    let mut restored = crate::sim::world::Simulation::new();
    restored.radiation =
        save_codec::deserialize(&save_codec::serialize(&original.radiation).unwrap()).unwrap();
    restored
        .radiation
        .sites
        .get_mut(&(17, 24))
        .unwrap()
        .radius_leptons += 1;
    assert_eq!(original.restore_after_snapshot_load(), Ok(()));
    assert_eq!(restored.restore_after_snapshot_load(), Ok(()));
    assert_eq!(
        original.radiation.cell_level((24, 24)).to_bits(),
        restored.radiation.cell_level((24, 24)).to_bits()
    );
    assert_ne!(
        original.state_hash(),
        restored.state_hash(),
        "admitted saved radii control future decay even with equal current cells"
    );
}
