#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod windows_viewer;

#[cfg(windows)]
fn main() {
    if let Err(error) = windows_viewer::run() {
        windows_viewer::show_error(&format!("{error:#}"));
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The VXL viewer is available on Windows.");
}
