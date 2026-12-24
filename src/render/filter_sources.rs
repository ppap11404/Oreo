//! Desktop filter shaders are installed as loose files. Resolve them once per
//! pipeline build, never from the current working directory or on each frame.
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

pub(super) const WGSL_FOLDER: &str = "RenderFilters";

pub(super) fn packaged() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    crate::util::platform_dir::packaged_resource_dir(exe.parent()?, WGSL_FOLDER)
}

pub(super) struct ShaderFiles {
    roots: Vec<PathBuf>,
}

impl ShaderFiles {
    pub(super) fn new(directory: Option<&Path>) -> Self {
        let mut roots: Vec<_> = directory
            .map(|dir| dir.join(WGSL_FOLDER))
            .into_iter()
            .chain(packaged())
            .collect();
        #[cfg(test)]
        roots.push(Path::new(env!("CARGO_MANIFEST_DIR")).join(WGSL_FOLDER));
        roots.dedup();
        Self { roots }
    }

    pub(super) fn read(&self, name: &str) -> Result<String> {
        for root in &self.roots {
            let path = root.join("Core").join(name);
            match std::fs::read_to_string(&path) {
                Ok(mut text) => {
                    if text.starts_with('\u{feff}') {
                        text.remove(0);
                    }
                    anyhow::ensure!(!text.trim().is_empty(), "Empty shader {}", path.display());
                    log::debug!("Loaded filter shader {}", path.display());
                    return Ok(text);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e).with_context(|| format!("Reading {}", path.display())),
            }
        }
        anyhow::bail!("Missing RenderFilters/Core/{name} in {:?}", self.roots)
    }

    pub(super) fn join(&self, names: &[&str]) -> Result<String> {
        let sources: Result<Vec<_>> = names.iter().map(|name| self.read(name)).collect();
        Ok(sources?.join("\n"))
    }
}

pub(super) fn validated<T>(
    device: &wgpu::Device,
    label: &str,
    build: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let result = build();
    if let Some(error) = super::gpu::block_on(scope.pop()) {
        anyhow::bail!("{label}: {error}");
    }
    result
}

#[cfg(all(test, tests_render_a_r))]
mod tests {
    use super::*;

    #[test]
    fn shader_resolution_is_per_file_and_reports_broken_overrides() {
        let tmp = tempfile::tempdir().unwrap();
        let local = tmp.path().join("user");
        let package = tmp.path().join("app");
        for root in [&local, &package] {
            std::fs::create_dir_all(root.join("Core")).unwrap();
        }
        let files = ShaderFiles { roots: vec![local.clone(), package.clone()] };
        std::fs::write(package.join("Core/a.wgsl"), "base").unwrap();
        std::fs::write(package.join("Core/b.wgsl"), "other").unwrap();
        let a = local.join("Core/a.wgsl");
        std::fs::write(&a, "\u{feff}custom").unwrap();
        assert_eq!(files.join(&["a.wgsl", "b.wgsl"]).unwrap(), "custom\nother");
        std::fs::write(&a, [0xff]).unwrap();
        assert!(files.read("a.wgsl").is_err());
        std::fs::write(&a, "  ").unwrap();
        assert!(files.read("a.wgsl").is_err());
        assert!(files.read("missing.wgsl").unwrap_err().to_string().contains("missing.wgsl"));
    }
}
