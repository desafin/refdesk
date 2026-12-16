//! Build script of the refdesk executable. Each step is its own function; `main` calls them.
//! Nothing happens on Linux.
//!
//! The target is read from `CARGO_CFG_*` (the build script itself runs on the host). Windows
//! builds are native (`docs/ARCHITECTURE.md` §9), so `winresource` is a build dependency of
//! Windows only and is named under `cfg(windows)`.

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
    delay_load_vulkan();
}

/// Puts the icon, the version information and the application manifest into `refdesk.exe` when
/// building for Windows (WP-103, PORT-9).
///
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

/// With `embedded-vulkan` on Windows (MSVC), links `vulkan-1.dll` as a delayed import (WP-104).
///
/// llama.cpp's Vulkan backend calls a few Vulkan functions directly, so a normal link puts
/// `vulkan-1.dll` in the import table and Windows refuses to start refdesk.exe on a PC without a
/// Vulkan driver, even when the engine is never used. Delayed, the DLL is loaded on first use;
/// `refdesk_core::platform::prepare_gpu_library` loads it from System32 before llama.cpp starts,
/// or makes llama.cpp leave Vulkan alone when there is none (the engine then runs on the CPU).
fn delay_load_vulkan() {
    let vulkan = std::env::var_os("CARGO_FEATURE_EMBEDDED_VULKAN").is_some();
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if vulkan && os == "windows" && env == "msvc" {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:vulkan-1.dll");
        // The helper that performs delayed loads.
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
}
