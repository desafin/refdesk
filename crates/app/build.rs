//! Build script of the refdesk executable. Each step is its own function; `main` calls them.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    delay_load_vulkan();
}

/// With `embedded-vulkan` on Windows (MSVC), links `vulkan-1.dll` as a delayed import (WP-104).
///
/// llama.cpp's Vulkan backend calls a few Vulkan functions directly, so a normal link puts
/// `vulkan-1.dll` in the import table and Windows refuses to start refdesk.exe on a PC without a
/// Vulkan driver, even when the engine is never used. Delayed, the DLL is loaded on first use;
/// `refdesk_core::platform::prepare_gpu_library` loads it from System32 before llama.cpp starts,
/// or makes llama.cpp leave Vulkan alone when there is none (the engine then runs on the CPU).
///
/// The target is read from `CARGO_CFG_*` (the build script itself runs on the host). Nothing on
/// Linux or without the feature.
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
