//! The native corpus contains full estimator rows and direct kernel rows.
//! Only actual observed `489180` invocations are compared here: this does not
//! claim implementation of the surrounding estimated-damage factor pipeline.

use super::*;
#[test]
fn parser_admitted_percent_overflow_uses_native_masked_kernel() {
    use crate::rules::ini_parser::IniFile;
    use crate::rules::warhead_type::WarheadType;

    // Native exceptional_percent_{7f800000,ff800000}_{0,1}_0 rows:
    // spread0 bypasses interpolation; spread1 produces an invalid cancellation
    // then original _ftol's low32 indefinite. The complete parser admits these.
    for authored in ["1e40", "-1e40"] {
        for (spread, expected) in [(0, 100), (1, 0)] {
            let ini = IniFile::from_str(&format!(
                "[WH]\nCellSpread={spread}\nPercentAtMax={authored}\n"
            ));
            let warhead = WarheadType::from_ini_section("WH", ini.section("WH").unwrap());
            assert!(warhead.percent_at_max_f64.is_infinite());
            let actual = apply_warhead_damage(
                100,
                warhead.cell_spread_f64,
                warhead.percent_at_max_f64,
                warhead
                    .interaction(crate::rules::armor::armor_index("plate"))
                    .multiplier(),
                0,
                false,
                i32::MAX,
            );
            assert_eq!(actual, expected, "PAM={authored}, spread={spread}");
        }
    }
}

#[test]
fn native_binary32_spill_can_change_distance_zero_damage() {
    let run = |spread| {
        apply_warhead_damage(
            16_777_217,
            spread,
            0.0,
            NativeF64Bits::ONE,
            0,
            false,
            i32::MAX,
        )
    };
    assert_eq!(run(1.0), 16_777_216);
    assert_eq!(run(0.0), 16_777_217);
}
