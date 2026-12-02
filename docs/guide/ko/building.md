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

릴리스 파일은 `embedded` 로 빌드한다. `scripts/check-embedded.sh` 는 `embedded-vulkan` 으로 검사를 돌린다.

## 릴리스 묶음

`scripts/package.sh` 는 `.tar.gz` 와 `.deb` 묶음을 `dist/` 에 만든다. 릴리스 절차는 `docs/RELEASING.md` 에
있다.
