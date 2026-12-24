use super::*;

#[test]
fn initial_positional_loop_preserves_native_attack_admission() {
    let Some(definitions) = crate::rules::retail_ini_fixture::retail_audio_definitions() else {
        return;
    };
    let Some(mut player) = SfxPlayer::new() else {
        return;
    };
    let registry = definitions.sounds();
    assert!(player.play_animation_sound_spatial(
        79_u64,
        "GattlingGunAttackLoop1",
        SpatialGain::CENTRED_FULL,
        registry,
    ));
    let event = player
        .arbiter
        .validate_loop_handle(HandleOwner::Positional(79));
    assert!(event.is_some());
    assert!(player.arbiter.plays_attack_sample(event.unwrap()));
    player.stop_all();
}
