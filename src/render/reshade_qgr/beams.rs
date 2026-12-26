//! Finite laser and electric-arc lights, binned by projected screen bounds.
//! Use camera coordinates scaled by zoom so pixel distances and the physical
//! radius agree even when the camera moves or changes scale.
use super::{Emitter, GpuContext};
use crate::render::live_light::{self, LightGrid, WIDTH};
use crate::rules::weapon_type::BeamLight;

pub(super) struct Segment {
    ends: [f32; 4],
    lift: [f32; 2],
    radius: f32,
    intensity: f32,
}

impl Emitter {
    /// Count submitted primitives, not gameplay objects or fired weapons.
    /// Several segments may describe one beam or one curved bolt.
    pub(crate) fn visual_counts(inputs: &[Self]) -> [usize; 4] {
        let mut counts = [0; 4];
        for e in inputs {
            let category = if e.page.is_some() {
                usize::from(e.quad.params[2] != 0.)
            } else if e
                .beam
                .as_ref()
                .is_some_and(|b| b.radius > 0. && b.intensity > 0.)
            {
                2
            } else {
                3
            };
            counts[category] += 1;
        }
        counts
    }

    // Capture the original geometry before the impact mask trims the halo.
    // Decorative antialiasing rows have a halo but no physical emitter.
    pub(crate) fn spatial(mut self, lift: Option<[i32; 2]>, config: BeamLight, zoom: f32) -> Self {
        self.beam = Some(Segment {
            ends: self.quad.args,
            lift: lift.unwrap_or_default().map(|z| z as f32 * zoom),
            radius: f32::from(config.radius) * 0.01 * 30. * std::f32::consts::SQRT_2 * zoom,
            intensity: if lift.is_some() { f32::from(config.intensity) * 0.01 } else { 0. },
        });
        self
    }
}

pub(super) fn texture(device: &wgpu::Device, rows: u32) -> wgpu::Texture {
    live_light::texture(device, WIDTH as u32, rows, wgpu::TextureFormat::Rgba32Float)
}

pub(super) fn upload(
    gpu: &GpuContext,
    size: wgpu::Extent3d,
    sources: &[Emitter],
    dest: &mut wgpu::Texture,
) -> wgpu::TextureView {
    let mut bins = None;
    // Each projected map cell spans 30*sqrt(2) world pixels. The camera
    // up vector is (0, cos(30), sin(30)); recover depth from height and y.
    let position = |x: f32, y: f32, lift: f32, w| [x, -y, 2. * lift / 0.8660254 + 1.7320508 * y, w];
    for e in sources {
        let Some(s) = &e.beam else { continue };
        let r = s.radius;
        if r <= 0. || s.intensity <= 0. { continue; }
        let [x, y, u, v] = s.ends;
        let bounds = [x.min(u) - r, y.min(v) - r, x.max(u) + r, y.max(v) + r];
        if bounds[2] < 0. || bounds[3] < 0. || bounds[0] >= size.width as f32 || bounds[1] >= size.height as f32 { continue; }
        let grid = bins.get_or_insert_with(|| LightGrid::new([0.; 2], [size.width as f32, size.height as f32]));
        let [red, green, blue, _] = e.quad.params;
        grid.insert(position(x, y, s.lift[0], r), bounds);
        grid.insert(position(u, v, s.lift[1], 0.), bounds);
        grid.insert([red, green, blue, s.intensity], bounds);
    }
    let mut records = bins.map(|g| g.pack(0)).unwrap_or_default();
    let mut rows = records.len().div_ceil(WIDTH).max(1) as u32;
    if rows > gpu.device().limits().max_texture_dimension_2d {
        records.clear();
        rows = 1;
    }
    if rows > dest.height() {
        *dest = texture(gpu.device(), rows);
    }
    records.resize(rows as usize * WIDTH, [0.; 4]);
    live_light::upload(gpu, dest, bytemuck::cast_slice(&records), rows, WIDTH as u32 * 16);
    dest.create_view(&Default::default())
}
