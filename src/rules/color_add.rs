//! Source-ordered `[ColorAdd]` rules data retained for later rendering consumers.
//!
//! The three channel values are raw RGB565 magnitudes, not display RGB bytes.
//! This module assigns no consumer meaning to the fixed native slots.

use crate::rules::ini_parser::{IniFile, IniSection};

/// Triples reserved before RulesClass's four AudioVisual color selectors.
pub const COLOR_ADD_SLOT_COUNT: usize = 16;

/// One source entry in the fixed `[ColorAdd]` table.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct ColorAddEntry {
    /// Exact key spelling retained from the source section; `None` marks an unused tail slot.
    pub name: Option<String>,
    /// Raw RGB565 channel magnitudes. These values are deliberately not normalized.
    pub rgb: [u8; 3],
}

/// Rules-owned fixed `[ColorAdd]` table in source declaration order.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ColorAddTable {
    slots: [ColorAddEntry; COLOR_ADD_SLOT_COUNT],
}

impl Default for ColorAddTable {
    fn default() -> Self {
        // RulesClass665650 initializes all16 triples to black before Process.
        // Original prefilled constructor control: tools/berserk_color.json.
        Self {
            slots: std::array::from_fn(|_| ColorAddEntry::default()),
        }
    }
}

impl ColorAddTable {
    /// Parse at most 16 source entries, leaving the unused tail zero-filled.
    #[cfg(any(test, feature = "test-support"))]
    pub fn from_ini(ini: &IniFile) -> Self {
        let mut table = Self::default();
        table.apply_pass(ini);
        table
    }

    /// ReadColorAdd66D480, Process668C03..668C8B and Reset668B13..668B8E
    /// enumerate the current section from slot 0, retaining its current tail.
    /// Full Reset clears the table before LANG and that final root loop.
    /// Names are diagnostic; native consumers use only slot indexes.
    /// RESIDUAL: native enumeration has no 16-entry clamp and overwrites
    /// adjacent Rules bytes on longer custom sections; VERA truncates to the
    /// actual table to preserve memory safety. Stock has 14 entries. Consumed
    /// original controls, including entry 17 overwriting LaserTargetColor:
    /// tools/berserk_color.json.
    pub(crate) fn apply_pass(&mut self, ini: &IniFile) {
        let Some(section) = ini.section("ColorAdd") else {
            return;
        };
        // The original loop reuses ReadColorRGB474B50's scanf destinations.
        // RESIDUAL: before its first successful scan these are uninitialized
        // native stack words. VERA starts them at 0 for deterministic recovery;
        // subsequent incomplete scans retain native per-channel carry.
        let mut scan_locals = [0; 3];
        for (slot, key) in self.slots.iter_mut().zip(section.keys()) {
            *slot = ColorAddEntry {
                name: Some(key.to_string()),
                rgb: section.read_color_rgb(key, [0; 3], Some(&mut scan_locals)),
            };
        }
    }

    /// Read-only source order; mutations remain with the retained rules owner.
    #[cfg(any(test, feature = "test-support"))]
    pub fn entries(&self) -> &[ColorAddEntry; COLOR_ADD_SLOT_COUNT] {
        &self.slots
    }

    /// The colour word a draw ORs into its pixels for the entry at `index`, as
    /// `BuildingClass_DrawBody` converts it (`0x0043D44F..0x0043D4E9`; its other
    /// readers repeat the conversion): the RGB565 arm of the pixel format
    /// `0x004BBC90` reports (format 2, the active retail one) falls through the
    /// other two, so the word is `R<<11 | G<<5 | B`, `R<<11 | (G>>1)<<6 | B` and
    /// `R<<10 | (G>>1)<<5 | B` together, of which the blitters OR the low 16
    /// bits (`0x00494CD9`). Executed: `tools/superweapon_oracle.py`
    /// `building_colour_word`.
    ///
    /// RESIDUAL: an index outside the table reads the Rules bytes after it
    /// natively; VERA answers 0. Retail's indexes are all inside it.
    pub fn rgb565_word(&self, index: i32) -> u16 {
        let Some(entry) = usize::try_from(index).ok().and_then(|i| self.slots.get(i)) else {
            return 0;
        };
        let [r, g, b] = entry.rgb.map(u32::from);
        let word =
            (r << 11 | g << 5 | b) | (r << 11 | (g >> 1) << 6 | b) | (r << 10 | (g >> 1) << 5 | b);
        word as u16
    }

    /// Phobos `GeneralUtils::GetColorFromColorAdd`
    /// (`src/Utilities/GeneralUtils.cpp`): its pixel-format switch breaks after
    /// the RGB565 arm, so unlike [`Self::rgb565_word`] the word is only
    /// `R<<11 | G<<5 | B`. With `[AudioVisual] ColorAddUse8BitRGB=yes` it
    /// instead runs `Drawing::RGB_To_Int`, whose RGB565 shifts (`Drawing.h`,
    /// the retail primary surface) downscale the entry's 0..=255 channels to
    /// `R>>3<<11 | G>>2<<5 | B>>3`. An index outside the table answers 0.
    pub fn phobos_word(&self, index: i32, use_8bit_rgb: bool) -> u16 {
        let Some(entry) = usize::try_from(index).ok().and_then(|i| self.slots.get(i)) else {
            return 0;
        };
        let [r, g, b] = entry.rgb.map(u32::from);
        if use_8bit_rgb {
            ((r >> 3) << 11 | (g >> 2) << 5 | (b >> 3)) as u16
        } else {
            (r << 11 | g << 5 | b) as u16
        }
    }
}

/// ReadAudioVisual6691E0's signed ColorAdd indexes (Rules+18A4..18B0).
/// The live registry owns their process lifetime; RuleSet receives a projection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ColorAddSelectors {
    laser_target_color: i32,
    iron_curtain_color: i32,
    berserk_color: i32,
    force_shield_color: i32,
}

impl ColorAddSelectors {
    /// Constructor6678AA/6678B0/6678B6/6678C1 initializes all four to0.
    /// AudioVisual66B818..66B891 reads exact-case keys in this order with
    /// each retained field as its ReadInt5276D0 default; there is no clamp.
    /// Original constructor/reader controls: tools/berserk_color.json.
    pub(crate) fn read_pass(&mut self, section: &IniSection) {
        self.laser_target_color = section.read_int("LaserTargetColor", self.laser_target_color);
        self.iron_curtain_color = section.read_int("IronCurtainColor", self.iron_curtain_color);
        self.berserk_color = section.read_int("BerserkColor", self.berserk_color);
        self.force_shield_color = section.read_int("ForceShieldColor", self.force_shield_color);
    }

    pub(crate) fn laser_target_color(self) -> i32 {
        self.laser_target_color
    }
    pub(crate) fn iron_curtain_color(self) -> i32 {
        self.iron_curtain_color
    }
    pub(crate) fn berserk_color(self) -> i32 {
        self.berserk_color
    }
    pub(crate) fn force_shield_color(self) -> i32 {
        self.force_shield_color
    }
}

#[cfg(all(test, tests_rules_a_n))]
mod tests {
    use super::*;

    #[test]
    fn phobos_color_add_word_switches_to_eight_bit_rgb() {
        let mut table = ColorAddTable::default();
        table.slots[0].rgb = [24, 56, 0];
        table.slots[1].rgb = [248, 4, 8];
        // The RGB565-magnitude form keeps 24/56 as the red and green fields;
        // the native multi-format word also ORs the other two arms.
        assert_eq!(table.phobos_word(0, false), 0xC700);
        assert_ne!(table.rgb565_word(0), table.phobos_word(0, false));
        // ColorAddUse8BitRGB=yes routes through Drawing::RGB_To_Int with the
        // retail RGB565 shifts: R>>3<<11 | G>>2<<5 | B>>3.
        assert_eq!(table.phobos_word(1, true), 0xF821);
        assert_eq!(table.phobos_word(1, false), 0xC088);
        assert_eq!(table.phobos_word(99, false), 0);
    }

    #[test]
    fn color_add_use_8bit_rgb_is_a_phobos_audio_visual_key() {
        use crate::rules::ini_parser::IniFile;
        use crate::rules::ruleset::RuleSet;

        let off = RuleSet::from_ini(&IniFile::from_str("[AudioVisual]\n")).unwrap();
        assert!(!off.general.color_add_use_8bit_rgb);
        let on = RuleSet::from_ini(&IniFile::from_str(
            "[AudioVisual]\nColorAddUse8BitRGB=yes\n",
        ))
        .unwrap();
        assert!(on.general.color_add_use_8bit_rgb);
        assert!(on.phobos(), "the Phobos reader marks the key's presence");
    }

    #[test]
    fn retained_color_defaults_survive_serialization_handoff() {
        use crate::rules::native_processing::RulesLayerStack;
        use crate::rules::ruleset::RuleSet;
        let root = IniFile::from_str(
            "[ColorAdd]\nA=1,2,3\nB=4,5,6\nC=7,8,9\n[AudioVisual]\nLaserTargetColor=4\nIronCurtainColor=9\nBerserkColor=4\nForceShieldColor=6\n",
        );
        let processed = RulesLayerStack::new(root).process().unwrap();
        let saved: crate::rules::native_processing::ProcessedRulesLayers =
            crate::util::save_codec::deserialize(
                &crate::util::save_codec::serialize(&processed).unwrap(),
            )
            .unwrap();
        let (_, trace) = saved.into_ini_and_native_type_construction_trace();
        let registry = trace.into_registry_state_discarding_events();
        let continued = RulesLayerStack::new(IniFile::from_str("[AudioVisual]\nberserkcolor=99\n"))
            .process_with_fixed_art_and_registry_state(&IniFile::empty(), registry)
            .unwrap();
        let rules = RuleSet::from_processed_rules(&continued).unwrap();
        assert_eq!(rules.general.berserk_color, 4);
        assert_eq!(rules.general.iron_curtain_color, 9);
        assert_eq!(rules.general.laser_target_color, 4);
        assert_eq!(rules.general.force_shield_color, 6);
        assert_eq!(rules.color_add.slots[1].rgb, [4, 5, 6]);
    }

    #[test]
    fn later_rules_color_add_replaces_prefix_and_retains_tail() {
        use crate::rules::native_processing::{RulesLayerKind, RulesLayerStack};
        use crate::rules::ruleset::RuleSet;
        let mut layers = RulesLayerStack::new(IniFile::from_str(
            "[ColorAdd]\nFirst=1,2,3\nSecond=4,5,6\nThird=7,8,9\n",
        ));
        // ReadColorAdd66D480 and Process668C03..668C8B restart at index0
        // for this section; they retain all slots after its last entry.
        layers.push(
            RulesLayerKind::GameMode,
            IniFile::from_str("[ColorAdd]\nSecond=0,0,24\n"),
        );
        layers.push(RulesLayerKind::Scenario, IniFile::empty());
        let rules = RuleSet::from_rules_layers(&layers).unwrap();
        assert_eq!(rules.color_add.slots[0].rgb, [0, 0, 24]);
        assert_eq!(rules.color_add.slots[1].rgb, [4, 5, 6]);
        assert_eq!(rules.color_add.slots[2].rgb, [7, 8, 9]);
    }
}
