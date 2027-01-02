//! Opt-in point defence. A real zero-damage round carries the pursuit.
//! Only a live round reaching contact can resolve its original acquisition.
use super::{actions::Apply, *};
use crate::sim::projectile::{ProjectileCoord, ProjectilePayload, ProjectileTarget};

#[derive(Clone, Debug, Hash, Serialize, Deserialize)]
pub(super) struct Pursuit {
    order: Command,
    pub(super) round: u64,
    expires: u32,
    relative: [i64; 3],
}

impl Apply<'_, '_> {
    pub(super) fn resolve_intercept(&mut self, c: Command, e: &Effect, id: u64) {
        let Some(b) = self.sim.projectiles.get(id) else {
            return;
        };
        let source = b.source_id();
        if let Some(name) = e.watch.first() {
            let Some(w) = self.rules.weapon(name) else {
                return;
            };
            let (Some(wh), Some(pt)) = (w.warhead.as_deref(), w.projectile.as_deref()) else {
                return;
            };
            if self.rules.warhead(wh).is_none() || self.rules.projectile(pt).is_none() {
                return;
            }
            let names = &mut self.sim.interner;
            let payload = ProjectilePayload::new(
                w.damage,
                names.intern(wh),
                Some(names.intern(pt)),
                w.bright,
            )
            .with_installed_weapon(Some(names.intern(name)));
            self.sim.projectiles.exchange_round(id, payload);
            self.sim.ext_modules.kratos_mut().converted.insert(id);
        } else if e.args[5] == 0 {
            self.remove(c, id, true);
            return;
        }
        if e.args[5] != 0
            && let Some(sender) = self
                .sim
                .entities()
                .get(source)
                .filter(|u| u.is_alive() && !u.in_limbo())
        {
            let p = crate::sim::movement::ground_pose::position_world_coord(&sender.position);
            self.sim.ext_modules.kratos_mut().converted.insert(id);
            self.sim.ext_modules.clear_projectile_path(id);
            self.sim.projectiles.kratos_redirect(
                id,
                ProjectileTarget::Entity(source),
                ProjectileCoord::new(p.x, p.y, p.z),
            );
        }
    }

    pub(super) fn launch_intercept(&mut self, c: Command, e: &Effect, id: u64) {
        let locks = &self.sim.ext_modules.kratos().intercepts;
        if locks.len() >= MAX_COMMANDS || locks.contains_key(&id) {
            return;
        }
        let Some(w) = self.rules.weapon(&e.secondary[0]) else {
            return;
        };
        let Some(pt) = w.projectile.as_deref() else {
            return;
        };
        if w.damage != 0
            || !self
                .rules
                .projectile(pt)
                .is_some_and(|p| !p.inviso && !p.arcing && !p.airburst)
        {
            return;
        }
        let Some(b) = self.sim.projectiles.get(id) else {
            return;
        };
        let pos = b.position();
        let aim = cell(pos);
        // Only a round allocated by this fire can become the carrier.
        // The weapon may emit other objects or detonate immediately.
        let query = crate::sim::spatial::SpatialQuery::new(crate::sim::spatial::SpatialUse::Launch);
        let window = query.before_launch(
            &self.sim.projectiles,
            self.sim.next_stable_object_id(),
            c.id,
        );
        self.emit(c, TargetKind::Cell(aim.0, aim.1), &e.secondary[..1], 0);
        let Some(round) = window.first_match(&self.sim.projectiles, |p| {
            p.payload()
                .projectile_type()
                .is_some_and(|t| self.sim.interner.resolve(t).eq_ignore_ascii_case(pt))
        }) else {
            return;
        };
        self.sim.ext_modules.clear_projectile_path(round);
        self.sim.projectiles.start_interception(round);
        self.sim.projectiles.kratos_redirect(
            round,
            ProjectileTarget::Cell {
                rx: aim.0,
                ry: aim.1,
            },
            pos,
        );
        let Some(shot) = self.sim.projectiles.get(round) else {
            return;
        };
        let relative = offset(shot.position(), pos);
        let expires = self.sim.session.binary_frame().saturating_add(e.args[4] as u32);
        self.sim.ext_modules.kratos_mut().intercepts.insert(
            id,
            Pursuit {
                order: c,
                relative,
                round,
                expires,
            },
        );
    }

    pub(super) fn guide_intercepts(&mut self) {
        let locks = std::mem::take(&mut self.sim.ext_modules.kratos_mut().intercepts);
        let frame = self.sim.session.binary_frame();
        for (id, mut lock) in locks {
            let c = lock.order;
            let round = lock.round;
            let Some(shot) = self.sim.projectiles.get(round) else {
                continue;
            };
            if self.sim.object_is_pending_delete(round) {
                continue;
            }
            let Some(target) = self.sim.projectiles.get(id).filter(|_| {
                !self.sim.object_is_pending_delete(id) && frame <= lock.expires
            }) else {
                self.remove(c, round, true);
                continue;
            };
            let Some(e) = self
                .rules
                .kratos_ae
                .definitions
                .get(c.definition)
                .and_then(|d| d.effects.get(c.effect))
            else {
                self.remove(c, round, true);
                continue;
            };
            let p = shot.position();
            let q = target.position();
            let current = offset(p, q);
            let previous = std::mem::replace(&mut lock.relative, current);
            if contact(previous, current, e.args[3]) {
                self.remove(c, round, true);
                self.resolve_intercept(c, e, id);
            } else if frame == lock.expires {
                // Even FlightLimit=1 includes the first segment after launch.
                self.remove(c, round, true);
            } else {
                let (rx, ry) = cell(q);
                self.sim
                    .projectiles
                    .kratos_redirect(round, ProjectileTarget::Cell { rx, ry }, q);
                self.sim
                    .ext_modules
                    .kratos_mut()
                    .intercepts
                    .insert(id, lock);
            }
        }
    }
}

fn offset(a: ProjectileCoord, b: ProjectileCoord) -> [i64; 3] {
    [(a.x, b.x), (a.y, b.y), (a.z, b.z)].map(|(a, b)| i64::from(a) - i64::from(b))
}

// Test the closest point of the actual relative motion. Fixed-point
// interpolation keeps crossing shots deterministic without a float sqrt.
fn contact(from: [i64; 3], to: [i64; 3], radius: i32) -> bool {
    const SCALE: i128 = 1 << 24;
    let a = from.map(i128::from);
    let v = std::array::from_fn::<_, 3, _>(|i| i128::from(to[i]) - a[i]);
    let dot = |a: [i128; 3], b: [i128; 3]| a.into_iter().zip(b).map(|(a, b)| a * b).sum::<i128>();
    let t = (-dot(a, v) * SCALE / dot(v, v).max(1)).clamp(0, SCALE);
    let closest = std::array::from_fn(|i| a[i] * SCALE + v[i] * t);
    dot(closest, closest) <= (i128::from(radius) * SCALE).pow(2)
}

#[cfg(all(test, tests_sim_h_o))]
#[test]
fn pursuit_crossing_and_parallel_miss() {
    assert!(contact([-160, 0, 7], [160, 0, 7], 8));
    assert!(!contact([-160, 0, 9], [160, 0, 9], 8));
    assert!(!contact([20, 0, 0], [20, 0, 0], 8));
    // Both rounds can cross several position buckets between decisions.
    // Test the relative segment, including exact tangency in three dimensions.
    for (z, expected) in [(8, true), (9, false)] {
        let start = offset(
            ProjectileCoord::new(0, 0, z),
            ProjectileCoord::new(8192, 0, 0),
        );
        let end = offset(
            ProjectileCoord::new(8192, 0, z),
            ProjectileCoord::new(0, 0, 0),
        );
        assert_eq!(contact(start, end, 8), expected);
    }
}

fn cell(pos: ProjectileCoord) -> (u16, u16) {
    let axis = |n: i32| (n / 256).clamp(0, u16::MAX as i32) as u16;
    (axis(pos.x), axis(pos.y))
}
