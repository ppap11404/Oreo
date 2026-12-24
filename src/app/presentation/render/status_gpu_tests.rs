//! Original ordinary Techno status calls through the actual shared
//! producer, retail resources and production replay. Location, HP, selection,
//! hover and surface planes are consumer inputs, not lifecycle parity claims.
/// ShieldClass::DrawShieldBar_Other (0x6F683C) uses PIPBRD/E00 for the
/// background. Compare its production replay with the existing health-border
/// material using the same physical frame, so PIPS UV/material mixing fails.
#[cfg(feature = "phobos")]
#[test]
#[ignore = "requires retail assets and GPU; shield PIPBRD texture and E00 material"]
fn a_selected_mobile_shield_background_keeps_its_pipbrd_binding() {
    use crate::app::presentation::ui_overlays::TechnoExtras;
    use crate::rules::ini_parser::IniFile;
    let retail = crate::rules::retail_ini_fixture::retail_battle_rules_for_map_with_patch(
        "XMP03T4.MAP",
        &IniFile::from_str(
            "[MTNK]\nShieldType=S\n[ShieldTypes]\n0=S\n\
             [S]\nStrength=100\nInitialStrength=0\nRespawn=1\n",
        ),
    )
    .expect("physical Battle rules with an empty respawning shield");
    let (_, assets) = crate::rules::retail_ini_fixture::retail_assets().unwrap();
    let gpu = Gpu::new();
    let format = wgpu::TextureFormat::Bgra8UnormSrgb;
    let size = [128, 96];
    let mut batch = BatchRenderer::new_with_device(&gpu.device, &gpu.queue, format);
    let overlay = SelectionOverlay::new_on_device(
        &gpu.device,
        &gpu.queue,
        &batch,
        Some(&assets),
        crate::render::interface_picture::PictureSizes::None,
    );
    let mut sim = Simulation::new();
    let owner = sim.intern("Americans");
    sim.houses_mut_for_test()
        .register(crate::sim::house_state::HouseState::new(
            owner, 0, None, true, 0, 10,
        ));
    let id = sim
        .construct_object_limbo_at_height(
            "MTNK",
            "Americans",
            20,
            20,
            0,
            0,
            &retail.rules,
            &mut crate::sim::world::FrameEffects::default(),
        )
        .unwrap();
    let entity = sim.entity_mut_for_test(id).unwrap();
    entity.lifecycle.set_in_limbo_for_test(false);
    entity
        .seldom
        .discovery
        .set_owned_by_current_house_for_test(true);
    entity.seldom.selection.set_selected_for_test(true);
    // The held constructor binds the shield but deliberately skips Unlimbo's
    // Display submission. Establish that drawing prior for this consumer test.
    sim.resubmit_entity_display_for_test(id);
    assert!(sim.display_layers().layer_of(id).is_some());
    *sim.fog_mut_for_test() = crate::sim::vision::FogState::new(64, 64);
    sim.fog_mut_for_test().reveal_all_for_owner(owner);
    let entity = sim.entities().get(id).unwrap();
    let coord = crate::sim::movement::ground_pose::object_get_coords(entity, None);
    let (x, y) = crate::util::lepton::absolute_leptons_to_screen(coord.x, coord.y, coord.z);
    let mut cam = camera(size);
    cam.camera_pos = [x - 64.0, y - 60.0];
    let record =
        crate::app::presentation::frame::ObjectRecord::of_test_sim(&sim, &retail.rules, id);
    let strip = techno_extras_for_parent(
        &sim,
        &record,
        Some(&retail.rules),
        &overlay,
        None,
        Some("Americans"),
        StatusViewport {
            camera: cam.camera_pos,
            size: size.map(|n| n as f32),
            zoom: 1.0,
            ignore_visibility: true,
        },
        HealthBarMode::Vanilla,
    );
    assert_eq!(strip.fills.len(), 17, "the empty shield adds no PIPS fills");
    let background = strip.shield_background.expect("selected shield border");
    let a = ShroudBuffer::fixture(
        &gpu.device,
        &gpu.queue,
        size,
        cam.camera_pos,
        &vec![127; (size[0] * size[1]) as usize],
    );
    batch.bind_shroud(&gpu.device, Some(&a));
    batch.write_camera(&gpu.queue, cam);
    let display = NativeDisplayOrder::new(&[id]);
    let mut pool = InstanceBufferPool::new();
    let mut outputs = Vec::new();
    for status in [
        TechnoExtras {
            shield_background: Some(background),
            ..Default::default()
        },
        TechnoExtras {
            background: Some(background),
            ..Default::default()
        },
    ] {
        let mut parent = OwnedPlannedObject::object(
            display.object_draw(id, SpriteEncoding::Plain).unwrap(),
            vec![],
        );
        parent.status = Some(status);
        let layer = lower_ground_object_instances(vec![parent]);
        pool.upload_on_device(
            &gpu.device,
            &gpu.queue,
            "object_extras",
            &layer.extras_instances,
        );
        let color = gpu.target(size, format);
        let depth = gpu.target(size, wgpu::TextureFormat::Depth32Float);
        let cv = color.create_view(&Default::default());
        let dv = depth.create_view(&Default::default());
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        clear(
            &mut encoder,
            &cv,
            &dv,
            u16::MAX,
            wgpu::LoadOp::Clear(wgpu::Color::BLACK),
        );
        let mut terrain = TerrainDrawRenderer::new(&gpu.device, &gpu.queue, format, &batch);
        terrain.prepare(&gpu.device, &color, &dv, cam);
        super::object_extras::draw_object_extras(
            &mut encoder,
            &cv,
            &dv,
            &mut terrain,
            [0, 0, size[0], size[1]],
            &batch,
            Some(&overlay),
            pool.get("object_extras").map(|(buffer, _)| buffer),
            None,
            &layer,
        );
        let read = gpu.read(&mut encoder, &color);
        outputs.push(gpu.finish(encoder, &[read], size).remove(0));
    }
    assert!(outputs[1].chunks_exact(4).any(|pixel| pixel[..3] != [0; 3]));
    assert_eq!(
        outputs[0], outputs[1],
        "the shield border uses the PIPBRD/E00 draw"
    );
}

// Ares GetPassengerPips (10044C90, hook 0x709D38) starts at the cargo tail.
// Ares TechnoClass_DrawExtras_PowerOff (10049FE0, hook 0x6F526C) replaces
// the wrench frame.
