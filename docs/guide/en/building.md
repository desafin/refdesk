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

The release downloads are built with `embedded`. `scripts/check-embedded.sh` runs the checks with
`embedded-vulkan`.

## Release bundles

`scripts/package.sh` builds the `.tar.gz` and `.deb` bundles into `dist/`. `docs/RELEASING.md`
describes the release process.
