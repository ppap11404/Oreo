//! Bind diagnostic picks to the same sprite data and retained order as
//! `merge_passes`. No simulation objects are queried unless a sprite was drawn.
use super::draw_plan_lowering::{ObjectLayerPass, ObjectTexture};
use crate::app::{
    match_runtime::sim_host::SimHost, presentation::state::MatchPresentationState,
    renderer_state::RendererState, studio_trial::Visual,
};
use crate::render::{
    draw_state::FX_SHADOW,
    terrain_draw::TerrainPiece,
    unit_pose_cache::VxlPoseFrameCache,
    visual_probe::{Piece, ownership},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn describe(state: &SimHost, id: u64, index: u32, layer: usize) -> Value {
    // Preserve all 64 bits in consumers built on JSON.parse.
    let mut info = json!({"index":index,"display":id.to_string(),"layer":layer});
    let Some(runtime) = state.presentation() else {
        return info;
    };
    let sim = &runtime.simulation;
    if let Some(object) = state.frame().and_then(|frame| frame.object(id)) {
        info["type"] = json!(sim.interner().resolve(object.type_ref()));
        info["owner"] = json!(sim.interner().resolve(object.owner()));
        info["kind"] = json!(format!("{:?}", object.category()));
        info["cell"] = json!([object.position.rx(), object.position.ry()]);
    } else if let Some(terrain) = sim.terrain_objects().get(id) {
        info["type"] = json!(sim.interner().resolve(terrain.type_ref()));
        info["kind"] = json!("terrain");
        info["cell"] = json!(terrain.cell());
    } else if let Some(anim) = sim.anim(id) {
        info["type"] = json!(sim.interner().resolve(anim.type_id()));
        info["kind"] = json!("animation");
    }
    info
}

#[allow(clippy::too_many_arguments)]
pub(super) fn capture(
    probe: &mut Visual,
    renderer: &RendererState,
    state: &SimHost,
    p: &MatchPresentationState,
    poses: &VxlPoseFrameCache,
    encoder: &mut wgpu::CommandEncoder,
    depth: &wgpu::TextureView,
    viewport: [u32; 4],
    layers: &[ObjectLayerPass; 5],
) {
    let batch = &renderer.batch_renderer;
    let zshape = p
        .building_zshape
        .as_ref()
        .map_or(batch.default_zshape_bind_group(), |z| &z.bind_group);
    let mut indices = BTreeMap::new();
    let mut pieces = Vec::new();
    let underlay = [
        (2, &layers[2].static_tree_runs),
        (2, &layers[2].building_base_runs),
    ];
    let display = layers
        .iter()
        .enumerate()
        .map(|(i, objects)| (i, &objects.runs));
    for (layer, runs) in underlay.into_iter().chain(display) {
        let Some((instances, _)) = renderer.instance_pool.get_page("object_layer", layer) else {
            continue;
        };
        let pass = &layers[layer];
        if pass.owners.len() != pass.instances.len() {
            return probe.fail("display instance owner mismatch");
        }
        for run in runs {
            let texture = match run.target {
                ObjectTexture::UnitAtlasPage(i) => {
                    p.unit_atlas.as_ref().and_then(|a| a.page_texture(i))
                }
                ObjectTexture::UnitPosePage(i) => poses.page_texture(i),
                ObjectTexture::ShpPage(i) | ObjectTexture::SpriteAtlasEdit(i, _) => p
                    .sprite_atlas
                    .as_ref()
                    .and_then(|a| a.page(i))
                    .map(|p| &p.texture),
                ObjectTexture::TerrainShp(_) => p.overlay_atlas.as_ref().map(|a| &a.texture),
                _ => continue,
            };
            let Some(texture) = texture else { continue };
            let voxel = matches!(
                run.target,
                ObjectTexture::UnitAtlasPage(_) | ObjectTexture::UnitPosePage(_)
            );
            let material = if voxel {
                let Some(palette) = p.palette_set.as_ref() else {
                    continue;
                };
                &palette.bind_group
            } else {
                zshape
            };
            let mask = matches!(
                run.target,
                ObjectTexture::TerrainShp(TerrainPiece::Shadow)
                    | ObjectTexture::SpriteAtlasEdit(_, TerrainPiece::Shadow)
            );
            for index in run.start..run.start + run.count {
                let id = pass.owners[index as usize];
                let (owner, body) = *indices.entry(id).or_insert_with(|| {
                    let slot = probe.owners.len() as u32 + 1;
                    let details = describe(state, id, slot, layer);
                    let body = details["cell"].is_array();
                    probe.owners.push(details);
                    (slot, body)
                });
                if owner > 10_000 || pieces.len() >= 32_768 {
                    return probe.fail("over 10000 Display owners or 32768 sprite pieces");
                }
                let shadow =
                    mask || pass.instances[index as usize].draw_state.fx_flags & FX_SHADOW != 0;
                pieces.push(Piece {
                    index,
                    owner,
                    voxel,
                    shadow,
                    body,
                    z: run.render_z,
                    instances,
                    source: &texture.bind_group,
                    material,
                });
            }
        }
    }
    let device = renderer.gpu.device();
    let [objects, bodies, shadows] = ownership(device, encoder, batch, depth, viewport, &pieces);
    probe.words(device, encoder, "objects", "GPU sprite replay", &objects);
    probe.words(device, encoder, "bodies", "GPU body replay", &bodies);
    probe.words(device, encoder, "shadows", "GPU shadow replay", &shadows);
}
