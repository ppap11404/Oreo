//! What a source file and the enabled Cargo features add to
//! `VERA20K_NETWORK_BUILD`, the build hash [`super::agreement::version`]
//! carries. build.rs includes this file; the game compiles it only for its
//! tests.

use std::io::BufRead;

/// Appends the enabled Cargo features to the build hash's input and returns
/// them, sorted. `variables` are the names of build.rs's environment
/// variables, where Cargo sets `CARGO_FEATURE_<NAME>` for each enabled
/// feature. Three kinds stay out, since none changes how the game plays, so
/// builds that differ only in them play together:
///
/// - the test groups, which choose the tests compiled (src/test_group_cfgs.rs);
/// - `wasm-threads`, the browser package's Web Worker pool (docs/en/sim-thread.md,
///   "The browser"). With it a tick runs the `sim::parallel` a desktop build
///   runs, and without it `sim::parallel_web`, which returns the same results
///   in the same order. A launcher seats a threaded browser package and a
///   desktop build of the package's other features in one room, and every
///   network start compares this hash (`StartupAgreement`);
/// - `ui-fonts`, which the Android app library turns on and only its
///   map-picture helper, which never plays, leaves off: every other build has
///   the fallback fonts whatever its features
///   (docs/en/android.md#hd-map-previews), so an APK meets a desktop build.
pub fn add_features(
    input: &mut Vec<u8>,
    variables: impl IntoIterator<Item = String>,
) -> Vec<String> {
    let mut features: Vec<_> = variables
        .into_iter()
        .filter(|name| {
            name.starts_with("CARGO_FEATURE_")
                && !name.starts_with("CARGO_FEATURE_TEST_FOCUS")
                && !name.starts_with("CARGO_FEATURE_TESTS_")
                && !matches!(
                    name.as_str(),
                    "CARGO_FEATURE_WASM_THREADS" | "CARGO_FEATURE_UI_FONTS"
                )
        })
        .collect();
    features.sort();
    for feature in &features {
        input.extend_from_slice(feature.as_bytes());
        input.push(0);
    }
    features
}

/// Appends the file at `path` below the checkout, holding `bytes`, to the
/// build hash's input, so that one source gives one hash on every platform:
/// the path with '/' between its parts, and the bytes with each CRLF as LF,
/// since Git for Windows checks text files out with CRLF line endings.
pub fn add_source(input: &mut Vec<u8>, path: &str, bytes: &[u8]) {
    input.extend_from_slice(path.replace('\\', "/").as_bytes());
    input.push(0);
    // `read_until` finds each CR with std's optimized search. Cargo compiles
    // build.rs unoptimized, where a loop over every byte of the ~100 MB of
    // sources took 0.7 s on each rerun and this under 0.1 s (measured on
    // 2026-11-18).
    let mut lf = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while !rest.is_empty() {
        rest.read_until(b'\r', &mut lf)
            .expect("reading a byte slice cannot fail");
        if lf.last() == Some(&b'\r') && rest.first() == Some(&b'\n') {
            lf.pop();
        }
    }
    input.extend_from_slice(&(lf.len() as u64).to_le_bytes());
    input.extend_from_slice(&lf);
}

/// The standalone editor, including its web assets and demo launch template,
/// is never loaded into a game. User-authored simulation files are still
/// checked separately when agreeing on a mod.
pub fn is_game_source(path: &std::path::Path) -> bool {
    !path.starts_with("src/bin/gameplay_studio") && !is_test_source(path)
}

/// File conventions reserved for standalone tests in both source trees.
/// Keep all mixed production files, binary assets and shader sources in the hash.
/// Do not infer this from a substring like "test" or the presence of a test block.
pub fn is_test_source(path: &std::path::Path) -> bool {
    // Older test-only modules that predate the *_tests.rs convention.
    // Keep exceptions path-specific: the browser builds parallel_web.rs for real,
    // and build.rs itself uses this module, even though unit tests also include both.
    const SUPPORT: &[&str] = &[
        "src/asset_tools/retail_corpus/certify_audio.rs",
        "src/asset_tools/retail_corpus/certify_roundtrip.rs",
        "src/asset_tools/retail_corpus/certify_structural.rs",
        "src/map/rmg/sqrt_table.rs",
        "src/net/fault_proxy.rs",
        "src/rules/retail_ini_fixture.rs",
        "src/sim/arena_fixture.rs",
        "src/sim/arena_fixture/mastermind.rs",
        "src/sim/bridge_state/ordinary_test_host.rs",
        "src/sim/combat/receiver_fixture.rs",
        "src/sim/miner/miner_dock.rs",
        "src/sim/movement/bridge_retail_power_fixture.rs",
        "src/sim/movement/bridge_tile_retail_probe.rs",
        "src/sim/movement/movement_test_hooks.rs",
        "src/sim/particles/native_fixture.rs",
        "src/util/retail_trig/executable.rs",
    ];
    if path.starts_with("src/app/updater/fixtures")
        || SUPPORT.iter().any(|file| path == std::path::Path::new(file))
    {
        return true;
    }
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    let Some(stem) = name.strip_suffix(".rs") else {
        return false;
    };
    let reserved = |s: &str| {
        matches!(s, "tests" | "test_support" | "test_fixture" | "architecture_guards")
            || s.ends_with("_tests")
            || s.ends_with("_test_support")
            || s.ends_with("_test_fixture")
            || s.ends_with("_test_evidence")
    };
    // relay-protocol only enables the network simulator for tests or test-support.
    path.starts_with("services/relay-protocol/src/netsim")
        || reserved(stem)
        || path.parent().is_some_and(|parent| {
            parent.iter().any(|part| part.to_str().is_some_and(reserved))
        })
}
