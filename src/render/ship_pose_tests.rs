//! Ship69F670 numeric controls and physical model/pose-page integration.
//! Native corpus assertions are added with the original harness output;
//! ordinary per-part integration is independent of a final-frame golden.
use super::*;
use crate::render::unit_atlas::{PoseTilt, UnitModel, UnitSpriteKey, VxlLayer};

#[test]
fn physical_destroyer_pose_uses_loaded_hull_and_omits_unregistered_guns() {
    let Some(battle) = crate::rules::retail_ini_fixture::retail_battle_rules() else {
        return;
    };
    let Some((_, assets)) = crate::rules::retail_ini_fixture::retail_assets() else {
        return;
    };
    let rules = &battle.rules;
    let model = UnitModel::load(&assets, "DEST", Some(rules)).expect("physical stock DEST model");
    let vpl = VplFile::from_bytes(assets.get_ref("VOXELS.VPL").unwrap()).unwrap();
    let pose = GroundPose {
        angles: [0.5, 0.],
        body_facing: 64,
        slope_blend: None,
        tunnel_tilt: None,
        turret_offset: rules.art().get("DEST").map_or(0, |art| art.turret_offset),
    };
    let key = UnitSpriteKey {
        type_id: "DEST".into(),
        turret_index: 0,
        facing: pose.body_facing,
        layer: VxlLayer::Body,
        frame: 0,
        slope_type: 0,
        barrel_pitch: 0,
    };
    let (body, body_bounds) = model
        .render_pose(&key, Some(&vpl), PoseTilt::Ground(pose), false, None, false)
        .unwrap();
    assert!(body.palette_indices.iter().any(|&index| index != 0));
    assert!(body_bounds.is_some());
    let mut cache = crate::render::unit_pose_cache::VxlPoseFrameCache::default();
    let entry = cache
        .render(&assets, Some(rules), &key, PoseTilt::Ground(pose), false)
        .unwrap();
    assert_eq!(entry.pixel_size, [body.width as f32, body.height as f32]);
    assert_eq!(
        [entry.offset_x, entry.offset_y],
        [body.offset_x, body.offset_y]
    );
    assert_eq!(entry.native_draw_bounds, body_bounds);
    assert!(
        !rules.object("DEST").unwrap().has_turret,
        "actual RULESMD Turret=no"
    );
    for layer in [VxlLayer::Turret, VxlLayer::Barrel] {
        let key = UnitSpriteKey {
            layer,
            ..key.clone()
        };
        assert!(
            model
                .render_pose(&key, Some(&vpl), PoseTilt::Ground(pose), false, None, false)
                .is_none(),
            "no invented stock DEST gun assets"
        );
        assert!(
            cache
                .render(&assets, Some(rules), &key, PoseTilt::Ground(pose), false,)
                .is_none()
        );
    }
    let level = GroundPose {
        angles: [0.; 2],
        ..pose
    };
    let (unposed, _) = model
        .render_pose(
            &key,
            Some(&vpl),
            PoseTilt::Ground(level),
            false,
            None,
            false,
        )
        .unwrap();
    assert_ne!(
        (body.width, body.height, body.palette_indices),
        (unposed.width, unposed.height, unposed.palette_indices),
        "completed grapple roll must affect actual rasterized hull"
    );
}
