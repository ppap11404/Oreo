//! The two production Firepower consumers must read the one House bias owner.
//! Arithmetic expected values come from the existing original fire/estimator
//! corpora; these checks cover the binding of that owner to both call sites.

#[test]
#[cfg(feature = "phobos")]
fn phobos_firepower_multiplier_folds_the_constructor_stages() {
    use crate::util::native_x87::{NativeF32Bits, NativeF64Bits};

    let stages = super::damage::attacker::FireDamageStages {
        house_firepower: NativeF64Bits::from_bits(1.5_f64.to_bits()),
        unit_firepower: NativeF64Bits::from_bits(2.0_f64.to_bits()),
        rank_firepower: Some(NativeF64Bits::from_bits(1.2_f64.to_bits())),
        occupied: Some(NativeF32Bits::from_bits(0.5_f32.to_bits())),
        bunkered: None,
        open_topped: None,
        ae_firepower: 1.1,
    };
    let value = super::phobos_firepower_multiplier(&stages);
    assert!((f64::from_bits(value.bits()) - 1.98).abs() < 1e-12);
}
