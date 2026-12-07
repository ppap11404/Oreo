use super::*;
use crate::render::frame_readback::PendingTextureReadback;
use std::time::Duration;

#[test]
fn both_filters_smooth_a_staircase_and_leave_the_sidebar_unchanged() {
    let gpu = GpuContext::new_offscreen((80, 64), wgpu::Backends::PRIMARY)
        .expect("antialiasing test requires a GPU adapter");
    let device = gpu.device();
    let queue = gpu.queue();
    let size = wgpu::Extent3d {
        width: 80,
        height: 64,
        depth_or_array_layers: 1,
    };
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let field = [7, 5, 56, 51];
    let [x, y, w, h] = field;
    let input = (0..size.height)
        .flat_map(|row| {
            (0..size.width).map(move |col| {
                if (x..x + w).contains(&col) && (y..y + h).contains(&row) {
                    if (col - x) * 2 + 5 > row - y {
                        [255, 255, 255, 255]
                    } else {
                        [0, 0, 0, 255]
                    }
                } else {
                    [0, 72, 155, 255]
                }
            })
        })
        .collect::<Vec<_>>();
    let target = texture(
        device,
        "Antialiasing test frame",
        size,
        format,
        wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::RENDER_ATTACHMENT,
    );
    let view = target.create_view(&Default::default());
    let mut aa = BattlefieldAa::default();
    let mut outputs = Vec::new();
    for mode in [Antialiasing::Off, Antialiasing::Fxaa, Antialiasing::Smaa1x] {
        queue.write_texture(
            target.as_image_copy(),
            input.as_flattened(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * size.width),
                rows_per_image: None,
            },
            size,
        );
        let mut encoder = device.create_command_encoder(&Default::default());
        aa.encode(&gpu, &mut encoder, &target, &view, field, mode);
        let readback = PendingTextureReadback::encode(
            device,
            &mut encoder,
            &target,
            format,
            size.width,
            size.height,
        )
        .unwrap();
        let submission = queue.submit([encoder.finish()]);
        let rgba = readback
            .finish(device, submission, Duration::from_secs(20))
            .unwrap();
        let mut blended = 0;
        for (i, (pixel, original)) in rgba.as_chunks::<4>().0.iter().zip(&input).enumerate() {
            // PendingTextureReadback always reports BGRA, even for RGBA attachments.
            let [b, g, r, a] = *pixel;
            let pixel = [r, g, b, a];
            let col = i as u32 % size.width;
            let row = i as u32 / size.width;
            if mode == Antialiasing::Off || !(x..x + w).contains(&col) || !(y..y + h).contains(&row)
            {
                assert_eq!(
                    &pixel, original,
                    "{mode:?} changed ({col}, {row}) outside the filtered area"
                );
            } else {
                assert_eq!(
                    pixel[0], pixel[1],
                    "{mode:?} sampled the blue pixels outside the battlefield"
                );
                assert_eq!(
                    pixel[1], pixel[2],
                    "{mode:?} sampled the blue pixels outside the battlefield"
                );
                assert_eq!(pixel[3], 255);
                blended += usize::from(pixel[0] > 0 && pixel[0] < 255);
            }
        }
        if mode != Antialiasing::Off {
            assert!(blended >= 12, "{mode:?} must smooth the staircase");
        }
        outputs.push(rgba);
    }
    assert_ne!(
        outputs[1], outputs[2],
        "FXAA and SMAA use different filters"
    );
}
