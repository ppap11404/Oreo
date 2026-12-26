use super::network_build::*;

/// A Windows checkout, with '\' between path parts and CRLF line endings,
/// adds what an LF checkout does; a lone CR still counts, at the end too.
#[test]
fn a_windows_checkout_adds_what_an_lf_checkout_does() {
    let add = |path, bytes: &[u8]| {
        let mut input = Vec::new();
        add_source(&mut input, path, bytes);
        input
    };
    assert_eq!(
        add("src\\main.rs", b"fn main() {}\r\n// a\r\n"),
        add("src/main.rs", b"fn main() {}\n// a\n")
    );
    assert_ne!(add("src/main.rs", b"a\rb\n"), add("src/main.rs", b"ab\n"));
    assert_ne!(add("src/main.rs", b"a\r"), add("src/main.rs", b"a"));
}

/// A threaded browser package (`--network --threads`) adds the features a
/// desktop build with `--features wasm-net` does, whatever tests either
/// compiles; a LAN package still adds its own.
#[test]
fn the_thread_pool_and_the_test_groups_add_no_feature() {
    let add = |variables: &[&str]| {
        let mut input = Vec::new();
        add_features(&mut input, variables.iter().map(|name| name.to_string()));
        input
    };
    let desktop = add(&["CARGO_FEATURE_WASM", "CARGO_FEATURE_WASM_NET", "PATH"]);
    assert_eq!(
        add(&[
            "CARGO_FEATURE_WASM_THREADS",
            "CARGO_FEATURE_WASM_NET",
            "CARGO_FEATURE_WASM",
            "CARGO_FEATURE_TESTS_APP",
            "CARGO_FEATURE_TEST_FOCUS",
        ]),
        desktop
    );
    assert_ne!(
        add(&[
            "CARGO_FEATURE_WASM",
            "CARGO_FEATURE_WASM_LAN",
            "CARGO_FEATURE_WASM_NET",
        ]),
        desktop
    );
}

/// The Android app library names the fallback fonts that a desktop build
/// always has, and adds what a desktop build of its other features does; its
/// dev chord still counts.
#[test]
fn the_android_librarys_fonts_add_no_feature() {
    let add = |variables: &[&str]| {
        let mut input = Vec::new();
        add_features(&mut input, variables.iter().map(|name| name.to_string()));
        input
    };
    let android = add(&["CARGO_FEATURE_UI_FONTS"]);
    assert_eq!(android, add(&[]));
    assert_ne!(
        add(&["CARGO_FEATURE_UI_FONTS", "CARGO_FEATURE_DEV_OVERLAYS"]),
        android
    );
}

#[test]
fn only_standalone_rust_tests_are_excluded() {
    use std::path::Path;
    for file in [
        "src/sim/world/command_tests.rs",
        "src/app/network_build_tests.rs",
        "src/sim/world/world_tests/helpers.rs",
        "src/util/tests.rs",
        "src/sim/particles/native_fixture.rs",
        "src/asset_tools/retail_corpus/certify_audio.rs",
        "src/app/updater/fixtures/manifest.json",
        "src/architecture_guards/inputs.rs",
        "services/relay-protocol/src/tests/handshake.rs",
        "services/relay-protocol/src/netsim/mod.rs",
        "services/relay-protocol/src/netsim/appendix_a.rs",
        "services/relay-protocol/src/netsim/inspect/v3.rs",
    ] {
        assert!(is_test_source(Path::new(file)), "{file}");
    }
    for file in [
        "src/core_lib.rs",
        "src/sim/parallel_web.rs",
        "src/ui/skirmish_shell/state/hit_test.rs",
        "src/app/shell_network_setup/network_build.rs",
        "src/sim/contest.rs",
        "src/sim/shortest_path.rs",
        "src/sim/test_mode.rs",
        "src/app/shell_wol/test_service.rs",
        "src/render/tests/shader.wgsl",
        "services/relay-protocol/src/session.rs",
        "services/relay-protocol/src/sequenced/pack.rs",
    ] {
        assert!(!is_test_source(Path::new(file)), "{file}");
    }
}

#[test]
fn gameplay_sdk_excludes_only_offline_studio_and_test_helpers() {
    use std::path::Path;
    for name in [
        "src/bin/gameplay_studio/project.rs",
        "src/bin/gameplay_studio/web/views.js",
        "src/bin/gameplay_studio/offline.ini",
        "src/app/ui_modules/gameplay/tests.rs",
        "src/sim/gameplay_sdk/tests.rs",
        "src/sim/ext_modules_tests/engine_kit.rs",
        "wasm-ext/src/native_lua/components_tests.rs",
        "src/bin/gameplay_studio/trial.lua",
    ] {
        assert!(!is_game_source(Path::new(name)), "{name}");
    }
    for name in [
        "src/sim/gameplay_sdk/commands.lua",
        "src/sim/gameplay_sdk/runtime.lua",
        "src/sim/gameplay_sdk/behavior.lua",
        "src/sim/gameplay_sdk/graphs.rs",
        "src/sim/gameplay_sdk/abilities.lua",
        "wasm-ext/src/native_lua/components.rs",
        "wasm-ext/lua/gameplay.h",
        "src/app/ui_modules/gameplay.rs",
        "src/bin/gameplay_studio_helper.rs",
    ] {
        assert!(is_game_source(Path::new(name)), "{name}");
    }
}
