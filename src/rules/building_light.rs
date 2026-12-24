//! Retained BuildingType radius-light inputs, before LightSource construction.
//!
//! Constructor45DE12..45DE33 and reader460C8C..460DCA own these integers.
//! Each admitted type section re-reads all five keys. Crucially, the four
//! ReadDouble defaults use signed integer division by1000, not a fractional
//! conversion. A sound-only map override therefore clears a stock .01 lamp.
//! Native execution and its limits: tools/spatial_oracle/building_body_rules.py
//! `--lights`, building_light_fields.json and its metadata sidecar.

use crate::rules::ini_parser::IniSection;
use crate::util::native_x87::{MaskedX87Chop53 as X87, NativeF64Bits};

/// ProcessedType owns mutation during Rules passes; ObjectType receives an
/// immutable projection. LightSource consumers use these units directly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct BuildingLightRules {
    visibility_leptons: i32,
    intensity_units: i32,
    tint_units: [i32; 3],
}

impl Default for BuildingLightRules {
    fn default() -> Self {
        Self {
            visibility_leptons: 5000,
            intensity_units: 0,
            // Native45DE1C loads0xF4240 before storing all three channels.
            // This is1000.0 on the reader's scale, not a guessed unity tint.
            tint_units: [1_000_000; 3],
        }
    }
}

impl BuildingLightRules {
    pub const fn visibility_leptons(self) -> i32 {
        self.visibility_leptons
    }

    pub const fn intensity_units(self) -> i32 {
        self.intensity_units
    }

    pub const fn tint_units(self) -> [i32; 3] {
        self.tint_units
    }

    /// Call only for a reached, exact-case BuildingType Rules section.
    pub(crate) fn read_pass(&mut self, section: &IniSection) {
        self.visibility_leptons = section.read_int("LightVisibility", self.visibility_leptons);
        self.intensity_units = read_units(section, "LightIntensity", self.intensity_units);
        for (field, key) in
            self.tint_units
                .iter_mut()
                .zip(["LightRedTint", "LightGreenTint", "LightBlueTint"])
        {
            *field = read_units(section, key, *field);
        }
    }
}

fn read_units(section: &IniSection, key: &str, current: i32) -> i32 {
    //460CAC/460CB4 IMUL+SAR implements signed /1000 before FILD. The
    // ReadDouble's widened value is multiplied by1000, then biased by .1
    // (7E3860). Binary64 suffices for the executed retail/control corpus;
    // arbitrary extreme mod-value rounding is not certified. Reuse only the
    // existing ftol conversion for its low-dword/invalid semantics, rather
    // than Rust's saturating float cast or a second x87 arithmetic model.
    let value = section.read_double(key, f64::from(current / 1000));
    X87::ftol_i32_low_masked(X87::load_f64(NativeF64Bits::from_bits(
        (value * 1000.0 + 0.1).to_bits(),
    )))
}
