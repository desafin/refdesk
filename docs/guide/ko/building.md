[English](../en/building.md)

# 소스에서 빌드

## 필요한 것

- `rust-toolchain.toml` 에 고정된 버전의 Rust(`rustup` 을 쓰면 첫 빌드 때 설치된다).
- C 컴파일러와 libclang. Ubuntu 에서는:

  ```sh
  sudo apt install build-essential libclang-dev
  ```

릴리스에 쓰는 꾸러미 전체 목록은 `packaging/build-deps.txt` 에 있다.

## 빌드와 실행

```sh
git clone https://github.com/desafin/refdesk.git
cd refdesk
cargo build --release -p refdesk
./target/release/refdesk
```

내 계정에 설치하려면(실행 파일은 `~/.local/bin`, 프로그램 메뉴 항목과 아이콘) `scripts/install.sh` 를
실행한다. 먼저 내장 번역 엔진을 넣은 릴리스 실행 파일을 빌드한다. `--set-default` 를 붙이면 기본 PDF
뷰어로도 정한다. `scripts/uninstall.sh` 로 지운다.

`scripts/check.sh` 는 서식 검사, 린트, 모든 테스트를 돌린다.

## 내장 번역 엔진

refdesk 안에서 GGUF 모델 파일을 돌리는 엔진(`backend = "embedded"`, [번역](translation.md#내장-엔진) 참고)은
선택 빌드 기능이다. 빌드하려면 `cmake` 도 필요하다.

| 기능 | 도는 곳 | 더 필요한 꾸러미 |
|---|---|---|
| `embedded` | 프로세서 | `cmake` |
| `embedded-vulkan` | Vulkan 으로 GPU, 없으면 프로세서 | `cmake glslc libvulkan-dev spirv-headers` |

```sh
cargo build --release -p refdesk --features embedded-vulkan
```

Linux 릴리스 파일은 `embedded`, Windows 릴리스 파일은 `embedded-vulkan` 으로 빌드한다.
`scripts/check-embedded.sh` 는 Linux 에서 `embedded-vulkan` 으로 검사를 돌린다.

## Windows 에서 빌드

필요한 것(Windows 10·11, x64):

- Visual Studio 2022 이후 또는 그 Build Tools 의 **C++를 사용한 데스크톱 개발**(MSVC v143 도구와 Windows SDK).
  MuPDF 는 MSBuild 로 빌드한다.
- [rustup](https://rustup.rs) 으로 깐 Rust(`x86_64-pc-windows-msvc` 툴체인)와 Git.
- libclang 을 위한 LLVM: `winget install LLVM.LLVM`.
- 내장 번역 엔진에는 CMake 와 Ninja(Visual Studio 에 든 것도 된다.
  `Common7\IDE\CommonExtensions\Microsoft\CMake`), `embedded-vulkan` 에는
  [Vulkan SDK](https://vulkan.lunarg.com/sdk/home#windows).
- 설치 프로그램에는 [Inno Setup 6](https://jrsoftware.org/isinfo.php).

PowerShell 에서:

```powershell
$env:CARGO_TARGET_DIR = 'C:\t'                      # MSBuild 는 긴 경로에서 실패한다
$env:LIBCLANG_PATH = 'C:\Program Files\LLVM\bin'
$env:MUPDF_MSVC_PLATFORM_TOOLSET = 'v143'           # Visual Studio 2022 의 도구. 2026 에서도
cargo build --release -p refdesk
C:\t\release\refdesk.exe
```

내장 엔진을 GPU 로 돌리려면 Ninja 를 `PATH` 에 두고 Vulkan SDK 를 깐 뒤:

```powershell
$env:VULKAN_SDK = 'C:\VulkanSDK\<버전>'
$env:CMAKE_GENERATOR = 'Ninja'                      # Visual Studio 생성기는 셰이더 빌드에서 실패한다
cargo build --release -p refdesk --features embedded-vulkan
```

`refdesk.exe` 는 Microsoft Visual C++ 런타임(`MSVCP140.dll`, `VCRUNTIME140.dll`, `VCRUNTIME140_1.dll`)이
있어야 한다. Visual Studio 가 깔아 둔다. 다른 PC 에서는 릴리스 파일처럼 이 파일들을 옆에 두거나 Visual C++
재배포 가능 패키지를 깐다.

## 릴리스 묶음

`scripts/package.sh` 는 `.tar.gz` 와 `.deb` 묶음을 `dist/` 에 만든다. Windows 에서는
`powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1` 이 설치 프로그램과 zip 파일을 `dist\` 에
만든다. Visual Studio, LLVM, Ninja, Inno Setup 을 스스로 찾고 없는 것을 알려 준다. 릴리스 절차는
`docs/RELEASING.md` 에 있다.
