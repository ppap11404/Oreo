//! App-owned runtime for transient combat-light presentation.
//!
//! The simulation emits receiver facts; this module materializes the native
//! 24-byte light-vector payload, ages it on committed logic frames, and hands
//! reverse insertion order to the dedicated tactical renderer. It deliberately
//! owns no gameplay state and never enters snapshots or world hashes.

use crate::rules::ruleset::RuleSet;
use crate::sim::combat::CombatLightRequest;
use crate::sim::intern::StringInterner;
use crate::sim::projectile::ProjectileCoord;

use super::detail::DetailState;

const STAGE_STEP: u8 = 8;
const EXPIRE_STAGE: u8 = 0x50;

/// Native stage-to-surface scale table. Persistent lights only observe the
/// entries at stages 0, 8, ..., 72, but retaining the complete table makes the
/// integer indexing contract explicit.
#[rustfmt::skip]
const STAGE_SCALE: [u8; 90] = [
     5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55, 60, 61, 62, 63, 63,
    63, 62, 61, 60, 59, 58, 57, 56, 55, 54, 53, 52, 51, 50, 49, 48,
    47, 46, 45, 44, 43, 42, 41, 40, 39, 38, 37, 36, 35, 34, 33, 32,
    31, 30, 29, 28, 27, 26, 25, 24, 23, 22, 21, 20, 19, 18, 17, 16,
    15, 14, 13, 12, 11, 10,  9,  8,  7,  6,  5,  4,  3,  2,  1,  0,
    64,65,66,67,68,69,70,71,72,73,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CombatLight {
    pub coord: ProjectileCoord,
    pub stage: u8,
    pub base_size: i32,
    pub flags: u32,
}

impl CombatLight {
    /// Spotlight5FF850's shared admission and stage selection. Both temporary
    /// System62E280 lights and the later5FFFA0 vector call this owner.
    pub(crate) fn draw_record(self, detail: &mut DetailState) -> Option<CombatLightDrawRecord> {
        if self.flags & 0xE == 0 && detail.frame_rate() < detail.minimum_frame_rate() {
            return None;
        }
        Some(CombatLightDrawRecord {
            coord: self.coord,
            surface_index: scaled_surface_index(self.base_size, self.stage),
            flags: self.flags,
        })
    }
}

/// ParticleSystemDraw62E280 constructs/draws/destroys one temporary Spotlight.
/// F4 is the current stage, independent of persistent light ageing. The body
/// continues drawing after F0 ends while its children remain registered.
pub(crate) fn particle_system_light(
    system: &crate::sim::particles::ParticleSystem,
    kind: &crate::rules::particle_system_type::ParticleSystemType,
    detail: &mut DetailState,
    ares: bool,
) -> Option<CombatLightDrawRecord> {
    let count =
        i32::try_from(system.particles().len()).expect("native particle vector count fits i32");
    // Ares 3.0 ParticleSystemClass_Draw (Ares.dll 10029050, hook 0x62E2AD on
    // the count read, resuming at 0x62E2B3): its Spark/Railgun records count
    // too, and `ParticleCap=0` counts nothing instead of dividing by zero.
    // `ares` is [`RuleSet::ares`](crate::rules::ruleset::RuleSet::ares).
    let count = if !ares {
        count
    } else if kind.particle_cap == 0 {
        0
    } else {
        count.saturating_add(system.ares().map_or(0, |ext| {
            i32::try_from(ext.particles().len()).unwrap_or(i32::MAX)
        }))
    };
    if !kind.one_frame_light || kind.light_size <= 0 || count <= 0 {
        return None;
    }
    let base_size = system_light_base_size(count, kind.particle_cap, kind.light_size).ok()?;
    CombatLight {
        coord: ProjectileCoord::new(system.coords().x, system.coords().y, system.coords().z),
        stage: system.facing(),
        base_size,
        flags: 0,
    }
    .draw_record(detail)
}

fn system_light_base_size(
    count: i32,
    cap: i32,
    light_size: i32,
) -> Result<i32, crate::util::native_x87::NativeX87Error> {
    use crate::util::native_x87::{NativeF32Bits, NativeF64Bits, X87Chop53 as X, X87Ordering};
    // Original62E280: division, binary64 lower clamp7E3550,
    // binary32 upper clamp7E2AC8, multiplication then Math::ftol.
    // Consumed original controls: procedural_drawing_oracle/welding.json.
    let minimum = X::load_f64(NativeF64Bits::from_bits(0x3fd9_9999_9999_999a))?;
    let maximum = X::load_f32(NativeF32Bits::from_bits(0x3f80_0000))?;
    // `ParticleCap=0` (mod data): FIDIV of a positive count by zero gives +inf
    // under the masked zero-divide, which the upper clamp makes 1.0.
    let mut ratio = if cap == 0 {
        maximum
    } else {
        X::div(X::load_i32(count), X::load_i32(cap))?
    };
    if X::compare(ratio, minimum) == X87Ordering::Less {
        ratio = minimum;
    }
    if X::compare(ratio, maximum) == X87Ordering::Greater {
        ratio = maximum;
    }
    Ok(X::ftol_i64(X::mul(ratio, X::load_i32(light_size)))? as i32)
}

#[derive(Debug, serde::Serialize)]
pub(crate) struct CombatLightObservation {
    coord: [i32; 3],
    stage: u8,
    base_size: i32,
    flags: u32,
    surface_index: i32,
}

pub(crate) use crate::render::combat_light::CombatLightDrawRecord;

#[derive(Debug, Default)]
pub(crate) struct CombatLightRuntime {
    entries: Vec<CombatLight>,
}

impl CombatLightRuntime {
    pub(crate) fn observations(&self) -> impl Iterator<Item = CombatLightObservation> + '_ {
        self.entries.iter().map(|entry| CombatLightObservation {
            coord: [entry.coord.x, entry.coord.y, entry.coord.z],
            stage: entry.stage,
            base_size: entry.base_size,
            flags: entry.flags,
            surface_index: scaled_surface_index(entry.base_size, entry.stage),
        })
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    /// Age the pre-existing vector before this logic frame's producers append.
    /// RESIDUAL (invisible): `SpotLightClass::UpdateAll @ 0x005FF390` runs at
    /// 0x0055B5BE, after the trigger events and the team/DiskLaser loops, so a
    /// light those create is aged once and first draws at stage 8, one frame
    /// shorter. Here every new light first draws at stage 0.
    pub(crate) fn commit_frame(&mut self, new_entries: impl IntoIterator<Item = CombatLight>) {
        for entry in &mut self.entries {
            entry.stage = entry.stage.saturating_add(STAGE_STEP);
        }
        self.entries.retain(|entry| entry.stage < EXPIRE_STAGE);
        self.entries.extend(new_entries);
    }

    /// DrawAll5FFFA0 walks tail to head. Draw5FF860..5FF879 queries the
    /// shared mutative FPS threshold for every light without flags bits1..3,
    /// before projection. Options Detail gates Spark creation, not this draw.
    /// Original executable controls: electric_bolt.py `light_admission`.
    pub(crate) fn draw_records(&self, detail: &mut DetailState) -> Vec<CombatLightDrawRecord> {
        self.entries
            .iter()
            .rev()
            .filter_map(|entry| entry.draw_record(detail))
            .collect()
    }
}

/// Materialize current-frame receiver records into the final native light-vector
/// fields. Helper-only provenance (target, warhead, damage) intentionally stops
/// at this boundary.
pub(crate) fn materialize_combat_lights(
    impacts: Vec<CombatLightRequest>,
    rules: Option<&RuleSet>,
    interner: &StringInterner,
    detail_level: u32,
    detail: &mut DetailState,
) -> Vec<CombatLight> {
    impacts
        .into_iter()
        .filter_map(|effect| match effect {
            CombatLightRequest::Spark { coord, base_size } => {
                (detail_level == 2).then_some(CombatLight {
                    coord,
                    base_size,
                    stage: 0,
                    flags: 0,
                })
            }
            CombatLightRequest::Impact {
                damage,
                warhead_ref,
                coord,
                force_create,
                flags,
                ..
            } => {
                // Flash48A620..48A65A queries mutable55AF60 before Bright,
                // including calls that produce no light. Force bypasses only
                // Bright; creation's low-nibble bypass differs from Draw's E.
                // Native controls: trigger_map_lighting flash_controls.
                let fps_admitted = detail_level != 0 && {
                    let minimum = detail.minimum_frame_rate();
                    detail.frame_rate() >= minimum
                };
                if !fps_admitted && flags & 0xF == 0 {
                    return None;
                }
                let warhead = rules.and_then(|rules| rules.warhead(interner.resolve(warhead_ref)));
                if !force_create && !warhead.is_some_and(|warhead| warhead.bright) {
                    return None;
                }
                let override_size = warhead.map_or(0.0, |warhead| warhead.combat_light_size_f64);
                Some(CombatLight {
                    coord,
                    stage: 0,
                    base_size: materialize_base_size(damage, override_size),
                    flags,
                })
            }
        })
        .collect()
}

fn materialize_base_size(damage: i32, override_size: f64) -> i32 {
    if override_size > 0.0 {
        // ReadDouble is f32-first; positive values are capped only at the high
        // end and Math::ftol chops the product toward zero.
        return (override_size.min(1.0) * 63.0) as i32;
    }
    // Preserve the actual signed 32-bit shifts. `/ 4` differs for negative
    // values and cannot reproduce the wrapping left shift.
    (damage.wrapping_shl(6) >> 8).clamp(0x15, 0x3f)
}

fn scaled_surface_index(base_size: i32, stage: u8) -> i32 {
    // Native indexes beyond the known90-byte table are undefined; preserve a
    // missing logical record instead of inventing another type16 light.
    let Some(&scale) = STAGE_SCALE.get(usize::from(stage)) else {
        return -1;
    };
    if scale >= 64 {
        i32::from(scale)
    } else {
        base_size.wrapping_mul(i32::from(scale)) / 64
    }
}

#[cfg(all(test, tests_app_presentation))]
mod tests {
    use super::*;

    /// `ParticleSystemClass::DrawIt @ 0x0062E280` with `ParticleCap=0`: the
    /// zero divide gives +inf, clamped to 1.0, so the light is full size.
    #[test]
    fn a_zero_particle_cap_draws_the_full_size_light() {
        assert_eq!(system_light_base_size(3, 0, 120).unwrap(), 120);
    }

}
