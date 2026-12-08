//! Windows tries the preferred graphics API first, then the other native
//! API, then OpenGL. Once a device starts, the process keeps that API.
//! Startup markers retain driver failures for diagnostics.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::app::persistence::options_profile::GraphicsApi;
use crate::util::file_system;

/// The record beside VERA.INI: one line per API that lost the device at a
/// start, `<api> <vendor:device> <adapter name>`, after a comment that says
/// what it is.
const RECORD: &str = "GraphicsLostAtStart.txt";
const RECORD_HEADER: &str = "# VERA20k did not finish starting on these graphics APIs.\n";
/// The marker a start leaves beside VERA.INI from its adapter choice until
/// startup finishes: one line as the record holds it. Left behind, it says
/// the start hung or was killed before "GPU initialized" or the first menu.
const STARTING: &str = "GraphicsStarting.txt";
const UNFINISHED: &str = "(never finished starting)";

/// Windows' default order, including the compatibility renderer.
const WINDOWS_APIS: [wgpu::Backend; 3] = [
    wgpu::Backend::Vulkan,
    wgpu::Backend::Dx12,
    wgpu::Backend::Gl,
];

/// Where [`start_graphics`] found the record, for [`record_loss`] and
/// [`start_finished`].
///
/// This and [`STARTED`] are process-wide because their readers
/// have no app state in reach: the panic and device-loss boxes
/// (`system_dialog`), which the panic hook reaches, and [`starting`], which
/// the GPU start calls as a plain `fn`. A `static` must be `Sync`, hence the
/// atomic.
static SETTINGS_DIR: OnceLock<PathBuf> = OnceLock::new();
/// Startup has finished ([`start_finished`]): a loss from now on is play's.
static STARTED: AtomicBool = AtomicBool::new(false);
fn windows_apis(
    configured: GraphicsApi,
    client_override: Option<&str>,
    diagnostic_override: Option<&str>,
) -> Vec<wgpu::Backend> {
    fn parse_override(value: &str) -> Option<wgpu::Backend> {
        let value = value.trim();
        if value.eq_ignore_ascii_case("gl") || value.eq_ignore_ascii_case("opengl") {
            Some(wgpu::Backend::Gl)
        } else {
            GraphicsApi::parse(value).map(GraphicsApi::backend)
        }
    }

    if let Some(api) = client_override
        .and_then(parse_override)
        .or_else(|| diagnostic_override.and_then(parse_override))
    {
        return vec![api];
    }

    let preferred = configured.backend();
    std::iter::once(preferred)
        .chain(WINDOWS_APIS.into_iter().filter(|&api| api != preferred))
        .collect()
}

pub(crate) fn start_graphics<T>(
    settings_dir: Option<&Path>,
    configured: GraphicsApi,
    mut start: impl FnMut(wgpu::Backends, bool) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    if !cfg!(target_os = "windows") {
        return start(wgpu::Backends::PRIMARY, false);
    }
    if let Some(dir) = settings_dir {
        let _ = SETTINGS_DIR.set(dir.to_owned());
        if let Some(previous) = note_unfinished_in(dir) {
            log::warn!("The previous startup did not finish on {}", api_name(previous));
        }
    }
    let client = std::env::var("VERA20K_GRAPHICS_API").ok();
    let diagnostic = std::env::var("WGPU_BACKEND").ok();
    let apis = windows_apis(configured, client.as_deref(), diagnostic.as_deref());
    try_windows_apis(&apis, start)
}

fn try_windows_apis<T>(
    apis: &[wgpu::Backend],
    mut start: impl FnMut(wgpu::Backends, bool) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let mut failures = Vec::new();
    for &api in apis {
        log::info!("Requested graphics API: {}", api_name(api));
        // Skip CPU adapters on the native APIs so the remaining APIs can
        // try the graphics card. An explicit override may use the CPU.
        let require_hardware = apis.len() > 1 && api != wgpu::Backend::Gl;
        match start(wgpu::Backends::from(api), require_hardware) {
            Ok(gpu) => return Ok(gpu),
            Err(error) => {
                forget_start();
                log::warn!("{} startup failed: {error:#}", api_name(api));
                failures.push(format!("{}: {error:#}", api_name(api)));
            }
        }
    }
    Err(anyhow::anyhow!(failures.join("; ")).context(crate::render::gpu::GraphicsUnavailable))
}

/// The start has chosen its adapter and is about to ask the driver for a
/// device (`GpuContext::new`): leave the marker that [`start_graphics`] reads as
/// this API's failure if startup never finishes.
pub(crate) fn starting(info: &wgpu::AdapterInfo) {
    if !cfg!(target_os = "windows") {
        return;
    }
    if let Some(dir) = SETTINGS_DIR.get() {
        starting_in(dir, info.backend, &adapter_line(info));
    }
}

/// Startup failed or died for a reason that is not the graphics API's (a
/// missing file, a panic on a working device): the marker goes, so the next
/// start keeps its API.
pub(crate) fn forget_start() {
    if let Some(dir) = SETTINGS_DIR.get() {
        forget_start_in(dir);
    }
}

/// Startup has finished on the process's device
/// (`render::gpu::device_identity`): its API works here, so it leaves the
/// record and the start marker. A loss from now on is play's.
pub(crate) fn start_finished() {
    STARTED.store(true, Ordering::Release);
    if let (Some(dir), Some(identity)) = (SETTINGS_DIR.get(), crate::render::gpu::device_identity())
    {
        forget_start_in(dir);
        finish_in(dir, identity.backend);
    }
}

/// Record driver loss during startup for the log and diagnostics.
pub(crate) fn record_loss() {
    if STARTED.load(Ordering::Acquire) || !cfg!(target_os = "windows") {
        return;
    }
    if let (Some(dir), Some(identity)) = (SETTINGS_DIR.get(), crate::render::gpu::device_identity()) {
        forget_start_in(dir);
        record_loss_in(
            dir,
            identity.backend,
            &format!(
                "{:04x}:{:04x} {}",
                identity.vendor, identity.device, identity.name
            ),
        );
    }
}

fn adapter_line(info: &wgpu::AdapterInfo) -> String {
    format!("{:04x}:{:04x} {}", info.vendor, info.device, info.name)
}

fn starting_in(dir: &Path, api: wgpu::Backend, adapter: &str) {
    let path = dir.join(STARTING);
    if let Err(error) = file_system::write(&path, format!("{} {adapter}\n", api.to_str())) {
        // Without the marker a hung start is not told apart from a working one.
        log::warn!("Could not write {}: {error}", path.display());
    }
}

fn forget_start_in(dir: &Path) {
    let path = dir.join(STARTING);
    match file_system::remove_file(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => log::warn!("Could not remove {}: {error}", path.display()),
    }
}

/// A marker the last start left behind goes into the record as its API's
/// failure; the API, when there was one.
fn note_unfinished_in(dir: &Path) -> Option<wgpu::Backend> {
    let line = file_system::read_to_string(dir.join(STARTING)).ok()?;
    forget_start_in(dir);
    let line = line.trim();
    let api = api_of(line)?;
    let mut lines = read_lines(dir);
    if !lines.iter().any(|known| api_of(known) == Some(api)) {
        lines.push(format!("{line} {UNFINISHED}"));
        write_lines(dir, &lines);
    }
    Some(api)
}

/// The API's name as the player knows it.
pub(crate) fn api_name(api: wgpu::Backend) -> &'static str {
    match api {
        wgpu::Backend::Vulkan => "Vulkan",
        wgpu::Backend::Dx12 => "DirectX 12",
        wgpu::Backend::Gl => "OpenGL",
        wgpu::Backend::Metal => "Metal",
        other => other.to_str(),
    }
}

fn record_loss_in(dir: &Path, api: wgpu::Backend, adapter: &str) {
    if !WINDOWS_APIS.contains(&api) {
        return;
    }
    let mut lines = read_lines(dir);
    if !lines.iter().any(|line| api_of(line) == Some(api)) {
        lines.push(format!("{} {adapter}", api.to_str()));
        write_lines(dir, &lines);
    }
}

fn finish_in(dir: &Path, api: wgpu::Backend) {
    let lines = read_lines(dir);
    let kept: Vec<String> = lines
        .iter()
        .filter(|line| api_of(line) != Some(api))
        .cloned()
        .collect();
    if kept.len() != lines.len() {
        log::info!(
            "Startup finished on {}: it leaves {}",
            api_name(api),
            dir.join(RECORD).display()
        );
        write_lines(dir, &kept);
    }
}

#[cfg(all(test, tests_app))]
fn read_failed(dir: &Path) -> Vec<wgpu::Backend> {
    read_lines(dir)
        .iter()
        .filter_map(|line| api_of(line))
        .collect()
}

/// The record's API lines, without its comment.
fn read_lines(dir: &Path) -> Vec<String> {
    file_system::read_to_string(dir.join(RECORD))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

fn write_lines(dir: &Path, lines: &[String]) {
    let path = dir.join(RECORD);
    let result = if lines.is_empty() {
        match file_system::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    } else {
        file_system::write(&path, format!("{RECORD_HEADER}{}\n", lines.join("\n")))
    };
    if let Err(error) = result {
        log::warn!("Could not write {}: {error}", path.display());
    }
}

fn api_of(line: &str) -> Option<wgpu::Backend> {
    match line.split_whitespace().next()? {
        "vulkan" => Some(wgpu::Backend::Vulkan),
        "dx12" => Some(wgpu::Backend::Dx12),
        "gl" => Some(wgpu::Backend::Gl),
        _ => None,
    }
}

#[cfg(all(test, tests_app))]
mod tests {
    use super::*;
    use wgpu::Backend::{Dx12, Gl, Vulkan};

    fn record_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vera-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn configured_renderer_is_tried_first_and_overrides_are_exact() {
        assert_eq!(windows_apis(GraphicsApi::Vulkan, None, None), [Vulkan, Dx12, Gl]);
        assert_eq!(windows_apis(GraphicsApi::DirectX12, None, None), [Dx12, Vulkan, Gl]);
        assert_eq!(windows_apis(GraphicsApi::Vulkan, None, Some("opengl")), [Gl]);
        assert_eq!(windows_apis(GraphicsApi::Vulkan, Some("dx12"), Some("gl")), [Dx12]);
    }

    #[test]
    fn failed_initialization_advances_in_order_and_success_stops_the_search() {
        use wgpu::Backends;
        let order = [(Backends::VULKAN, true), (Backends::DX12, true), (Backends::GL, false)];
        for (index, (expected, _)) in order.into_iter().enumerate() {
            let mut tried = Vec::new();
            let picked = try_windows_apis(&WINDOWS_APIS, |api, require_hardware| {
                tried.push((api, require_hardware));
                if api == expected {
                    Ok(api)
                } else {
                    anyhow::bail!("test initialization failure");
                }
            })
            .unwrap();
            assert_eq!(picked, expected);
            assert_eq!(tried, order[..=index]);
        }

        let error = try_windows_apis(&WINDOWS_APIS, |_, _| -> anyhow::Result<()> {
            anyhow::bail!("test initialization failure");
        })
        .unwrap_err();
        assert!(error.is::<crate::render::gpu::GraphicsUnavailable>());
        for api in WINDOWS_APIS {
            assert!(format!("{error:#}").contains(api_name(api)));
        }
    }

    #[test]
    fn a_start_that_never_finished_fails_its_api() {
        let dir = record_dir("startup-backend-unfinished");
        // A finished start leaves no marker and blames nothing.
        starting_in(&dir, Vulkan, "8086:5916 Intel(R) HD Graphics 620");
        forget_start_in(&dir);
        assert_eq!(note_unfinished_in(&dir), None);
        assert_eq!(read_failed(&dir), []);
        // One that hung in the driver leaves it, and the next start reads it.
        starting_in(&dir, Vulkan, "8086:5916 Intel(R) HD Graphics 620");
        assert_eq!(note_unfinished_in(&dir), Some(Vulkan));
        assert!(!dir.join(STARTING).exists());
        assert_eq!(read_failed(&dir), [Vulkan]);
        let text = std::fs::read_to_string(dir.join(RECORD)).unwrap();
        assert!(
            text.contains(
                "\nvulkan 8086:5916 Intel(R) HD Graphics 620 (never finished starting)\n"
            ),
            "{text}"
        );
        // Read once: a second start finds no marker.
        assert_eq!(note_unfinished_in(&dir), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_start_that_finishes_takes_its_api_out_of_the_record() {
        let dir = record_dir("startup-backend-finish");
        record_loss_in(&dir, Vulkan, "10de:139a GeForce GTX 950M");
        record_loss_in(&dir, Dx12, "10de:139a NVIDIA GeForce GTX 950M");
        finish_in(&dir, Dx12);
        assert_eq!(read_failed(&dir), [Vulkan]);
        // Finishing on an API the record never named changes nothing.
        finish_in(&dir, Dx12);
        assert_eq!(read_failed(&dir), [Vulkan]);
        // The last API out takes the file with it.
        finish_in(&dir, Vulkan);
        assert!(!dir.join(RECORD).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

}
