//! Module flight (RFC 0001 section 9, appendix 4.5 `Launch` and
//! `ProjectileFrame`, 7.4): what modules keep per projectile, the two
//! decision points that steer a bullet, and the projectile properties.
//!
//! [`ModuleProjectiles`] is the side table (RFC 15.1, item 9): per bullet
//! creation serial, the 16 bytes of module data (`Data0`, `Data1`), the frame
//! its flight count starts and a `Launch` path. Only bullets a module touches
//! have an entry; the entry goes with its bullet
//! (`Simulation::forget_ext_module_object`). It is saved with the modules and
//! folded into the state hash and the multiplayer checksum while it holds
//! anything, so stock play hashes as before.
//!
//! Decision points (each checks `TriggerRuntime::module_decides` first):
//! - `Launch` → a `PathSpec`, once per bullet `BulletClass::Fire` launches
//!   through the combat owner (`combat::projectile_delivery::admit_bullet`:
//!   FireAt and a `Fire` plan, shrapnel, airburst, NukeMaker, the silo and
//!   trigger strikes), after its Unlimbo, Ares' launch firestorm test and
//!   before an `Inviso=` bullet's placement, which is never asked (it does
//!   not fly). `subject` is the launcher (0 when gone or none), `other` the
//!   target object, `cell` the target coordinate's cell. Bindings: the
//!   launcher or its type, the weapon, warhead and projectile type.
//! - `ProjectileFrame` → a `ProjectileStep`, in the bullet's own Logic slot
//!   (`Simulation::visit_logic_bullet`, `BulletClass::AI @ 0x004666E0`), after
//!   its head (anim wait), Trailer, target resolution and frame fuse, before
//!   the candidate step, for a bullet of a bound projectile type that reaches
//!   that step ([`ProjectileStore::reaches_candidate_step`]). `subject` is the
//!   bullet, `value` the frames since its entry started. The Lua SDK can
//!   request a single return to sender on an eligible shot. `other` is
//!   the live source, `value2` is 1 when eligible or -1 when returning.
//!
//! [`ProjectileStore::reaches_candidate_step`]: crate::sim::projectile::ProjectileStore::reaches_candidate_step
//!
//! A step or path replaces the candidate step of the flight arm, guided and
//! Vertical included, and with it the detonation tests inside those arms
//! (`crate::sim::projectile::ModuleMotion`); the ordinary tail and everything
//! after it still run. Answered `ProjectileFrame` steps win over a path for
//! that frame; the path's progress waits. Velocities are leptons per frame
//! with 16 fraction bits, exact in the bullet's binary64 velocity; a step
//! that sets none keeps its bits. Each axis of a velocity, a path's speed and
//! a frame's displacement is clamped to [`MAX_STEP`] leptons.
//!
//! Paths (`PathKind`): the engine advances `progress` by `speed` each frame
//! (16 fraction bits; a speed of 0 or less is the bullet's current speed) and
//! places the bullet at that fraction of the path's length `L`, in integers:
//! - `Bezier`: the curve with the launch position and the points as control
//!   points, at parameter `progress / L`, `L` the control polygon's length;
//! - `Parabola`: the line to the one point, raised by `4 h u (1 - u)`, `h`
//!   `param[0]`, `u = progress / L`, `L` the straight distance;
//! - `Spiral`: the line to the one point, offset across it by
//!   `4 r u (1 - u)` (`r` `param[0]`) at angle `2 pi frames / param[1]`,
//!   sideways and up;
//! - `Waypoints`: the polyline through the points at `progress` leptons.
//!
//! The path's end is an impact there. Each frame sets the velocity to the
//! step taken, so the bullet's facing follows the path.
//!
//! Residuals:
//! - `ProjectileFrame`'s count starts at launch for a bullet whose type a
//!   `ProjectileFrame` decider was bound to then, or that has a path or
//!   module data from launch; otherwise at its first request.
//! - Sines are Bhaskara's rational approximation (error under 0.2%).
//! - `Data0` and `Data1` are read and written through `get`/`set` and
//!   `ProjectileStep`, but no action creates a projectile yet
//!   (`CreateProjectile` stays `Unsupported`).

use std::collections::BTreeMap;

use vera20k_wasm_ext::decide::{EVENT_LAUNCH, EVENT_PROJECTILE_FRAME, PathSpec, ProjectileStep};
use vera20k_wasm_ext::{NAME_PROJECTILE, Status};

use super::decide::{DecideAsk, Decided};
use super::{ExtModules, Host, ModuleEvent, Reader, Ref, cell_ref, decode_ref, type_ref};
use crate::rules::ruleset::RuleSet;
use crate::sim::entity_store::EntityStore;
use crate::sim::intern::StringInterner;
use crate::sim::projectile::{
    ModuleMotion, Projectile, ProjectileCoord, ProjectileStore, ProjectileTarget,
    ProjectileVelocity,
};
use crate::sim::trigger_runtime::TriggerRuntime;
use crate::util::native_x87::NativeF64Bits;

/// The largest per-axis velocity, path speed and frame displacement, in
/// leptons per frame (RFC 15.4).
pub(crate) const MAX_STEP: i32 = 2048;
/// One in 16.16 fixed point.
const ONE: i64 = 1 << 16;

/// `PathKind` (appendix 8.3, enum 22).
const PATH_BEZIER: u8 = 0;
const PATH_PARABOLA: u8 = 1;
const PATH_SPIRAL: u8 = 2;
const PATH_WAYPOINTS: u8 = 3;
// Internal path kind only. The saved, hashed path itself marks a reflected
// shot, without taking a Data slot or introducing a second projectile ID.
const PATH_RETURN: u8 = 4;
const REFLECT: i64 = 0x5246_4c54; // RFLT in the native SDK's on_decide

/// The side table (module docs), by bullet creation serial.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub(crate) struct ModuleProjectiles {
    entries: BTreeMap<u64, ModuleProjectile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
struct ModuleProjectile {
    /// The frame `ProjectileFrame`'s count starts from.
    started: u32,
    /// `Data0` (bytes 0..7) and `Data1` (8..15), little endian.
    data: [u8; 16],
    path: Option<Path>,
}

/// A `Launch` path in flight.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
struct Path {
    kind: u8,
    /// Leptons per frame, 16 fraction bits.
    speed: i64,
    param: [i64; 2],
    /// The launch position, the first control point.
    start: [i32; 3],
    points: Vec<[i32; 3]>,
    /// Leptons, at least 1.
    length: i64,
    /// Leptons travelled, 16 fraction bits.
    progress: i64,
    /// Frames flown on the path (the spiral's angle).
    frames: u32,
}

impl ExtModules {
    pub(in crate::sim) fn valid_saved_projectile_paths(&self) -> bool {
        self.projectiles
            .entries
            .values()
            .filter_map(|entry| entry.path.as_ref())
            .all(|path| {
                (Path::valid_shape(path.kind, path.points.len(), path.param[1])
                    || (path.kind == PATH_RETURN && path.points.len() == 1))
                    && (1..=i64::MAX / ONE).contains(&path.length)
                    && (1..=i64::from(MAX_STEP) * ONE).contains(&path.speed)
                    && path.progress >= 0
            })
    }
}

impl ModuleProjectiles {
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn forget(&mut self, id: u64) {
        if !self.entries.is_empty() {
            self.entries.remove(&id);
        }
    }

    /// `id`'s entry, started at `frame` when new.
    fn entry(&mut self, id: u64, frame: u32) -> &mut ModuleProjectile {
        self.entries.entry(id).or_insert(ModuleProjectile {
            started: frame,
            data: [0; 16],
            path: None,
        })
    }

    /// `Data0` (`half` 0) or `Data1` (1); 0 without an entry.
    pub(crate) fn data(&self, id: u64, half: usize) -> i64 {
        self.entries.get(&id).map_or(0, |entry| {
            i64::from_le_bytes(entry.data[half * 8..half * 8 + 8].try_into().unwrap())
        })
    }

    fn set_data(&mut self, id: u64, frame: u32, half: usize, value: i64) {
        self.entry(id, frame).data[half * 8..half * 8 + 8].copy_from_slice(&value.to_le_bytes());
    }

    /// Starts `id`'s entry with `data` at `frame` (a `Fire` plan entry); an
    /// entry of all zero data needs none.
    pub(crate) fn launch_with_data(&mut self, id: u64, frame: u32, data: [u8; 16]) {
        if data != [0; 16] {
            self.entry(id, frame).data = data;
        }
    }

    /// The table as checksum bytes, in serial order.
    pub(crate) fn state_bytes(&self) -> impl Iterator<Item = u8> + '_ {
        self.entries.iter().flat_map(|(id, entry)| {
            let path = entry.path.iter().flat_map(|path| {
                [path.kind]
                    .into_iter()
                    .chain(
                        [
                            path.speed,
                            path.param[0],
                            path.param[1],
                            path.length,
                            path.progress,
                        ]
                        .into_iter()
                        .flat_map(i64::to_le_bytes),
                    )
                    .chain(path.frames.to_le_bytes())
                    .chain(
                        std::iter::once(&path.start)
                            .chain(path.points.iter())
                            .flat_map(|point| point.iter().flat_map(|v| v.to_le_bytes())),
                    )
            });
            id.to_le_bytes()
                .into_iter()
                .chain(entry.started.to_le_bytes())
                .chain(entry.data)
                .chain(path)
        })
    }
}

impl Path {
    fn valid_shape(kind: u8, count: usize, period: i64) -> bool {
        match kind {
            PATH_BEZIER | PATH_WAYPOINTS => {
                (1..=vera20k_wasm_ext::decide::MAX_PATH_POINTS).contains(&count)
            }
            PATH_PARABOLA => count == 1,
            PATH_SPIRAL => count == 1 && period > 0,
            _ => false,
        }
    }

    /// The path `spec` describes from `start`; `None` for a kind, point
    /// count or parameter it does not admit. `native_speed` is the bullet's
    /// current speed in leptons per frame.
    fn new(spec: &PathSpec, start: ProjectileCoord, native_speed: i64) -> Option<Self> {
        let kind = u8::try_from(spec.kind).ok()?;
        if !Self::valid_shape(kind, spec.points.len(), spec.param[1]) {
            return None;
        }
        let points: Vec<[i32; 3]> = spec
            .points
            .iter()
            .map(|point| point.map(|v| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32))
            .collect();
        let limit = i64::from(MAX_STEP) * ONE;
        let speed = match spec.speed {
            speed if speed > 0 => speed.min(limit),
            _ => (native_speed.max(1) * ONE).min(limit),
        };
        let start = [start.x, start.y, start.z];
        let length = match kind {
            PATH_PARABOLA | PATH_SPIRAL => distance(start, points[0]),
            _ => std::iter::once(&start)
                .chain(points.iter())
                .zip(points.iter())
                .map(|(a, b)| distance(*a, *b))
                .sum::<i64>(),
        }
        .max(1);
        Some(Self {
            kind,
            speed,
            param: spec.param,
            start,
            points,
            length,
            progress: 0,
            frames: 0,
        })
    }

    /// One frame along the path: the new position and whether it is the end.
    fn advance(&mut self) -> ([i32; 3], bool) {
        self.frames = self.frames.wrapping_add(1);
        self.progress = self.progress.saturating_add(self.speed);
        let done = self.progress >= self.length.saturating_mul(ONE);
        let end = *self.points.last().expect("validated path has a point");
        if done {
            return (end, true);
        }
        let u = self.progress / self.length;
        let at = match self.kind {
            PATH_WAYPOINTS | PATH_RETURN => self.along_polyline().map(clamp_i32),
            PATH_BEZIER => {
                let mut points = [[0; 3]; vera20k_wasm_ext::decide::MAX_PATH_POINTS + 1];
                points[0] = self.start.map(i64::from);
                for (slot, point) in points[1..].iter_mut().zip(&self.points) {
                    *slot = point.map(i64::from);
                }
                for width in (1..=self.points.len()).rev() {
                    for i in 0..width {
                        points[i] = lerp(points[i], points[i + 1], u);
                    }
                }
                points[0].map(clamp_i32)
            }
            _ => {
                let mut at = lerp(self.start.map(i64::from), end.map(i64::from), u).map(i128::from);
                // 4 u (1 - u), 16 fraction bits: 0 at both ends, 1 midway.
                let bulge = 4 * u * (ONE - u) / ONE;
                // Module radii span i64. Keep the projection and its addition to the
                // base coordinate wide until the final coordinate clamp.
                let amplitude = mul_q16(i128::from(self.param[0]), bulge);
                if self.kind == PATH_PARABOLA {
                    at[2] += amplitude;
                } else {
                    let turn = ((i64::from(self.frames) * ONE) / self.param[1]).rem_euclid(ONE);
                    let across = mul_q16(amplitude, cos_q16(turn));
                    let up = mul_q16(amplitude, sin_q16(turn));
                    let dx = i128::from(end[0]) - i128::from(self.start[0]);
                    let dy = i128::from(end[1]) - i128::from(self.start[1]);
                    let flat = i128::from(isqrt((dx * dx + dy * dy) as u128));
                    if flat == 0 {
                        at[0] += across;
                    } else {
                        at[0] += -dy * across / flat;
                        at[1] += dx * across / flat;
                    }
                    at[2] += up;
                }
                at.map(|v| v.clamp(i128::from(i32::MIN), i128::from(i32::MAX)) as i32)
            }
        };
        (at, false)
    }

    /// The polyline position `progress` leptons from the start.
    fn along_polyline(&self) -> [i64; 3] {
        let mut left = self.progress / ONE;
        let mut from = self.start;
        for &to in &self.points {
            let segment = distance(from, to);
            if left <= segment {
                return match segment {
                    0 => to.map(i64::from),
                    _ => lerp(from.map(i64::from), to.map(i64::from), left * ONE / segment),
                };
            }
            left -= segment;
            from = to;
        }
        from.map(i64::from)
    }
}

/// `a + (b - a) * u`, `u` with 16 fraction bits, rounded toward minus
/// infinity.
fn lerp(a: [i64; 3], b: [i64; 3], u: i64) -> [i64; 3] {
    [0, 1, 2].map(|i| a[i] + (((b[i] - a[i]) as i128 * u as i128) >> 16) as i64)
}

/// `a * b`, `b` with 16 fraction bits.
fn mul_q16(a: i128, b: i64) -> i128 {
    (a * i128::from(b)) >> 16
}

fn clamp_i32(value: i64) -> i32 {
    value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// Integer distance in leptons, rounded down.
fn distance(a: [i32; 3], b: [i32; 3]) -> i64 {
    let square: u128 = (0..3)
        .map(|i| {
            let d = (i64::from(b[i]) - i64::from(a[i])).unsigned_abs() as u128;
            d * d
        })
        .sum();
    isqrt(square) as i64
}

/// The integer square root, rounded down.
fn isqrt(n: u128) -> u64 {
    if n == 0 {
        return 0;
    }
    let mut x = 1u128 << (128 - n.leading_zeros()).div_ceil(2);
    loop {
        let y = (x + n / x) / 2;
        if y >= x {
            return x as u64;
        }
        x = y;
    }
}

/// The sine of `turn` (a whole turn is [`ONE`]), 16 fraction bits:
/// Bhaskara I's `16 h (1 - h) / (5 - 4 h (1 - h))` on each half turn.
fn sin_q16(turn: i64) -> i64 {
    let turn = turn.rem_euclid(ONE);
    let (half, sign) = if turn < ONE / 2 {
        (turn * 2, 1)
    } else {
        ((turn - ONE / 2) * 2, -1)
    };
    let p = half * (ONE - half) / ONE;
    sign * (16 * p * ONE) / (5 * ONE - 4 * p)
}

fn cos_q16(turn: i64) -> i64 {
    sin_q16(turn + ONE / 4)
}

/// A 16.16 velocity component as the bullet's binary64 (exact).
fn velocity_component(value: i64) -> NativeF64Bits {
    let limit = i64::from(MAX_STEP) * ONE;
    let value = value.clamp(-limit, limit) as f64 / ONE as f64;
    NativeF64Bits::from_bits(value.to_bits())
}

/// The bullet's binary64 velocity component in 16.16, toward zero.
fn fixed_component(value: NativeF64Bits) -> i64 {
    (f64::from_bits(value.bits()) * ONE as f64) as i64
}

/// `candidate` with each axis at most [`MAX_STEP`] from `from`.
fn clamp_step(from: ProjectileCoord, candidate: [i64; 3]) -> ProjectileCoord {
    let axis = |from: i32, to: i64| {
        let from = i64::from(from);
        clamp_i32(to.clamp(from - i64::from(MAX_STEP), from + i64::from(MAX_STEP)))
    };
    ProjectileCoord::new(
        axis(from.x, candidate[0]),
        axis(from.y, candidate[1]),
        axis(from.z, candidate[2]),
    )
}

/// What a `ProjectileSpec.target` names: an object or a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpecTarget {
    Object(u64),
    Cell(u16, u16),
}

/// `reference` as a `ProjectileSpec.target`; `None` for 0 or any other
/// reference.
pub(crate) fn spec_target(reference: i64) -> Option<SpecTarget> {
    match decode_ref(reference).ok()?? {
        Ref::Object(id) => Some(SpecTarget::Object(id)),
        Ref::Cell { x, y } => Some(SpecTarget::Cell(x, y)),
        _ => None,
    }
}

/// The rules index of `projectile`'s type, −1 without one.
fn projectile_type_index(
    interner: &StringInterner,
    rules: &RuleSet,
    projectile: &Projectile,
) -> i32 {
    projectile
        .payload()
        .projectile_type()
        .and_then(|id| rules.projectile_index(interner.resolve(id)))
        .map_or(-1, |index| index as i32)
}

/// `Launch` for bullet `id`, just launched (module docs): starts its
/// `ProjectileFrame` count when its type is bound to a decider, and returns
/// the `Launch` request, `None` without a decider
/// ([`projectile_launched`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn projectile_launch_ask(
    trigger_runtime: &TriggerRuntime,
    ext_modules: &mut ExtModules,
    projectiles: &ProjectileStore,
    entities: &EntityStore,
    interner: &StringInterner,
    binary_frame: u32,
    rules: &RuleSet,
    id: u64,
) -> Option<DecideAsk<'static>> {
    let launch = trigger_runtime.module_decides(EVENT_LAUNCH);
    let frame = trigger_runtime.module_decides(EVENT_PROJECTILE_FRAME);
    if !launch && !frame {
        return None;
    }
    let projectile = projectiles.get(id)?;
    let now = binary_frame;
    let projectile_type = projectile_type_index(interner, rules, projectile);
    let (source, payload, at, target) = (
        projectile.source_id(),
        projectile.payload(),
        projectile.launch_target(),
        projectile.target(),
    );
    if frame && binds_projectile_frame(trigger_runtime, projectile_type) {
        ext_modules.projectiles.entry(id, now);
    }
    if !launch {
        return None;
    }
    let weapon = payload
        .installed_weapon()
        .and_then(|weapon| rules.weapon_index(interner.resolve(weapon)))
        .map_or(-1, |index| index as i32);
    let warhead = rules
        .warhead_index(interner.resolve(payload.warhead))
        .map_or(-1, |index| index as i32);
    let event = ModuleEvent {
        other: match target {
            ProjectileTarget::Entity(target) => target,
            _ => 0,
        },
        projectile: id,
        cell: Some(((at.x / 256) as u16, (at.y / 256) as u16)),
        weapon,
        warhead,
        projectile_type,
        ..ModuleEvent::new(
            EVENT_LAUNCH,
            if entities.get(source).is_some() {
                source
            } else {
                0
            },
        )
    };
    Some(DecideAsk::new(event, 0, Some).with_area(Vec::new()))
}

/// Bullet `id`'s path from `Launch`'s answer `decided` (module docs), from
/// where it stands at its own speed: a decision moves nothing.
pub(crate) fn projectile_launched(
    ext_modules: &mut ExtModules,
    projectiles: &ProjectileStore,
    binary_frame: u32,
    id: u64,
    decided: Decided,
) {
    let (Some(len), Some(projectile)) = (decided.answer, projectiles.get(id)) else {
        return;
    };
    let (start, speed) = (
        projectile.position(),
        i64::from(projectile.speed_leptons_per_frame()),
    );
    let path = usize::try_from(len)
        .ok()
        .and_then(|len| PathSpec::from_bytes(&decided.area, len))
        .and_then(|spec| Path::new(&spec, start, speed));
    if let Some(path) = path {
        ext_modules.projectiles.entry(id, binary_frame).path = Some(path);
    }
}

/// A `Fire` plan entry's module data for bullet `id`, before its
/// launch, so `Launch` reads it ([`ModuleProjectiles::launch_with_data`]).
pub(crate) fn module_projectile_data(
    ext_modules: &mut crate::sim::ext_modules::ExtModules,
    binary_frame: u32,
    id: u64,
    data: [u8; 16],
) {
    let now = binary_frame;
    ext_modules.projectiles.launch_with_data(id, now, data);
}

/// Drops what modules keep for bullet `id`, which was never launched.
pub(crate) fn forget_module_projectile(
    ext_modules: &mut crate::sim::ext_modules::ExtModules,
    id: u64,
) {
    ext_modules.projectiles.forget(id);
}

/// Whether a `ProjectileFrame` decider is bound to projectile type
/// `projectile_type` (−1 for none).
fn binds_projectile_frame(triggers: &TriggerRuntime, projectile_type: i32) -> bool {
    u32::try_from(projectile_type).is_ok_and(|id| {
        !triggers
            .module_triggers()
            .deciders(EVENT_PROJECTILE_FRAME, 0, None, &[(NAME_PROJECTILE, id)])
            .is_empty()
    })
}

/// Whether a bullet's flight visit asks [`projectile_motion`]:
/// a `ProjectileFrame` decider exists or some bullet has a path.
pub(crate) fn module_flight_active(
    triggers: &TriggerRuntime,
    ext_modules: &crate::sim::ext_modules::ExtModules,
) -> bool {
    !ext_modules.projectiles.is_empty() || triggers.module_decides(EVENT_PROJECTILE_FRAME)
}

/// Read-only world inputs for deciding whether this particular projectile
/// can return. They are consulted only for a subscribed projectile type.
pub(crate) struct FlightTargets<'a> {
    pub entities: &'a EntityStore,
    pub houses: &'a crate::sim::houses::Houses,
    pub alliances: &'a crate::sim::house_diplomacy::HouseAlliances,
    pub terrain: Option<&'a crate::map::resolved_terrain::ResolvedTerrainGrid>,
}

/// Coordinates and ownership sampled together before asking the read-only
/// decision chain. A previously fired shell can change allegiance in flight.
pub(crate) struct Reflection {
    defender: u64,
    shooter: u64,
    owner: crate::sim::intern::InternedId,
    destination: ProjectileCoord,
}

impl FlightTargets<'_> {
    fn reflection(
        &self,
        shot: &Projectile,
        interner: &StringInterner,
        rules: &RuleSet,
    ) -> Option<Reflection> {
        let ProjectileTarget::Entity(defender) = shot.target() else {
            return None;
        };
        let shooter = shot.source_id();
        let shield = self.entities.get(defender)?;
        let firing = self.entities.get(shooter)?;
        if !firing.is_live_on_map()
            || !shield.is_live_on_map()
            || shot.payload().base_damage <= 0
            || shot.nuke_owner().is_some()
            || shot.ares_nuke_sw().is_some()
            || matches!(
                shot.trajectory(),
                crate::sim::projectile::ProjectileTrajectory::Vertical { .. }
            )
            || self
                .alliances
                .is_allied(interner, shield.owner(), firing.owner())
            || self.houses.get(&firing.owner())?.multiplay_passive()
            || self.houses.get(&shield.owner())?.multiplay_passive()
        {
            return None;
        }
        let at = crate::sim::movement::ground_pose::object_target_coords(
            firing,
            self.terrain,
            interner.object_type(firing.type_ref(), rules),
        );
        Some(Reflection {
            defender,
            shooter,
            owner: shield.owner(),
            destination: ProjectileCoord::new(at.x, at.y, at.z),
        })
    }
}

impl Reflection {
    fn turn(self, shots: &mut ProjectileStore, id: u64, entry: &mut ModuleProjectile) {
        let Some(shot) = shots.get(id) else { return };
        let start = shot.position();
        let speed = i64::from(shot.speed_leptons_per_frame()).clamp(1, i64::from(MAX_STEP));
        let from = [start.x, start.y, start.z];
        let dest = [self.destination.x, self.destination.y, self.destination.z];
        let tinted = shot.firer_house().is_some();
        // Keep the projectile and its hit payload. Redirect through the
        // normal touch-tracking path, including resetting the proximity
        // reference, so expiry/collisions/scoring now see the new parties.
        shots.kratos_redirect(id, ProjectileTarget::Entity(self.shooter), self.destination);
        shots.set_owner(id, self.defender);
        if tinted {
            shots.set_firer_house(id, Some(self.owner));
        }
        #[cfg(feature = "phobos")]
        shots.set_phobos_firer_house(id, Some(self.owner));
        entry.path = Some(Path {
            kind: PATH_RETURN,
            speed: speed * ONE,
            param: [0, 0],
            start: from,
            points: vec![dest],
            length: distance(from, dest).max(1),
            progress: 0,
            frames: 0,
        });
    }
}

/// `ProjectileFrame` for bullet `id`'s flight visit, which reaches its
/// candidate step (module docs): the request when a decider is bound to its
/// projectile type, `None` otherwise ([`projectile_motion`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn projectile_frame_ask(
    trigger_runtime: &TriggerRuntime,
    ext_modules: &mut ExtModules,
    projectiles: &ProjectileStore,
    interner: &StringInterner,
    binary_frame: u32,
    rules: &RuleSet,
    id: u64,
    targets: FlightTargets<'_>,
) -> Option<(DecideAsk<'static>, Option<Reflection>)> {
    let now = binary_frame;
    let projectile = projectiles.get(id)?;
    let projectile_type = projectile_type_index(interner, rules, projectile);
    if !trigger_runtime.module_decides(EVENT_PROJECTILE_FRAME)
        || !binds_projectile_frame(trigger_runtime, projectile_type)
    {
        return None;
    }
    let entry = ext_modules.projectiles.entry(id, now);
    let returning = entry.path.as_ref().is_some_and(|p| p.kind == PATH_RETURN);
    let reflection = if returning {
        None
    } else {
        targets.reflection(projectile, interner, rules)
    };
    let event = ModuleEvent {
        projectile: id,
        other: targets
            .entities
            .get(projectile.source_id())
            .map_or(0, |e| e.stable_id()),
        value: i64::from(now.wrapping_sub(entry.started)),
        value2: if returning {
            -1
        } else {
            i64::from(reflection.is_some())
        },
        projectile_type,
        ..ModuleEvent::new(EVENT_PROJECTILE_FRAME, id)
    };
    Some((
        DecideAsk::new(event, 0, Some).with_area(Vec::new()),
        reflection,
    ))
}

/// The module step for bullet `id`'s flight visit, which reaches its
/// candidate step (module docs): `ProjectileFrame`'s answer `decided`, else
/// its path's next point, else `None` (native flight).
pub(crate) fn projectile_motion(
    ext_modules: &mut ExtModules,
    projectiles: &mut ProjectileStore,
    binary_frame: u32,
    id: u64,
    decided: Option<(Decided, Option<Reflection>)>,
) -> Option<ModuleMotion> {
    let now = binary_frame;
    let position = projectiles.get(id)?.position();
    if let Some((decided, reflection)) = decided
        && let Some(answer) = decided.answer
    {
        // A structured WASM answer always wins over any earlier scalar
        // request. Numeric replies cannot manufacture a reflection target.
        if let Some(step) = ProjectileStep::from_bytes(&decided.area) {
            return Some(apply_projectile_step(ext_modules, id, now, position, &step));
        }
        if answer == REFLECT
            && decided.area.is_empty()
            && let Some(turn) = reflection
        {
            turn.turn(projectiles, id, ext_modules.projectiles.entry(id, now));
        }
    }
    let path = ext_modules
        .projectiles
        .entries
        .get_mut(&id)?
        .path
        .as_mut()?;
    let (at, done) = path.advance();
    let candidate = clamp_step(position, at.map(i64::from));
    Some(ModuleMotion {
        velocity: Some(ProjectileVelocity::new(
            candidate.x.wrapping_sub(position.x),
            candidate.y.wrapping_sub(position.y),
            candidate.z.wrapping_sub(position.z),
        )),
        position: Some(candidate),
        detonate: done,
    })
}

/// A `ProjectileStep` as the flight's motion; its module data is kept.
fn apply_projectile_step(
    ext_modules: &mut crate::sim::ext_modules::ExtModules,
    id: u64,
    now: u32,
    position: ProjectileCoord,
    step: &ProjectileStep,
) -> ModuleMotion {
    if step.flags & ProjectileStep::SET_DATA != 0 {
        ext_modules.projectiles.entry(id, now).data = step.data;
    }
    let velocity = (step.flags & ProjectileStep::SET_VELOCITY != 0).then(|| {
        let [x, y, z] = step.velocity.map(|v| velocity_component(i64::from(v)));
        ProjectileVelocity::from_native([x, y, z])
    });
    let position = (step.flags & ProjectileStep::SET_POSITION != 0)
        .then(|| clamp_step(position, step.position.map(i64::from)));
    ModuleMotion {
        velocity,
        position,
        detonate: step.flags & ProjectileStep::DETONATE != 0,
    }
}

impl Reader<'_> {
    /// A projectile's property (appendix 7.4).
    pub(super) fn projectile_property(&self, id: u64, name: &str) -> (i64, Status) {
        let Some(projectile) = self.projectiles.get(id) else {
            return (0, Status::Gone);
        };
        let position = projectile.position();
        let [vx, vy, vz] = projectile.velocity().native().map(fixed_component);
        let value = match name {
            "Type" => match projectile_type_index(self.interner, self.rules, projectile) {
                -1 => return (0, Status::NotFound),
                index => type_ref(NAME_PROJECTILE, index as u32),
            },
            // `Category` 4: Projectile (appendix 8.3).
            "Category" => 4,
            "X" => i64::from(position.x),
            "Y" => i64::from(position.y),
            "Z" => i64::from(position.z),
            "Cell" => match (
                u16::try_from(position.x / 256),
                u16::try_from(position.y / 256),
            ) {
                (Ok(x), Ok(y)) => cell_ref(x, y),
                _ => return (0, Status::Gone),
            },
            "VX" => vx,
            "VY" => vy,
            "VZ" => vz,
            "Source" => match projectile.source_id() {
                source if self.entities.get(source).is_some() => source as i64,
                _ => 0,
            },
            "Target" => match projectile.target() {
                ProjectileTarget::Entity(target) => target as i64,
                ProjectileTarget::Cell { rx, ry } => cell_ref(rx, ry),
                _ => 0,
            },
            "Data0" => self.ext_modules.projectiles.data(id, 0),
            "Data1" => self.ext_modules.projectiles.data(id, 1),
            _ => return (0, Status::Unsupported),
        };
        (value, Status::Ok)
    }
}

impl Host<'_, '_> {
    /// `set` of `Data0` or `Data1` on a projectile; the other projectile
    /// properties are read-only (appendix 7.4).
    pub(super) fn write_projectile_property(&mut self, id: u64, name: &str, value: i64) -> Status {
        if self.sim.projectiles.get(id).is_none() {
            return Status::Gone;
        }
        let half = match name {
            "Data0" => 0,
            "Data1" => 1,
            _ => return Status::Refused,
        };
        let now = self.sim.session.binary_frame();
        self.sim
            .ext_modules
            .projectiles
            .set_data(id, now, half, value);
        Status::Ok
    }
}

/// Path arithmetic the flight tests (`ext_modules_flight_tests`) check.
#[cfg(all(test, tests_sim_c_g))]
pub(crate) mod tests_support {
    use super::*;

    /// The first point of a one-point `Waypoints` path from `start` to
    /// `end` at `speed` leptons a frame.
    pub(crate) fn waypoint_step(start: [i32; 3], end: [i32; 3], speed: i64) -> [i32; 3] {
        let spec = PathSpec {
            kind: i32::from(PATH_WAYPOINTS),
            speed: speed << 16,
            param: [0, 0],
            points: vec![end.map(i64::from)],
        };
        let start = ProjectileCoord::new(start[0], start[1], start[2]);
        Path::new(&spec, start, 0).expect("a path").advance().0
    }

    pub(crate) fn check_arithmetic() {
        assert_eq!(isqrt(0), 0);
        assert_eq!(isqrt(15), 3);
        assert_eq!(isqrt(16), 4);
        assert_eq!(isqrt(u128::from(u64::MAX) * u128::from(u64::MAX)), u64::MAX);
        assert_eq!(sin_q16(0), 0);
        assert_eq!(sin_q16(ONE / 4), ONE);
        assert_eq!(sin_q16(ONE / 2), 0);
        assert_eq!(sin_q16(3 * ONE / 4), -ONE);
        assert_eq!(cos_q16(0), ONE);
        let origin = ProjectileCoord::new(0, 0, 0);
        // A Bezier ends on its last control point.
        let bezier = PathSpec {
            kind: i32::from(PATH_BEZIER),
            speed: 16 << 16,
            param: [0, 0],
            points: vec![[512, 512, 0], [1024, 0, 0]],
        };
        let mut path = Path::new(&bezier, origin, 0).expect("a Bezier");
        let mut last = ([0; 3], false);
        for _ in 0..1000 {
            last = path.advance();
            if last.1 {
                break;
            }
        }
        assert_eq!(last, ([1024, 0, 0], true));
        // A parabola peaks midway, at its height.
        let parabola = PathSpec {
            kind: i32::from(PATH_PARABOLA),
            speed: 512 << 16,
            param: [300, 0],
            points: vec![[1024, 0, 0]],
        };
        let mut path = Path::new(&parabola, origin, 0).expect("a parabola");
        assert_eq!(path.advance(), ([512, 0, 300], false));
        assert_eq!(path.advance(), ([1024, 0, 0], true));
        // A spiral needs a period; a parabola exactly one point.
        let spiral = PathSpec {
            kind: i32::from(PATH_SPIRAL),
            speed: 0,
            param: [64, 0],
            points: vec![[1, 0, 0]],
        };
        assert!(Path::new(&spiral, origin, 0).is_none());
        // Full-width radii project onto an ordinary one-cell path.
        let wide = PathSpec {
            speed: 128 * ONE,
            param: [i64::MIN, 2],
            points: vec![[256, 0, 0]],
            ..spiral
        };
        let mut path = Path::new(&wide, origin, 0).expect("a spiral");
        assert_eq!(path.advance(), ([128, i32::MAX, 0], false));
        let two = PathSpec {
            points: vec![[1, 0, 0], [2, 0, 0]],
            ..parabola
        };
        assert!(Path::new(&two, origin, 0).is_none());
    }
}

#[cfg(all(test, tests_sim_c_g))]
mod tests {
    use super::*;
    use crate::sim::snapshot::{GameSnapshot, SnapshotError};
    use crate::sim::world::Simulation;

    #[test]
    fn gameplay_kit_return_path_keeps_shell_and_payload_and_changes_credit_once() {
        use crate::sim::intern::InternedId;
        use crate::sim::projectile::ProjectilePayload;

        crate::test_fixture::on_game_stack(|| {
            let mut sim = Simulation::new();
            let payload = ProjectilePayload::new(90, InternedId::from_index(3), None, false)
                .with_installed_weapon(Some(InternedId::from_index(5)));
            let attacker = InternedId::from_index(7);
            let defender = InternedId::from_index(8);
            let mut shots = ProjectileStore::default();
            let id = shots.construct(17, 1001, 0, 40, ProjectileTarget::Entity(50), payload);
            shots.set_firer_house(id, Some(attacker));
            let shot = shots.get_mut(id).unwrap();
            shot.set_speed_leptons_per_frame_for_test(64);
            shot.set_position_for_test(ProjectileCoord::new(512, 125, 27));
            shot.set_velocity_for_test(ProjectileVelocity::new(64, 0, 0));
            let ext = &mut sim.ext_modules;
            ext.projectiles.set_data(id, 0, 0, 37);
            ext.projectiles.set_data(id, 0, 1, -97);
            let initial: Vec<_> = ext.projectiles.state_bytes().collect();
            let destination = ProjectileCoord::new(256, 125, 27);
            Reflection {
                defender: 50,
                shooter: 40,
                owner: defender,
                destination,
            }
            .turn(&mut shots, id, ext.projectiles.entry(id, 1));
            let shot = shots.get(id).unwrap();
            assert_eq!(shots.len(), 1);
            assert_eq!(shot.source_id(), 50);
            assert_eq!(shot.target(), ProjectileTarget::Entity(40));
            assert_eq!(shot.firer_house(), Some(defender));
            assert_eq!(shot.payload().base_damage, payload.base_damage);
            assert_eq!(shot.payload().warhead, payload.warhead);
            assert_eq!(shot.last_target_position(), destination);
            assert_eq!(shot.proximity_reference(), destination);
            assert_eq!(shot.velocity(), ProjectileVelocity::new(-64, 0, 0));
            assert_eq!(ext.projectiles.data(id, 0), 37);
            assert_eq!(ext.projectiles.data(id, 1), -97);
            assert_ne!(ext.projectiles.state_bytes().collect::<Vec<_>>(), initial);
            assert!(ext.valid_saved_projectile_paths());
            assert!(!Path::valid_shape(PATH_RETURN, 1, 0));
            for (frame, x) in [(1, 448), (2, 384), (3, 320), (4, 256)] {
                let step = projectile_motion(ext, &mut shots, frame, id, None).unwrap();
                let position = ProjectileCoord::new(x, 125, 27);
                assert_eq!(step.position, Some(position));
                assert_eq!(step.detonate, frame == 4);
                shots.get_mut(id).unwrap().set_position_for_test(position);
            }
            ext.projectiles.forget(id);
            assert!(ext.projectiles.is_empty());
        });
    }

    #[test]
    fn gameplay_kit_return_rechecks_live_combatants_and_current_ownership() {
        use crate::sim::arena_fixture::{clear_ground_ini, rival_arena};
        use crate::sim::projectile::ProjectilePayload;

        crate::test_fixture::on_game_stack(|| {
            let rules = RuleSet::from_ini(&clear_ground_ini(
                "[Countries]\n0=Americans\n1=Russians\n[VehicleTypes]\n0=MTNK\n\
                 [MTNK]\nStrength=300\nSpeed=4\nMovementZone=Normal\n\
                 Locomotor={4A582741-9839-11d1-B709-00A024DDAFD1}\n",
            ))
            .unwrap();
            let mut sim = rival_arena(&rules, 0xAE61);
            crate::sim::world::intern_rule_type_ids(&mut sim.interner, &rules);
            sim.resolve_type_handles(&rules);
            let a = sim
                .spawn_object("MTNK", "Americans", 4, 4, 0, &rules)
                .unwrap();
            let b = sim
                .spawn_object("MTNK", "Russians", 9, 4, 0, &rules)
                .unwrap();
            sim.resolve_type_handles(&rules);
            let home = sim.intern("Americans");
            let away = sim.intern("Russians");
            let payload = ProjectilePayload::new(90, sim.intern("AP"), None, false);
            let mut shots = ProjectileStore::default();
            let id = shots.construct(17, 1001, 0, a, ProjectileTarget::Entity(b), payload);
            let eligible = |s: &Simulation, shots: &ProjectileStore| {
                FlightTargets {
                    entities: &s.substrate.entities,
                    houses: &s.houses,
                    alliances: &s.house_alliances,
                    terrain: s.map.resolved_terrain.as_ref(),
                }
                .reflection(shots.get(id).unwrap(), &s.interner, &rules)
            };
            let ready = eligible(&sim, &shots).expect("an enemy shell");
            assert_eq!((ready.shooter, ready.defender, ready.owner), (a, b, away));
            let shot = shots.get_mut(id).unwrap();
            shot.set_target_for_test(ProjectileTarget::None);
            assert!(eligible(&sim, &shots).is_none());
            let shot = shots.get_mut(id).unwrap();
            shot.set_target_for_test(ProjectileTarget::Entity(b));
            shot.set_source_id_for_test(0);
            assert!(eligible(&sim, &shots).is_none());
            let shot = shots.get_mut(id).unwrap();
            shot.set_source_id_for_test(a);
            let mut non_damage = payload;
            non_damage.base_damage = 0;
            shot.set_payload_for_test(non_damage);
            assert!(eligible(&sim, &shots).is_none());
            shots.get_mut(id).unwrap().set_payload_for_test(payload);
            sim.substrate.entities.change_owner(b, home);
            assert!(eligible(&sim, &shots).is_none());
            sim.substrate.entities.change_owner(b, away);
            sim.substrate.entities.change_owner(a, away);
            assert!(eligible(&sim, &shots).is_none());
            sim.substrate.entities.change_owner(a, home);
            assert!(eligible(&sim, &shots).is_some());
            sim.entity_mut_for_test(a)
                .unwrap()
                .lifecycle
                .set_object_alive_for_test(false);
            assert!(eligible(&sim, &shots).is_none());
        });
    }

    #[test]
    fn a_save_with_a_zero_length_module_path_is_refused_on_load() {
        crate::test_fixture::on_game_stack(|| {
            let mut sim = Simulation::new();
            let mut path = Path::new(
                &PathSpec {
                    kind: i32::from(PATH_WAYPOINTS),
                    speed: ONE,
                    param: [0; 2],
                    points: vec![[256, 0, 0]],
                },
                ProjectileCoord::new(0, 0, 0),
                0,
            )
            .unwrap();
            path.length = 0;
            sim.ext_modules.projectiles.entry(1, 0).path = Some(path);
            let bytes = GameSnapshot::save_validated(&sim, 0, 0, "damaged path", 0);
            assert!(matches!(
                GameSnapshot::load_with_resources(&bytes),
                Err(SnapshotError::InvalidModuleProjectilePath)
            ));
        });
    }
}
