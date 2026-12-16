//! Puts the icon, the version information and the application manifest into `refdesk.exe` when
//! building for Windows (WP-103, PORT-9). Nothing happens elsewhere.
//!
//! The build runs on the system it builds for (Windows builds are native, `docs/ARCHITECTURE.md`
//! §9), so `winresource` is a build dependency of Windows only and is named under `cfg(windows)`;
//! `CARGO_CFG_TARGET_OS` decides whether anything is done.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=refdesk.exe.manifest");
    println!("cargo:rerun-if-changed=../../assets/refdesk.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && let Err(err) = windows_resources()
    {
        // A refdesk.exe without its icon would still work, but must not be released.
        panic!("cannot add the Windows resources to refdesk.exe: {err}");
    }
}

/// Cross-building for Windows from another system is not supported (§9).
#[cfg(not(windows))]
fn windows_resources() -> std::io::Result<()> {
    Err(std::io::Error::other(
        "build refdesk for Windows on Windows",
    ))
}

#[cfg(windows)]
fn windows_resources() -> std::io::Result<()> {
    let dir = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    let path = |p: std::path::PathBuf| p.to_string_lossy().into_owned();
    let mut res = winresource::WindowsResource::new();
    res.set_icon(&path(dir.join("../../assets/refdesk.ico")))
        .set_manifest_file(&path(dir.join("refdesk.exe.manifest")))
        .set("FileDescription", "refdesk")
        .set("ProductName", "refdesk")
        .set("InternalName", "refdesk")
        .set("OriginalFilename", "refdesk.exe")
        .set("LegalCopyright", "AGPL-3.0-or-later");
    // Only the executable, not the test programs of this package.
    res.compile_for("refdesk")
}
