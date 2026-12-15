//! The Windows side of [`crate::platform`]. Placeholders until WP-103.

use std::ffi::OsStr;

pub(super) fn open_with_default(target: &OsStr) -> Result<(), String> {
    // WP-103: ShellExecuteExW("open"), and `explorer.exe /select,` for "Show in File Manager".
    Err(format!(
        "opening {} with its default program is not available on Windows yet",
        target.to_string_lossy()
    ))
}

pub(super) fn wayland_session() -> bool {
    false
}
