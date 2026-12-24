//! Native comparison: `tools/procedural_drawing_oracle/fire_particles.json`
//! runs the original ParticleSystem constructor (`0x0062DC50`) as FireAt
//! builds a Fire system, then live Logic through AI_Fire (`0x0062F9A0`), the
//! Fire particle AI (`0x0062CB10`), Move_Dispatch (`0x0062D5E0`) and
//! SpawnParticleWithInsert (`0x0062E4C0`) to retirement. The owner's facts
//! replay each case's script; the damage walk runs on real cell lists, and
//! its ReceiveDamage calls are recorded as the native stubs record theirs.

use super::fire::wobble_target;
use glam::IVec3;
/// `0x0062FC14..0x0062FD34` on a VERA-only map: `(46_341, 46_341)` squares to
/// `2^32 + 9_266`, which the native arm reads as 96 leptons (near); the true
/// square is 65,536 (far). The arm changes the wave step, so at least one of
/// the 500 frames must differ.
#[test]
fn vera_only_wobble_keeps_the_far_arm() {
    let location = IVec3::new(46_341, 46_341, 0);
    let target = IVec3::ZERO;
    assert!(
        (0..500).any(|frame| {
            wobble_target(frame, location, target, false)
                != wobble_target(frame, location, target, true)
        }),
        "a VERA-only map must not keep the wrapped near arm"
    );
}
