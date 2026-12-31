//! Short-lived local shots. The camera and the presented model sample the
//! same draw. Nothing here issues orders, advances the match or edits a preset.
use super::state::MatchPresentationState;
use crate::app::input::{camera, state::MatchInputState};
use crate::app::match_runtime::sim_host::SimHost;
use crate::sim::gameplay_sdk::scene::{Lighting, Mode, Scene, mix};
use crate::util::time::Instant;

type Point = (f32, f32);
pub(crate) struct Shot {
    pub owner: usize,
    pub spec: Scene,
    pub elapsed: u32,
    start: u32,
    anchors: Vec<Point>,
    released: bool,
}

#[derive(Default)]
pub(crate) struct Director {
    shot: Option<Shot>,
    attempted: bool,
    saved: Option<(Point, f32, f32)>,
    focus: Option<(Point, u64)>,
    // Camera keys retain observer handles. Only this draw's checked lookup
    // can turn one into a world ID, including when the simulation is lent.
    subject_frame: u32,
    subjects: Vec<(u64, u64)>,
    leave_framed: bool,
    held: Option<Instant>,
    look: Option<Lighting>,
}

impl Director {
    pub(crate) fn shot(&self) -> Option<&Shot> {
        self.shot.as_ref()
    }
    pub(crate) fn look(&self) -> Option<Lighting> {
        self.look
    }
    pub(crate) fn needs_focus_owner(&self) -> bool {
        self.focus.is_some_and(|(_, unit)| unit != 0) && !self.movie()
    }
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(crate) fn begin_effects_setup(&mut self) -> bool {
        self.shot.is_some() && !std::mem::replace(&mut self.attempted, true)
    }
    pub fn restoring(&self) -> bool {
        self.saved.is_some() || self.focus.is_some()
    }
    pub fn movie(&self) -> bool {
        self.shot
            .as_ref()
            .is_some_and(|s| s.spec.mode == Mode::Movie)
    }
    pub fn owns(&self, id: usize) -> bool {
        self.shot.as_ref().is_some_and(|s| s.owner == id)
    }
    pub fn stop(&mut self) {
        self.shot = None;
        self.held = None;
        self.look = None;
    }
    pub(crate) fn clear_view(&mut self) {
        self.stop();
        self.focus = None;
        self.leave_framed = false;
        self.subjects.clear();
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn bind_subjects(
        &mut self,
        frame: u32,
        mut resolve: impl FnMut(u64) -> Option<u64>,
    ) {
        self.subject_frame = frame;
        self.subjects.clear();
        let mut bind = |handle: &mut u64| {
            if *handle == 0 {
                return;
            }
            if let Some(unit) = resolve(*handle) {
                self.subjects.push((*handle, unit));
            } else {
                // Do not let an unissued number become valid at a later key.
                // Keep the director's authored waypoint and weather timeline.
                *handle = 0;
            }
        };
        if let Some((_, handle)) = &mut self.focus {
            bind(handle);
        }
        if let Some(shot) = &mut self.shot {
            for key in &mut shot.spec.camera {
                bind(&mut key.follow);
            }
        }
    }

    pub(crate) fn subject(&self, handle: u64, frame: u32) -> Option<u64> {
        if handle == 0 || self.subject_frame != frame {
            return None;
        }
        self.subjects
            .iter()
            .find_map(|&(key, unit)| (key == handle).then_some(unit))
    }

    pub fn release_guide(&mut self) {
        if let Some(s) = self.shot.as_mut().filter(|s| s.spec.mode == Mode::Guide) {
            s.released = true;
            self.leave_framed = true;
        }
    }
    pub fn accept(
        &mut self,
        owner: usize,
        mut spec: Scene,
        binary_frame: u32,
        mut point: impl FnMut(i32) -> Option<Point>,
    ) {
        if spec.mode == Mode::Focus {
            if !self.movie()
                && let Some(k) = spec.camera.first()
            {
                self.focus = point(k.waypoint).map(|p| (p, k.follow));
            }
            return;
        }
        if spec.mode == Mode::Stop {
            if self.owns(owner) {
                self.stop();
            }
            return;
        }
        if self.shot.as_ref().is_some_and(|s| s.owner != owner) {
            return;
        }
        let tick = Self::scene_frame(binary_frame);
        let start = spec.start.unwrap_or(tick).min(tick);
        if tick - start >= spec.frames {
            self.stop();
            return;
        }
        let mut anchors = Vec::with_capacity(spec.camera.len());
        for k in &spec.camera {
            let Some(p) = point(k.waypoint) else {
                log::warn!(target:"gameplay","unavailable shot waypoint {}",k.waypoint);
                self.stop();
                return;
            };
            anchors.push(p);
        }
        if !self.movie() || spec.mode != Mode::Movie || spec.skip.is_empty() {
            self.held = None
        }
        if spec.mode == Mode::Movie {
            self.focus = None;
        }
        spec.prepare();
        self.shot = Some(Shot {
            owner,
            spec,
            elapsed: 0,
            start,
            anchors,
            released: false,
        });
        self.step(binary_frame);
    }
    // on_frame(N) emits a cue before commit_native_frame advances to N+1.
    // A draw at N+1 still owns N's last shot. Expiring it one tick early
    // would show the sidebar and cancel a held Escape between two movies.
    fn scene_frame(binary_frame: u32) -> u32 {
        binary_frame.saturating_sub(1)
    }
    pub fn step(&mut self, binary_frame: u32) {
        let tick = Self::scene_frame(binary_frame);
        let Some(s) = &mut self.shot else { return };
        if tick < s.start || tick - s.start >= s.spec.frames {
            self.stop();
            return;
        }
        s.elapsed = tick - s.start;
        self.look = Some(s.spec.lighting(s.elapsed as f32));
    }
    pub fn escape(&mut self, pressed: bool, repeat: bool) -> bool {
        if !pressed {
            return self.held.take().is_some();
        }
        if !self.movie() || self.shot.as_ref().is_none_or(|s| s.spec.skip.is_empty()) {
            return false;
        }
        if !repeat {
            self.held = Some(Instant::now())
        }
        true
    }
    pub fn progress(&self) -> Option<f32> {
        self.held
            .map(|t| (t.elapsed().as_secs_f32() / 0.65).min(1.0))
    }
    pub fn take_skip(&mut self) -> Option<(usize, &str)> {
        if self.progress()? < 1.0 {
            return None;
        }
        self.held = None;
        self.shot.as_ref().map(|s| (s.owner, s.spec.skip.as_str()))
    }
    pub fn restore(&mut self, input: &mut MatchInputState) {
        if let Some((p, z, target)) = self.saved.take() {
            // keep retains the destination, never a transient zoom or shake.
            if !self.leave_framed {
                camera::set_camera_position(input, p);
            }
            input.zoom_level = z;
            input.zoom_target = target;
        }
        self.leave_framed = false;
    }
}

fn owned_position(
    presentation: &MatchPresentationState,
    runtime: &SimHost,
    owner: Option<&str>,
    unit: u64,
) -> Option<Point> {
    if unit == 0 {
        return None;
    }
    let sim = &runtime.presentation()?.simulation;
    let player = sim.interner().get(owner?)?;
    let entity = runtime.frame()?.object(unit)?;
    if entity.owner() != player
        || !entity.is_object_alive()
        || entity.in_limbo()
        || entity.passenger_role.is_inside_transport()
        || entity.in_tube
        || entity.sinking.is_active()
    {
        return None;
    }
    let p = entity.hud.location;
    Some(
        presentation
            .unit_motion
            .follow_anchor(entity)
            .unwrap_or_else(|| crate::util::lepton::absolute_leptons_to_screen(p.x, p.y, p.z)),
    )
}

/// One update before ordinary follow and the one shared clamp. A
/// following subject always has a map fallback, also while it is in limbo.
pub(crate) fn frame(
    presentation: &mut MatchPresentationState,
    input: &mut MatchInputState,
    runtime: &SimHost,
    owner: Option<&str>,
    extent: (u32, u32),
) {
    // Consume the jump once, without stealing a different HUD's weather
    // track. A legacy CenterCamera request may still have a multi-frame
    // FocusOn interpolation. Leaving it active would immediately pan back.
    let tick = runtime
        .presentation()
        .map(|r| r.simulation.session().binary_frame());
    if let Some((fallback, handle)) = presentation.story.focus.take()
        && !presentation.story.movie()
    {
        let center = tick
            .and_then(|t| presentation.story.subject(handle, t))
            .and_then(|unit| owned_position(presentation, runtime, owner, unit))
            .unwrap_or(fallback);
        let director = &mut presentation.story;
        director.release_guide();
        director.restore(input);
        input.pending_camera_scroll = Default::default();
        input.follow_target = None;
        let target = camera::tactical_camera_top_left(
            center,
            extent.0 as f32,
            extent.1 as f32,
            input.zoom_level,
        );
        camera::set_camera_position(input, target);
        return;
    }
    let director = &presentation.story;
    let pose = director.shot.as_ref().and_then(|s| {
        if s.released {
            return None;
        }
        let t = s.elapsed as f32 + presentation.unit_motion.draw_fraction();
        let (a, b, f) = s.spec.framing(t)?;
        let anchor = |k: &crate::sim::gameplay_sdk::scene::Camera| {
            let position = runtime
                .frame()
                .and_then(|frame| {
                    let id = director.subject(k.follow, tick?)?;
                    let entity = frame.object(id)?;
                    if !entity.is_object_alive()
                        || entity.in_limbo()
                        || entity.in_tube
                        || entity.passenger_role.is_inside_transport()
                        || entity.sinking.is_active()
                        || entity.seen.fog_concealed
                    {
                        return None;
                    }
                    Some(
                        presentation
                            .unit_motion
                            .follow_anchor(entity)
                            .unwrap_or_else(|| {
                                let p = entity.hud.location;
                                crate::util::lepton::absolute_leptons_to_screen(p.x, p.y, p.z)
                            }),
                    )
                })
                .unwrap_or_else(|| {
                    let i = s.spec.camera.partition_point(|v| v.at < k.at);
                    s.anchors[i]
                });
            (position.0 + k.x as f32, position.1 + k.y as f32)
        };
        let p = anchor(a);
        let q = anchor(b);
        let saved_zoom = director.saved.map_or(input.zoom_level, |(_, z, _)| z);
        let zoom = |key: &crate::sim::gameplay_sdk::scene::Camera| {
            if key.player_zoom {
                saved_zoom
            } else {
                key.zoom as f32 * 0.01
            }
        };
        let z = mix(zoom(a), zoom(b), f);
        let amplitude = director.look.map_or(0.0, |v| v.shake) / z;
        let center = (
            mix(p.0, q.0, f) + amplitude * (t * 2.11).sin(),
            mix(p.1, q.1, f) + amplitude * (t * 1.71).cos(),
        );
        Some((center, z, s.spec.keep))
    });
    let director = &mut presentation.story;
    if let Some((center, z, keep)) = pose {
        director.saved.get_or_insert((
            (input.camera_x, input.camera_y),
            input.zoom_level,
            input.zoom_target,
        ));
        // A guide may first be drawn a few ticks after the request. Release
        // only *after* its last key has actually been applied, even for cuts.
        if let Some(s) = &mut director.shot
            && s.spec.mode == Mode::Guide
            && s.spec.camera.last().is_some_and(|key| s.elapsed >= key.at)
        {
            s.released = true;
        }
        director.leave_framed = keep;
        input.zoom_level = z;
        input.zoom_target = z;
        camera::set_camera_position(
            input,
            camera::tactical_camera_top_left(center, extent.0 as f32, extent.1 as f32, z),
        );
    } else {
        let before = input.zoom_level;
        let center = (
            input.camera_x + extent.0 as f32 * 0.5 / before,
            input.camera_y + extent.1 as f32 * 0.5 / before,
        );
        let keep = director.saved.is_some() && director.leave_framed;
        director.restore(input);
        if keep && before != input.zoom_level {
            let pos = camera::tactical_camera_top_left(
                center,
                extent.0 as f32,
                extent.1 as f32,
                input.zoom_level,
            );
            camera::set_camera_position(input, pos);
        }
    }
}

#[cfg(all(test, tests_app_presentation, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use std::time::Duration;

    fn shot(mode: Mode) -> Scene {
        Scene {
            mode,
            frames: 50,
            skip: if mode == Mode::Movie {
                "skip".into()
            } else {
                String::new()
            },
            ..Default::default()
        }
    }

    #[test]
    fn focus_does_not_replace_a_guide_or_interrupt_a_movie() {
        let jump = || {
            serde_json::from_value::<Scene>(serde_json::json!({
                "mode":"focus","camera":[{"at":0,"waypoint":3,"follow":9}]
            }))
            .unwrap()
        };
        let mut d = Director::default();
        d.accept(2, shot(Mode::Guide), 42, |_| None);
        d.accept(4, jump(), 43, |_| Some((31., 25.)));
        assert_eq!(d.focus, Some(((31., 25.), 9)));
        assert!(d.needs_focus_owner());
        assert!(d.owns(2));
        d.accept(2, shot(Mode::Movie), 43, |_| None);
        assert!(d.focus.is_none());
        d.accept(4, jump(), 44, |_| Some((31., 25.)));
        assert!(d.focus.is_none() && d.movie() && d.owns(2));
        assert!(!d.needs_focus_owner());
    }
    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn hud_identity_focus_only_resolves_issued_subjects_for_the_same_draw() {
        let jump = |handle: u64| {
            serde_json::from_value::<Scene>(serde_json::json!({
                "mode":"focus","camera":[{"at":0,"waypoint":3,"follow":handle}]
            }))
            .unwrap()
        };
        let mut d = Director::default();
        let handle = 1u64 << 44;
        d.accept(1, jump(handle), 25, |_| Some((31., 25.)));
        d.bind_subjects(25, |id| (id == handle).then_some(7));
        assert_eq!(d.subject(handle, 25), Some(7));
        assert_eq!(d.subject(handle, 26), None);
        assert!(d.needs_focus_owner());
        d.accept(1, jump(7), 26, |_| Some((31., 25.)));
        d.bind_subjects(26, |id| (id == handle).then_some(7));
        assert!(!d.needs_focus_owner());
        assert_eq!(d.focus, Some(((31., 25.), 0)));
        assert!(d.subject(7, 26).is_none());
        d.clear_view();
        assert!(!d.restoring());
    }

    #[test]
    fn escape_can_be_cancelled_and_fires_once_for_the_active_owner() {
        let mut d = Director::default();
        d.accept(2, shot(Mode::Movie), 42, |_| None);
        assert!(d.movie());
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        {
            assert!(d.begin_effects_setup());
            assert!(!d.begin_effects_setup());
        }
        assert!(d.escape(true, false));
        assert!(d.escape(false, false));
        assert!(d.take_skip().is_none());
        assert!(d.escape(true, false));
        d.held = Some(Instant::now() - Duration::from_millis(700));
        assert!(d.escape(true, true));
        d.accept(1, Scene::default(), 44, |_| None);
        assert!(d.owns(2));
        assert_eq!(d.take_skip(), Some((2, "skip")));
        assert!(d.take_skip().is_none());
        d.step(92);
        assert!(!d.movie() && d.look.is_none());
        assert!(!d.escape(true, false));
    }

    #[test]
    fn consecutive_movie_cues_keep_the_last_draw_and_held_skip() {
        let mut d = Director::default();
        let mut first = shot(Mode::Movie);
        first.start = Some(0);
        d.accept(2, first, 0, |_| None);
        assert_eq!(d.shot.as_ref().unwrap().elapsed, 0);
        assert!(d.escape(true, false));
        d.step(50);
        assert_eq!(d.shot.as_ref().unwrap().elapsed, 49);
        let mut second = shot(Mode::Movie);
        second.start = Some(50);
        d.accept(2, second, 51, |_| None);
        assert_eq!(d.shot.as_ref().unwrap().elapsed, 0);
        assert!(d.movie() && d.progress().is_some());
        d.step(100);
        assert_eq!(d.shot.as_ref().unwrap().elapsed, 49);
        d.step(101);
        assert!(!d.movie() && d.progress().is_none());
    }

    #[test]
    fn guide_yields_control_and_late_or_invalid_scenes_release_the_player() {
        let mut d = Director::default();
        d.accept(2, shot(Mode::Guide), 50, |_| None);
        d.release_guide();
        assert!(d.shot.as_ref().unwrap().released && d.leave_framed);
        let mut stale = shot(Mode::Movie);
        stale.start = Some(2);
        d.accept(2, stale, 54, |_| None);
        assert!(d.shot.is_none());
        let bad = serde_json::from_value(serde_json::json!({
            "mode":"movie","frames":50,"camera":[{"at":0,"waypoint":999}]
        }))
        .unwrap();
        d.accept(2, bad, 54, |_| None);
        assert!(d.shot.is_none());
        d.accept(2, shot(Mode::Movie), 56, |_| None);
        d.escape(true, false);
        d.accept(2, shot(Mode::Radio), 57, |_| None);
        assert!(!d.movie() && d.progress().is_none());
        d.step(11);
        assert!(d.shot.is_none());
    }
}
