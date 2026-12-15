//! The Linux side of [`crate::platform`]. Moved here unchanged from the modules that used it.

use std::ffi::OsStr;
use std::process::{Command, Stdio};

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

pub(super) fn wayland_session() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
}
