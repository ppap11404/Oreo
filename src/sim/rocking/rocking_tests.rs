//! Consumers of unmodified original70B280/70B570 execution. Expected
//! state words are native output, not calculations from the Rust formula.

use super::{RockerImpulse, RockingState, apply_rocker_impulse};
use crate::util::fixed_math::SimFixed;
use crate::util::native_x87::NativeF32Bits;
fn state(bits: [u32; 4]) -> RockingState {
    RockingState {
        angle_sideways: NativeF32Bits::from_bits(bits[0]),
        angle_forwards: NativeF32Bits::from_bits(bits[1]),
        vel_sideways: NativeF32Bits::from_bits(bits[2]),
        vel_forwards: NativeF32Bits::from_bits(bits[3]),
    }
}

#[test]
fn rejected_loaded_model_gate_preserves_sparse_state_and_existing_rates() {
    //70B29E is a plain early return; neither allocation nor state writes.
    let request = RockerImpulse {
        position: [2432, 2176, 0],
        origin: [2432, 2178, 0],
        body_facing: 0,
        force: NativeF32Bits::from_bits(0x3fc0_0000),
        weight: SimFixed::ONE,
        no_dampen: false,
        has_loaded_voxel: false,
    };
    let mut absent = None;
    assert!(!apply_rocker_impulse(&mut absent, request));
    assert!(absent.is_none());
    let mut present = Some(Box::new(state([0, 0, 0x3ca3_d70a, 0xbca3_d70a])));
    let before = present.as_deref().unwrap().native_bits();
    assert!(!apply_rocker_impulse(&mut present, request));
    assert_eq!(present.as_deref().unwrap().native_bits(), before);
}
