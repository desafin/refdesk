[한국어](../ko/building.md)

# Building from source

## Requirements

- Rust, in the version pinned in `rust-toolchain.toml` (with `rustup`, it is installed on the
  first build).
- A C compiler and libclang. On Ubuntu:

  ```sh
  sudo apt install build-essential libclang-dev
  ```

The full list of packages used for releases is in `packaging/build-deps.txt`.

## Building and running

```sh
git clone https://github.com/desafin/refdesk.git
cd refdesk
cargo build --release -p refdesk
./target/release/refdesk
```

To install it for your user (executable in `~/.local/bin`, application menu entry and icon), run
`scripts/install.sh`. It builds a release executable with the built-in translation engine first.
Add `--set-default` to make refdesk the default PDF viewer. `scripts/uninstall.sh` removes it.

`scripts/check.sh` runs the formatting check, the lints and all tests.

## The built-in translation engine

The engine that runs GGUF model files inside refdesk (`backend = "embedded"`, see
[Translation](translation.md#the-built-in-engine)) is an optional build feature. Building it also
needs `cmake`.

| Feature | Runs on | Extra packages |
|---|---|---|
| `embedded` | the processor | `cmake` |
| `embedded-vulkan` | the GPU through Vulkan, else the processor | `cmake glslc libvulkan-dev spirv-headers` |

```sh
cargo build --release -p refdesk --features embedded-vulkan
```

The Linux downloads are built with `embedded`, the Windows downloads with `embedded-vulkan`.
`scripts/check-embedded.sh` runs the checks with `embedded-vulkan` on Linux.

## Building on Windows

Requirements (Windows 10 or 11, x64):

- Visual Studio 2022 or later, or its Build Tools, with **Desktop development with C++** (the MSVC
  v143 tools and a Windows SDK). MuPDF is built with MSBuild.
- Rust through [rustup](https://rustup.rs) (the `x86_64-pc-windows-msvc` toolchain), and Git.
- LLVM, for libclang: `winget install LLVM.LLVM`.
- For the built-in translation engine: CMake and Ninja (Visual Studio's own copies work, in
  `Common7\IDE\CommonExtensions\Microsoft\CMake`), and for `embedded-vulkan` the
  [Vulkan SDK](https://vulkan.lunarg.com/sdk/home#windows).
- For the installer: [Inno Setup 6](https://jrsoftware.org/isinfo.php).

In PowerShell:

```powershell
$env:CARGO_TARGET_DIR = 'C:\t'                      # MSBuild fails on long paths
$env:LIBCLANG_PATH = 'C:\Program Files\LLVM\bin'
$env:MUPDF_MSVC_PLATFORM_TOOLSET = 'v143'           # Visual Studio 2022's tools, also with 2026
cargo build --release -p refdesk
C:\t\release\refdesk.exe
```

With the built-in engine on the GPU, Ninja on `PATH` and the Vulkan SDK installed:

```powershell
$env:VULKAN_SDK = 'C:\VulkanSDK\<version>'
$env:CMAKE_GENERATOR = 'Ninja'                      # the Visual Studio generator fails on the shaders
cargo build --release -p refdesk --features embedded-vulkan
```

`refdesk.exe` needs the Microsoft Visual C++ runtime (`MSVCP140.dll`, `VCRUNTIME140.dll`,
`VCRUNTIME140_1.dll`), which Visual Studio installs. On another PC put these files next to it, as the
release downloads do, or install the Visual C++ Redistributable.

## Release bundles

`scripts/package.sh` builds the `.tar.gz` and `.deb` bundles into `dist/`. On Windows,
`powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1` builds the installer and the
zip file into `dist\`; it finds Visual Studio, LLVM, Ninja and Inno Setup itself and names what is
missing. `docs/RELEASING.md` describes the release process.
