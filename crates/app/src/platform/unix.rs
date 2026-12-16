//! The Linux side of [`crate::platform`]. Moved here unchanged from the modules that used it.

use std::ffi::OsStr;
use std::path::Path;
use std::process::{Command, Stdio};

use eframe::egui;

/// The app id of every window: GNOME matches it to `refdesk.desktop` (`StartupWMClass`).
const APP_ID: &str = "refdesk";

pub(super) fn open_with_default(target: &OsStr) -> Result<(), String> {
    Command::new("xdg-open")
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("xdg-open: {e}"))
        .and_then(|status| {
            if status.success() {
                Ok(())
            } else {
                Err(format!("xdg-open: {status}"))
            }
        })
}

pub(super) fn show_in_file_manager(file: &Path) -> Result<(), String> {
    match file.parent() {
        Some(dir) => open_with_default(dir.as_os_str()),
        None => Err(format!("{} has no folder", file.display())),
    }
}

pub(super) fn set_app_identity() {}

pub(super) fn with_app_identity(builder: egui::ViewportBuilder) -> egui::ViewportBuilder {
    builder.with_app_id(APP_ID)
}

pub(super) fn attach_console() {}

pub(super) fn screen_work_area() -> Option<egui::Rect> {
    None
}

pub(super) fn wayland_session() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
}
