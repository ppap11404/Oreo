//! Order only free world effects against overlapping, visible buildings.
//! The later draw supplies its actual coverage (including holes, animated
//! parts and model depth). Never turn the footprint into a screen-space mask.
use super::{BuildingPieceKind, ObjectTexture, ParentSprites, PlannedObjects, RenderZPolicy};
use crate::app::match_runtime::state::MatchState;
use crate::render::batch::SpriteInstance;
use crate::rules::foundation::Foundation;

impl super::PlannedBuildingPieceInstance {
    pub(crate) fn covers_effects(&self) -> bool {
        !matches!(
            self.kind,
            BuildingPieceKind::Shadow | BuildingPieceKind::BibShadow | BuildingPieceKind::Bib
        ) && self.instance.alpha > 0.
    }
}

fn overlaps(a: &SpriteInstance, b: &SpriteInstance) -> bool {
    (0..2).all(|i| {
        a.position[i] < b.position[i] + b.size[i] && b.position[i] < a.position[i] + a.size[i]
    })
}

// XY in foundation-relative leptons. Project onto the nearest occupied cell,
// not the bounding rectangle (refineries and custom foundations have holes).
// The viewer is towards increasing X and Y. An impact on the structure
// itself wins ties. A raised source that clears the roof also wins.
fn behind(foundation: &Foundation, [x, y]: [i32; 2], lift: f32, roof: f32) -> bool {
    if lift > 0. && lift >= roof {
        return false;
    }
    let mut closest = (i64::MAX, 0i64);
    for (cx, cy) in foundation.cell_offsets() {
        let dx = i64::from(x) - i64::from(cx) * 256;
        let dy = i64::from(y) - i64::from(cy) * 256;
        if (0..256).contains(&dx) && (0..256).contains(&dy) {
            return false;
        }
        let dx = dx - dx.clamp(0, 255);
        let dy = dy - dy.clamp(0, 255);
        let distance = dx.saturating_mul(dx).saturating_add(dy.saturating_mul(dy));
        closest = closest.min((distance, dx + dy));
    }
    closest.1 < 0
}

impl PlannedObjects {
    pub(crate) fn resolve_effect_occlusion(
        &mut self,
        state: &MatchState,
        _renderer: &crate::app::renderer_state::RendererState,
    ) {
        let (Some(runtime), Some(frame)) =
            (state.sim_runtime.presentation(), state.sim_runtime.frame())
        else {
            return;
        };
        if !self.objects.iter().any(|p| p.effect_anchor.is_some()) {
            return;
        }
        let mut buildings = Vec::new();
        for (i, object) in self.objects.iter().enumerate() {
            let ParentSprites::Building(span) = object.sprites else {
                continue;
            };
            let Some(entity) = frame.object(object.parent.id) else {
                continue;
            };
            let Some(kind) = runtime
                .simulation
                .interner()
                .object_type(entity.type_ref(), &runtime.resources.rules)
            else {
                continue;
            };
            let pos = &entity.position;
            let base = [i32::from(pos.rx()) * 256, i32::from(pos.ry()) * 256];
            let elevation = f32::from(pos.z() as i8) * 15.;
            let row = (f32::from(pos.rx()) + f32::from(pos.ry())) * 15. - elevation;
            let mut min = [f32::INFINITY; 2];
            let mut max = [f32::NEG_INFINITY; 2];
            for p in self.sprites.building_pieces[span.range()]
                .iter()
                .filter(|p| p.covers_effects())
            {
                for axis in 0..2 {
                    min[axis] = min[axis].min(p.instance.position[axis]);
                    max[axis] = max[axis].max(p.instance.position[axis] + p.instance.size[axis]);
                }
            }
            let body_origin = self.sprites.building_pieces[span.range()]
                .iter()
                .find(|p| p.kind == BuildingPieceKind::Body)
                .map(|p| p.instance.position);
            buildings.push((
                i,
                span,
                &kind.foundation,
                base,
                elevation,
                row,
                min,
                max,
                entity.type_ref(),
                body_origin,
            ));
        }
        if buildings.is_empty() {
            return;
        }
        let slot = |p: &super::PlannedObjectInstance| (p.parent.layer, p.parent.display_order);
        let mut edits = Vec::new();
        let mut masks = Vec::new();
        for (i, effect) in self.objects.iter().enumerate() {
            let Some([x, y, z]) = effect.effect_anchor else {
                continue;
            };
            let ParentSprites::Object(span) = effect.sprites else {
                continue;
            };
            let Some(body) = self.sprites.pieces[span.range()]
                .iter()
                .find(|p| matches!(p.target, ObjectTexture::ShpPage(_)))
            else {
                continue;
            };
            let mut before = None;
            let mut after = None;
            let source_height = crate::util::native_x87::adjust_for_z_standard(z) as f32;
            for &(j, pieces, foundation, base, elevation, row, min, max, _kind, _origin) in
                &buildings
            {
                if (0..2).any(|axis| {
                    body.instance.position[axis] >= max[axis]
                        || body.instance.position[axis] + body.instance.size[axis] <= min[axis]
                }) {
                    continue;
                }
                let roof = (row + 15. - min[1]).max(0.);
                if !self.sprites.building_pieces[pieces.range()]
                    .iter()
                    .any(|p| p.covers_effects() && overlaps(&body.instance, &p.instance))
                {
                    continue;
                }
                let key = slot(&self.objects[j]);
                let lift = source_height - elevation;
                let local = [x.saturating_sub(base[0]), y.saturating_sub(base[1])];
                // Keep direct hits and near-side blasts in front. A far-side
                // source can clear one roof while a second, taller one is
                // still in front of it. The depth field is independent of
                // whether the user has enabled post-processing.
                let far_side = behind(foundation, local, 0., roof);
                #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
                let measured = if far_side && lift > 0. {
                    _renderer.reshade.as_ref().and_then(|effects| {
                        let live = &effects.live;
                        if !live.ensure_loaded(&_renderer.gpu) {
                            return None;
                        }
                        let col = (base[0] - base[1]) as f32 * (30. / 256.);
                        let (_, sy) = crate::util::lepton::absolute_leptons_to_screen(x, y, z);
                        // Both depth values are expressed relative to the
                        // building's floor, even on hills.
                        live.roof_covers(
                            runtime.simulation.interner().resolve(_kind),
                            [col, row],
                            _origin,
                            &body.instance,
                            sy + lift * (4. / 3.),
                        )
                    })
                } else {
                    None
                };
                #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
                let measured: Option<bool> = None;
                if far_side && measured.unwrap_or(lift <= 0. || lift < roof) {
                    before = Some(before.map_or(key, |v| std::cmp::min(v, key)));
                    masks.push(j);
                } else {
                    after = Some(after.map_or(key, |v| std::cmp::max(v, key)));
                }
            }
            if before.is_none() && after.is_none() {
                continue;
            }
            let original = slot(effect);
            let mut target = (original, 0i8);
            if let Some(back) = after.filter(|&s| s >= original) {
                target = (back, 1);
            }
            // When two building slots conflict, prefer hiding the effect
            // behind the nearer facade over drawing through it.
            // Building hulls render in a separate pass before Display.
            // Insert immediately ahead of the first covering hull, after
            // farther buildings, even if this effect originated in Air.
            if let Some(front) = before {
                target = (front, -1);
            }
            edits.push((i, target, span));
        }
        if edits.is_empty() {
            return;
        }
        for j in masks {
            self.objects[j].masks_glow = true;
        }
        // Ranks may already contain interpolated motion in their high bits.
        // Keep those comparisons intact, inserting only immediately before
        // or after the selected building. Stable ties preserve effect order.
        let mut order: Vec<_> = self
            .objects
            .iter()
            .enumerate()
            .map(|(i, p)| ((slot(p), 0i8), slot(p), i))
            .collect();
        for (i, target, span) in edits {
            order[i].0 = target;
            if let Some(index) = span
                .range()
                .find(|&idx| matches!(self.sprites.pieces[idx].target, ObjectTexture::ShpPage(_)))
            {
                self.sprites.pieces[index].render_z = RenderZPolicy::None;
                if target.1 == -1 && target.0.0.0 == 2 {
                    self.sprites.before_base.insert(index);
                }
            }
        }
        order.sort_unstable();
        for (rank, ((key, _), _, i)) in order.into_iter().enumerate() {
            self.objects[i].parent.layer = key.0;
            self.objects[i].parent.display_order = rank as u64;
        }
        // Apply the permutation without a second sort of large draw records.
        for i in 0..self.objects.len() {
            while self.objects[i].parent.display_order as usize != i {
                let dest = self.objects[i].parent.display_order as usize;
                self.objects.swap(i, dest);
            }
        }
    }
}

#[cfg(all(test, tests_app_presentation_render))]
mod tests {
    use super::*;
    #[test]
    fn footprint_respects_front_back_inside_sides_and_altitude() {
        let f = Foundation::Stock(crate::rules::foundation::foundation_id("3x2"));
        assert_eq!(f.dimensions(), (3, 2));
        for (xy, expected) in [
            ([-128, -128], true),
            ([384, -128], true),
            ([-128, 384], true),
            ([384, 128], false),
            ([768, 128], false),
            ([384, 640], false),
        ] {
            assert_eq!(behind(&f, xy, 0., 54.), expected, "{xy:?}");
        }
        assert!(behind(&f, [384, -128], 20., 54.));
        assert!(!behind(&f, [384, -128], 55., 54.));
    }
}
