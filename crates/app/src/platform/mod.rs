//! The application's operating-system differences that touch the desktop: other programs, the
//! clipboard (rule R-11, `docs/ARCHITECTURE.md` §4.18). Decisions live in
//! `refdesk_core::platform`; this module only runs things.

use std::ffi::OsStr;
use std::path::PathBuf;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as os;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;

/// Hands a web address, a file or a folder to the desktop's default program and waits for the
/// launcher to finish (not for the program it starts). Blocks: call it off the UI thread.
///
/// * Linux: `xdg-open TARGET`.
/// * Windows: an error for now (WP-103: `ShellExecuteExW`, `explorer.exe /select,`).
pub fn open_with_default(target: &OsStr) -> Result<(), String> {
    os::open_with_default(target)
}

/// The `wl-copy` program the screen capture copies images with, when there is one.
///
/// * Linux: `wl-copy` on `PATH`, in a Wayland session only.
/// * Windows: never (the capture copies through egui).
pub fn wl_copy_program() -> Option<PathBuf> {
    if !os::wayland_session() {
        return None;
    }
    std::env::var_os("PATH")
        .and_then(|path| crate::overlays::capture::find_in_path("wl-copy", &path))
}
