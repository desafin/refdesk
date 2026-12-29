# refdesk 아키텍처 v0.1

[SPEC.md](SPEC.md) 가 "무엇을"이라면 이 문서는 "어떤 구조와 계약으로"다.
개발 과정의 작업 패키지(WP)는 이 문서의 절 번호를 **계약**으로 인용했다.
구조를 그림으로 먼저 보려면 [OVERVIEW.md](OVERVIEW.md) 를 읽는다.

- 여기 적힌 타입·함수 시그니처·규칙이 모듈 사이의 약속이다. 구현 세부(비공개 함수, 자료구조)는 구현자가 정한다.
- 계약을 바꿔야 하면 코드보다 이 문서를 먼저 고치고, 그 계약에 기대는 WP 를 확인한다.
- 시그니처는 의도를 보이기 위한 것이다. 수명·제네릭 같은 표기는 컴파일되는 형태로 다듬어도 되지만 의미는 유지한다.

## 1. 불변 규칙

모든 WP 에 적용된다. 어기는 변경은 검수에서 반려한다.

| # | 규칙 |
|---|---|
| R-1 | UI 스레드는 MuPDF 를 부르지 않고 블록하지 않는다(`*_wait` 함수, 채널 `recv`, 큰 파일 IO 금지) |
| R-2 | `crates/*/src` 에서 `mupdf` 크레이트를 import 하는 파일은 `crates/core/src/engine/backend.rs` 하나뿐이다(테스트 디렉터리는 예외) |
| R-3 | `egui_dock` 을 import 하는 파일은 `crates/app/src/windows/dock.rs` 하나뿐이다 |
| R-4 | `refdesk-core` 는 egui·eframe·winit 에 의존하지 않는다 |
| R-5 | 위치는 페이지 공간(§3)의 `Location` 으로만 저장·전달한다. 화면 픽셀 좌표를 상태나 파일에 넣지 않는다 |
| R-6 | 창·탭·문서 목록 같은 앱 구조를 바꾸는 곳은 `dispatch` 뿐이다. 위젯은 `Action` 을 큐에 넣는다 |
| R-7 | 워커가 만든 결과에는 문서 세대 번호가 붙고, 현재 세대와 다르면 버린다 |
| R-8 | 사용자 데이터 파일은 임시 파일에 쓴 뒤 rename 한다. 읽기에 실패하면 기본값으로 뜨고 원본은 `.bad` 로 남긴다 |
| R-9 | 깨진 PDF, 없는 파일, 깨진 설정으로 panic 하지 않는다. `Result` 로 올려 화면에 표시한다. `unwrap`/`expect` 는 테스트 코드와, 불가능함을 주석으로 설명한 곳에만 쓴다 |
| R-10 | 판단 로직(히스토리 규칙, 목적지 해석, 배치 계산, 검색 정규화, diff)은 core 에 두고 단위 테스트한다. app 은 그리기와 입력 연결만 한다 |
| R-11 | 운영체제마다 다른 코드(`#[cfg(unix)]`·`#[cfg(windows)]`·`#[cfg(target_os = …)]`, `std::os::unix`·`std::os::windows`, `windows-sys`)는 `crates/core/src/platform/` 과 `crates/app/src/platform/` 안에만 둔다. 다른 모듈은 그 함수를 부른다(§4.18). 예외: 테스트 코드, `Cargo.toml` 의 대상별 의존성, 크레이트 속성이라 `main.rs` 에만 둘 수 있는 `#![cfg_attr(not(test), windows_subsystem = "windows")]`(PORT-10), 실행 파일 리소스를 넣는 `crates/app/build.rs`(WP-103) |
| R-12 | 인터넷 주소에 접속하는 코드는 `crates/core/src/models/http.rs` 하나뿐이고, 사용자가 동의한 모델 받기(TR-21)에서만 부른다. 번역 백엔드의 HTTP(`translate/http.rs`)는 사용자가 정한 번역 서버에만 간다(TR-24) |

## 2. 작업 공간

```
Cargo.toml                 작업 공간. 의존성 버전은 [workspace.dependencies] 한 곳에서 고정
rust-toolchain.toml        1.95
crates/
  core/                    패키지 refdesk-core (라이브러리)
  app/                     패키지 refdesk (실행 파일 refdesk)
spikes/feasibility/        컴파일 확인된 라이브러리 사용 예. 작업 공간에 속하지 않음
docs/  scripts/  assets/   문서, 스크립트, .desktop·아이콘(.svg, Windows 용 .ico)
packaging/                 Linux 묶음(.deb, tar.gz)과 Windows 묶음(packaging/windows/: 설치 프로그램 스크립트)
references/                참고용 외부 소스(gitignore)
```

### 2.1 의존성

이 머신에서 함께 빌드됨을 확인한 것:

```toml
mupdf     = { version = "0.8.0", default-features = false, features = ["system-fonts", "base14-fonts"] }  # vendor/ 의 패치본, 아래
eframe    = "0.37"
egui_dock = "0.22"
# eframe 의 system_fonts(fontique)가 fontconfig 를 dlopen 모드로 켠다. font-kit 도 맞추지 않으면 컴파일이 깨진다.
font-kit  = { version = "0.14", features = ["source-fontconfig-dlopen"] }
```

쓰기로 한 것(WP-00 이 버전을 고정하며 빌드로 확인): `similar` 3.2, `serde`, `serde_json`, `toml`, `thiserror`, `log`,
`rfd`, `notify`, `directories`, `xxhash-rust`, `unicode-normalization`, `png`, 개발 의존성 `egui_kittest` 0.37.

번역(WP-80): `ureq` 3.x — 번역 서버에 붙는 블로킹 HTTP 클라이언트. `rustls` 기능(`rustls`·`ring`·`webpki-roots`)을 켠다: HTTPS 로 닿는 OpenAI 호환 서버, 그리고 모델 받기(WP-107). 모델 받기의 SHA-256 은 그 `ring` 의 `digest` 를 쓴다(core 가 직접 의존하지만 새 크레이트는 아니다).

캡처(WP-106, §5.7): `jpeg-encoder` — 캡처를 JPEG 로 저장한다(0.7.1, 순수 Rust, `(MIT OR Apache-2.0) AND IJG` — IJG 가 요구하는 "based in part on the work of the Independent JPEG Group" 문구는 MuPDF 의 libjpeg 때문에 고지에 이미 있다).

Markdown(WP-98, §4.17): `mupdf` 에 기능 `html`, `svg` 를 더한다(MuPDF 의 HTML 엔진과 SVG 그림 — 둘 다 MuPDF 소스에
들어 있어 시스템 패키지가 늘지 않는다. `html` 은 MuPDF 에 HarfBuzz 와 Gumbo 를 함께 컴파일해 넣으므로 고지에 둘이 더해진다).
`pulldown-cmark` 0.13(`default-features = false, features = ["html"]`), `imagesize` 0.15(그림 파일의 가로·세로만 읽는다.
기능은 `png`, `jpeg`, `gif` 만), `base64`(의존성 트리에 이미 있던 0.23).

Windows(§4.18, §9): `windows-sys` 0.61(Win32 API — 이름 있는 파이프, `ShellExecuteExW`, `AssocIsDangerous`, `GetSystemPowerStatus`,
`AllowSetForegroundWindow`, AppUserModelID, 사용자 언어. `[target.'cfg(windows)'.dependencies]` 에 두고 기능은 쓰는 것만 켠다.
WP-100 이 core 에 켠 것: `Win32_Foundation`, `Win32_Security`, `Win32_Security_Authorization`, `Win32_Storage_FileSystem`,
`Win32_System_IO`, `Win32_System_Pipes`, `Win32_System_RemoteDesktop`, `Win32_System_Threading`, `Win32_UI_WindowsAndMessaging`.
WP-103 이 더한 것: core 에 `Win32_Globalization`(표시 언어), `Win32_System_Power`(배터리), app 에 `Win32_Foundation`, `Win32_System_Com`,
`Win32_System_Console`, `Win32_System_Registry`(`SHELLEXECUTEINFOW` 가 요구), `Win32_UI_Shell`, `Win32_UI_WindowsAndMessaging`;
WP-102 가 core 에 더한 것: `Win32_UI_Shell`(`AssocIsDangerous`); WP-104 가 더한 것: `Win32_System_LibraryLoader`(`vulkan-1.dll` 을 System32 에서 올린다)),
core 의 `dwrote` 0.11(Windows 만, DirectWrite 로 시스템 글꼴 찾기 — font-kit 의 Windows 소스가 쓰던 같은 크레이트, `default-features = false`),
app 의 빌드 의존성 `winresource` 0.1(Windows 만, `default-features = false`. 실행 파일에 아이콘·버전 정보·매니페스트를 넣는다,
`crates/app/build.rs`, `crates/app/refdesk.exe.manifest`), `jiff` 에 `tzdb-bundle-platform`(Windows 에는 시스템 tzdb 가 없다). Linux 전용 기능은 대상별로 가른다:
`rfd` 의 `xdg-portal`·`wayland`, `arboard` 의 `wayland-data-control`, `font-kit` 의 `source-fontconfig-dlopen`, `mupdf` 의 `system-fonts`
(`[target.'cfg(target_os = "linux")'.dependencies]`). core 의 `font-kit` 은 `cfg(unix)` 에만 있다(Windows 는 `dwrote` 를 바로 쓴다).

**mupdf 는 패치한 사본을 쓴다(WP-100)**: mupdf 0.8.0 은 Windows(MSVC)에서 컴파일되지 않는다
(`error[E0425]: cannot find type max_align_t`, `src/device/native.rs`). 최신 LLVM(22)의 bindgen 이 `mupdf-sys` 바인딩에
`max_align_t` 를 내지 않아서다. 상류는 고쳤지만(mupdf-rs 커밋 80e7792, 2026-11-16) 아직 릴리스하지 않았다. 그래서 0.8.0 의 크레이트
소스(`Cargo.toml`, `LICENSE`, `README.md`, `src/` — 예제·테스트는 빼고, `Cargo.toml` 에서 그 항목도 지웠다)를 `vendor/mupdf-0.8.0/` 에 두고
그 수정 한 군데(`#[cfg(target_env = "msvc")] struct max_align_t(f64)`, 출처 주석 포함)만 적용해 작업 공간 `Cargo.toml` 의
`[patch.crates-io] mupdf = { path = "vendor/mupdf-0.8.0" }` 로 쓴다. `target_env = "msvc"` 에서만 바뀌므로 Linux 빌드는 그대로다.
`vendor/` 는 작업 공간 멤버가 아니다(`exclude`). 고지에는 `mupdf | 0.8.0 (patched copy in vendor/mupdf-0.8.0)` 로 나온다.
상류가 수정을 릴리스하면 `vendor/` 와 패치 항목을 지우고 버전을 올린다. `mupdf-sys` 는 crates.io 의 것 그대로다.

새 의존성을 더할 때는 WP 보고에 이유를 적는다. C 라이브러리나 시스템 패키지를 요구하는 크레이트는 더하지 않는다.

### 2.2 라이브러리 API 주의

egui·eframe·egui_dock·mupdf 의 현재 API 는 모델이 기억하는 것과 다르다. 이 프로젝트에서 실제로 겪은 예:

- `eframe::App` 의 화면 함수는 `update` 가 아니라 `fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame)` 이고, UI 없는 처리는 `fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame)` 이다.
- `DockArea` 는 `.show_inside(ui, &mut viewer)` 로 그린다. `TabViewer` 는 `id()` 구현이 필수다.
- 자식 창은 `ctx.show_viewport_immediate(id, builder, |ui, class| { .. })` 이다.
- `TopBottomPanel` 은 없다. `egui::Panel::top(id)` / `Panel::bottom(id)` 를 `.show(ui, ..)` 로 그린다. `CentralPanel` 도 `Ui` 를 받는다.
- `ctx.screen_rect()` 는 없다. `ctx.viewport_rect()` / `ctx.content_rect()` 를 쓴다.
- 메뉴를 닫는 것은 `ui.close()` 다(`close_menu` 는 없다). `egui::Id::new` 는 폐기 예정이고 `Id::unique(..)` 를 쓴다.
- 메뉴 막대는 `egui::MenuBar::new().ui(ui, |ui| ui.menu_button(..))`.
- 창 없는 테스트는 `Context::run_ui(RawInput, |ui| ..)` 로 돌린다. 돌려받은 `FullOutput` 은 `.drop_without_applying_deltas()` 로 버려야 한다(안 그러면 drop 에서 panic).
- `Ui::id()` 는 폐기 예정이고 `Ui::scope_id()` 를 쓴다. `Painter::rect_stroke` 는 넷째 인자 `StrokeKind` 가 필요하다.
- Ctrl+휠은 스크롤 값이 아니라 `zoom_delta()` 로 온다. `consume_key` 도 여분의 Shift 를 무시한다(Shift+Space 를 Space 보다 먼저 검사).
- 창 없는 테스트에서 문서 notifier 의 다시 그리기 요청을 기다리려면 `Context::set_request_repaint_callback` 을 쓴다(sleep 없이 조건 대기).
  `RawInput` 에 `max_texture_side` 를 주지 않으면 2048 이다.
- 단축키 비교(`consume_shortcut`)는 여분의 Shift 를 무시한다. Ctrl+Shift+Tab 을 Ctrl+Tab 보다 먼저 검사해야 한다. Ctrl+Shift+= 는 `Key::Plus` 로 온다.
- 글꼴 추가는 `ctx.add_font(FontInsert::new(..))`. eframe 은 `NativeOptions::system_font_fallback`(기본 켜짐)으로 없는 글리프를 시스템 글꼴에서 찾는다.
- egui_dock 0.22: `TabViewer::context_menu(ui, tab, path: NodePath)`, `is_closeable(&self, &Tab)`, `allowed_in_windows(&self, &mut Tab)`.
  `find_tab_from` / `remove_tab` 은 `TabPath` 를 쓴다. 드래그 상태는 비공개이고, 끄는 탭의 `Response` 는 따로 만들어지므로
  `on_tab_button` 에서 `response.dragged()` 로는 끌기를 알 수 없다(`spikes/m0/src/main.rs` 의 감지 방법 참고).
- egui_dock 0.22(이어서): `OnCloseResponse` 는 `egui_dock::tab_viewer::OnCloseResponse` 에 있다. 내장 탭 메뉴는 자기 영어 항목(Close, Eject)을 덧붙이므로
  끄고 `on_tab_button` 의 `response.context_menu(..)` 로 직접 그린다. `Node::Horizontal` 이 좌우, `Vertical` 이 상하 분할이다.
  `Tree::split` 은 비율이 0..=1 밖이면 panic 한다. `DockState::new(vec![])` 는 빈 트리가 아니라 탭 없는 패인 하나다. 탭 내용은 `ScrollArea` 로 감싸지므로 `scroll_bars` 를 꺼야 한다.
- mupdf 0.8: `Pixmap::samples()` 는 `stride()` 에 패딩이 있을 수 있다. `Document` 는 `Send` 가 아니다.
- eframe: 창이 여러 개여도 painter 가 하나라 텍스처는 공유된다. 자식 창의 이벤트는 부모 창을 다시 그리는 것으로 처리된다.

**추측으로 쓰지 말고 고정된 버전의 소스를 읽는다.**

- 정확한 버전의 소스: `~/.cargo/registry/src/*/{egui-0.37.0, eframe-0.37.0, egui_dock-0.22.0, mupdf-0.8.0}`
- 컴파일 확인된 사용 예: `spikes/feasibility/src/bin/probe.rs`(mupdf), `uicheck.rs`(eframe + egui_dock + 자식 창),
  `spikes/m0/src/main.rs`(여러 창, 탭 이동, 끌기 감지, 파일 선택기, 클립보드 — 실제로 실행되는 앱)
- `references/` 의 클론은 더 새 버전이라 시그니처가 다를 수 있다. 설계와 예제를 참고하는 용도다.

## 3. 좌표와 단위

| 공간 | 단위·원점 | 쓰는 곳 |
|---|---|---|
| **페이지 공간** | pt(1/72 인치). 원점은 그 페이지의 왼쪽 위, y 는 아래로 증가 | core 전체, 저장 파일, core↔app 경계 |
| **내용 공간** | 논리 픽셀. 문서 전체를 세로로 이어 놓은 평면 | `PageLayout`, 스크롤 |
| **화면 공간** | egui points(논리 픽셀) | app 의 그리기·입력 |

- 엔진은 MuPDF 가 준 좌표에서 페이지 bounds 의 원점을 빼서 페이지 공간으로 맞춘 뒤에만 밖으로 내보낸다.
- `scale` = 논리 픽셀 / pt. 줌 100% 는 `scale = 96/72`.
- 렌더링 배율 = `scale × pixels_per_point`. 이 머신은 `pixels_per_point = 1.0` 이지만 항상 곱한다.
- 링크 목적지 좌표: MuPDF 0.8.0 은 목적지(`DestinationKind` 의 left/top)를 이미 위쪽 기준 좌표로 준다
  (WP-11 에서 관측: 페이지 공간 (72, 100) 을 가리키게 만든 링크가 `XYZ { left: 72, top: 100 }` 으로 나옴). 뒤집지 않는다.
  WP-12 의 링크 좌표 테스트가 이를 고정한다.

## 4. core — 모듈과 계약

```
crates/core/src/
  lib.rs
  geom.rs            Point, Size, Rect, Quad
  model.rs           Location, ZoomMode, ViewState
  error.rs
  engine/
    mod.rs           DocumentHandle 와 요청·응답 타입 (공개 계약)
    worker.rs        문서 워커 스레드, 우선순위 큐, 취소
    backend.rs       MuPDF 호출 전부 (R-2)
                     (mod.rs 에는 공개 API 껍데기가 먼저 들어가 있고, WP-12 가 구현을 채운다)
  layout.rs          PageLayout
  nav/
    dest.rs          Destination → Location
    history.rs       History
  outline.rs         Outline
  link.rs            Link, LinkTarget, 사각형 병합
  text.rs            PageText, 선택
  search/            normalize.rs, job.rs
  diff/              extract.rs, noise.rs, align.rs, refine.rs, result.rs, job.rs
  store/             paths.rs, atomic.rs, config.rs, docstate.rs, session.rs, save_timer.rs
  fingerprint.rs
  ipc.rs
  workspace.rs       작업 폴더 훑기와 감시
  testutil.rs        테스트용 PDF 생성기 (feature "testutil")
```

### 4.1 geom · model

```rust
pub struct Point { pub x: f32, pub y: f32 }
pub struct Size  { pub w: f32, pub h: f32 }
pub struct Rect  { pub x0: f32, pub y0: f32, pub x1: f32, pub y1: f32 }   // x0 <= x1, y0 <= y1
pub struct Quad  { pub ul: Point, pub ur: Point, pub ll: Point, pub lr: Point } // 기울어진 글자 대응. bounds() -> Rect

/// 문서 안의 한 점. 페이지 공간.
pub struct Location { pub page: u32, pub x: f32, pub y: f32 }

pub enum ZoomMode { FitWidth, FitPage, Custom(f32) }   // Custom(1.0) = 100%

/// 뷰 하나의 저장 가능한 상태. serde 직렬화.
pub struct ViewState {
    pub anchor: Location,    // 뷰포트 왼쪽 위가 가리키는 문서 위치
    pub zoom: ZoomMode,
    pub history: History,
}
```

### 4.2 engine — core 와 app 의 주 접점

문서마다 워커 스레드 하나가 MuPDF 문서를 소유한다. `DocumentHandle` 은 그 워커와 이야기하는 값싼 복제 가능한 손잡이다.

```rust
pub type Notifier = Arc<dyn Fn() + Send + Sync>;   // 새 결과가 생기면 호출. app 은 repaint 요청을 넘긴다

pub enum DocStatus { Loading, Ready, NeedsPassword, Failed(String) }

pub struct DocumentInfo {
    pub path: PathBuf,
    pub generation: u32,             // reload 마다 +1
    pub page_sizes: Vec<Size>,       // pt. 길이 = 쪽수
    pub page_labels: Vec<String>,    // 없으면 빈 Vec
    pub title: Option<String>,
    pub outline: Outline,            // §4.5
}

pub struct RenderKey { pub page: u32, pub scale_milli: u32, pub generation: u32 }  // scale_milli = 렌더링 배율 × 1000
pub struct RenderedPage { pub key: RenderKey, pub width: u32, pub height: u32, pub rgb: Vec<u8> } // 흰 배경, 픽셀당 3바이트
pub enum Priority { Visible, Preview, Prefetch, Background }                       // 앞일수록 먼저

impl DocumentHandle {
    pub fn open(path: &Path, notifier: Notifier) -> DocumentHandle;   // 즉시 반환. 열기는 워커에서
    pub fn path(&self) -> &Path;
    pub fn status(&self) -> DocStatus;
    pub fn info(&self) -> Option<Arc<DocumentInfo>>;                  // Ready 전에는 None
    pub fn authenticate(&self, password: &str);
    pub fn reload(&self);                                             // 파일을 다시 읽고 세대 +1

    // UI 스레드용. 절대 블록하지 않는다.
    pub fn request_render(&self, key: RenderKey, prio: Priority);
    pub fn poll_rendered(&self) -> Vec<RenderedPage>;                 // 완료된 것을 꺼내 감
    pub fn render_failed(&self, key: RenderKey) -> bool;              // 이 세대에서 그 키의 렌더가 실패했는가(다시 시도되지 않음)
    pub fn page_text(&self, page: u32) -> Option<Arc<PageText>>;      // 없으면 요청을 걸어 두고 None
    pub fn page_links(&self, page: u32) -> Option<Arc<[Link]>>;

    // 백그라운드 작업용. 블록한다 (R-1: UI 스레드에서 호출 금지).
    pub fn page_text_wait(&self, page: u32) -> Result<Arc<PageText>, EngineError>;
    pub fn render_wait(&self, key: RenderKey) -> Result<RenderedPage, EngineError>;
    pub fn render_region_wait(&self, page: u32, region: Rect, scale_milli: u32)
        -> Result<RenderedImage, EngineError>;                         // region 은 페이지 공간. 화면 캡처용
}

pub struct RenderedImage { pub width: u32, pub height: u32, pub rgb: Vec<u8> }
```

동작 규칙

- **요청은 "지금 이것이 필요하다"는 선언이다.** app 은 필요한 동안 매 프레임 `request_render` 를 다시 부른다. 같은 키의 중복 요청은 하나로 합친다.
- 워커는 우선순위가 높은 것, 같은 우선순위면 가장 최근에 요청된 것부터 처리한다(빠르게 스크롤할 때 지금 보이는 쪽이 먼저 나오게).
- 250ms 동안 다시 요청되지 않은 대기 중 렌더 요청은 버린다. 작업 단위(쪽) 사이마다 큐를 다시 확인한다.
- 텍스트와 링크는 한 번 추출하면 문서가 열려 있는 동안 보관한다. 렌더 결과는 core 가 보관하지 않는다(app 의 텍스처 캐시가 주인).
- 결과가 생길 때마다 `notifier` 를 부른다.
- `reload` 후에는 이전 세대 키의 요청·결과를 버린다(R-7).
- 열기 실패, 페이지 로드 실패는 `DocStatus::Failed` 또는 `EngineError` 로 전달한다(R-9).
- `render_region_wait` 는 쪽 전체를 그 배율로 그린 뒤 잘라 내도 된다(최적화는 나중). 쪽 밖으로 나간 영역은 쪽 안으로 줄인다.
- 워커는 `DocumentHandle` 의 마지막 복제본이 사라지면 종료한다.
- 처리 순서: 제어(reload, 암호) → `Visible`/`Preview` 렌더 → 블록하지 않는 텍스트·링크 요청 → `*_wait` 요청 → `Prefetch`/`Background` 렌더.
  즉 화면에 보이는 것이 검색·비교 같은 백그라운드 작업보다 먼저다.
- 실패한 렌더 키·쪽은 기억해 두고 다시 시도하지 않는다(매 프레임 재시도 방지). `reload` 때 비운다.
- 쪽 하나의 크기를 읽지 못하면 앞 쪽의 크기로 두고 문서는 연다. 렌더 하나의 픽셀 수는 1억 2천만으로 제한한다.
- 다른 파일을 가리키는 링크의 목적지는 쪽 번호만 살린다(`DestKind::Fit`).
- mupdf 0.8.0 은 깨진 링크 목적지에서 panic 할 수 있어 backend 가 MuPDF 호출을 `catch_unwind` 로 감싼다.
- 시험용으로 `DocumentHandle::open_with(path, notifier, EngineOptions)` 가 있다(대기 요청 만료 시간 조절).
- `.md`·`.markdown` 은 §4.17 의 방식으로 연다. 그 밖의 계약(쪽, 텍스트, 링크, 렌더, reload)은 PDF 와 같다.
  `DocumentInfo` 는 문서의 종류(`Pdf` / `Markdown`)를 알려 준다 — app 이 쪽 사이 간격 같은 표시만 그것으로 가른다.

참고 설계: `references/viewers/tdf/src/renderer.rs`(전용 스레드, 쪽 사이 취소, 현재 쪽 주변 우선).

### 4.3 layout

연속 세로 배치의 계산을 전부 맡는다. 순수 함수라 단위 테스트한다.

```rust
pub struct LayoutParams { pub viewport: Size, pub zoom: ZoomMode, pub gap: f32, pub margin: f32, // 논리 픽셀
                           pub fit_page: u32 }                    // FitPage 의 기준 쪽

impl PageLayout {
    pub fn new(page_sizes: &[Size], params: LayoutParams) -> PageLayout;
    pub fn scale(&self) -> f32;                                   // 논리 픽셀 / pt
    pub fn content_size(&self) -> Size;
    pub fn page_rect(&self, page: u32) -> Rect;                   // 내용 공간
    pub fn visible_pages(&self, scroll: Point, viewport: Size) -> Range<u32>;
    pub fn location_at(&self, content: Point) -> Location;        // 쪽 사이·바깥은 가장 가까운 쪽으로
    pub fn content_pos(&self, loc: Location) -> Point;
    pub fn max_scroll(&self, viewport: Size) -> Point;
    pub fn clamp_scroll(&self, scroll: Point, viewport: Size) -> Point;
    /// loc 이 뷰포트 안의 viewport_pos 자리에 오게 하는 스크롤. 줌할 때 커서 아래 지점을 고정하는 데 쓴다.
    pub fn scroll_to_keep(&self, loc: Location, viewport_pos: Point, viewport: Size) -> Point;
}
```

- `FitWidth` 는 문서에서 가장 넓은 쪽을 기준으로 한다(쪽마다 배율이 달라지지 않게). `FitPage` 는 `fit_page`(보통 `anchor` 가 있는 쪽) 기준.
- 줌은 10% ~ 800% 로 제한한다(`MIN_ZOOM`, `MAX_ZOOM`).
- 쪽은 가로 가운데 정렬. 내용이 뷰포트보다 넓으면 가로 스크롤.
- 뷰의 스크롤 상태는 `ViewState.anchor` 가 원본이다. 배치가 바뀌면(줌, 창 크기) `content_pos(anchor)` 로 스크롤을 다시 구한다 — 그래서 읽던 곳이 유지된다.

### 4.4 nav — 목적지와 히스토리

```rust
pub enum DestKind {
    Xyz  { left: Option<f32>, top: Option<f32> },
    Fit, FitH { top: Option<f32> }, FitV { left: Option<f32> }, FitR(Rect),
}
pub struct Destination { pub page: u32, pub kind: DestKind }      // 페이지 공간으로 정규화된 상태
pub fn resolve(dest: &Destination, page_size: Size) -> Location;
```

`resolve`: 없는 값은 0. `Fit` 은 쪽의 (0,0), `FitH` 는 (0, top), `FitV` 는 (left, 0), `FitR` 은 사각형의 왼쪽 위.
음수는 0 으로 올린다(약간 어긋난 목적지가 앞 쪽을 보여 주지 않게). 목적지가 요구하는 줌은 무시한다(LINK-1).

```rust
pub struct Place { pub doc: PathBuf, pub loc: Location }

impl History {
    pub fn new(start: Place) -> History;
    pub fn jump(&mut self, from: Place, to: Place);               // 긴 점프
    pub fn back(&mut self, current: Place) -> Option<Place>;
    pub fn forward(&mut self, current: Place) -> Option<Place>;
    pub fn touch(&mut self, current: Place);                      // 스크롤이 멈췄을 때
    pub fn can_back(&self) -> bool;  pub fn can_forward(&self) -> bool;
}
```

히스토리는 "다녀온 곳"의 목록과 "지금 있는 곳"을 가리키는 색인이다.

- `jump(from, to)`: 현재 항목을 `from` 으로 갱신 → 색인 뒤쪽 항목 삭제 → `to` 가 `from` 과 같은 자리(같은 문서·같은 쪽이고 y 차이가 작음)가 아니면 추가하고 색인 이동.
- `back(current)`: 현재 항목을 `current` 로 갱신한 뒤 색인을 하나 앞으로. 그래야 다시 `forward` 했을 때 떠났던 자리로 온다.
- `touch(current)`: 현재 항목의 위치만 갱신. 항목을 늘리지 않는다 — 스크롤이 히스토리를 채우지 않는 이유.
- 최대 200개. 넘치면 가장 오래된 것부터 버린다. serde 직렬화(저장은 최근 50개, LINK-11).

### 4.5 outline

```rust
pub struct OutlineItem {
    pub title: String,
    pub depth: u16,                 // 최상위 0
    pub parent: Option<u32>,
    pub target: Option<Location>,   // 문서 안 목적지가 없으면 None
    pub uri: Option<String>,
}
pub struct Outline { pub items: Vec<OutlineItem> }   // 선순위(문서 순서)로 평탄화

impl Outline {
    pub fn current(&self, at: Location) -> Option<u32>;           // at 이전에 시작하는 마지막 항목
    pub fn ancestors(&self, idx: u32) -> Vec<u32>;                // 가까운 조상부터
    pub fn has_children(&self, idx: u32) -> bool;
    pub fn path_titles(&self, idx: u32) -> Vec<&str>;             // 최상위 → idx (TOC-6 경로 표시)
}
```

`current` 는 (쪽, y) 순으로 비교한다. 같은 쪽에 여러 항목이 있으면 y 로 가린다. 목적지가 문서 순서와 어긋난 목차도 틀리지 않게,
`target` 기준으로 정렬한 색인을 따로 만들어 이분 탐색한다.

### 4.6 link

```rust
pub enum LinkTarget {
    Internal(Destination),
    External(String),                                     // http(s), mailto 등
    OtherDocument { path: PathBuf, dest: Option<Destination> },
}
pub struct Link { pub rects: Vec<Rect>, pub target: LinkTarget }  // rects: 페이지 공간, 줄마다 하나

pub fn hit_test(links: &[Link], p: Point) -> Option<usize>;
// 링크·그림 주소가 가리키는 파일(순수, WP-102). None 이면 다른 프로그램의 주소(https:, mailto: …)
pub fn file_path_of(address: &str, style: PathStyle) -> Option<Vec<u8>>;    // 퍼센트 디코딩한 경로 바이트
pub fn join_link_path(base: &Path, path: PathBuf, style: PathStyle) -> PathBuf;
```

같은 목적지를 가리키며 문서 순서로 이어진 주석(여러 줄에 걸친 링크)은 하나의 `Link` 로 합친다.
참고: `references/viewers/sioyek/pdf_viewer/document.cpp:861-933`.

### 4.7 text — 텍스트 모델과 선택

```rust
pub struct TextChar  { pub ch: char, pub quad: Quad, pub size: f32 }
pub struct TextLine  { pub chars: Range<u32>, pub bounds: Rect }
pub struct TextBlock { pub lines: Range<u32>, pub bounds: Rect }
pub struct PageText  { pub chars: Vec<TextChar>, pub lines: Vec<TextLine>, pub blocks: Vec<TextBlock> }

impl PageText {
    pub fn char_at(&self, p: Point) -> Option<u32>;               // 글자 위(또는 그 줄의 가까운 여백)인가. 아니면 None
    pub fn nearest_char(&self, p: Point) -> Option<u32>;          // 글자가 있으면 항상 가장 가까운 글자
    pub fn caret_at(&self, p: Point) -> Option<u32>;              // 드래그 선택용 경계 위치(0 ..= 글자 수)
    pub fn word_at(&self, ch: u32) -> Range<u32>;                 // "7.3.2", "SWS_EM_01004" 는 한 단어
    pub fn line_of(&self, ch: u32) -> Range<u32>;
    pub fn block_of(&self, ch: u32) -> Range<u32>;                // 문단
    pub fn rects(&self, range: Range<u32>) -> Vec<Rect>;          // 줄마다 합쳐진 사각형
    pub fn text(&self, range: Range<u32>, opts: CopyOptions) -> String;
}

pub struct TextPos { pub page: u32, pub ch: u32 }
pub struct Selection { pub anchor: TextPos, pub focus: TextPos }  // 쪽을 넘어갈 수 있음
pub struct CopyOptions { pub join_lines: bool, pub dehyphenate: bool }

// Selection: ordered(), is_empty(), pages(), range_on(page, page_chars). TextPos.ch 는 경계 위치다.
pub fn selection_text(sel: &Selection, page: impl Fn(u32) -> Option<Arc<PageText>>, opts: CopyOptions) -> String;
```

글자 순서는 MuPDF 가 준 읽기 순서를 그대로 쓴다. 선택은 글자 색인 범위다(화면 사각형으로 고르지 않는다 — 2단 문서에서 한 단만 선택되게).
이 모델을 검색과 diff 가 그대로 쓴다.

### 4.8 search

```rust
pub struct SearchQuery { pub text: String, pub case_sensitive: bool, pub whole_word: bool, pub regex: bool }
pub struct MatchPart { pub page: u32, pub chars: Range<u32>, pub rects: Vec<Rect> }
pub struct SearchMatch { pub page: u32, pub chars: Range<u32>, pub rects: Vec<Rect>,   // 시작한 쪽의 부분
                         pub cont: Option<MatchPart>,                                    // 다음 쪽으로 넘어간 부분
                         pub before: String, pub matched: String, pub after: String }
pub struct SearchSnapshot { pub matches: Vec<SearchMatch>, pub pages_done: u32, pub pages_total: u32,
                            pub finished: bool, pub truncated: bool }                    // 일치 10만 개에서 멈춤

impl SearchJob {
    pub fn start(doc: DocumentHandle, query: SearchQuery, start_page: u32, notifier: Notifier)
        -> Result<SearchJob, SearchError>;         // 빈 검색어, 잘못된 정규식은 Err
    pub fn snapshot(&self) -> Arc<SearchSnapshot>; // 값싸다. matches 는 항상 문서 순서. 최대 50ms 늦을 수 있다
}   // drop 하면 취소 (기다리지 않는다)
```

- 자체 스레드에서 `page_text_wait` 로 `start_page` 부터 끝까지, 이어서 처음부터 돈다. 쪽마다 취소 여부를 확인한다.
- 정규화(`normalize.rs`): 대소문자(옵션), NFKC(합자), 줄바꿈 → 공백, 글자 사이에 낀 줄 끝 하이픈 제거.
  정규화된 문자열의 각 위치가 원래 글자 색인으로 돌아가는 표를 함께 만든다.
- 쪽 경계에 걸친 문구를 위해 다음 쪽 앞부분을 이어 붙여 검색하고, 일치는 시작한 쪽에 속한다.
- 대소문자를 무시할 때 ß 는 ss 로 본다. 정규식 방식에서는 검색어를 정규화하지 않는다.
- `before`·`matched`·`after`(결과 목록에 보이는 문맥)는 원문의 대소문자를 유지한다(`SWS_EM_01004` 를 `sws_em` 으로 찾아도 대문자로 보인다). 소문자로 바꾸면 길이가 달라지는 글자(ß, İ)가 있는 쪽에서만 소문자로 바꾼 글을 보인다.
- 문서가 아직 열리는 중이면 검색 스레드가 기다린다. 열 수 없는 문서는 결과 없이 끝난다.
- 참고: `references/engines/pdfjs/web/pdf_find_controller.js:95-366`.

### 4.9 diff

파이프라인은 SPEC §8.5. 공개 계약:

```rust
pub struct DiffOptions { pub skip_repeated_lines: bool, pub ignore_case: bool }   // 단어 단위 비교라 공백은 원래 무시된다
pub struct DiffLimits { pub paragraph_timeout: Duration, pub word_timeout: Duration, pub total_word_timeout: Duration }
pub struct DiffInput { pub tokens: DocTokens, pub page_sizes: Vec<Size> }
pub fn diff_tokens(left: &DiffInput, right: &DiffInput, limits: &DiffLimits) -> DiffResult;   // 순수 로직

pub enum ChangeKind { Added, Removed, Modified }
pub struct Span { pub start: TextPos, pub end: TextPos }
pub struct Change { pub kind: ChangeKind, pub left: Option<Span>, pub right: Option<Span>,
                    pub left_text: String, pub right_text: String,      // 목록 표시용 일부(200자 이내)
                    pub anchor: (Location, Location) }                  // 양쪽에서 이 변경이 놓인 자리
pub enum MarkKind { Removed, Added, ModifiedBlock, ModifiedWord }
pub struct Mark { pub rect: Rect, pub kind: MarkKind, pub change: u32 } // change: changes 의 색인
pub enum Side { Left, Right }

pub struct DiffResult {
    pub changes: Vec<Change>,                  // 문서 순서
    pub left_marks: Vec<Vec<Mark>>,            // 쪽별. ModifiedBlock 이 ModifiedWord 보다 앞(순서대로 그리면 단어가 위)
    pub right_marks: Vec<Vec<Mark>>,
    pub sync: Vec<(Location, Location)>,       // 양쪽에서 대응하는 점. 양쪽 모두 엄격히 증가
    pub added: u32, pub removed: u32, pub modified: u32,
    pub left_page_sizes: Vec<Size>, pub right_page_sizes: Vec<Size>,
    pub approximate: bool,                     // 시간 제한에 걸린 구간이 있었다(그 구간은 통째로 삭제 + 추가)
    pub generations: (u32, u32),               // 계산에 쓴 양쪽 문서 세대 (R-7)
}
impl DiffResult {
    pub fn marks(&self, side: Side, page: u32) -> &[Mark];
    pub fn map_location(&self, from: Side, loc: Location) -> Location;   // 동기 스크롤: 한쪽 위치 → 다른 쪽 위치
}

impl DiffJob {
    pub fn start(left: DocumentHandle, right: DocumentHandle, opts: DiffOptions, notifier: Notifier) -> DiffJob;
    pub fn progress(&self) -> f32;                       // 0.0 ..= 1.0, 줄지 않는다
    pub fn result(&self) -> Option<Result<Arc<DiffResult>, String>>;
}   // drop 하면 취소 (기다리지 않는다)
```

- `sync` 는 동기 스크롤의 근거다. `map_location` 이 한쪽 위치를 `sync` 의 이웃한 두 점 사이에서 보간해 다른 쪽 위치를 준다.
- `Modified` 로 묶는 기준: 두 문단이 공유하는 단어가 짧은 쪽 단어 수의 50% 이상. 그보다 적으면 삭제 + 추가다.
- 단어 비교에서 하이픈은 빼고 본다(줄 끝에서 끊긴 복합어가 변경으로 나오지 않게). 하이픈만 달라진 변경은 보이지 않는다.
- 알려진 한계: 옮겨진 문단은 삭제 + 추가로 나온다. 표·다단에서 읽기 순서가 버전마다 다르면 큰 변경으로 나온다.
  `Modified` 의 자리는 묶음의 첫 문단이라, 긴 문단의 뒷부분이 바뀌면 목록에서 눌렀을 때 문단 처음으로 간다.
- 입력은 `diff::extract` 가 만든 `DocTokens`(문단과 단어의 흐름, 반복되는 머리글·바닥글 제거됨)다. 정의는 `crates/core/src/diff/extract.rs`.
- 반복 줄 판정(`diff/noise.rs`): 쪽 위·아래 15% 띠의 줄 가운데, 숫자를 가린 모양과 글자 크기가 같은 것이 전체 쪽의 절반 이상,
  또는 짝수 쪽(홀수 쪽)의 절반 이상, 또는 3쪽 이상 이어져 나타나면 잡음으로 본다.
  알려진 한계: 쪽마다 글이 다른 머리글(현재 절 제목)은 못 거른다. 띠 안에서 여러 쪽 이어지는 표의 열 제목은 지워진다.
- 1차 정렬은 `similar` 의 임의 토큰 비교(문단 해시). 2차는 어긋난 구간 전체를 단어 단위로 다시 맞춘다 —
  같은 글이 버전마다 다른 문단 경계로 쪼개질 수 있어서, 단어가 같으면 문단 경계가 달라도 변경이 아니어야 한다. 모두 시간 제한을 건다.
- 참고: `references/diff/pdf-diff-joshdata/pdf_diff/command_line.py`(전체를 한 흐름으로 비교, 결과를 상자로 되돌리기).

### 4.10 store — 저장

```rust
pub struct Paths { pub state_dir: PathBuf, pub config_dir: PathBuf, pub socket_path: PathBuf, pub capture_dir: PathBuf,
                   pub data_dir: PathBuf, pub projects_dir: PathBuf }
impl Paths {
    pub fn from_env() -> Paths;         // = platform::default_paths()
                                        // Linux: $XDG_STATE_HOME/refdesk, $XDG_CONFIG_HOME/refdesk, $XDG_RUNTIME_DIR/refdesk.sock, ~/Pictures/refdesk
                                        // Windows: %LOCALAPPDATA%\refdesk(상태·모델), %APPDATA%\refdesk, \\.\pipe\refdesk-<SID>-<세션>, 사진\refdesk, 문서\refdesk (§4.18)
    pub fn from_values(state_home, config_home, runtime_dir, home: Option<PathBuf>) -> Paths;   // Linux 규칙(순수 함수)
    pub fn from_windows_values(app_data, local_app_data, pictures, documents: Option<PathBuf>,
                               pipe: PathBuf, fallback: &Path) -> Paths;                       // Windows 규칙(순수 함수, 양쪽에서 테스트)
    pub fn under(root: &Path) -> Paths; // 테스트용: 모든 경로를 root 아래로(socket_path 는 Windows 에서 파이프 이름이 아니다)
}
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()>;   // 임시 파일 → fsync → rename (R-8)
// Windows: 폴더 fsync 는 하지 않고, 대상 파일을 다른 프로그램(백신, 색인)이 잠깐 열고 있어 rename 이 공유 위반으로
// 실패하면 짧게 몇 번 다시 시도한다(platform::replace_file).
```

모든 파일의 최상위에 `"version"` 을 둔다. 모르는 필드는 무시하고, 없는 필드는 기본값을 쓴다.

**session.json** — 마지막에 열려 있던 것.

```rust
pub struct Session { pub version: u32, pub windows: Vec<SessionWindow>, pub tabs: BTreeMap<String, SessionTab> }
pub struct SessionWindow { pub main: bool, pub size: (f32, f32), pub maximized: bool,
                           pub layout: LayoutNode, pub toc_open: bool, pub toc_width: f32 }
pub enum LayoutNode {
    Tabs  { tabs: Vec<String>, active: usize },                       // 탭 키 목록
    Split { vertical: bool, fraction: f32, first: Box<LayoutNode>, second: Box<LayoutNode> },
}
pub enum SessionTab { Pdf { path: PathBuf, view: ViewState }, Diff { left: PathBuf, right: PathBuf } }
```

배치는 `egui_dock` 의 직렬화 형식이 아니라 우리 `LayoutNode` 로 저장한다. 도킹 라이브러리 버전이 바뀌어도 세션 파일이 유효하도록.
`LayoutNode` ↔ 도킹 상태 변환은 app 의 `windows/dock.rs` 가 한다.

**documents.json** — 문서별 기억.

```rust
pub struct DocRecord { pub path: PathBuf, pub fingerprint: Option<String>, pub size: u64, pub mtime: i64,
                       pub last_opened: i64, pub view: ViewState, pub toc_collapsed: Vec<Vec<String>> }
impl DocStateDb {
    pub fn load(path: &Path) -> DocStateDb;          // 실패해도 빈 DB 로 뜬다 (R-8)
    pub fn lookup(&self, path: &Path, fingerprint: Option<&str>) -> Option<&DocRecord>; // 경로 또는 해시, 최근 것 우선 (SES-4)
    pub fn record(&mut self, rec: DocRecord);
    pub fn recent(&self, n: usize) -> Vec<&DocRecord>;        // SES-7
    pub fn save(&self, path: &Path) -> io::Result<()>;
}
```

저장 함수들은 경로를 인자로 받는다(전역 경로를 몰래 쓰지 않는다 — 테스트가 홈 디렉터리를 건드리지 않게). 시각도 호출자가 넘긴다.
경로(PORT-5): 파일에는 보이는 경로를 그대로 쓴다. app 은 `normalize_path`(§4.18 `platform::canonical`)를 거친 보통 형태(`C:\…`, `\\?\` 없음)를 넘긴다.
`DocStateDb` 는 경로를 `platform::path_key` 로 비교한다(`lookup`, `record`, 최근 폴더, 읽을 때의 중복 제거) — Windows 에서 대소문자·구분자만 다른
두 경로는 한 기록이고, 마지막에 넘긴 철자가 남는다. Linux 에서는 지금처럼 글자 그대로 비교한다.
최근 문서 목록은 따로 저장하지 않고 `DocStateDb::recent` 로 얻는다.

`fingerprint` 는 파일 전체의 XXH3-128. 백그라운드에서 계산하고 (size, mtime) 이 같으면 다시 계산하지 않는다.
경로가 같으면 지문이 달라도 같은 문서로 본다(같은 자리에 새 버전이 온 경우).

**prefs.json** — 앱 안에서 바꾼 환경 설정(스크롤 속도 등). 앱이 쓴다. 값이 있으면 `config.toml` 의 같은 항목보다 우선한다.
`config.toml` 은 사람이 고치는 파일이라 앱이 덮어쓰지 않으므로, 메뉴에서 바꾼 값은 여기에 둔다.

**config.toml** — 사람이 고치는 설정: 테마, 기본 줌, 세션 복원 여부, 캐시 예산, 언어, 단축키 재정의.

### 4.11 ipc — 단일 인스턴스

> `IpcRequest::Open` 에는 `find: Option<String>` 이 있다(FIND-12, 없으면 직렬화하지 않는다). 받은 쪽은 파일을 연 뒤 그 글로 모든 문서 찾기를 시작한다.

`socket_path()` 의 유닉스 소켓에 한 줄짜리 JSON 을 보낸다. Windows 에서는 같은 자리의 값이 이름 있는 파이프
`\\.\pipe\refdesk-<사용자 SID>-<로그인 세션 ID>` 이고, 프로토콜(한 줄 JSON, 응답, 1초 시간 제한)은 같다. 전송만 `platform` 이 한다(§4.18,
`platform::{IpcServer, IpcStream, ipc_connect, ipc_remove_endpoint}`, 크레이트 안에서만 공개):
파이프는 소유자가 이 사용자이고 이 사용자만 접근하는 DACL(`O:<SID>D:P(A;;GA;;;<SID>)`), `FILE_FLAG_FIRST_PIPE_INSTANCE`(이름 가로채기 방지),
`PIPE_REJECT_REMOTE_CLIENTS`, 인스턴스 하나(`nMaxInstances = 1`)로 만든다. 한 인스턴스가 손님을 차례로 받으므로 refdesk 가 도는 동안 이름이
사라지지 않는다. 서버는 답을 쓴 뒤 손님이 읽고 닫을 때까지(최대 1초) 기다렸다가 `DisconnectNamedPipe` 한다(끊으면 읽지 않은 답이 버려진다).
읽기·쓰기는 overlapped I/O 로 시간 제한을 건다. 보내는 쪽은 식별 수준(`SECURITY_IDENTIFICATION`)으로 열고, 파이프의 소유자가 자기인지
확인한 뒤(아니면 `PermissionDenied`), `AllowSetForegroundWindow(ASFW_ANY)` 를 불러 받는 창이 앞으로 올 수 있게 한다. 파이프가 없으면
`Ok(false)`, 다른 손님을 받는 중이면 1초 기다렸다 한 번 더 열어 보고 안 되면 `Ok(false)`. 이미 있는 이름에 `listen` 하면 `AddrInUse`.

```rust
pub enum IpcRequest { Open { targets: Vec<OpenTarget> }, Diff { left: PathBuf, right: PathBuf }, InstallModel }   // InstallModel: WP-107
pub struct OpenTarget { pub path: PathBuf, pub page: Option<u32> }       // path 는 절대 경로
pub fn send(socket: &Path, req: &IpcRequest) -> io::Result<bool>;        // 받은 인스턴스가 있으면 true
pub fn listen(socket: &Path, on_request: impl Fn(IpcRequest) + Send + 'static) -> io::Result<IpcListener>;
// IpcRequest::with_absolute_paths(&cwd): 보내는 쪽이 자기 현재 디렉터리 기준으로 절대 경로로 바꾼다
```

시작 시 `send` 가 `true` 면 그대로 종료. 연결이 안 되는 낡은 소켓 파일은 지우고 새로 연다.
소켓 경로는 인자로 받는다(`Paths::from_env().socket_path`). `OpenTarget` 은 여기(`core::ipc`)에 있고 app 이 가져다 쓴다.
명령줄 해석은 app 의 `cli.rs` 에 있다: `refdesk [파일[#page=N]]...`, `--diff A B`, `--no-single-instance`, `--help`, `--version`.
`--install-model`(WP-107, TR-23)은 혼자만 온다. 함께 올 수 있는 것은 `--no-single-instance` 하나뿐이고(그 밖의 인자와 함께면 오류, `--` 뒤면 파일 이름), 그때는 넘기지 않고 이 프로세스가 뜬 뒤 받기 화면을 연다(`win-vm.sh run --install-model` 을 위해, WP-107 후속). 실행 중인 인스턴스가 있으면 `IpcRequest::InstallModel`(줄 `{"type":"install_model"}`)을 보내고 끝나며, 받은 쪽은 창을 앞으로 올리고 모델 받기 화면을 연다. 없으면 자기가 뜬 뒤 그 화면을 연다(세션 복원은 평소대로).
이 요청을 모르는 예전 인스턴스(확인: 0.4.0 릴리스 실행 파일, Xvfb, 2026-12-21)는 `error: unknown variant `install_model`…` 로 답하고 아무것도 하지 않는다. 보낸 쪽의 `send` 는 `false` 라 스스로 뜨고, 소켓은 예전 인스턴스가 잡고 있어 `listen` 이 실패한다(경고만, 요청은 받지 못하는 인스턴스). 그래서 창이 둘이 되고 새 창에 받기 화면이 뜬다. 테스트 `ipc::tests::a_request_type_the_listener_does_not_know_is_refused` 가 그 답을 본다.

### 4.13 workspace — 작업 폴더

폴더를 훑어 PDF 파일의 색인을 만든다. 디스크를 읽으므로 백그라운드에서 돈다(R-1).

```rust
pub enum EntryKind { Dir, Pdf }
pub struct WorkspaceEntry { pub name: String, pub rel_path: PathBuf, pub kind: EntryKind,
                            pub parent: Option<u32>, pub depth: u16 }
pub struct WorkspaceIndex { pub root: PathBuf, pub entries: Vec<WorkspaceEntry>, pub truncated: bool }
// entries: 선순위(트리를 위에서 아래로 그린 순서). 폴더 먼저, 이름은 자연 순서. PDF 가 없는 폴더는 들어 있지 않다.

pub struct ScanLimits { pub max_entries: usize, pub max_depth: u16 }       // 기본 100_000, 16
pub fn scan(root: &Path, limits: &ScanLimits, cancel: &AtomicBool) -> io::Result<WorkspaceIndex>;

impl WorkspaceScan {                                                        // 백그라운드 실행
    pub fn start(root: PathBuf, limits: ScanLimits, notifier: Notifier) -> WorkspaceScan;
    pub fn index(&self) -> Option<Arc<WorkspaceIndex>>;   // 끝난 가장 최근 결과
    pub fn scanning(&self) -> bool;
    pub fn rescan(&self);
}   // drop 하면 취소

impl WorkspaceWatcher {                                                     // 폴더 변화 감시
    pub fn start(root: &Path, on_change: impl Fn() + Send + 'static) -> io::Result<WorkspaceWatcher>;
}
```

- PDF 판정은 확장자 `.pdf`(대소문자 무시)만 본다. 이름이 `.` 으로 시작하는 항목은 건너뛴다.
- 폴더 심볼릭 링크는 이미 지나온 폴더로 돌아가지 않을 때만 따라간다(순환 방지).
- 상한을 넘으면 거기서 멈추고 `truncated` 를 세운다. 읽을 수 없는 폴더는 건너뛴다.
- 감시는 폴더와 PDF 파일의 변화만 알리고, 0.5초 동안의 변화를 한 번으로 묶는다. 감시를 걸 수 없으면(감시 수 한도 등) 오류를 돌려주고, 호출자는 수동 새로 고침으로 지낸다.
- 세션에는 작업 폴더와 펼친 폴더를(`Session.workspace`), 문서 기록 파일에는 최근 폴더를 둔다.
- 구현 메모(WP-70): `WorkspaceIndex` 는 `scan` 이나 `WorkspaceIndex::new` 로만 만든다(안에 조회용 색인이 있다). `find` 는 디스크를 읽지 않는다.
  5만 개 파일의 훑기가 86ms, `find` 가 1µs 미만이다. 훑기와 감시의 알림은 백그라운드 스레드에서 불린다.

### 4.14 translate — 로컬 모델에 번역 묻기 (WP-80, TR-5 ~ 8)

```rust
pub enum TranslateKind { Passage, Word { context: String } }      // context: 그 단어가 든 문장
pub struct TranslateRequest { pub text: String, pub kind: TranslateKind }
pub enum TranslateError { Unreachable(String), ModelMissing(String), Http { status: u16, message: String },
                          Protocol(String), Cancelled }

pub trait TranslateBackend: Send + Sync {                          // app 의 테스트는 가짜 구현을 넣는다
    /// 번역을 조각으로 흘려보낸다. cancel 이 서면 가능한 한 빨리 Err(Cancelled).
    fn translate(&self, req: &TranslateRequest, cancel: &AtomicBool,
                 on_text: &mut dyn FnMut(&str)) -> Result<(), TranslateError>;
    /// 모델을 메모리에 올린다(없으면 ModelMissing, 서버가 없으면 Unreachable).
    fn warm_up(&self, cancel: &AtomicBool) -> Result<(), TranslateError>;
    /// 서버가 가진 모델의 이름들(TR-12).
    fn models(&self, cancel: &AtomicBool) -> Result<Vec<String>, TranslateError>;
    /// 캐시 열쇠에 들어갈 이름(모델과 대상 언어).
    fn identity(&self) -> String;
}
pub struct OllamaBackend;   // Ollama 고유 API: /api/chat, /api/generate(올리기), /api/tags(목록)
pub struct OpenAiBackend;   // OpenAI 호환 API: /v1/chat/completions(SSE), /v1/models(목록)
pub fn backend_from_config(config: &TranslateConfig) -> Arc<dyn TranslateBackend>;   // [translate] backend 로 고른다

pub struct TranslateSnapshot { pub text: String, pub state: TranslateState }   // Running | Done | Failed(TranslateError)
impl TranslateJob {
    pub fn start(backend: Arc<dyn TranslateBackend>, req: TranslateRequest, notifier: Notifier) -> TranslateJob;
    pub fn warm_up(backend: Arc<dyn TranslateBackend>, notifier: Notifier) -> TranslateJob;
    pub fn snapshot(&self) -> Arc<TranslateSnapshot>;              // 값싸다
}   // drop 하면 취소 (기다리지 않는다)

pub struct TranslationCache;                                       // LRU, state_dir/translations.json
impl TranslationCache { pub fn get(&mut self, identity: &str, req: &TranslateRequest) -> Option<&str>;
                        pub fn insert(&mut self, identity: &str, req: &TranslateRequest, text: String);
                        pub fn load(path) -> Self; pub fn save(&self, path) -> io::Result<()>; }
```

- `OllamaBackend` 는 Ollama 의 HTTP API 를 쓴다(`POST /api/chat`, `stream: true`, 줄마다 JSON 하나). HTTP 는 `ureq`(블로킹)이고 **항상 작업 스레드에서만** 부른다(R-1). 연결 제한 시간은 짧게(2초), 응답은 조각마다 `cancel` 을 본다.
- **백엔드는 갈아 끼운다**(TR-11): app 은 `TranslateBackend` 만 안다. 지금 둘 — `ollama`(기본)와 `openai`(llama.cpp `llama-server`, LM Studio, vLLM 등 OpenAI 호환 서버). 추론 엔진을 앱에 내장하는 세 번째 백엔드(TR-14)도 이 트레이트의 구현 하나로 들어온다.
- 주소와 모델은 `Config.translate`(`config.toml` 의 `[translate]`): `backend`(`ollama` | `openai`, 기본 `ollama`), `endpoint`(기본은 백엔드에 따라 `http://127.0.0.1:11434` / `http://127.0.0.1:8080`), `model`(기본 `translategemma:4b`), `target`(기본 `ko`), `keep_alive_minutes`(기본 30, Ollama 에만), `word_with_sentence`(기본 true), `passage_prompt`·`word_prompt`(없으면 내장 지시문. 자리 표시 `{text}` `{word}` `{sentence}` `{target}`). 앱에서 고른 모델(`Prefs.translate_model`)이 있으면 설정 파일의 `model` 보다 우선한다(TR-12). 기본 주소는 이 머신이다. 다른 주소를 넣으면 글이 그 주소로 간다 — 설정 파일의 주석에 적는다.
- 프롬프트는 순수 함수다(`translate/prompt.rs`). 모델 이름이 `translategemma` 로 시작하면 그 모델이 요구하는 정해진 틀을, 아니면 일반 지시문을 쓴다. 단어는 "이 문장에서 이 단어의 뜻을 한국어 낱말 하나나 둘로"를 묻는다. 식별자·숫자·단위는 그대로 두라고 지시한다(TR-8). 출력은 다듬는다(앞뒤 공백·따옴표, 단어는 첫 줄만).
- **내장 백엔드**(`translate/embedded.rs`, WP-83): `backend = "embedded"`. `llama-cpp-2`(`=0.1.161`)는 선택 의존이고 기능 `embedded`(CPU) / `embedded-vulkan` / `embedded-cuda` 로만 컴파일된다 — 기본 빌드와 `scripts/check.sh` 에는 들어가지 않는다(따로 `scripts/check-embedded.sh`). 추론 전용 스레드 하나가 모델과 컨텍스트를 가진다. 모델은 `models_dir`(기본 `Paths::models_dir()` = XDG 데이터 폴더의 `refdesk/models`)의 `.gguf` 파일이고 `models()` 가 그 목록을 준다. `gpu_layers`, `threads`(자동은 최대 16), `context_tokens`.
- 트레이트에 `fn release(&self)`(기본은 아무것도 안 함): 앱이 번역 모드를 끌 때와 모델을 바꿀 때 부른다. 내장 백엔드는 모델을 버려 GPU 메모리를 돌려준다. 쓰지 않고 `keep_alive_minutes` 가 지나도 버린다. 오류 변형 `NotBuilt`(기능 없이 빌드됨)와 `Engine(String)`(모델을 읽지 못함)이 있다.
- 내장 백엔드의 드롭은 엔진 스레드가 모델을 놓을 때까지 최대 3초 기다린다(기다리지 않으면 프로세스가 끝나며 GPU 드라이버를 내리는 동안 스레드가 버퍼를 풀다 죽는다). 그래서 앱은 바꾼 백엔드를 UI 스레드 밖에서 드롭한다.
- 실측(2026-11-26, RTX 4070 Laptop 8GB, `translategemma:4b`, 100% GPU): 모델 올리기 17초, 단어 0.05 ~ 0.1초, 한 줄 0.35 ~ 0.6초, 85 토큰/초.
- **Windows**(WP-104, PORT-1): 모델 폴더는 `%LOCALAPPDATA%\refdesk\models`(PORT-3). 모델 이름에 `:` 가 있으면(기본값 `translategemma:4b` 는 Ollama 이름) 폴더에 잇지 않는다 — NTFS 에서 `a:b` 는 파일 `a` 의 스트림 `b` 다. 그래서 바로 "폴더의 첫 `.gguf`"로 간다(Linux 는 그대로 정확한 이름 → `.gguf` 붙인 이름 → 첫 `.gguf`). 판단은 `platform::model_name_fits_file_names`(순수, 양쪽 규칙을 테스트).
  - `embedded-vulkan` 의 refdesk.exe 는 `vulkan-1.dll` 을 **지연 로드**한다(`crates/app/build.rs` 의 `/DELAYLOAD:vulkan-1.dll` + `delayimp.lib`). llama.cpp 의 Vulkan 백엔드가 Vulkan 함수 몇 개를 직접 불러 보통 링크하면 가져오기 표에 `vulkan-1.dll` 이 들어가고, Vulkan 드라이버가 없는 PC 에서는 프로그램이 아예 시작하지 않는다. 엔진이 llama.cpp 를 처음 부르기 전에 `platform::prepare_gpu_library()` 가 `vulkan-1.dll` 을 System32 에서 올린다. 없으면 C 런타임 환경에 `GGML_DISABLE_VULKAN=1` 을 넣어(`_putenv_s` — ggml 은 `getenv` 로 읽고, `SetEnvironmentVariableW` 는 C 런타임의 사본을 바꾸지 않는다) ggml 이 Vulkan 을 건드리지 않게 한다. 실패한 지연 로드는 C++ 예외가 아니라 구조적 예외라 프로세스가 끝나기 때문이다. DLL 은 있지만 GPU·드라이버가 없으면 ggml 이 Vulkan 초기화 오류를 스스로 잡고 CPU 로 돈다.
  - 그 밖의 방법을 고르지 않은 까닭: ggml 의 동적 백엔드(`GGML_BACKEND_DL`, llama-cpp-2 의 `dynamic-backends`)는 llama.dll·ggml*.dll 과 백엔드 DLL 여럿을 함께 배포하고 불러올 폴더를 관리해야 한다. Vulkan 없는 기본 배포 + 별도 Vulkan 배포는 사용자가 골라야 한다. 지연 로드는 실행 파일 하나로 둘 다 된다.
  - 빌드: Vulkan SDK(`VULKAN_SDK`, `glslc`; SPIRV-Headers 는 SDK 의 `Lib\cmake` 에 있어 따로 필요 없다)와 **`CMAKE_GENERATOR=Ninja`**(Visual Studio 빌드 도구의 `Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja` 를 `PATH` 에). Visual Studio 생성기로는 llama.cpp 의 `vulkan-shaders-gen` 하위 빌드(ExternalProject)의 configure·build·install 단계가 MSBuild 에서 동시에 돌아 실패한다(CMake 4.4, MSBuild 17.14 에서 두 번 재현).
  - 배포(WP-105): Windows zip·설치 프로그램은 `embedded-vulkan` 으로 만든다(GPU 가 있으면 Vulkan, 없으면 CPU — 실행 파일 하나). 실행 파일은 MSVC 런타임을 동적으로 쓴다(`MSVCP140.dll`, `VCRUNTIME140.dll`, `VCRUNTIME140_1.dll` 를 가져온다 — llama.cpp 가 C++). 정적 런타임은 `mupdf-sys` 의 vcxproj 가 `/MD` 로 고정되어 있어 쓰지 않는다. 그래서 이 세 DLL 을 `refdesk.exe` 옆에 둔다(Visual Studio 의 `VC\Redist\MSVC\<버전>\x64\Microsoft.VC143.CRT`, 재배포 허용 파일). `api-ms-win-crt-*`(UCRT)는 Windows 10 부터 운영체제에 있다. `vulkan-1.dll` 은 넣지 않는다(GPU 드라이버가 설치한다).
  - 기본 모델은 앱 안의 모델 받기(§4.19, WP-107)로 받는다. 예전의 `scripts/install-model.ps1` 은 없앴고 `install-model.sh` 는 `refdesk --install-model` 을 부르기만 한다. 모델이 없을 때의 안내 문구는 운영체제와 관계없이 "보기 ▸ 번역 모델 ▸ 모델 받기…" 를 말한다.
  - 실측(2026-12-15, 가상 머신 `refdesk-win11`: CPU 8개 중 4스레드, GPU 없음, 디버그 빌드 — llama.cpp 는 `/O2`): `refdesk --translate` 로 두 문장(`translategemma-4b-it.Q4_K_M.gguf`): 파일이 캐시에 없을 때 올리기 12초·전체 27초, 있을 때 올리기 2초·전체 7초(`embedded`)와 9초(`embedded-vulkan`, Vulkan 없이 CPU). Vulkan 의 실제 속도는 실제 PC 에서 본다.
- 테스트는 실제 Ollama 를 쓰지 않는다. 테스트가 직접 띄운 가짜 서버(`127.0.0.1:0`)에만 붙는다.

### 4.15 project — 프로젝트 (WP-90, PROJ-1 ~ 5)

- 프로젝트 = 폴더 + 그 안의 `refdesk-project.toml`(`project::PROJECT_FILE`). refdesk 가 만든 자료는 폴더 안의 숨김 폴더 `.refdesk/`(`project::data_dir`)에 둔다 — 작업 폴더 훑기는 `.` 으로 시작하는 이름을 건너뛰므로 탐색기에 보이지 않는다. 어떤 폴더가 프로젝트인지는 `project::is_project(root)` 하나로 판단한다.
- 프로젝트는 작업 폴더(§4.13)의 한 종류다. 열린 프로젝트 = 프로젝트 파일이 있는 작업 폴더. 탐색기·빠른 열기·세션은 작업 폴더의 것을 그대로 쓴다.
- core 가 주는 것: `Project`(`create`, `open`, `name`, `rename`), `ImportJob`((원본, 대상 상대 경로) 쌍의 목록을 받아 백그라운드에서 복사, 충돌에서 멈춰 결정을 기다림, 취소), `SourceSurvey`(폴더 아래의 PDF 목록과 "이미 있음" 판정), 프로젝트 휴지통(`trash`, `restore`, `list_trash`, `empty_trash`), 폴더 만들기·이름 바꾸기. 프로젝트의 작업 폴더는 `ScanOptions { keep_empty_dirs: true }` 로 훑어 빈 폴더도 탐색기에 보인다(보통 작업 폴더는 PDF 없는 폴더를 숨긴다).
- app: `panels/project.rs`. 바깥에서 오는 가져오기의 모든 입구(파일 선택기, 탐색기 우클릭, 붙여넣기)는 `Action::ImportIntoProject` 하나로 모인다. 끌어다 놓기는 하지 않는다(PROJ-6).
- 가져오기는 복사다. 같은 내용인지는 `fingerprint_file` 로 본다. 복사는 임시 이름으로 쓴 뒤 이름을 바꾼다(중간에 끊겨도 반쪽 파일이 PDF 로 보이지 않게). 지우기는 `.refdesk/trash/` 로 옮긴다.

### 4.16 pretranslate — 미리 번역해 두기 (WP-92, TR-15 ~ 19)

- 단위는 문장이다. `translate::segment` 가 쪽의 글을 문장 조각(쪽 안의 글자 범위 + 원문)으로 나눈다. 번역할 가치가 없는 조각은 표시해 건너뛴다.
- 저장: `<프로젝트>/.refdesk/translations/<문서 지문>.<백엔드 identity 의 해시>.json` — 쪽마다 조각들의 (글자 범위, 원문의 해시, 번역). 형식 버전, 원자적 쓰기, 깨지면 버리고 다시 한다(R-8). 켜짐 여부와 일시 정지는 `.refdesk/pretranslate.json`.
- `PretranslateJob`: 작업 스레드 하나가 조각을 하나씩 `TranslateBackend::translate` 로 보낸다(GPU 는 하나다). 조각 사이마다 취소·일시 정지·"앞에서 번역 중"(사용자가 띄운 팝업의 작업) 표시를 본다 — 앞의 작업이 도는 동안은 다음 조각을 보내지 않는다. 순서는 app 이 주는 우선순위(지금 쪽 주변 → 열린 문서 → 나머지)를 따른다.
- 팝업은 선택한 글자 범위에 걸친 조각들을 저장소에서 찾아, 모두 있으면 그것을 이어 보이고 없으면 지금처럼 바로 번역한다.

### 4.17 markdown — Markdown 을 쪽으로 (WP-98, MD-1 ~ 9)

흐름: Markdown 글 → `markdown::to_html`(core, 순수 함수) → HTML 문자열 → backend 가 MuPDF 의 HTML 엔진으로 열고
정해진 쪽 크기로 배치(`Document::from_bytes(html, "text/html")`, `Document::layout(w, h, em)`) → 그다음은 PDF 와 같은
쪽·텍스트·링크·목차. 확인용 시험 구현과 견본: `spikes/markdown/`(2026-12-07, MuPDF 1.27.2).

- **변환(`crates/core/src/markdown.rs`)**: `to_html(source, base_dir, &MdGeometry) -> String`. 파일을 읽는 것은 그림뿐이다.
  `convert(..) -> Converted { html, anchors }` 는 제목 id 목록도 함께 준다(backend 가 그 id 의 자리를 구한다, 아래 "링크").
  - pulldown-cmark 옵션: 표, 각주, 취소선, 체크박스, 제목 속성, YAML 머리말(머리말 내용은 버린다).
  - 제목마다 GitHub 식 id(소문자, 글자·숫자·`-`·`_` 만, 빈칸은 `-`, 한글 유지, 겹치면 `-1`, `-2`)를 붙인다. MuPDF 가 이 id 로
    `#…` 링크와 목차의 목적지를 만든다.
  - 체크박스는 `☑ ` / `☐ ` 글자로 바꾼다(MuPDF 는 `<input>` 을 그리지 않는다). `<script>` 는 버린다.
  - CSS 는 변환이 넣는다. 본문 `font-family: "Noto Sans CJK KR", "Noto Sans KR", "NanumGothic", sans-serif`,
    코드 `"Noto Sans Mono CJK KR", "D2Coding", "NanumGothicCoding", monospace` — MuPDF 는 목록을 앞에서부터 시스템에서 찾고
    굵기별로 따로 연다. `pre` 는 `white-space: pre-wrap`. 표 머리칸은 `nowrap`. 각주 정의는 번호와 글을 한 줄에.
- **그림**: MuPDF 에 문서 폴더를 넘길 방법이 없으므로(바이트로 연다) 로컬 그림은 변환이 읽어 넣는다.
  - PNG·JPG·GIF 는 `data:` URI 로, SVG 는 파일 내용을 `<svg>` 요소로 HTML 에 그대로 넣는다(MuPDF 의 `data:` 는 SVG 를 받지 않는다).
  - Markdown 그림과 HTML `<img>` 모두. 크기는 그림 파일에서 읽고(`imagesize`, SVG 는 `width`/`height` 또는 `viewBox`)
    px × 0.75 = pt, `width`/`height` 속성이 있으면 그것을 따르고, 쪽의 내용 폭·높이 안으로 비율을 지켜 줄인다.
  - **MuPDF 1.27.2 의 버그 우회**: MuPDF 는 그림을 "쪽 높이"가 아니라 첫 쪽의 바닥까지 남은 높이로 줄인다(`html-layout.c` 의
    `max_h = bounds[B] - bounds[T]`). 첫 쪽 끝에 걸린 그림은 점만 하게 줄거나 사라진다. 그래서 그림 하나하나를
    `<div style="height:Hpt">` 로 감싸고(H = 그림의 최종 높이) 그림에도 `width`/`height` 를 pt 로 준다. MuPDF 는 블록의
    `height` 를 최소 높이로 다루므로 내용이 밀려도 겹치지 않고, 그 블록 안에서는 그림이 줄지 않으며, 줄이 쪽 끝을
    넘으면 통째로 다음 쪽으로 간다. 그림은 한 줄에 하나씩 블록으로 보인다(글 사이의 작은 그림도).
  - 인터넷 그림(`scheme://`)·없는 파일·읽지 못하는 파일은 `[대체 글]`(없으면 파일 이름)로 보인다. 그림 하나는 32MB 까지.
- **쪽 크기(`MdGeometry`)**: 한 줄 길이 설정(MD-8) 셋 — 좁게/보통/넓게 = 쪽 폭 480 / 595 / 760pt, 높이는 폭 × 1.4142,
  `em` 11pt. 쪽 여백은 좌우 40pt, 위아래 0 이다. 이어 보기에서 쪽 경계의 빈 띠는 위아래 여백과 앞 쪽에 남은 자리(한 줄이
  들어가지 않는 만큼)의 합이라, 여백을 두면 코드 블록 한가운데에도 띠가 생겼다(2026-12-07 화면 확인). 문서 맨 처음과 맨 끝의
  빈자리는 `body` 의 padding 24pt 로 준다. 그림의 최대 높이는 쪽 높이에서 그 padding 둘을 뺀 것이다(첫 쪽에도 들어가게).
  설정은 프로세스 하나에 하나다(`engine` 의 전역 값). 문서를 여는 곳이 여럿(뷰, 찾기, 비교, 미리 번역)이어도 같은
  배치를 써야 쪽 좌표가 맞기 때문이다. 바꾸면 app 이 열린 Markdown 문서를 모두 `reload` 한다.
- **글꼴(backend)**: mupdf 0.8 의 Linux 시스템 글꼴 로더는 "이 글자가 있는 글꼴"(fallback) 요청에 답하지 않아, 없는
  글자가 □ 로 나온다. backend 가 처음 문서를 열기 전에 한 번 `mupdf::set_font_loader` 로 로더를 등록해
  `load_fallback_font` 에 font-kit 으로 답한다(한글·한자 → Noto Sans CJK KR 계열, 가나 → JP, 그 밖 → Noto Sans Symbols2 등).
  MuPDF 는 fallback 글꼴을 글자 종류마다 하나만 기억하고 굵기를 가리지 않으므로, 굵기가 필요한 본문은 위의
  `font-family` 목록으로 처리하고 fallback 은 목록의 글꼴에 없는 글자(기호 등)만 맡는다. PDF 의 빠진 글자도 이 로더로 채워진다.
- **링크**: MuPDF 는 `#id` 를 그 쪽의 목적지로 풀어 준다. 상대 경로 URI(`other.md#x`, `a.pdf#page=3`)는 app 이 문서 폴더
  기준으로 풀어 연다(MD-6).
  - MuPDF 가 주는 제목의 목적지는 그 줄의 위끝보다 몇 pt 아래라, 그대로 가면 제목 윗부분이 뷰 위로 잘린다. backend 는
    Markdown 문서의 목적지(목차, `#id` 링크, 아래 anchors)를 그 자리의 글줄 위끝보다 4pt 위로 옮긴다(MD-5).
  - `DocumentInfo` 에 `kind`(`Pdf`/`Markdown`), `line_length`(Markdown 이면 배치에 쓴 한 줄 길이), `anchors`(제목 id →
    `Location`)를 둔다. 다른 문서의 제목으로 가는 링크(`other.md#usage`)는 `LinkTarget::OtherDocument` 의 `fragment` 로
    오고, app 은 그 문서를 연 뒤(`Action::OpenAtAnchor`) 탭에 기다리는 id 를 두었다가 문서가 열리면 `anchors` 에서 찾아 간다.
  - 링크 주소와 그림 주소가 가리키는 파일은 `link::file_path_of(주소, PathStyle)` 한 곳에서 정한다(양쪽 규칙을 양쪽에서 테스트).
    Windows 에서는 `C:\…`·`C:/…`·`file:///C:/…`·`file://localhost/C:/…`·PDF 식 `file:///C/…` 가 절대 경로이고(Linux 에서 `C:` 는 여전히 스킴),
    `file://서버/공유/…` 는 `\\서버\공유\…` 가 된다. 원격(`platform::is_remote`)인 그림은 읽지 않고 `[대체 글]`로 보이며, 원격인 링크는
    문서라도 열지 않고 "다른 컴퓨터에 있는 파일이라 열지 않았습니다" 안내를 띄운다(PORT-7). Linux 에서 `file://a/b` 는 전처럼 상대 경로 `a/b` 다
    (MuPDF 가 상대 URI 동작 `a/b` 를 그렇게 쓴다). Windows 에서는 `file://이름` 처럼 뒤에 경로가 없으면 문서 폴더의 파일 `이름`
    (같은 폴더의 다른 문서로 가는 상대 링크), `file://a/b` 처럼 뒤에 경로가 있으면 원격으로 친다(서버와 구별할 수 없다).
  - `page=` 같은 PDF 여는 인자가 아닌 조각만 `fragment` 가 된다. `.pdf`·`.md`·`.markdown` 이 아닌 로컬 파일은 기본 프로그램
    (`xdg-open`)으로 연다. 실행 권한이 있는 파일, `.desktop`, 없는 파일은 열지 않는다(문서가 프로그램을 실행시킬 수 없게).
    Windows 에서는 실행 권한 대신 형식으로 판단한다(`platform::is_dangerous_to_open`, §4.18).
    그 밖의 파일도 확인 대화상자(파일 경로, "열기"/"취소")를 거친다. `.jar`, `.exe`(Wine)처럼 기본 프로그램이 곧 실행하는
    형식이 있고, 받은 문서의 링크는 믿을 수 없기 때문이다. "열기" 때 다시 확인한다(그사이 실행 파일이 됐을 수 있다).
    판단은 `views/links.rs` 의 `local_open` 순수 함수.
- **프로젝트 가져오기(MD-9)**: Markdown 이 가리키는 로컬 그림 목록을 `markdown::local_images(source, base_dir)` 로 얻어,
  문서 폴더 안에 있는 것을 같은 상대 위치로 함께 복사한다. 그림은 문서 바로 뒤에 복사 항목으로 붙는다. 문서가 그 경로를
  가리키므로 "프로젝트에 같은 내용이 있음" 판정은 하지 않고, 대상 경로에 같은 내용이 이미 있을 때만 "이미 있음"이다.
  폴더 밖의 그림은 `ImportSnapshot::images_outside` 로 센다.
- **설정(MD-8)**: `config.toml` 의 `markdown_line_length`(`narrow`/`normal`/`wide`), 메뉴(**보기 ▸ Markdown 한 줄 길이**)에서
  고른 값은 `prefs.json` 에 남고 설정 파일보다 우선한다. app 은 문서를 하나라도 열기 전에(세션 복원 전) 엔진의 전역 값을 맞춘다
  (`action::apply_markdown_line_length`). 테스트는 한 프로세스에서 앱을 여럿 시작하므로, 이 값을 바꿔 배치를 확인하는
  테스트는 `test_support::MARKDOWN_LINE_LENGTH` 의 쓰기 잠금을 잡고 그동안 다른 테스트의 앱 시작은 기다린다.
- 미리 번역 저장소의 키에 Markdown 문서는 한 줄 길이 설정을 더한다(쪽마다 저장하므로 배치가 바뀌면 다른 문서다).
- 알려진 한계: MuPDF 의 SVG 는 `text-anchor` 를 따르지 않아 가운데 맞춘 글이 오른쪽으로 밀린다. `<details>` 는 펼친 채로,
  표의 칸 폭은 MuPDF 가 정한다.

### 4.18 platform — 운영체제마다 다른 것 (Windows 지원, PORT-1 ~ 11)

R-11 에 따라 운영체제마다 다른 코드는 여기에만 있다. 판단 로직(위험한 파일 형식, 이름 규칙, 경로 비교)도 core 의 `platform` 에
두고 양쪽 운영체제에서 단위 테스트한다(R-10). 운영체제와 상관없이 정할 수 있는 판단은 `mod.rs` 의 순수 함수로 두어 양쪽에서 테스트한다.

```
crates/core/src/platform/mod.rs      공통 API(문서 주석에 Linux·Windows 동작), 순수 판단 함수, 운영체제별 구현을 고른다
crates/core/src/platform/unix.rs     지금까지 흩어져 있던 Linux 구현을 옮긴 것(동작 그대로)
crates/core/src/platform/windows.rs  Windows 구현(windows-sys)
crates/app/src/platform/{mod,unix,windows}.rs   다른 프로그램·클립보드와 닿는 것
```

**core::platform** (WP-100 이 만든 실제 시그니처. "WP-10x" 는 그 WP 가 Windows 쪽을 채울 때까지의 안전한 기본값)

```rust
pub fn default_paths() -> Paths;                                  // Paths::from_env 가 부른다
pub fn mtime_secs(meta: &Metadata) -> i64;
pub fn os_string_from_bytes(bytes: Vec<u8>) -> Option<OsString>;  // file: URI 의 퍼센트 디코딩 결과
pub fn sync_dir(dir: &Path) -> io::Result<()>;
pub fn replace_file(from: &Path, to: &Path) -> io::Result<()>;
pub enum DocumentSource { Path(String), Bytes(Vec<u8>) }
pub fn read_document(path: &Path) -> io::Result<DocumentSource>;
pub fn is_executable(meta: &Metadata) -> bool;
pub fn is_dangerous_to_open(path: &Path, meta: &Metadata) -> bool;
pub fn is_remote(path: &Path) -> bool;
pub fn on_battery() -> Option<bool>;
pub fn ui_language() -> Option<String>;
// 순수 함수(양쪽에서 테스트)
pub fn power_supply_on_battery(dir: &Path) -> bool;               // /sys/class/power_supply 형식의 폴더
pub fn is_unc_or_device_path(name: &str) -> bool;                 // \\서버\…, //서버/…, \\?\UNC\…, \\.\… (\\?\C:\… 는 아님)
pub fn is_document_name(path: &Path) -> bool;                     // .pdf, .md, .markdown
// 경로와 이름 (WP-101, PORT-5·8)
pub fn canonical(path: &Path) -> io::Result<PathBuf>;             // 실제 경로. 화면·세션·기록에 쓰는 보통 형태
pub fn plain_path(path: &Path) -> PathBuf;                        // \\?\ 형태를 보통 형태로(Windows)
pub struct PathKey;                                               // 비교·사전 키(Hash, Eq, Ord). starts_with(&PathKey), as_path()
pub fn path_key(path: &Path) -> PathKey;                          // 저장하지 않는다. 저장은 보이는 경로
pub fn same_path(a: &Path, b: &Path) -> bool;                     // path_key 가 같다
pub fn same_entry(a: &Path, b: &Path) -> io::Result<bool>;        // 디스크의 같은 항목(링크는 따라가지 않는다)
pub fn is_hidden(path: &Path, meta: &Metadata) -> bool;
pub fn is_hidden_entry(entry: &DirEntry) -> bool;                 // 폴더 목록용: 양쪽 다 시스템 호출을 더하지 않는다
pub fn is_hidden_path(path: &Path) -> bool;                       // 메타데이터가 없을 때(감시자): Linux 는 이름만
pub fn move_entry(from: &Path, to: &Path) -> io::Result<()>;      // 이름 바꾸기·이동. Windows 는 덮어쓰지 않는다
pub enum NameRules { Linux, Windows }                             // NameRules::CURRENT = 이 운영체제
impl NameRules { fn allows_char(c) -> bool; fn check(name) -> Result<(), NameProblem>;
                 fn sanitize(name) -> String; fn name_key(name) -> String }
pub enum NameProblem { Empty, BadChar(char), TrailingDotOrSpace, Reserved, TooLong }
pub fn check_file_name(name: &str) -> Result<(), NameProblem>;    // = NameRules::CURRENT.check
pub fn sanitize_file_name(name: &str) -> String;                  // = NameRules::CURRENT.sanitize (빈 문자열이면 호출자가 정한다)
pub fn same_file_name(a: &OsStr, b: &OsStr) -> bool;              // name_key 가 같다(.refdesk 보호)
// 순수 함수(양쪽에서 테스트)
pub fn plain_windows_path(text: &str) -> Option<String>;          // \\?\C:\… → C:\…, \\?\UNC\서버\… → \\서버\…, 못 바꾸면 None
pub fn windows_path_key(text: &str) -> String;                    // Windows 의 path_key
pub fn attributes_are_hidden(attributes: u32) -> bool;            // FILE_ATTRIBUTE_HIDDEN (SYSTEM 만으로는 아님)
// 내장 번역 엔진 (WP-104)
pub fn model_name_is_a_file_name(model: &str) -> bool;            // model_name_fits_file_names(model, 이 운영체제)
pub fn model_name_fits_file_names(model: &str, windows: bool) -> bool;   // 순수. Windows 규칙: `:` `* ? " < > |`·제어 문자 없음
pub fn free_space(dir: &Path) -> io::Result<u64>;                // 모델 받기(WP-107): dir 이 든 볼륨에서 이 사용자가 쓸 수 있는 바이트
pub fn prepare_gpu_library() -> Option<&'static str>;             // llama.cpp 를 처음 부르기 전에. Some 은 로그에 남길 말
// 링크 (WP-102, PORT-7)
pub enum PathStyle { Unix, Windows }  // PathStyle::CURRENT — 링크 주소의 판단을 양쪽 규칙으로 테스트하려고 (WP-102)
pub fn is_remote_name(name: &str, style: PathStyle) -> bool;      // is_remote 의 순수판. 경로 글자 또는 file: URI
pub const WINDOWS_DANGEROUS_TYPES: &[&str];                       // 실행·설치·연결하는 형식(출처는 주석: Outlook 차단 목록 ∪ Chromium)
pub fn is_dangerous_windows_name(name: &str, pathext: Option<&str>) -> bool;  // 대소문자, 끝의 점·공백, ADS(`:`)
// 크레이트 안(ipc.rs 가 쓴다, §4.11)
pub(crate) struct IpcServer;   // bind(&Path) -> io::Result<IpcServer>, accept(&self) -> io::Result<IpcStream>
pub(crate) struct IpcStream;   // set_timeout(&self, Duration), Read·Write for &IpcStream
pub(crate) fn ipc_connect(endpoint: &Path, wait: Duration) -> io::Result<Option<IpcStream>>;
pub(crate) fn ipc_remove_endpoint(endpoint: &Path);
```

| 함수 | Linux | Windows |
|---|---|---|
| `default_paths()` | `XDG_*`, `HOME` (`Paths::from_values`) | 환경 변수 `APPDATA`·`LOCALAPPDATA` 를 먼저, 없으면 알려진 폴더(`directories`). 사진·문서 폴더. 아무것도 없으면 임시 폴더 아래(`/tmp` 같은 Unix 기본값은 없다) (PORT-3, `Paths::from_windows_values`) |
| ipc 전송 | 유닉스 소켓(0600), 낡은 소켓 파일 정리 | 이름 있는 파이프(§4.11의 보안 조건 전부) |
| `mtime_secs` | `st_mtime` | `modified()` 를 유닉스 초로(1970 이전은 내림) |
| `os_string_from_bytes` | 아무 바이트나 | UTF-8 이 아니면 `None`(그 링크는 따라가지 않는다) |
| `sync_dir` | 폴더 fsync | 하지 않음 |
| `replace_file` | `rename` | `rename`, 공유 위반·접근 거부·잠금 위반이면 50ms 간격으로 20번까지 |
| `read_document` | `Path`(지금처럼 MuPDF 가 연다). 경로가 UTF-8 이 아니면 `Bytes` | 늘 `Bytes` — MuPDF 가 파일을 잡고 있지 않게 (PORT-6). `engine/backend.rs` 가 `Document::from_bytes(…, "application/pdf")` 를 부른다(R-2 는 그대로) |
| `is_executable` | 실행 비트 | `false` — 실행 권한이 없고 형식이 정한다(이름이 필요해 `is_dangerous_to_open` 이 맡는다). 유일한 다른 호출(캡처의 `wl-copy` 찾기)은 Windows 에서 돌지 않는다 (WP-102) |
| `is_dangerous_to_open` | 실행 비트 또는 `.desktop` | `is_dangerous_windows_name`(`WINDOWS_DANGEROUS_TYPES` + `PATHEXT` 의 형식, ADS 는 늘 위험) 또는 `AssocIsDangerous`. 적힌 이름과 파일 시스템의 이름(`canonicalize` — 8.3 짧은 이름은 긴 이름으로, 심볼릭 링크는 대상으로) 둘 다 본다. 원격이면 늘 위험. 형식이 없는 파일은 위험하지 않다(Linux 처럼 확인을 받는다) (WP-102) |
| `is_remote` | `false` | `is_remote_name(.., Windows)`: UNC·장치 경로(`\\서버\`, `//서버/`, `\\?\UNC\`, `\\.\`, `\??\`), 예약 장치 이름이 든 경로(`CON`, `nul.txt`, `COM1` …), 호스트가 있는 `file:` URI. 이름만 보고 아무것도 건드리지 않는다. 매핑된 네트워크 드라이브(`Z:\`)는 원격이 아니다 — 사용자가 연결해 둔 것이라 새 로그인 정보가 가지 않고, 문서는 서버를 고를 수 없다 (WP-102) |
| `on_battery` | `power_supply_on_battery("/sys/class/power_supply")` | `GetSystemPowerStatus` → `power_status_on_battery`: 배터리 없음 `Some(false)`, AC 아님 `Some(true)`, AC `Some(false)`, 모름 `None`(전원으로 친다) (WP-103) |
| `ui_language` | `LANG` | `GetUserPreferredUILanguages` 의 첫 언어(`ko-KR` 같은 BCP 47 이름). app 의 `lang_from_env_value` 가 `_ - . @` 앞의 언어 부분이 `ko` 면 한국어 (WP-103) |
| `canonical` | `fs::canonicalize` | `fs::canonicalize` 뒤 `\\?\C:\…` → `C:\…`, `\\?\UNC\서버\…` → `\\서버\…`. 이름 하나라도 보통 형태로 쓸 수 없으면(끝의 점·공백, `NUL` 같은 장치 이름, `.`·`..`) 그대로. 260자가 넘어도 보통 형태(std 가 시스템에 넘길 때 접두사를 붙인다). 파일 감시자의 뿌리만은 시스템 형태 그대로(`notify` 가 그대로 넘긴다) |
| `plain_path` | 그대로 | `plain_windows_path`, 못 바꾸면 그대로 |
| `path_key` | 경로 그대로(대소문자 구별) | `windows_path_key`: `/` → `\`, `\\?\` 형태 → 보통 형태, 글자마다 대문자로(한 글자가 한 글자로 바뀔 때만, NTFS 처럼). 디스크를 보지 않으므로 8.3 짧은 이름(`C:\Users\RUNNER~1\…`)과 긴 이름은 다른 키다 — 비교할 경로는 먼저 `canonical`(app 은 `normalize_path`)을 거친다 |
| `same_entry` | 장치 + inode(`symlink_metadata`) | 볼륨 일련번호 + 파일 인덱스(`GetFileInformationByHandle`, 접근 권한 없이 `FILE_FLAG_BACKUP_SEMANTICS \| FILE_FLAG_OPEN_REPARSE_POINT` 로 연다) |
| `is_hidden*` | 이름이 `.` 으로 시작 | 그것에 더해 `FILE_ATTRIBUTE_HIDDEN`. `SYSTEM` 만 있는 것은 탐색기처럼 보인다 |
| `move_entry` | `rename`(지금처럼. 호출자가 먼저 있는지 본다) | `MoveFileExW`(덮어쓰기 없음 — 대상이 있으면 `AlreadyExists`, 대소문자만 다른 자기 자신은 된다). 공유 위반·접근 거부·잠금 위반이면 `replace_file` 처럼 50ms 간격 20번까지. 248자가 넘으면 `\\?\` 를 붙여 부른다 |
| 이름 규칙(`NameRules::CURRENT`) | `Linux`: `/`·제어 문자만 안 된다(지금 그대로). `.`·`..` 도 안 된다 | `Windows`: `\ / : * ? " < > \|`·제어 문자, 끝의 점·공백, 장치 이름(`CON` `PRN` `AUX` `NUL` `CONIN$` `CONOUT$` `COM0`~`9` `LPT0`~`9` `COM¹²³` `LPT¹²³`, 확장자가 붙어도), 255 UTF-16 단위 초과. `sanitize` 는 `_` 로 바꾸고 끝의 점·공백을 떼고 장치 이름 뒤에 `_`(`CON` → `CON_`, `nul.txt` → `nul_.txt`). `name_key` 는 `:` 뒤(대체 데이터 스트림)와 끝의 점·공백을 떼고 대문자로 |
| `model_name_is_a_file_name` (WP-104) | 늘 `true` (정확한 이름 → `.gguf` 붙인 이름 → 첫 `.gguf`, 그대로) | `:` 나 Windows 이름에 없는 글자가 있으면 `false` — 폴더에 잇지 않고 첫 `.gguf` 로 (`translategemma:4b` 가 NTFS 스트림을 가리키지 않게) |
| `free_space` (WP-107) | `statvfs` 의 `f_bavail × f_frsize`(가장 가까운 있는 조상 폴더에서) | `GetDiskFreeSpaceExW` 의 호출자가 쓸 수 있는 바이트(가장 가까운 있는 조상 폴더에서, 긴 경로는 `\\?\`) |
| `prepare_gpu_library` (WP-104) | 아무것도 안 함(`None`) | `embedded-vulkan` 이면 `vulkan-1.dll` 을 System32 에서 올린다. 없으면 `_putenv_s("GGML_DISABLE_VULKAN", "1")` 하고 CPU 로 돈다는 말을 돌려준다. 엔진 스레드에서 llama.cpp 를 처음 부르기 직전에 한 번(`OnceLock`) 부른다. refdesk.exe 는 `vulkan-1.dll` 을 지연 로드한다(`crates/app/build.rs`) |
| `fonts::named_font` / `fonts::cjk_font` — MuPDF 가 이름으로 찾는 글꼴(CSS `font-family`, 내장되지 않은 PDF 글꼴) | `None` — mupdf 의 `system-fonts`(font-kit + fontconfig)가 답한다 | mupdf 의 `system-fonts` 는 끈다(없는 이름마다 설치된 글꼴 파일을 전부 읽었다 — Markdown 하나에 2분 반). DirectWrite(`dwrote`)의 가족 이름 조회 → PostScript 이름 표(처음 필요할 때 한 번, 글꼴의 정보 문자열로) → `name_guesses`(`ArialMT`, `Arial,Bold`, 부분 집합 접두사). 찾은 것·못 찾은 것 모두 (이름, 굵기, 기울임)별로 프로세스 동안 캐시. CJK 는 `cjk_names` 표(Batang, Gulim, MS-Mincho … 뒤에 Malgun Gothic, Yu Gothic 등) (WP-103) |
| `fonts::fallback_font` — 글리프가 없을 때(MuPDF 의 fallback 요청) | font-kit `select_best_match`: Noto CJK KR, Noto Sans KR, NanumGothic, UnDotum, Malgun Gothic / Noto Sans CJK JP … / Noto Sans Symbols2 … | DirectWrite: 한글·한자 Malgun Gothic, 가나 Yu Gothic·Meiryo·MS Gothic, 기호 Segoe UI Symbol·Segoe UI Emoji. 양쪽 모두 (문자 체계, 굵기)별 캐시 (WP-103) |
| `fonts::ui_fallback_font` — 화면 글자(egui)의 마지막 대체 글꼴. 앱의 `platform::add_font_fallback` 이 eframe 의 시스템 글꼴 조회 **뒤에** 묻는 `FontProvider` 로 단다 | `None`(목록이 비었다) — eframe 의 조회가 fontconfig 의 대체까지 가서 어떤 글자든 찾는다 | eframe 의 조회(fontique)는 문자 체계가 없는 글자(기호·구두점)에 일반 가족 여섯(Arial, Segoe UI, Segoe UI Emoji, Cambria Math, Times New Roman, Consolas)만 묻는다. 거기 없는 확대 단추의 `⏷`(Segoe UI Symbol), 변경 목록의 전각 `＋ － ～`(Malgun Gothic)가 네모로 나왔다. `ui_fallback_families` 를 차례로, DirectWrite 의 `glyph_indices` 로 그 글자가 있는 첫 가족의 보통 굵기. 파일은 `named_font` 와 같은 캐시로 한 번 읽는다 (WP-105 확인 뒤) |
| `fonts::css_fonts` — Markdown CSS 의 `font-family` | 본문 Noto Sans CJK KR, Noto Sans KR, NanumGothic, Malgun Gothic / 코드 Noto Sans Mono CJK KR, D2Coding, NanumGothicCoding, Consolas (그대로) | 본문 Malgun Gothic / 코드 Consolas, Cascadia Mono — Windows 에 없는 Linux 이름을 앞에 두지 않는다 (WP-103) |

부르는 곳(WP-101): app `state::normalize_path`(= `canonical`, 없는 파일은 글자로 정리한 뒤 `plain_path`)와 `DocStore`(키 `path_key`),
세션 복원·"이미 열린 문서"·기록 조회(`same_path`), core `workspace`(스캔의 실제 경로, `find` 의 키, 숨김, 감시자),
`project`(가져오기의 실제 경로·숨김, `move_entry`, 대소문자만 바꾸는 `rename` 은 `same_path` + `same_entry` 로 허용,
`.refdesk` 는 `same_file_name` 으로 — Windows 에서 `.REFDESK`·`.refdesk.`·`.refdesk `·`.refdesk:x` 도 보호),
`project::folder_name`·app 의 이름 입력 확인(`check_file_name`, 문제마다 i18n 안내)·캡처 파일 이름(`sanitize_file_name`), `DocStateDb`.
감시자: Windows 는 이름 바꾸기를 추적 번호 없는 from·to 두 이벤트로 보낸다. 짝 없는 from 의 수를 세어 두었다가 to 가 오면 줄이고,
창이 끝날 때 남아 있으면(밖으로 옮겨짐) 알린다 — 추적 번호가 있는 Linux 와 같은 판단. 지운 것이 파일인지 폴더인지 알려고
`notify` 의 `with_windows_extended_information(true)`(`ReadDirectoryChangesExW`, NTFS)로 감시하고, 그것이 안 되는 파일 시스템이면
기본 설정으로 다시 감시한다(그때는 지운 것은 이름과 상관없이 모두 바뀜으로 친다). 다른 운영체제는 이 설정을 무시한다.

**app::platform**

```rust
pub fn open_with_default(target: &OsStr) -> Result<(), String>;   // 블록한다. 스레드에서 부른다(explorer::SystemOpener)
pub fn show_in_file_manager(file: &Path) -> Result<(), String>;    // 블록한다. "파일 관리자에서 보기"(파일)
pub const APP_USER_MODEL_ID: &str = "desafin.refdesk";             // WP-105 의 시작 메뉴 바로 가기도 같은 값
pub fn set_app_identity();                                         // main, 첫 창 전에
pub fn with_app_identity(builder: egui::ViewportBuilder) -> egui::ViewportBuilder;  // 모든 창
pub fn attach_console();                                           // main 의 맨 처음
pub fn screen_work_area() -> Option<egui::Rect>;                   // 새 창의 크기 (session::with_fitting_size)
pub fn wl_copy_program() -> Option<PathBuf>;                       // 캡처의 이미지 복사
// 순수 함수(양쪽에서 테스트)
pub fn explorer_select_argument(path: &str) -> Result<String, String>;  // `/select,"C:\…"`
pub fn shell_target(target: &str) -> Result<&str, String>;              // NUL 이 든 대상은 거절
pub fn ico_png_entry(ico: &[u8], size: u32) -> Option<&[u8]>;          // assets/refdesk.ico 의 PNG 항목
```

| 함수 | Linux | Windows |
|---|---|---|
| `open_with_default` | `xdg-open` | `ShellExecuteExW("open")`, `SEE_MASK_NOASYNC \| SEE_MASK_FLAG_NO_UI`(Windows 의 오류 상자 대신 시스템 오류 글을 돌려주어 상태 표시줄에 보인다), 그 스레드에 COM(STA). `cmd /c start` 는 쓰지 않는다 (WP-103) |
| `show_in_file_manager` | 부모 폴더를 `open_with_default`(전과 같다) | `%SystemRoot%\explorer.exe /select,"경로"`(파일이 선택된 채 폴더가 열린다). 인자는 `raw_arg` 로 그대로, `\\?\` 접두사를 떼고 `/` 를 `\` 로 (WP-103) |
| `set_app_identity` | 없음 | `SetCurrentProcessExplicitAppUserModelID(APP_USER_MODEL_ID)` — 작업 표시줄 묶음 (WP-103) |
| `with_app_identity` | `with_app_id("refdesk")`(GNOME 이 `refdesk.desktop` 과 맞춘다) | `with_icon`(`assets/refdesk.ico` 의 256 항목, 한 번 디코드한 같은 `Arc`) — 제목 표시줄·Alt+Tab. 탐색기·작업 표시줄의 exe 아이콘은 리소스 (WP-103) |
| `attach_console` | 없음 | `AttachConsole(ATTACH_PARENT_PROCESS)`, 비어 있는 표준 출력·오류만 `CONOUT$` 로(GUI 프로그램은 붙어도 표준 핸들을 받지 못한다. 부모가 파일·파이프로 돌린 것은 그대로) — 터미널에서 띄우면 `--help`·`--version`·`--translate`·인자 오류·로그(표준 오류)가 그 터미널로. 탐색기에서 띄우면 붙을 콘솔이 없어 로그는 버려진다(Linux 데스크톱 실행과 같다) (WP-103, PORT-10) |
| `screen_work_area` | `None`(GNOME 이 화면보다 큰 창을 줄인다) | 주 모니터의 작업 영역(`GetMonitorInfoW` 의 `rcWork`, 작업 표시줄 제외)을 그 배율(`GetDpiForMonitor`)로 나눈 점 단위, 한 번 읽어 둔다(같은 빌더가 매 프레임 같아야 egui 가 창을 옮기지 않는다). Windows 는 요청한 크기대로 화면 밖까지 창을 연다. `session::fit_on_screen` 이 창과 틀(좌우 16, 위아래 39점)이 들어가게 줄이고, 줄였을 때만 가운데에 둔다(기본 1280×800 은 1920×1080 150% 노트북의 1280×688 에 안 들어간다) |
| `wl_copy_program` | Wayland 세션이면 `PATH` 의 `wl-copy` | `None`(arboard/egui 만) |

실행 파일(WP-103, PORT-9·10): `main.rs` 의 `#![cfg_attr(not(test), windows_subsystem = "windows")]` 로 GUI 서브시스템(콘솔 창이 뜨지 않는다).
디버그 빌드도 같다 — 가상 머신에서 확인하는 것이 배포되는 것과 같아야 하고, 디버그 로그도 터미널에서 띄우면 `attach_console` 로 그 터미널에 나온다.
테스트 실행 파일은 빼서 cargo 가 출력을 읽는다. `crates/app/build.rs` 가 Windows 에서만 `winresource` 로 아이콘(`assets/refdesk.ico`:
16, 20, 24, 32, 40, 48, 64, 256 — `scripts/make-ico.py` 가 `assets/refdesk.svg` 에서 크기마다 그린 PNG), 버전 정보, 매니페스트
(`crates/app/refdesk.exe.manifest`: Windows 10/11 `supportedOS`, Common Controls 6, `asInvoker`, `PerMonitorV2, PerMonitor` DPI 인식,
`longPathAware`)를 넣는다. DPI 인식은 winit 이 시작할 때 부르는 `SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)` 와 같은 값이라
winit 의 호출은 이미 정해진 값을 만나 아무것도 바꾸지 않는다.
`AllowSetForegroundWindow(ASFW_ANY)` 는 앱이 아니라 core 의 `ipc_connect`(Windows)가 보내기 직전에 부른다(PORT-4).

끌어다 놓기(PORT-11, OPEN-8)는 `windows::draw_window` 가 그 창의 `raw.dropped_files` 를 `windows::dropped_actions` 로 바꾼다:
폴더는 `OpenFolder`(작업 폴더), 파일은 한 번의 `OpenFiles` — 명령줄로 받은 것과 같다. 놓은 창이 초점을 받아 그 창에 열린다.
운영체제와 무관한 코드다(Wayland 에서는 그 이벤트가 오지 않을 뿐).

### 4.19 models — 모델 목록과 받기 (WP-107, TR-20 ~ 24)

받을 수 있는 모델과 받는 방법이 **앱 안 한 곳**에만 있다. Linux 스크립트, Windows 설치 프로그램과 시작 메뉴는 `refdesk --install-model` 을 부르기만 한다.
모델이나 엔진이 바뀌면 목록의 줄을 고친다.

```rust
// core::models (models/mod.rs, catalog.rs, download.rs, http.rs)
pub struct ModelFile { pub name: &'static str, pub url: &'static str, pub size: u64, pub sha256: &'static str }
pub struct CatalogModel {
    pub id: &'static str,             // "translategemma-4b-it-q4_k_m"
    pub title: &'static str,          // "TranslateGemma 4B (Q4_K_M)" — 화면에 그대로
    pub files: &'static [ModelFile],  // 지금은 하나. 여러 파일을 쓰는 엔진이 오면 늘린다
    pub source: &'static str,         // 모델 페이지(https)
    pub license: &'static str,        // "Gemma Terms of Use"
    pub license_url: &'static str,    // https://ai.google.dev/gemma/terms
}
pub const CATALOG: &[CatalogModel];
pub fn default_model() -> &'static CatalogModel;          // CATALOG[0]. `[translate] fallback_model` 의 기본값도 이것의 파일 이름
pub enum Installed { Missing, Partial { bytes: u64 }, Present(PathBuf), Unverified(PathBuf) }
pub fn installed(model: &CatalogModel, models_dir: &Path) -> Installed;   // 파일 크기만 본다(싸다). 해시는 받을 때만

pub enum DownloadEvent { Checking, Started { total: u64, from: u64 }, Progress { done: u64, total: u64 }, Verifying, Done(PathBuf) }
pub enum DownloadError { AlreadyInstalled(PathBuf), Unverified(PathBuf), NoSpace { need: u64, free: u64 },
                         Network(String), Http(u16), BadResume(u16), Busy,
                         WrongSize { expected: u64, got: u64 }, WrongHash, Io(String), Cancelled }
pub trait Fetch: Send + Sync {                            // 테스트는 가짜를 넣는다
    /// GET url. from > 0 이면 `Range: bytes=from-`. 리디렉션은 따라간다.
    fn get(&self, url: &str, from: u64) -> Result<FetchResponse, DownloadError>;
}
pub struct FetchResponse { pub status: u16, pub length: Option<u64>,
                           pub range: Option<(u64, Option<u64>)>,   // Content-Range 의 (시작, 전체 — `*` 면 None)
                           pub body: Box<dyn Read + Send> }
pub struct HttpFetch;                                      // ureq (models/http.rs, R-12)
pub fn download(model: &CatalogModel, models_dir: &Path, env: &DownloadEnv, cancel: &AtomicBool,
                on_event: &mut dyn FnMut(DownloadEvent)) -> Result<PathBuf, DownloadError>;
pub struct DownloadEnv { pub fetch: Arc<dyn Fetch>, pub free_space: fn(&Path) -> io::Result<u64> }   // 기본: HttpFetch, platform::free_space
pub struct DownloadJob;                                    // TranslateJob 처럼: 작업 스레드 하나, snapshot(), cancel(). drop 하면 취소
```

- **받기 순서**(`download`, 파일마다): 대상 이름이 있으면 크기가 맞으면 `AlreadyInstalled`, 다르면 `Unverified`(덮어쓰지 않는다 — 사용자가 둔 파일일 수 있다).
  받는 중의 파일은 모델 폴더의 `.<이름>.part`(점으로 시작해 모델 목록에 나오지 않는다. 예전 `install-model.ps1` 과 같은 이름이라 그것이 받다 만 것도 이어진다).
  필요한 공간(전체 − 이미 받은 것 + 여유 64MB)이 `free_space` 보다 크면 요청 전에 `NoSpace`.
  `.part` 가 있으면 그 길이부터 `Range` 로 묻는다: 206 이면 `Content-Range` 의 시작이 `.part` 의 길이와 같고 전체 크기(밝혔으면)가 목록의 크기와 같을 때만 뒤에 붙인다.
  200 이면(범위를 무시한 서버) `Content-Length` 가 목록의 크기일 때만 `.part` 를 비우고 처음부터 쓴다. 그 밖(엉뚱한 시작·다른 크기·크기 없음)은 `BadResume(상태)` 로 끝나고 `.part` 는 그대로다.
  416 이면 받은 것이 다 됐다고 보고 확인으로 간다.
  1MiB 씩 쓰며 조각마다 `cancel` 을 보고, 진행은 0.1초나 1% 마다 한 번만 알린다. 끝나면 길이(`WrongSize`)와 SHA-256(`WrongHash`, 파일 전체를 다시 읽는다)을 확인하고,
  틀리면 `.part` 를 지운다. 맞으면 `.part` 를 대상 이름으로 `platform::move_entry`(Windows 에서 백신·색인이 막 닫은 파일을 잡고 있으면 잠깐 다시 해 보고, 대상을 덮어쓰지 않는다 —
  `AlreadyExists` 면 그 크기로 `AlreadyInstalled`/`Unverified`, `.part` 는 남긴다). 연결이 끊기거나 취소되거나 HTTP·입출력 오류면 `.part` 는 남는다(다음에 이어 받는다).
- **잠금**(WP-107 후속): 두 프로세스(예전 인스턴스가 소켓을 쥔 경우, `--no-single-instance`)가 같은 `.part` 에 붙여 쓰지 않게, 모델의 파일마다 모델 폴더의 `.<이름>.lock` 에
  std `File::try_lock`(배타, 기다리지 않음; Linux 는 열린 파일마다 `flock`, Windows 는 핸들마다 `LockFileEx` — 한 프로세스의 두 핸들도 서로 막는다)을 건다.
  `.part` 크기를 읽기 전부터 마지막 이름 바꾸기까지(꽉 찬 `.part` 를 확인만 하는 경로도) 쥔다. 이미 잠겨 있으면 아무것도 건드리지 않고 `Busy`.
  잠금 파일은 지우지 않는다(지우면 두 프로세스가 서로 다른 파일을 잠글 수 있다). `.` 으로 시작하고 `.lock` 으로 끝나 `installed()`·모델 목록·설치 프로그램의 `*.gguf` 에 걸리지 않는다.
- **HTTP**(`HttpFetch`): 목록의 주소는 모두 `https://`(테스트가 본다). Hugging Face 는 CDN 으로 리디렉션하므로 따라간다(최대 10). 연결 제한 15초, 읽기는 조각마다 60초,
  전체 제한은 없다(2.5GB). `User-Agent: refdesk/<버전>`. TLS 는 rustls + `webpki-roots`(이미 빌드에 있다). 프록시는 ureq 의 환경 변수 읽기(`HTTPS_PROXY`·`ALL_PROXY`·`NO_PROXY`).
  Windows 의 시스템 프록시 설정(인터넷 옵션)은 읽지 않는다 — 안내서에 적는다. ureq API 는 기억으로 쓰지 않고 `~/.cargo/registry` 의 `ureq-3.5.x` 소스를 읽는다.
- **목록의 지금 한 줄**: TranslateGemma 4B Q4_K_M(`mradermacher/translategemma-4b-it-GGUF`, revision `d37868f759d2f817a43d28dd80cf9f982ffa62fd`,
  `translategemma-4b-it.Q4_K_M.gguf`, SHA-256 `81200d03e843d2ec1ece6eeafe7d13cb6e5211e1fcd336ade55790b683a08330`) — 예전 두 스크립트의 값 그대로. 크기는 그 파일의 바이트 수(구현할 때 HTTP `HEAD` 로 한 번 재서 적는다, 약 2.5GB).
- **라이선스**: refdesk 는 모델을 배포하지 않는다(사용자의 PC 가 Hugging Face 에서 직접 받는다). 그래서 받기 전 동의(TR-21)와 약관 링크가 필요하고, 모델을 묶음·릴리스에 넣지 않는다.
- 테스트는 인터넷을 쓰지 않는다. `download` 는 가짜 `Fetch` 와 가짜 `free_space` 로, `HttpFetch` 는 테스트가 직접 띄운 가짜 서버(`127.0.0.1:0`, `http://`)로 본다(Range, 206/200/416, 리디렉션).
- **구현에서 정한 것(WP-107)**:
  - 더한 공개 API: `CatalogModel::total_size`, `const fn default_model_file_name()`(`store::config::DEFAULT_FALLBACK_MODEL` 이 이것이다 — 목록의 첫 모델 첫 파일),
    `part_path(dir, file)`, `lock_path(dir, file)`, `SPACE_MARGIN`(64MiB), `PROGRESS_INTERVAL`(0.1초), `DownloadError::resumable()`(받은 것을 지우지 않는 실패 — `WrongSize`·`WrongHash` 말고 모두.
    앱의 "다시 받으면 이어서 받습니다"는 이것이 아니라 실제로 `.part` 가 남았는지(`Installed::Partial`)로 정한다),
    `DownloadJob::start(model: &'static CatalogModel, dir, env, Notifier)` / `snapshot() -> DownloadSnapshot { state: DownloadState, done, total }` / `cancel()`.
    `DownloadState` 는 `Checking`·`Running`·`Verifying`·`Done(PathBuf)`·`Failed(DownloadError)`. 끝은 취소된 뒤에도 알린다(앱이 끝을 보게).
    `models::fake`(`testutil` 기능): 바이트로 만든 모델(`model_of`)과 메모리에서 주는 `FakeFetch`(206/200/416/상태/연결 없음, 끊기, 멈춰 세우기) — app 테스트도 쓴다.
  - `HttpFetch` 는 unit struct 가 아니라 ureq `Agent` 를 든 구조체다: `HttpFetch::new()`(=`Default`)는 `https_only(true)`(리디렉션도), 환경 변수 프록시.
    테스트 전용 `HttpFetch::local()` 은 `http://` 를 허용하고 프록시를 끈다(테스트하는 머신의 프록시 설정과 무관하게). ureq 의 `Proxy::try_from_env` 는
    `ALL_PROXY`·`HTTPS_PROXY`·`HTTP_PROXY`(소문자도)와 `NO_PROXY` 를 읽는다. 이름 풀이도 15초 제한(`timeout_resolve`). Range 헤더는 리디렉션 뒤에도 남는다(ureq-proto 가 요청 헤더를 그대로 옮긴다, 테스트가 본다).
  - `download` 의 경계: `.part` 가 파일 크기와 같으면 요청 없이 확인으로 간다(예전 `install-model.ps1` 이 다 받고 멈춘 경우). 파일보다 길면 지우고 처음부터.
    416 은 있는 그대로 확인한다(짧으면 `WrongSize` 로 지워진다). 본문이 오류 없이 일찍 끝나면 `WrongSize` 가 아니라 `Network`("연결이 N 바이트 뒤 끝남")이고 `.part` 는 남는다.
    받는 중에 파일 크기를 넘으면 거기서 멈추고 `WrongSize`(`.part` 삭제) — 디스크를 채우지 않게. `free_space` 를 읽지 못하면 로그만 남기고 받는다.
    받는 사이에 대상 이름의 파일이 생기면 덮어쓰지 않고 그 크기로 `AlreadyInstalled`/`Unverified`. 진행은 파일 하나가 끝날 때 한 번 더 알린다.
  - `platform::free_space` 는 `dir` 이 아직 없어도 된다: 가장 가까운 있는 조상 폴더를 묻는다(Linux `libc::statvfs`, `libc` 는 core 의 unix 대상 의존성 — `Cargo.lock` 에 새 크레이트 없음).
  - `scripts/install-model.sh` 는 자기 옆의 `bin/refdesk`(tar 폴더), 같은 폴더의 `refdesk`(.deb 의 `/usr/bin/refdesk-install-model`), `PATH` 의 `refdesk` 순서로 찾아
    `exec refdesk --install-model` 한다. `--help` 는 부를 명령을 `Runs: <경로> --install-model` 로 보인다(`verify-in-container.sh` 와 `main.rs` 의 스크립트 테스트가 본다).

### 4.12 testutil — 테스트용 PDF

저장소에 외부 PDF 를 넣지 않는다. 내용과 좌표를 아는 PDF 를 테스트 코드에서 만든다.

```rust
let pdf: Vec<u8> = PdfBuilder::new()
    .page(612.0, 792.0, |p| { p.text(72.0, 100.0, 12.0, "1 Introduction"); p.link_to(rect, 2, Some((72.0, 100.0))); })
    .page(612.0, 792.0, |p| { /* .. */ })
    .outline("1 Introduction", 0, 100.0, |o| { o.child("1.1 Scope", 1, 300.0); })
    .build();
```

PDF 를 바이트로 직접 써 내는 작은 생성기다(기본 14 글꼴만 사용, 압축 없음). 좌표 인자는 페이지 공간(왼쪽 위 원점)으로 받고 내부에서 PDF 좌표로 바꾼다.
`feature = "testutil"` 로 app 의 테스트에서도 쓴다.

실제 API 는 `crates/core/src/testutil.rs` 의 문서 주석이 원본이다. 생성기의 쪽 번호는 1부터 센다(코어의 `Location.page` 는 0부터).
여러 쪽에 걸친 문단 흐름은 `flow_document` 로 만든다.

## 5. app — 구조

```
crates/app/src/
  main.rs            명령줄, 단일 인스턴스, eframe 시작
  app.rs             RefdeskApp: eframe::App 구현 (logic, ui)
  state.rs           AppState 와 하위 저장소
  action.rs          Action, dispatch
  commands.rs        명령 표(이름, 기본 단축키, 가능 여부), 단축키 처리
  windows/
    mod.rs           WindowState, 모든 창 그리기(루트 + 자식 뷰포트)
    dock.rs          egui_dock 접점 전부 (R-3)
    transfer.rs      탭의 창 간 분리·결합
  views/
    pdf_view.rs      PDF 뷰 위젯
    textures.rs      텍스처 캐시
    diff_view.rs     비교 뷰
    selection.rs     텍스트 선택의 판단 로직
    links.rs         링크의 판단 로직
    preload.rs       전체 쪽 미리 그리기
    start_page.rs
  panels/            toc.rs, search.rs(검색 막대와 결과 목록), changes.rs(비교 변경 목록), status_bar.rs, breadcrumb.rs
  overlays/          palette.rs, link_preview.rs, goto_page.rs, password.rs, capture.rs
  session.rs         AppState ↔ Session, 지연 저장, 문서별 기억
  task.rs            백그라운드 작업 하나와 그 결과 (§5.16)
  persist.rs         지연 저장: 바이트를 만들고 작업 스레드에서 쓴다 (§5.16)
  cli.rs             명령줄 해석
  i18n.rs  theme.rs
```

### 5.1 상태

```rust
pub struct AppState {
    pub docs: DocStore,            // DocId → DocumentHandle (+ 경로로 찾기). 같은 파일은 하나만
    pub tabs: TabStore,            // TabId → Tab
    pub windows: Vec<WindowState>, // [0] 이 주 창
    pub focus: Option<TabId>,      // 명령이 적용될 뷰 (WIN-6)
    pub textures: TextureCache,
    pub config: Config,
    pub doc_db: DocStateDb,
    pub actions: Vec<Action>,      // 이번 프레임에 쌓인 것
    pub file_dialog_requested: bool, // dispatch 가 세우고 logic() 이 파일 선택기 스레드를 띄운다
}
pub enum Tab { Pdf(PdfTab), Diff(DiffTab), Start }
pub struct PdfTab { pub doc: DocId, pub view: ViewState, pub ui: PdfViewUiState } // ui: 선택, 검색, 호버 등 저장하지 않는 상태
pub struct WindowState { pub id: WindowId, pub dock: DockLayout, pub toc_open: bool, pub toc_width: f32, .. }
```

- 문서는 공유, 뷰는 독립. 탭을 옮기는 것은 `TabId` 를 한 창의 배치에서 다른 창의 배치로 옮기는 것뿐이다.
- `DockLayout` 은 `windows/dock.rs` 가 정의하는, 도킹 상태를 감싼 타입이다. 다른 모듈은 그 메서드만 쓴다.

### 5.2 Action 과 프레임 흐름 (R-6)

```rust
pub enum Action {
    OpenFiles(Vec<OpenTarget>), CloseTab(TabId), DuplicateTab(TabId), FocusTab(TabId),
    DetachTab(TabId), MoveTab { tab: TabId, to: WindowId }, MergeAllWindows, NewWindow, CloseWindow(WindowId),
    Navigate { tab: TabId, to: Location, how: OpenHow }, // 히스토리에 기록되는 긴 점프. 문서는 그 탭의 문서(WP-31)
    ToggleToc,                                           // 포커스된 창의 목차 패널을 켜고 끈다
    Back(TabId), Forward(TabId),
    SetZoom { tab: TabId, zoom: ZoomMode }, StartDiff { left: PathBuf, right: PathBuf },
    // ...
}
pub enum OpenHow { Here, NewTab, SplitSide }
pub fn dispatch(state: &mut AppState, action: Action, ctx: &egui::Context);
```

한 프레임:

1. `logic()`: 외부 이벤트(IPC, 파일 변경)를 `Action` 으로 바꿔 큐에 넣는다. 모든 문서의 `poll_rendered()` 를 꺼내 텍스처로 올린다. 세션 지연 저장 타이머를 돌린다.
2. `ui()`: 주 창을 그리고, 나머지 창을 각각 `show_viewport_immediate` 로 그린다. 위젯은 상태를 읽고 `Action` 을 큐에 넣는다.
3. `ui()` 의 끝: 큐의 `Action` 을 순서대로 `dispatch` 한다. 구조 변경은 여기서만 일어난다.

위젯이 자기 뷰의 `ViewState`(스크롤 위치, 줌)와 `PdfViewUiState` 를 직접 고치는 것은 허용한다. 그것은 구조가 아니라 그 뷰의 내용이다.
`dispatch` 는 창을 띄우지 않고 테스트한다.

### 5.3 명령과 단축키

모든 사용자 동작은 명령 표의 한 줄이다: 식별자, 이름(한/영), 기본 단축키, 지금 가능한지 판단하는 함수, 만들어 낼 `Action`.
메뉴·우클릭 메뉴·명령 팔레트·단축키는 모두 이 표를 읽는다(SPEC 원칙 3). 기능을 추가하는 WP 는 반드시 명령을 등록한다.
단축키는 포커스된 창에서 프레임당 한 번 처리하고, 글자를 입력 중인 텍스트 칸이 있으면 그쪽이 우선이다.

### 5.4 창과 도킹

- 창마다 `DockLayout` 하나. 탭의 내용은 `TabId` 로 `TabStore` 에서 찾아 그린다.
- `dock.rs` 가 제공하는 것: 탭 추가·제거·활성화, 분할, 패인 사이 이동, 탭 우클릭 메뉴 연결, `LayoutNode` 와의 상호 변환, 각 패인의 화면 사각형.
  정확한 API 는 `crates/app/src/windows/dock.rs` 의 `DockLayout`, `DockHost`.
- 탭을 한 창에서 다른 창으로 옮기기: `windows[from].dock.remove_tab(tab)` → `windows[to].dock.add_tab(tab, None)` → `state.focus = Some(tab)`. 탭과 `ViewState` 는 그대로다.
- 탭 우클릭 메뉴는 `commands::TAB_MENU` 표에서 만든다. 창 목록처럼 동적인 항목은 `windows/mod.rs` 의 `tab_menu()` 에서 덧붙인다.
- 창 하나의 내용은 `windows::show_window(ui, state, window_index, queue)` 가 그린다.
- `transfer.rs`: 분리(`DetachTab` → 새 창을 만들고 탭을 옮김), 결합(`MoveTab`), 모두 합치기.
  끌어 놓기에 의한 분리·결합은 M0 결과에 따라 여기에 구현한다(§6).
- 빈 창이 되면(마지막 탭이 떠나면) 그 창은 닫는다. 주 창은 시작 화면 탭을 보여 준다.

### 5.5 PDF 뷰 위젯

매 프레임의 순서:

1. `doc.info()` 가 없으면 상태(`Loading`/`Failed`/`NeedsPassword`)를 그리고 끝.
2. `PageLayout::new` 로 배치 계산. 스크롤 위치는 `content_pos(view.anchor)`.
3. 입력 처리: 스크롤, Ctrl+휠 줌(커서 아래 지점 고정), 드래그 선택, 링크 호버·클릭. 결과로 `view.anchor` 를 갱신하거나 `Action` 을 낸다.
4. 보이는 쪽(+ 주변 쪽은 `Prefetch`: 멈춰 있으면 앞뒤 6쪽, 스크롤 중이면 진행 방향 10쪽·반대쪽 3쪽, 가까운 쪽부터)마다:
   정확한 배율의 텍스처가 있으면 그린다. 없으면 `request_render` 하고,
   같은 쪽의 다른 배율 텍스처(최소한 미리보기, §5.6)가 있으면 늘려서, 없으면 흰 사각형을 그린다(VIEW-3).
5. 겹쳐 그리기: 검색 강조, 선택, 링크 호버, 도착 지점 강조, (비교 뷰에서) 변경 표시.

줌 동작이 이어지는 동안은 새 배율로 렌더를 요청하지 않고 기존 텍스처를 늘려 그리다가, 80ms 멈추면 요청한다.

구현 메모(WP-15)
- 스크롤은 egui 의 `ScrollArea` 를 쓰지 않고 직접 관리한다. 현재 스크롤 값(내용 공간)은 `PdfViewUiState` 에 있고,
  `anchor` 에서 다시 구하는 것은 배치가 바뀌었을 때와 밖에서 `anchor` 를 바꿨을 때뿐이다. 스크롤 막대도 직접 그린다.
- `anchor` 는 쪽 안으로 줄이지 않은 위치로 둔다(쪽 위 여백에서는 y 가 음수일 수 있다). 스크롤 → anchor → 스크롤이 정확히 왕복하게 하려는 것이다.
- 쪽 맞춤의 기준 쪽은 그 방식을 고른 순간의 현재 쪽으로 고정한다.
- 어느 쪽을 어떤 우선순위로 요청할지, 어느 텍스처를 쓸지, 줌 뒤의 스크롤 값은 egui 없이 테스트되는 순수 함수다.
- Markdown 문서(§4.17)는 쪽 사이 간격을 0 으로, 쪽 그림자·테두리 없이 그려 한 장으로 이어 보이게 한다(MD-3).
  고정한 링크 미리보기도 같다(`pinned_preview::preview_gap`). 떠 있는 링크 미리보기는 쪽 하나의 부분만 그린다.

### 5.6 텍스처 캐시

두 층으로 둔다(VIEW-10).

| 층 | 내용 | 수명 |
|---|---|---|
| 미리보기 | 문서의 **모든 쪽**을 낮은 배율로 그린 것. 문서를 열면 백그라운드에서 채운다 | 문서가 열려 있는 동안 버리지 않는다 |
| 선명한 그림 | 지금 배율로 그린 것. 보이는 쪽과 그 주변(스크롤 방향으로 더 멀리) | 바이트 예산 LRU |

- 어느 쪽이든 화면에 들어오면 미리보기가 이미 있으므로 빈 쪽이 보이지 않는다. 선명한 그림이 도착하면 바꿔 그린다.
- 미리보기 배율은 문서마다 정한다: 미리보기 예산을 쪽수로 나눠 쪽 폭을 240 ~ 900 픽셀 사이에서 고른다(쪽이 적은 문서는 거의 읽을 수 있는 해상도, 수천 쪽 문서는 윤곽이 보이는 해상도).
- 미리보기 요청은 엔진에 `Priority::Background` 로, 지금 보는 쪽에서 가까운 쪽부터 묶음으로 낸다(엔진은 다시 요청되지 않은 대기 요청을 버리므로 매 프레임 다음 묶음을 갱신한다).

구현 메모(WP-17)
- 미리보기 배율: 문서당 예산 `min(1GB, 3GB / 열린 문서 수)`, 가장 넓은 쪽의 폭 `W = clamp(sqrt(예산 / (쪽수 × 4 × 평균 세로/가로)), 240, 900)`,
  배율 = `W / 가장 넓은 쪽의 폭(pt)`, 어느 쪽의 긴 변도 `max_texture_side` 를 넘지 않게 낮춘다. `views/preload.rs` 의 순수 함수.
- 캐시는 그 문서의 미리보기 배율과 같은 키를 미리보기 층에 넣는다. 배율이 바뀌면(열린 문서 수 변화) 옛 미리보기는 같은 쪽의 새 것이 올 때까지 남는다.
- 렌더에 실패한 미리보기 쪽은 `render_failed` 로 알아내 "끝난 것"으로 친다. 실패는 notifier 를 부르지 않으므로,
  미리 그리기가 남아 있는 동안은 100ms 마다 프레임을 돌린다.
- 같은 우선순위 안에서는 가장 최근 요청이 먼저 처리되므로, 요청은 중요한 것이 마지막에 오게 거꾸로 낸다.
- 텍스처 올리기는 프레임당 16MB 까지(선명한 그림 먼저). 남은 것은 다음 프레임으로 넘기고 다시 그리기를 요청한다.


키 `(DocId, RenderKey)`, 값은 텍스처 핸들과 바이트 수. 예산(기본 2GB)을 넘으면 가장 오래 안 쓴 것부터 버린다.
"같은 쪽의 가장 가까운 배율" 조회(`nearest(doc, page, generation, scale_milli)`: 배율의 비가 가장 가까운 것, 같으면 더 선명한 쪽)를 제공한다.
세대가 지난 항목은 문서 reload 시 한꺼번에 버린다. 구현은 `views/textures.rs`.

### 5.7 화면 캡처

`overlays/capture.rs`. 캡처 모드에서는 PDF 뷰의 드래그가 텍스트 선택 대신 사각형을 그린다.
놓으면 사각형을 페이지 공간의 `Rect` 로 바꿔(R-5) 백그라운드 스레드에서 `render_region_wait` 를 부르고(R-1),
결과가 오면 클립보드에 넣고 알림을 띄운다. 알림에는 "저장" 버튼이 있다. PNG 인코딩과 파일 쓰기도 백그라운드에서 한다.
사각형이 두 쪽에 걸치면 시작한 쪽 안으로 줄인다.

클립보드: `wl-copy` 가 `PATH` 에 있고 Wayland 세션이면 PNG 를 `wl-copy --type image/png` 의 표준 입력으로 넘기고(백그라운드 스레드, 2초 안에 끝나야 한다),
없거나 실패하면 egui 의 `ctx.copy_image` 를 쓴다. GNOME Wayland 에서 `ctx.copy_image` 는 X11 클립보드로 들어가 다른 앱에 붙지 않을 수 있어서 순서를 이렇게 정했다(§6).
클립보드는 `Clipboard` trait 뒤에 있고(`AppState.capture_clipboard` 로 바꿔 끼운다), 방법 고르기(`plan_methods`)는 순수 함수다.

구현 메모(WP-54)
- 동작은 `Action::StartCapture / CapturePage / CaptureRegion { tab, page, rect, scale_milli } / SaveCapture` 다. 뷰는 놓는 순간 `CaptureRegion` 을 큐에 넣고, 스레드는 `dispatch` 가 띄운다.
- 캡처 모드와 알림은 뷰마다 `PdfViewUiState.capture`(저장하지 않음, 복제하면 비어서 시작). 스레드는 `Inbox` 로 결과를 남기고 뷰가 매 프레임 꺼내 간다. 알림은 6초, 저장하면 6초 더.
- 사각형은 시작점을 **페이지 공간**으로 들고 있다가(스크롤해도 같은 자리) 시작한 쪽의 좌표계로 끝점을 환산해 쪽 안으로 줄인다. 어느 변이든 4 논리 픽셀 미만이면 취소.
- 배율 = 화면 배율(레이아웃 배율 × `pixels_per_point`) × `config.capture.scale`, 올림. 긴 변 8000 픽셀과 엔진의 쪽 전체 1억 2천만 픽셀 제한을 넘지 않게 낮춘다(`capture_scale_milli`).
- `AppState.paths` 가 없으면 저장은 꺼진다(연속 캡처 명령도 꺼진다).

구현 메모(WP-106 — SHOT-3, SHOT-7 ~ 10). 파일 이름이 WP-54 의 `문서이름-p쪽-날짜시각.png` 에서 바뀌었다.

- **이름**: `{문서이름}_p{쪽}_L{줄}_{순번}.{png|jpg}`. 문서이름은 지금처럼 `document_name`(파일 이름에서 확장자를 뺀 것)을
  `sanitize_file_name` 으로 정리한 것, 쪽은 1부터, 순번은 세 자리 이상(`{:03}`). 이름에 시각이 없으므로 `Stamp` 는 쓰이지 않으면 지운다
  (`jiff` 는 `panels/project.rs` 가 계속 쓴다).
- **줄 번호(SHOT-9)**: core `text.rs` 의 순수 함수 `PageText::line_number_in(&self, rect: Rect) -> u32`(0 = 줄 없음). 규칙은 SPEC SHOT-9 그대로:
  눈에 보이는 줄(행)로 센다 — `visual_rows` 가 `lines` 를 세로 가운데의 순서로 훑어, 행의 첫 줄과 서로의 가운데가 상대의 높이 안에 들면
  같은 행, 아니면 다음 행으로 묶는다(앞 줄이 아니라 행의 첫 줄과만 견주므로 조금씩 내려가는 줄이 한 행으로 이어지지 않는다). 엔진의 읽는 순서는
  쓰지 않는다 — 데모 PDF 에서 엔진은 쪽 맨 아래의 쪽 번호를 첫 줄로, 표의 칸을 따로 된 줄로 준다. 번호는 "걸친" 줄 가운데 맨 위 행의 것.
  걸친다 = 가로로 겹치고(넓이 > 0) 세로 겹침 ≥ 줄 높이의 절반. 없으면 아래쪽 변이 사각형 위쪽 변보다 위(같음 포함)인 줄 가운데 가장 아래의 것의 행 —
  가로로 겹치는 줄 가운데서 먼저 찾고, 없으면 모든 줄에서. 그것도 없으면 0. 쪽 전체 캡처는 쪽 사각형을 넘기므로 1 이 된다. 캡처 스레드가 `page_text_wait` 로 쪽 텍스트를 얻어 부른다(R-1). 텍스트를 못 얻으면 0.
- **순번(SHOT-3)**: 순수 함수 `next_sequence(doc_name, names) -> u32` — 폴더의 파일 이름들 가운데 `{문서이름}_p{숫자}_L{숫자}_{숫자}.{png|jpg}`
  (확장자는 대소문자 무시)의 가장 큰 순번 + 1, 없으면 1. 문서이름 부분은 `platform::same_file_name` 으로 비교한다(Windows 는 대소문자 무시, R-11).
  저장은 `create_new` 로 하고, 그 이름이 이미 있으면(다른 프로세스가 먼저 씀) 폴더를 다시 읽어 다음 번호로. 덮어쓰지 않는다.
- **순서**: 앱 전체에 저장 줄이 하나다 — 스레드 하나와 채널(FIFO). 파일을 쓰는 일은 모두 이 줄을 거친다(알림의 "저장" 단추, `always_save`, 연속 캡처).
  연속 캡처는 놓는 순간 렌더링·인코딩·저장을 통째로 이 줄에 넣으므로 순번이 끈 순서와 같다. 보통 캡처는 지금처럼 자기 스레드에서 렌더링하고 클립보드에 넣은 뒤,
  저장할 때만 줄에 넣는다. 줄은 결과를 그 캡처를 시작한 뷰의 `Inbox` 로 보낸다(뷰가 닫혔으면 버린다).
- **형식(SHOT-8)**: core `CaptureFormat { Png, Jpeg }`(`serde` 소문자 `png`/`jpeg`). `config.toml` 의 `[capture] format`(기본 `png`), `jpeg_quality`(1 ~ 100,
  기본 90, 밖이면 90 과 설정 안내 한 줄), `prefs.json` 의 `capture_format`. 고르는 함수는 `effective_capture_format(&Prefs, &Config)`. JPEG 는 `jpeg-encoder` 로
  RGB 그대로 인코딩한다. 클립보드에는 형식과 관계없이 지금처럼 PNG(그림)를 넣는다.
- **폴더(SHOT-10)**: `prefs.json` 의 `capture_dir: Option<PathBuf>`. 고르는 함수는 `effective_capture_dir(&Prefs, &Config, &Paths)` — 메뉴 > `[capture] dir` > `Paths::capture_dir`.
  지금 `config.capture_dir(paths)` 를 부르는 곳은 모두 이것으로 바꾼다. "캡처 폴더 선택…"은 폴더 대화상자를 자기 스레드에서 띄우고(app 의 `spawn_folder_dialog` 처럼,
  시작 폴더는 지금 캡처 폴더) 결과를 `Action::SetCaptureDir(PathBuf)` 로 보낸다 → `prefs.json` 저장, 상태 표시줄 알림. "캡처 폴더 열기"는 폴더를 만든 뒤
  `platform::open_with_default` 로 연다(자기 스레드, 실패는 상태 표시줄).
- **연속 캡처(SHOT-7)**: `Action::StartCaptureSeries(TabId)`(켜고 끄기). 뷰의 `CaptureState` 가 연속인지와 저장한 장 수를 든다. 연속이면 놓은 뒤 `Armed` 로 돌아간다.
  Esc, 오른쪽 클릭, 같은 명령, 뷰가 포커스를 잃는 것으로 끝난다. 휠·키보드 스크롤과 쪽 이동은 막지 않는다. 켜져 있는 동안 뷰 위쪽에 "연속 캡처 · N장 저장 · Esc 로 끝"
  띠를 보이고, 저장마다 알림(파일 이름)을 띄운다. 저장이 실패하면 알림에 이유를 보이고 모드는 그대로 둔다.
- **명령**: 편집 메뉴의 캡처 무리 — `edit.capture_region`(그대로), `edit.capture_page`(그대로), `edit.capture_series`(단축키 없음),
  "캡처 설정" 하위 메뉴 — 흐린 머리글 "캡처 형식" 아래 PNG / JPEG 라디오(`Action::SetCaptureFormat`), 구분선, `edit.capture_folder_pick`,
  `edit.capture_folder_open`. 두 폴더 명령은 명령 표의 편집 줄 그대로지만 메뉴 막대는 편집 메뉴에 바로 그리지 않고 이 하위 메뉴에 그린다
  (`windows/mod.rs` 의 `CAPTURE_SETTINGS`): 편집 메뉴가 높이 768 화면의 창보다 길어 마지막 줄이 잘렸다(가상 머신에서 확인). 명령 표의 줄은 팔레트에도 나온다.
- **구현에서 정한 것(WP-106)**: 저장 줄·폴더 대화상자·폴더 열기는 `AppState.capture: CaptureApp`(`overlays/capture.rs`)이 든다 —
  `SaveLine`(첫 일에서 스레드를 띄우는 `Sender<Box<dyn FnOnce() + Send>>`, 일 하나가 panic 해도 줄은 산다), 대화상자와 파일 관리자를 감싼
  `CaptureDesktop` trait(앱은 `SystemDesktop` = `rfd` + `platform::open_with_default`, 테스트는 가짜), 스레드가 남긴 `Action` 의 우편함.
  우편함은 `dispatch_queued` 의 처음에 큐로 옮긴다(`app.rs` 는 바뀌지 않는다). 뷰가 놓을 때 내는 `Action::CaptureRegion` 에 `series: bool` 이 붙는다
  (놓는 순간의 모드가 정한다). 알림의 "저장"과 `always_save` 는 캡처 스레드가 만든 PNG 를 줄에 넣고(JPEG 이면 줄에서 디코드해 다시 인코딩),
  결과 `Event::Saved { shot, result }` 는 캡처 번호(`Shot::id`)가 같은 알림에만 붙는다. 줄 번호는 보통 캡처는 캡처 스레드에서, 연속 캡처는 줄에서 구한다.
  JPEG 의 `jpeg-encoder` 는 0.7.1(라이선스 `(MIT OR Apache-2.0) AND IJG` — 고지의 IJG 문구는 MuPDF 의 libjpeg 때문에 이미 있다).

### 5.9 사이드바와 파일 탐색기

- 창 왼쪽의 사이드바는 두 구역이다: 위는 파일 탐색기(`panels/explorer.rs`), 아래는 목차(`panels/toc.rs`). 구역마다 접을 수 있고 경계를 끌 수 있다. 배치는 `panels/sidebar.rs` 가 맡는다.
- 작업 폴더는 앱 전체에 하나다(`AppState.workspace`). 모든 창의 탐색기가 같은 색인을 본다. 펼침·거르기·선택 상태는 창마다 따로다.
- 탐색기는 `WorkspaceIndex` 를 읽기만 한다. 보이는 줄 계산, 이름 거르기, 지금 문서까지 펼치기는 egui 없이 테스트되는 순수 함수다(R-10). 줄이 수만 개여도 보이는 줄만 그린다.
- **미리보기 탭**: `PdfTab.preview` 가 참인 탭. 탐색기에서 한 번 눌러 열면 포커스된 패인의 미리보기 탭을 대체한다(없으면 새로 만든다). 두 번 누르기, 탭 제목 두 번 누르기, 복제·분할·창 분리·비교에 쓰이면 고정 탭이 된다. 미리보기 탭도 세션에 저장된다.
- 빠른 열기는 열린 탭, 작업 폴더의 파일, 최근 문서 순으로 보여 준다.

### 5.10 모든 문서에서 찾기 (WP-55, FIND-7 ~ 12)

- 상태는 앱 전체에 하나다: `AppState.global_search: GlobalSearch`(`panels/global_search.rs`). 검색어와 옵션, 문서마다의 `SearchJob`·스냅숏·`PageIndex`, 지금 결과 `(DocId, MatchKey)`. 저장하지 않는다.
- 대상은 "PDF 탭에 열린 문서"다(같은 문서는 한 번). 비교 탭의 문서는 대상이 아니다. 문서의 순서는 파일 이름의 자연 순서(`natural_cmp`), 같으면 경로.
- 프레임마다 `logic()` 에서 `global_search::tick` 을 한 번 부른다: 대상 목록을 다시 구해 새 문서의 작업을 시작하고 닫힌 문서의 작업을 버리며, 세대가 바뀐 문서는 다시 찾고(R-7), 입력 지연이 끝난 검색어를 시작하고, 작업의 스냅숏을 받아 온다. core 의 `SearchJob` 을 문서마다 하나씩 그대로 쓴다(core 는 바꾸지 않는다). UI 스레드는 기다리지 않는다(R-1).
- 사이드바에는 보기가 여럿이다: `WindowState.sidebar_view` = `Files`(탐색기 + 목차, 기본) | `Search` | `Pages`(썸네일, `panels/thumbnails.rs` — 텍스처 캐시의 미리보기를 그대로 쓴다) | `Marks`(책갈피·하이라이트, WP-74). 보기는 창마다 따로지만 검색 상태는 하나라, 어느 창의 검색 보기도 같은 결과를 보인다. 탐색기·목차를 보이는 명령은 보기를 `Files` 로 돌린다.
- 결과 목록은 줄 높이가 일정하고 보이는 줄만 그린다(문서당 일치 10만 개까지 올 수 있다). 줄에는 접근성 이름을 단다.
- 강조: PDF 뷰는 자기 문서의 전체 검색 일치를 문서 내 검색 강조 **아래**에 다른 색으로 그린다. 보이는 쪽의 사각형만 계산한다(`search::match_rects` 재사용).
- 결과로 가기(`GlobalSearchGoTo`, `GlobalSearchStep`)는 dispatch 가 한다(R-6): 탭을 고르고(포커스된 탭이 그 문서면 그것, 아니면 동작이 일어난 창의 탭, 아니면 다른 창의 탭) → `FocusTab` 과 같은 방식으로 포커스 → 뷰를 옮기고 히스토리에 긴 점프로 남긴다.
- 무엇을 대상으로 삼는지, 묶음과 줄, 다음·이전(문서 넘기와 돌기), 탭 고르기, 요약 글은 egui 없이 테스트되는 순수 함수다(R-10).

### 5.11 검색 기록 (WP-56, FIND-13 ~ 15)

- core: `store/search_history.rs` 의 `SearchHistory` — 항목은 `SearchQuery` 의 네 값과 마지막으로 쓴 시각. `record`(같은 것은 맨 앞으로, 100개 상한), `remove`, `clear`, `entries`(최근 것 먼저). 파일은 `state_dir/search_history.json`(`Paths::search_history_file()`), 형식 버전·원자적 쓰기·깨지면 `.bad`(R-8).
- app: `AppState.search_history`. 바꾸는 것은 dispatch 뿐이다(R-6): `RecordSearch { query, replaces }`(`replaces` 는 머무름으로 기록했던 앞부분 — 있으면 그 항목을 치운다), `RemoveSearchHistory(usize)`, `ClearSearchHistory`. 바뀌면 바로 저장한다(`paths` 가 없으면 저장하지 않는다). 맨 앞 항목과 같은 검색어는 아무것도 바꾸지 않고 저장도 하지 않는다.
- `panels/search_history.rs` 가 입력란 하나에 붙는 부품을 준다: ↑/↓ 불러오기의 상태(`Recall`: 기록의 몇 번째를 보고 있는지와 불러오기 전에 치던 글), 기록 단추와 목록, "2초 동안 그대로"와 앞부분 대체를 판단하는 `Settle`. 문서 내 검색 막대와 모든 문서 찾기의 입력란이 같은 부품을 쓴다. 판단은 순수 함수다(R-10).

### 5.12 번역 (WP-81, TR-1 ~ 4, 7)

- 상태는 앱 전체에 하나다: `AppState.translate`(`overlays/translate.rs`) — 번역 모드(환경 설정 `prefs.json` 에 기억), 백엔드(`Arc<dyn TranslateBackend>`), 캐시, 준비 상태(`Off | Loading | Ready | Failed(이유)`), 모델 올리기 작업.
- 모델 바꾸기(TR-12): "보기 ▸ 번역 모델" 은 `backend.models()` 를 작업 스레드에서 받아 온 목록을 보인다. 고르면 `SetTranslateModel` 이 환경 설정에 저장하고 백엔드를 새로 만들고 모델 올리기를 다시 시작한다. 캐시의 열쇠에 모델 이름이 들어 있어 모델이 바뀌면 예전 번역이 섞이지 않는다.
- 번역 모드를 켜면 모델 올리기(`TranslateJob::warm_up`)를 시작하고, 끝나기 전의 요청은 그대로 보낸다(Ollama 가 줄 세운다). 실패한 이유는 상태 표시줄 단추와 팝업에 보인다.
- 팝업은 뷰마다 하나다(`PdfViewUiState.translate`): 무엇을 번역 중인지(단어 + 문장, 또는 선택), 작업, 뜨고 닫히는 시각. 단어 팝업은 포인터가 0.5초 머문 뒤 뜨고, 벗어나면 0.2초 뒤 닫힌다. 선택 팝업은 선택이 풀리거나 Esc 까지 남는다. 뜨고 닫히는 판단, 자리와 크기, 어떤 단어를 대상으로 삼는지(글자가 둘 이상, 라틴 글자가 있어야 함), 문장 잘라내기는 순수 함수다(R-10).
- 링크 위에서는 링크 미리보기(§5.5)가 우선이고 단어 팝업은 뜨지 않는다. 끄는 중, 메뉴·검색 입력·명령 팔레트가 열려 있을 때도 뜨지 않는다.
- 캐시에 있으면 작업을 만들지 않고 바로 보인다. 끝난 번역은 캐시에 넣고, 캐시는 바뀐 뒤 몇 초 묶어서 저장한다(§5.16).
- 비교 탭의 뷰에서는 동작하지 않는다(P2).
- **모델 받기**(WP-107, TR-20 ~ 23, `overlays/model_download.rs`): 상태는 앱 전체에 하나(`AppState.translate.download`), 한 번에 하나만 받는다. 명령 `view.translate_model_download`("모델 받기…") — "보기 ▸ 번역 모델" 하위 메뉴의 모델 목록 아래(구분선 뒤), 팔레트. 내장 엔진이 없는 빌드에서는 보이지 않는다. 모델이 없다는 안내(팝업·상태 표시줄 단추의 설명)는 이 명령을 말하고, 번역 팝업의 그 안내에는 "모델 받기…" 단추가 있다.
  - 받기 화면(egui 창 하나, 모달): 모델 이름·크기·출처 링크·라이선스 링크(브라우저로)·"refdesk 에 포함되지 않은 제3자 모델이며 받으면 그 약관에 동의하는 것"·모델 폴더와 남은 공간, "동의하고 받기"/"취소". 이미 있으면 "이미 받았습니다"와 "폴더 열기"/"닫기", 받다 만 것이 있으면 "이어서 받습니다(N GB 받음)". 받는 중에 다시 열면 진행을 보인다.
  - 받는 동안: 상태 표시줄에 "번역 모델 받는 중 37% · 0.9 / 2.5 GB" 와 "멈추기", 확인 중이면 "받은 파일 확인 중…". 창은 닫아도 받기는 계속된다. 앱이 끝나면 취소(`.part` 는 남는다).
  - 끝나면: 알림 "번역 모델을 받았습니다", 모델 목록을 다시 읽고, 번역 모드가 켜져 있고 모델이 없어 실패한 상태였으면 모델 올리기를 다시 시작한다. 실패는 알림에 이유(연결이면 "다시 받으면 이어서 받습니다").
  - 시험을 위해 `DownloadEnv` 를 `AppState` 에 둔다(기본 `HttpFetch`, 테스트는 가짜).
  - **구현에서 정한 것(WP-107)**: 상태는 `AppState.translate.download: ModelDownloadApp`(`open`, `env: Option<DownloadEnv>` — `None` 이면 받기를 시작할 때 기본값을 만든다,
    `model`(목록의 기본), `facts: FolderFacts { dir, installed, free }`(화면을 열 때와 받기가 끝날 때 읽는다), `last_error`,
    `finished_here`(받기가 끝난 뒤 화면을 닫기 전까지 "받았습니다. 바로 번역에 씁니다" — "이미 받았습니다"는 열 때 이미 있던 경우만),
    `stopping`(멈추기를 눌렀는데 스레드가 연결·읽기에 막혀 아직 끝나지 않음: 화면과 상태 표시줄에 "멈추는 중…", 멈추기 단추는 꺼진다)). 액션은 `Action::ModelDownload(DownloadAction)`:
    `Show`·`Close`·`Start`·`Stop`·`OpenFolder`·`OpenLink(&'static str)`. 모델 폴더는 `[translate] models_dir`, 없으면 `Paths::models_dir()`(`paths` 가 없으면 받기를 시작할 수 없다).
  - 화면은 `egui::Modal`(정보 창과 같은 방식)이고 주 창(창 0)에 그린다. Esc·바깥 누르기·"취소"/"닫기"는 닫기만 한다. 남은 공간이 모자란 줄 알면 경고를 보이고 "동의하고 받기"를 끈다.
    지난 받기의 실패 이유를 다음 받기까지 화면에 보인다(사용자가 멈춘 `Cancelled` 는 경고색이 아닌 보통 색). `Busy` 는 "다른 refdesk 창이 이 모델을 받고 있습니다". 링크와 "폴더 열기"는 도움말 메뉴의 웹 주소 여는 함수(`views::help::open_path` → `HelpApp.opener`)로 연다.
    내장 엔진 없는 빌드에서도 `--install-model` 로는 화면이 열리고, "이 실행 파일에는 내장 번역 엔진이 없어…" 를 덧붙인다(메뉴·팔레트·팝업 단추는 숨긴다).
  - 명령 `view.translate_model_download`(`commands::MODEL_DOWNLOAD_COMMAND`)은 명령 표의 보기 줄이지만 메뉴 막대는 보기 메뉴에 바로 그리지 않고 "번역 모델" 하위 메뉴의 끝
    (`ModelRow::Download`, 구분선 뒤 — "목록 새로 고침" 아래)에 그린다. `commands::hidden(id)` 가 내장 엔진 없는 빌드에서 참이고 메뉴 막대와 팔레트(`palette::command_items`)가 거른다.
  - 상태 표시줄: 진행 글(누르면 받기 화면)·돌아가는 표시·"멈추기"를 막대의 오른쪽 절반에, 프로젝트 가져오기 띠가 있으면 왼쪽 절반에 오른쪽 맞춤으로 그린다.
    상태 알림이 떠 있는 몇 초 동안은 그리지 않는다(같은 자리). 받기 알림은 8초.
  - 끝났을 때(`translate::model_installed`): 모델 목록을 다시 묻는다. 모델이 올라와 있거나 올라가는 중이 아니면 백엔드를 다시 만든다(내장 엔진은 만들 때 파일을 찾는다).
    올리기가 실패해 있었고 번역 모드나 백그라운드 번역이 모델을 원하면 다시 올린다. `AlreadyInstalled` 로 끝나도 같다.
  - 번역 팝업의 "모델 받기…": 실패가 `ModelMissing`(내장 엔진)이거나 `Fallback { local: ModelMissing }` 이고 엔진이 있는 빌드일 때. 팝업은 큐 없이 그려지므로 누르면
    팝업을 닫고(포인터가 그 위에 있으면 모달 위에 그려져 단추를 가렸다) `TranslateView.download_requested` 를 세우며, 다음 `update` 가 액션을 낸다. 대체 실패 문구의 `{install}` 은 "보기 ▸ 번역 모델 ▸ 모델 받기…" 이고, 로컬 오류가 `NotBuilt` 면 비운다.

### 5.13 키를 가져가는 모드

- `AppState.key_grab: Option<KeyGrab>` 이 서 있는 동안 단축키 표는 아무 키도 가져가지 않는다(명령 팔레트가 열려 있을 때와 같다). 다음 키 입력을 기다리는 기능이 쓴다: 마크의 글자(`SetMark`, `GoToMark`), 링크 힌트의 글자(`LinkHints`). 세운 기능이 키를 직접 읽고, 끝나면(Esc 포함) 반드시 내린다. 탭이 닫히거나 포커스가 다른 탭으로 가도 내린다.

### 5.15 표시: 책갈피, 마크, 하이라이트 (WP-74)

- 저장은 core 의 `store/annotations.rs`(`state_dir/annotations.json`): 문서별 기록을 `DocStateDb` 와 같은 규칙(경로 또는 내용 지문, 최근 것 우선)으로 찾고, 파일이 옮겨지면 지문으로 따라가 경로를 고친다. 하이라이트는 쪽마다 조각 하나, 같은 `group` 으로 묶인다. 원본 PDF 는 건드리지 않는다.
- app: `panels/marks.rs`(동작 `Action::Marks(MarksAction)`, 사이드바 "표시" 보기, 바뀐 뒤 2초 묶어 저장 — §5.16)와 `views/highlights.rs`(칠하기, 포인터 아래 찾기, 우클릭 메뉴). 하이라이트는 쪽 그림 위, 선택·검색 강조 아래에 칠한다.
- 마크의 글자는 `key_grab`(§5.13)이 서 있는 동안 `views/highlights.rs::handle_keys` 가 뷰를 그릴 때 읽는다. 시간 초과·탭 닫힘·포커스 이동으로 인한 취소는 `marks::tick` 이 한다.

### 5.16 백그라운드 작업과 지연 저장 (WP-110, WP-111)

app 이 스레드를 띄워 일을 시키고 결과를 나중 프레임에 받는 곳, 그리고 바뀐 것을 조금 뒤에 파일로 쓰는 곳은 각자 짜지 않고 아래 둘을 쓴다.

**백그라운드 작업** — `crates/app/src/task.rs`. UI 스레드가 한 번 시키고 결과를 한 번 받는 일에 쓴다.

```rust
pub struct Background<T> { /* … */ }
pub enum Poll<T> { Running, Done(T), Gone }
impl<T: Send + 'static> Background<T> {
    /// `name` 이라는 스레드에서 `work` 를 돌린다. 끝나면 결과를 놓고, 그다음에 `ctx.request_repaint()` 를 부른다(§8).
    pub fn spawn(name: &str, ctx: &egui::Context, work: impl FnOnce() -> T + Send + 'static) -> Background<T>;
    pub fn poll(&mut self) -> Poll<T>;   // 블록하지 않는다. `Done` 은 한 번만 나온다
    pub fn start_error(&self) -> Option<&io::Error>;   // 스레드를 띄우지 못했으면 그 이유
    pub fn join(self) -> Option<T>;      // 끝날 때까지 기다린다. 앱을 끝낼 때만 쓴다(R-1)
}
/// 끝난 작업들의 결과를 시킨 순서대로 꺼내고, 끝난 작업(`Gone` 포함)을 목록에서 뺀다.
pub fn take_finished<T: Send + 'static>(tasks: &mut Vec<Background<T>>) -> Vec<T>;
```

- `Gone` 은 결과가 오지 않는다는 뜻이다: 스레드를 띄우지 못했거나, `work` 가 패닉했거나, 결과를 이미 꺼냈다. 어느 경우에도 `Running` 이 끝없이 이어지지 않는다.
  띄우지 못한 것을 사용자에게 알리는 곳은 `start_error` 로 구별한다.
- 결과는 작업을 시킨 쪽이 `Background` 를 가지고 있다가 프레임마다 `poll` 해서 받는다. 여러 개가 함께 돌 수 있으면 `Vec` 에 두고 `take_finished` 로 받는다.
  결과를 콜백이나 따로 만든 채널·슬롯으로 전하지 않는다. 앱의 다른 것을 바꾸는 일(클립보드, 알림, 액션)은 결과를 받은 UI 스레드가 한다.
- 값을 버려도(drop) 블록하지 않는다. 스레드는 끝까지 돌고 결과는 버려진다.
- 스레드 이름은 호출하는 곳이 정한다. 있던 이름은 그대로 둔다([OVERVIEW.md](OVERVIEW.md) 2절의 표와 디버깅에 쓰인다).
- 쓰지 않는 곳: 오래 도는 스레드(작업 폴더 감시, 전원 감시), core 가 가진 스레드(문서 작업자, 찾기·비교·번역 작업, IPC 수신),
  캡처의 스레드(찍기 `capture`, 저장 줄 `capture-save`, `wl-copy` 의 표준 입력에 쓰는 스레드). 이들은 요청과 결과를 여러 번 주고받는 자기 규약이 있다.
  캡처 하나는 결과를 둘 낸다: 찍은 것(`Captured`)과 저장한 것(`Saved`). 저장은 찍은 스레드가 줄에 넣고 탭이 닫혀도 이루어지며, 두 결과의 순서는
  한 inbox 가 지킨다. 결과가 없는 스레드(옛 번역 백엔드를 버리는 `refdesk-translate-drop`)도 쓰지 않는다.

**지연 저장** — 판단은 core 의 `crates/core/src/store/save_timer.rs`(R-10), 쓰기는 app 의 `crates/app/src/persist.rs`.

```rust
// core: 언제 쓸지. 시각은 호출자가 넘기는 초(단조 증가하면 된다).
pub enum SaveStep { Idle, Wait(Duration), Write }
impl SaveTimer {
    pub fn new(delay: Duration) -> SaveTimer;
    /// `dirty`: 디스크의 것과 다르다. `changed`: 지난 호출 뒤에 또 바뀌었다(지연을 처음부터 다시 잰다).
    /// 쓰는 동안은 언제나 `Idle` 이다.
    pub fn step(&mut self, dirty: bool, changed: bool, now: f64) -> SaveStep;
    pub fn write_started(&mut self);
    pub fn write_finished(&mut self, ok: bool, now: f64);
}

// app: 저장소가 자기 내용을 알려 주는 방법. 쓰는 순서와 다시 쓰기는 `DelayedSave` 만 안다.
pub type FileBytes = (PathBuf, Vec<u8>);
pub trait Store {
    type Revision: Clone + PartialEq;                          // 내용 하나를 가리키는 값
    fn revision(&self) -> Self::Revision;
    fn dirty(&self) -> bool;                                   // 마지막으로 저장된 것과 다르다
    fn files(&mut self) -> io::Result<Vec<FileBytes>>;         // 한 묶음으로 쓸 파일들
    fn mark_saved(&mut self, revision: Self::Revision);        // 이 내용이 디스크에 있다
}
pub type WriteFn = Arc<dyn Fn(&Path, &[u8]) -> io::Result<()> + Send + Sync>;   // 기본은 `atomic_write`. 테스트가 바꿔 끼운다
impl<R: Clone + PartialEq> DelayedSave<R> {
    pub fn new(thread: &'static str, delay: Duration) -> DelayedSave<R>;
    /// 프레임마다 한 번, `logic()` 에서. 끝난 쓰기를 거두고, 때가 되면 쓰기를 띄우고, 기다릴 것이 있으면 그때의 프레임을 요청한다.
    pub fn tick(&mut self, store: &mut impl Store<Revision = R>, ctx: &egui::Context, now: f64) -> SaveStep;
    /// 앱을 끝낼 때(규칙 6). 모두 디스크에 있으면 true.
    pub fn save_now(&mut self, store: &mut impl Store<Revision = R>) -> bool;
}
```

| 저장소 | `DelayedSave` 가 있는 곳 | 스레드 이름 | `Revision` |
|---|---|---|---|
| `session.json` + `documents.json` | `session::Saver` | `refdesk-session-save` | 그때의 `Session` 과 `doc_db` 가 바뀐 횟수 |
| `annotations.json` | `MarksApp.saver` | `refdesk-marks-save` | `MarksApp.version` |
| `translations.json` | `TranslateApp.saver` | `refdesk-translations-save` | `TranslationCache::revision()` |

대상은 위 표의 세 저장소다. 지연 시간은 저장소마다 다르다(세션과 표시 2초, 번역 기억 5초).
셋 다 아래 규칙을 똑같이 따른다.

1. 마지막 변경에서 지연 시간이 지나면 쓴다. 이어진 변경은 한 번으로 묶인다.
2. 바이트는 UI 스레드에서 만들고, 파일은 `Background` 스레드에서 `atomic_write` 로 쓴다(R-8). UI 스레드는 앱을 끝낼 때 말고는 이 파일들을 쓰지 않는다(R-1).
3. 저장소 하나에 쓰기는 한 번에 하나다. 쓰는 동안 또 바뀌면 그 쓰기가 끝난 뒤에 지연을 거쳐 다시 쓴다. 옛 내용이 새 내용보다 나중에 디스크에 내려가지 않는다.
4. "저장됨"은 쓰기가 **성공한 뒤에**, 그 쓰기를 시작할 때의 내용에 대해서만 표시한다. 쓰는 동안 생긴 변경은 여전히 바뀐 것이다.
   한 묶음의 파일은 하나라도 실패하면 모두 실패다. 실패한 뒤에는 디스크에 무엇이 있는지 모르므로, 내용이 마지막으로 저장된 것과 같아져도 다시 쓴다.
5. 쓰기가 실패하면(바이트를 만들지 못했거나 스레드를 띄우지 못한 것도 실패다) 로그를 남기고 지연 시간 뒤에 다시 쓴다. 실패가 이어지면 그 간격으로 되풀이한다(쉬지 않고 도는 일은 없다).
6. 앱을 끝낼 때(`on_exit`)는 돌고 있는 쓰기를 기다린 뒤, 디스크와 다른 것(아직 안 쓴 변경, 실패한 쓰기)이 있으면 그 자리에서 쓴다.
7. 저장할 곳이 없으면(`state.paths` 가 없다) 아무것도 쓰지 않는다.
8. 쓰기가 끝난 것은 `Background` 가 다시 그리기를 요청해서 안다. 끝났는지 보려고 짧은 간격으로 프레임을 돌리지 않는다.

`prefs.json` 과 `search_history.json` 은 사용자가 한 번 고를 때마다 바로 쓰는 작은 파일이라 지연 저장의 대상이 아니다.
`prefs.json` 을 쓰는 코드는 `persist::save_prefs` 하나다. 미리 번역의 저장은 core 의 작업이 스스로 한다(§4.16).

### 5.14 뷰 위의 도구 (WP-33)

- `overlays/region_zoom.rs`: 영역 확대(Z)와 가운데 버튼 끌기. 확대하기 전의 배율 방식과 자리를 뷰 상태에 기억하고 "이전 배율로"(Shift+Z)가 되돌린다. 히스토리는 배율을 되돌리지 않는다.
- `overlays/link_hints.rs`: 키보드 링크 힌트(F, Shift+F). `key_grab` 을 `LinkHints` 로 세우고, `dispatch_queued` 끝의 `settle` 이 끝난 모드를 내린다(탭 닫힘, 포커스 이동, 2초 경과 포함).
- `overlays/pinned_preview.rs`: 고정한 링크 미리보기. 탭마다 최대 4개, 위치와 크기는 뷰 영역에 대한 비율, 세션에는 저장하지 않는다. 상태는 `views/links.rs` 의 `LinkState` 에 있다.
- 쪽 색(WP-19): 색은 문서 핸들에 실린다(`set_page_colors`). 렌더 결과에 어떤 색으로 그렸는지가 들어 있어 캐시가 섞이지 않는다. 화면 캡처는 언제나 원래 색.

### 5.8 세션

`session.rs` 가 `AppState` → `Session` 변환과 그 반대를 맡는다. 구조나 위치가 바뀌면 2초 뒤 저장(연속 변경은 한 번으로), 종료 시 즉시 저장. 쓰는 방법은 §5.16 의 지연 저장을 따른다.
열린 문서의 자리는 저장할 때(와 탭·창을 닫을 때) `doc_db` 에 적는다(`record_open_documents`). 기록이 정말 달라졌을 때만 바뀐 것으로 친다.
복원 시 파일이 없는 탭은 지우지 않고 오류 상태의 탭으로 만든다(SES-6).

### 5.9 목차 패널 (WP-31)

`panels/toc.rs`. 창마다 왼쪽 옆 패널(`WindowState.toc_open`, `toc_width`), 내용은 그 창에서 포커스된 탭의 `Outline`.

- 탭마다 `PdfTab.toc: TocState`(필터 글, 접힌 항목, 저장하지 않음). 접힌 항목은 색인 집합이고, 세션 저장용으로는
  제목 경로 `Vec<Vec<String>>` 로 내보내고 되읽는다(`TocState::collapsed_paths` / `set_collapsed_paths`, `DocRecord.toc_collapsed` 의 형태).
  같은 부모 아래 같은 제목의 형제는 경로 마디 끝에 NUL 을 앞선 형제 수만큼 붙여 구별한다. 문서에 없는 경로는 되읽을 때 무시한다.
  되읽은 경로는 목차가 처음 그려질 때 적용된다. 문서 세대가 바뀌면 접힘 상태는 처음(최상위만)으로 돌아간다.
- 보이는 줄 계산(`visible_rows`), 필터(`filtered_rows`, 일치 구간 포함), 현재 절(`TocState::prepare`), 스크롤 판단(`scroll_target`)은 egui 없는 순수 함수다.
- 현재 절은 `anchor` 가 아니라 뷰포트 높이의 1/4 아래 지점(`reading_location`)으로 `Outline::current` 를 구한다.
  현재 절이 **바뀐 프레임에만** 그 경로를 펼치고(필터 중에는 펼치지 않음), 포인터가 패널 밖일 때만 그 줄로 스크롤한다.
- 목차 항목을 눌러 가는 곳의 x 는 0 으로 둔다(제목 목적지의 x 는 쪽 여백이라, 확대한 뷰가 옆으로 밀리지 않게).
- `Navigate` 는 `Here`(히스토리에 `jump`), `NewTab`(= `DuplicateTab` 후 이동), `SplitSide`(= 오른쪽 `SplitTab` 후 이동)다. 쪽 번호는 문서 쪽수로 줄인다.

## 6. M0 에서 확정될 것

아래는 창을 띄워 봐야 정해진다. 그 전까지 관련 코드는 `windows/` 안에 가둔다.

| 항목 | 지금의 가정 | 확정 후 영향 범위 |
|---|---|---|
| 끌어서 다른 창에 결합(WIN-3) | 놓은 직후 포인터가 들어온 창을 대상으로 판정 | `windows/transfer.rs` |
| 주 창을 닫을 때(WIN-5) | 주 창을 닫으면 저장 후 전체 종료 | `windows/mod.rs`, `app.rs` |
| 텍스처가 모든 창에서 공유되는가 | 공유된다(egui 컨텍스트가 하나) | 아니라면 `views/textures.rs` 를 창별로 |
| `logic()` 과 자식 창의 호출 순서 | 프레임마다 `logic` → `ui`, 자식 창은 `ui` 안에서 | §5.2 의 흐름 |
| 한글 입력 | 텍스트 칸에서 fcitx5 조합이 된다 | 안 되면 검색 입력 방식 재검토 |
| 이미지 클립보드 | `ctx.copy_image` 로 복사한 이미지가 다른 앱에 붙는다 | 안 되면 `overlays/capture.rs` 가 `wl-copy` 를 쓴다(WP-54 는 `wl-copy` 를 먼저 시도하는 순서로 구현) |

## 7. 오류와 로그

- 모듈마다 `thiserror` 오류 타입. core 의 공개 함수는 `Result` 를 돌려주거나, 실패할 수 없게 설계한다(`DocStateDb::load` 처럼).
- 사용자에게 보여야 하는 오류는 그 탭 안에(문서 오류) 또는 창 아래 알림으로(저장 실패 등) 표시한다.
- `log` 로 기록한다. 열기·렌더·검색·비교의 소요 시간은 `debug` 로 남긴다(SPEC 원칙 2: 최적화는 나중이지만 퇴행은 알아챌 수 있게).

## 8. 테스트 규약

- core: 모듈 옆 단위 테스트 + `crates/core/tests/` 통합 테스트. PDF 가 필요하면 `testutil::PdfBuilder`.
- 한 파일의 테스트 모듈(`#[cfg(test)] mod …`, 테스트용 도우미 모듈 `fake`·`test_support` 포함)이 합쳐서 200줄을 넘으면
  모두 옆 파일로 뺀다. `foo.rs` 와 `foo/mod.rs` 의 `mod tests` 는 `foo/tests.rs`, `main.rs` 의 것은 `src/<모듈 이름>.rs` 다.
  원래 파일에는 `#[cfg(test)] mod tests;` 만 남는다. 200줄 이하면 그 파일 안에 둔다. 모듈 경로는 같으므로
  `use super::*` 와 다른 모듈에서 부르는 경로(`views::test_support::…`)는 그대로다.
- app: `dispatch` 와 상태 변환은 창 없이 테스트. 위젯은 `egui_kittest` 로 상호작용과 화면을 검증.
- 테스트는 창을 띄우지 않고, 네트워크와 사용자 홈 디렉터리를 건드리지 않는다(경로는 임시 디렉터리로 주입).
- 버그를 고칠 때는 그 버그를 재현하는 테스트를 먼저 넣는다.
- 테스트는 Linux 와 Windows 에서 모두 돈다(§9). 경로는 임시 디렉터리에서 `join` 으로 만든다(`"/x/state"` 같은 글자 그대로의 경로는
  Windows 에서 절대 경로가 아니다). 한쪽에서만 뜻이 있는 테스트(실행 비트, 셸 스크립트, 이름 있는 파이프)는 `#[cfg(unix)]`·`#[cfg(windows)]` 로 가르고,
  `platform` 의 판단 로직(위험한 형식, 이름 규칙, 경로 키)은 운영체제와 상관없이 돌 수 있게 순수 함수로 만들어 양쪽 규칙을 다 테스트한다.

**일하는 스레드를 기다리는 테스트**(WP-108). 창 없는 테스트는 sleep 이나 늘린 제한 시간으로 기다리지 않고, 앱이 요청한 다시 그리기마다
프레임을 하나 돌리고 조건을 본다(`views::test_support::Repaints` 의 `wait_one`·`wait_until`, 각 셸의 `frames_until`·`until`).

- `Repaints` 는 eframe 이 다음 프레임을 돌릴 때에만 깨운다. 지금 그리라는 요청은 바로 깨우고, `request_repaint_after`(알림 타이머,
  입력 지연, 폴링)는 그 시간이 실제로 지난 뒤에 깨운다. 두 패스 전에 한 요청은 eframe 처럼 버린다(`run.rs` 의 `RequestRepaint`).
  그래서 결과를 놓고도 다시 그리기를 요청하지 않는 작업자는, 앱의 다른 타이머가 실제 앱도 깨웠을 경우가 아니면 테스트에서 시간 초과로 드러난다.
  나중 요청을 지금 요청처럼 받으면 기다리는 동안 프레임이 쉬지 않고 돌고, 프레임마다 가는 테스트 시계가 앱의 타이머를 다 써 버린다 —
  Windows 러너에서 캡처 저장 알림(6초)이 테스트 시계로 몇십 ms 만에 사라져 "timed out waiting for the save" 로 실패한 원인이다.
- 테스트 시계(`RawInput::time`)는 테스트가 직접 옮긴다(`time += …`, `pass_input_delay`). 프레임 수로 시간을 흘려보내지 않는다.
- 작업자는 결과를 먼저 놓고(inbox, 스냅숏) 그다음 다시 그리기를 요청한다. egui 는 다음 패스 전의 두 번째 요청을 콜백 없이 합치지만
  그 패스 시작에 다시 알리고(`outstanding`), eframe 은 한 패스 늦은 요청까지 받으므로 이 순서면 깨우기를 잃지 않는다.
  이 계약은 `views::test_support` 의 테스트가 고정한다.
- 작업 스레드와 겨루지 않는다. 프레임 사이에 지나가 버릴 수 있는 잠깐의 상태(예: "작업이 b.pdf 에 있다")를 기다리려면 가짜 백엔드로
  작업을 그 상태에 붙잡아 둔다(`fake::Log` 의 `manual`, 필요한 만큼만 `feed`). 일시정지처럼 프레임에서 작업에 전해지는 것은 작업을
  풀어 주기 전에 프레임을 한 번 돌려 전한다.
- 불안정이 의심되면 부하를 주고 반복한다: 코어 수의 두 배쯤 되는 바쁜 프로세스를 띄우고 테스트 바이너리를 여러 번(다른
  `--test-threads` 로도) 돌린다. 원인을 찾으려고 넣은 지연·로그는 고친 뒤 뺀다. 벽시계로 재는 시간 예산 테스트(`panels::toc`·`overlays::palette` 의
  "cheap"·"quickly")는 이런 과부하에서 실패할 수 있다(평소 부하·CI 에서는 실패한 적 없음).

## 9. Windows 빌드와 확인

**도구**(가상 머신과 GitHub 러너 같음): Visual Studio 2022 빌드 도구(MSVC, MSBuild — `mupdf-sys` 가 MuPDF 를 `msbuild` 로 빌드한다),
Rust 1.95 `x86_64-pc-windows-msvc`, Git, 내장 엔진용 CMake·LLVM(`LIBCLANG_PATH`, bindgen)·Vulkan SDK(`VULKAN_SDK`), 설치 프로그램용 Inno Setup 6.
MSBuild 의 경로 길이 제한 때문에 빌드 폴더는 짧게 둔다(`CARGO_TARGET_DIR=C:\t`, GitHub 러너의 CI 는 `D:\t`).

**CI**(`.github/workflows/ci.yml`): `windows-latest` 작업(WP-100) — Linux 와 같은 게이트(fmt, clippy `--features embedded -D warnings`,
test `--features embedded`)를 `LIBCLANG_PATH`(러너의 LLVM), `MUPDF_MSVC_PLATFORM_TOOLSET=v143`(러너는 Visual Studio 2026 이라
mupdf-sys 가 v142 를 고른다), cargo 캐시로 돈다. 빌드 폴더는 체크아웃(`D:\a\refdesk\refdesk`)에서 `..\..\..\t`, 즉 `D:\t` 를 단계에서 정하고
rust-cache 에도 같은 상대 경로(`workspaces: '. -> ../../../t'`)로 준다 — rust-cache 는 대상 폴더를 절대 경로여도 작업 공간 뒤에 붙여,
`C:\t` 로 적었던 동안(0.5.1 까지)은 빌드 폴더가 캐시되지 않아 Windows 게이트가 매번 MuPDF·llama.cpp 부터 빌드했다(약 50분).
캐시는 main 의 실행만 저장하고 PR 은 main 의 것을 받는다(저장소의 10GB 를 PR 캐시가 밀어내지 않게). CI 는 디버그 정보를 끈다
(`CARGO_PROFILE_DEV_DEBUG=0`: 링크 시간과 캐시 크기). main 의 실행은 새 push 가 와도 취소하지 않는다(릴리스가 그 결과를 기다린다). `build-windows-vulkan` 작업(WP-104) — 러너에 Vulkan SDK 가 없어 llama.cpp 의 릴리스 워크플로처럼 LunarG 설치 프로그램을 무인으로 돌리고(`VULKAN_SDK`),
`CMAKE_GENERATOR=Ninja`(러너 이미지의 Ninja)로 `cargo build -p refdesk --features embedded-vulkan` 만 한다(GPU 가 없어 테스트는 게이트의 `embedded` 로 충분).
끝에 `dumpbin /dependents` 로 `vulkan-1.dll` 이 지연 로드인지 확인한다. 게이트와 따로 돌아 90분 제한을 나눠 쓰지 않는다. 릴리스 워크플로는 Windows 묶음(설치 프로그램 exe, zip)을 만들어 같은 릴리스에 붙인다(§9.1).
서드파티 고지는 대상마다 의존성이 달라(`windows-sys`, `dwrote` …) 대상마다 따로 만든다(§9.1).

**로컬 가상 머신**: VirtualBox 의 `refdesk-win11`(Windows 11 Pro 25H2 한국어, CPU 8, 메모리 16GB, GPU 없음). 이 머신에서
`127.0.0.1:2222` 의 SSH 로 들어간다. `scripts/win-vm.sh` 가 감싼다:

- `sync` — 지금 작업 트리(git 이 아는 파일 + 바뀐 것)를 가상 머신의 `C:\src\refdesk` 로 보낸다. 빌드 폴더 `C:\t` 를 여러 worktree 가
  같이 쓰므로 파일 시각은 보낸 시각이다(`tar -m`). 원래 시각이면 cargo 가 다른 worktree 의 빌드를 그대로 쓴다
- `check` — `sync` 뒤 가상 머신에서 게이트(fmt, clippy, 전체 테스트, `--features embedded`).
  테스트의 임시 폴더는 GitHub 러너(`C:\Users\RUNNER~1\…`)처럼 8.3 짧은 이름으로 준다(`C:\src\refdesk-temp` 를 `REFDES~1` 같은 이름으로).
  그래서 임시 경로와 refdesk 가 가진 경로(`canonical` 이 긴 이름으로 바꾼다)를 그대로 비교하는 테스트는 CI 에서처럼 여기서도 실패한다
- `build [cargo 인자]` — `sync` 뒤 `cargo build -p refdesk`
- `run <인자>` — 로그인된 데스크톱 세션에서 `C:\t\debug\refdesk.exe` 를 새 자료 폴더로 띄운다(SSH 세션의 프로세스는 화면에
  보이지 않으므로 예약 작업으로 띄운다). `stop` 은 끝낸다
- `shot <파일.png>` — 호스트에서 `VBoxManage controlvm … screenshotpng` 로 가상 머신 화면 전체를 찍는다(대화상자·메뉴 포함)
- `type <글>`, `key <조합>…` — VirtualBox 로 글자·키를 보낸다
- `desktop '<PowerShell>'` — 데스크톱 세션에서 PowerShell 을 돌려 결과를 받는다(UI Automation 으로 메뉴·단추 누르기, 설치 확인)
- `ssh ['<PowerShell>']` — SSH 의 PowerShell. 이 세션은 관리자 권한으로 높여진 토큰이라 설치·제거 확인은 `desktop` 으로 한다
- `hold <명령>…` — 가상 머신 잠금을 쥔 채 명령을 돌린다. 잠금은 `win-vm.sh` 호출 하나 동안만 가고 `ssh` 는 잠그지 않으므로,
  `sync` 뒤 `ssh` 로 빌드하는 것처럼 여러 단계를 이을 때는 `hold` 안에서 한다(그 안의 `win-vm.sh` 는 잠금을 다시 잡지 않는다).
  다른 사용자의 `sync` 는 `C:\src\refdesk` 를 지우고 다시 만든다

가상 머신의 소프트웨어 렌더러에서는 속도를 판단하지 않는다. Vulkan GPU 경로는 실제 Windows PC 에서 확인한다(SPEC §10 R10).

### 9.1 Windows 배포 (WP-105, PORT-2)

GitHub Releases 에 Linux 묶음과 함께 `refdesk-<버전>-x86_64-windows-setup.exe`(Inno Setup 6)와
`refdesk-<버전>-x86_64-windows.zip` 을 올린다. 둘 다 `scripts/package-windows.ps1` 이 만든다(Windows PowerShell 5.1, ASCII).

**묶음 만들기**(`scripts/package-windows.ps1 [-Features embedded-vulkan] [-NoBuild]`):

1. 도구를 찾고 없는 것을 모두 적어 멈춘다: cargo, vswhere 로 찾은 Visual Studio(C++ 도구), 그 안의 `dumpbin.exe`, 재배포 폴더
   `VC\Redist\MSVC\<가장 새 버전>\x64\Microsoft.VC14x.CRT`, `LIBCLANG_PATH`(없으면 `C:\Program Files\LLVM\bin`), CMake·Ninja(없으면
   Visual Studio 에 든 것), Vulkan 기능이면 `VULKAN_SDK`, Inno Setup 6 의 `ISCC.exe`(Program Files (x86)·Program Files·
   `%LOCALAPPDATA%\Programs`·`PATH`), `SOURCE_DATE_EPOCH` 가 없으면 git. `MUPDF_MSVC_PLATFORM_TOOLSET` 은 없으면 `v143`,
   `CMAKE_GENERATOR` 는 없으면 `Ninja`(다른 값이면 멈춘다).
2. `cargo build --release --locked -p refdesk --features embedded-vulkan`.
3. `dumpbin /dependents`: `vulkan-1.dll` 은 지연 로드 쪽에만 있어야 한다. 가져오는 DLL 마다 재배포 폴더에 있으면 묶음에 넣고
   (그 DLL 이 가져오는 것도 같은 규칙으로), `api-ms-win-*`·System32 에 있는 것은 Windows 의 것, 그 밖은 멈춘다.
   지금 들어가는 것: `msvcp140.dll`, `vcruntime140.dll`, `vcruntime140_1.dll`. 정적 런타임은 쓰지 않는다(mupdf-sys 의 MSBuild 가 `/MD`).
4. 폴더 `refdesk-<버전>\`: `refdesk.exe`, 위 DLL, `LICENSE.txt`, `THIRD-PARTY-NOTICES.md`
   (= 저장소의 `THIRD-PARTY-NOTICES-windows.md`), `README.txt`(`packaging/windows/README.txt`, 영어·한국어, `@VERSION@` 을 바꾼다).
   글 파일은 git 이 어떻게 꺼냈든 CRLF·UTF-8(BOM 없음)로 쓴다. 모든 파일 시각은 `SOURCE_DATE_EPOCH`(기본: 마지막 커밋 시각).
   묶은 `refdesk.exe --version` 이 `refdesk <버전>` 인지 본다.
5. zip: .NET 의 `ZipArchive` 로 `refdesk-<버전>/` 폴더 항목과 파일을 이름 순(서수)으로, 시각은 `SOURCE_DATE_EPOCH`(UTC 로 적힌다).
   같은 실행 파일이면 같은 바이트다(가상 머신에서 두 번 만들어 확인. 설치 프로그램도 같았다). .NET 버전이 다르면(PowerShell 7) deflate 결과가
   다를 수 있어 워크플로도 Windows PowerShell 5.1 로 돌린다.
6. `ISCC.exe /DAppVersion=… /DStageDir=… /DOutputDir=dist packaging\windows\refdesk.iss`.
7. `dist\SHA256SUMS`: Linux 의 `sha256sum` 형식(소문자 16진, 공백 둘, LF).

**설치 프로그램**(`packaging/windows/refdesk.iss`, UTF-8 BOM):

| 항목 | 값 |
|---|---|
| 권한·위치 | `PrivilegesRequired=lowest`, `{autopf}\refdesk` = `%LOCALAPPDATA%\Programs\refdesk`. x64 만, Windows 10 이상 |
| AppId | `{0D719C2E-3DD2-466F-B7FC-28C0AB055060}`(바꾸지 않는다). 제거 항목 `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{AppId}_is1` |
| 언어 | 영어, 한국어(Inno 의 `Languages\Korean.isl`. 없으면 컴파일을 멈춘다). Windows 표시 언어로 고르고 처음에 묻는다 |
| 시작 메뉴 | `refdesk\refdesk.lnk`(AppUserModelID `desafin.refdesk` = `app::platform::APP_USER_MODEL_ID`, 테스트가 비교), `refdesk\번역 모델 설치.lnk`·`Install the translation model.lnk`(`"{app}\refdesk.exe" --install-model` — 앱의 모델 받기 화면, WP-107). 받기 단축 아이콘은 자기 AppUserModelID `desafin.refdesk.installmodel` 을 쓴다: "모든 앱"(`shell:AppsFolder`)은 ID 마다 하나만 보여 같은 ID 면 빠졌다(VM 에서 확인, 2026-12-21). 뜬 창은 프로세스가 `desafin.refdesk` 를 정하므로 refdesk 작업 표시줄 단추에 묶인다(확인) |
| 마지막 화면 | "refdesk 실행"(기본 켜짐), "번역 모델 받기 (약 2.5GB, 인터넷 필요)"(기본 꺼짐, `--install-model`, `skipifsilent`). 모델 폴더 `{localappdata}\refdesk\models` 에 `*.gguf` 가 하나라도 있으면 보이지 않는다(`Check`, 파일 이름을 설치 스크립트에 적지 않는다). 둘 다 고르면 받기 줄만 돈다: `[Code]` 의 `NextButtonClick(wpFinished)` 이 마침을 누른 순간 둘 다 켜져 있으면 "refdesk 실행"을 끈다 — `refdesk --install-model` 이 세션과 받기 화면을 함께 연다(VM 에서 창·프로세스 하나 확인). 따로 둘을 띄우면 서로의 파이프를 못 볼 수 있었다. `Check: NoModelYet`(`FindFirst *.gguf`) — 모델이 있으면 줄이 숨고, `.lock`·`.part` 만 있으면 보인다(VM 에서 확인). 예전 판의 `{app}\install-model.ps1` 은 `[InstallDelete]` 로 지운다 |
| 바탕 화면 | 선택 작업, 기본 꺼짐 |
| ProgID | `HKCU\Software\Classes\refdesk.pdf`, `refdesk.markdown`: 이름(설치 언어의 "PDF 문서"/"Markdown 문서"), `DefaultIcon` `"…\refdesk.exe",0`, `shell\open\command` `"…\refdesk.exe" "%1"` |
| 연결 프로그램 | `HKCU\Software\Classes\.pdf\OpenWithProgids` 에 `refdesk.pdf`, `.md`·`.markdown` 에 `refdesk.markdown`(빈 REG_SZ — Inno 의 `ValueType: none` 은 값을 만들지 않는다) |
| Applications | `HKCU\Software\Classes\Applications\refdesk.exe`: `FriendlyAppName`, `DefaultIcon`, `shell\open\command`, `SupportedTypes`(.pdf .md .markdown) |
| 기본 앱 설정 | `HKCU\Software\refdesk\Capabilities`(+`FileAssociations`)와 `HKCU\Software\RegisteredApplications\refdesk` — 설정 ▸ 앱 ▸ 기본 앱에 refdesk 가 나온다 |
| App Paths | `HKCU\Software\Microsoft\Windows\CurrentVersion\App Paths\refdesk.exe`(Win+R, `start refdesk`) |
| 기본 앱 | 바꾸지 않는다(`UserChoice` 를 쓰지 않는다). `ChangesAssociations=yes` 로 탐색기에 알린다 |
| 실행 중인 refdesk | 설치·업데이트: `CloseApplications=force`(Restart Manager. winit 은 RM 의 종료 요청에 끝나지 않아 강제로 끝낸다. 세션은 바뀐 뒤 2초에 저장된다). 제거: Inno 제거 프로그램은 RM 이 없어 `[Code]` 의 `InitializeUninstall` 이 `{app}\refdesk.exe` 에서 뜬 프로세스만 PowerShell 로 끝낸다(무인이 아니면 먼저 묻고, 취소하면 제거하지 않는다) |
| 제거 | 설치한 파일·바로 가기·위 레지스트리 항목(비게 된 `.pdf`·`.md`·`.markdown` 키 포함). 사용자 자료(`%APPDATA%\refdesk`, `%LOCALAPPDATA%\refdesk`, 모델)는 남긴다 |
| 서명 | 하지 않는다(PORT-12). SmartScreen 안내는 README·사용 안내 |

**고지**: `scripts/third-party-notices.sh` 가 `THIRD-PARTY-NOTICES.md`(Linux, `--features embedded`, 바뀌지 않음)와
`THIRD-PARTY-NOTICES-windows.md`(`cargo tree --target x86_64-pc-windows-msvc --features embedded-vulkan`)를 만든다. Linux 에서 돌고
`--check` 는 둘 다 본다(CI·릴리스의 Linux 작업). Windows 판의 차이: Rust 크레이트 목록, freetype-sys 없음(글꼴은 DirectWrite),
MuPDF 의 Visual Studio 프로젝트가 함께 넣는 Tesseract·Leptonica(refdesk.exe 의 문자열로 확인. MuJS·Brotli·extract·zxing·zint 는 들어가지 않는다),
llama.cpp/ggml 과 Vulkan 헤더, Microsoft Visual C++ 런타임의 재배포 문구.

**릴리스 워크플로**(`.github/workflows/release.yml`): `build`(Linux, 고지 확인과 묶음. 산출물 이름 `refdesk-<버전>-linux`),
`ci-passed`(게이트를 다시 돌리지 않고 `scripts/wait-for-ci.sh` 로 태그된 커밋의 main CI 실행을 기다려 통과를 확인한다. 태그 push 에서만.
0.5.1 까지는 릴리스가 Linux·Windows 게이트를 캐시 없이 다시 돌려 65분 걸렸다), `build-windows`(ci.yml 의 `build-windows-vulkan` 과 같은 Vulkan SDK·Ninja·libclang,
`core.autocrlf false` 로 꺼내 Linux 와 같은 bash 스크립트로 버전·태그·CHANGELOG 확인, `scripts/package-windows.ps1` 을 Windows PowerShell 5.1 로,
산출물 `refdesk-<버전>-windows`). `publish` 는 셋이 다 끝나야 돌고, 산출물마다 `sha256sum -c` 한 뒤 모든 파일을 모아 하나의 `SHA256SUMS` 를
다시 만들어 올린다. `workflow_dispatch` 는 산출물만 남긴다. 러너의 도구는 runner-images 의 `Windows2025-VS2026-Readme.md`(20261207.335.1)를
근거로 했다: Visual Studio 2026(v143 14.44 도구, `VC.Redist.14.Latest`), Inno Setup 6.7.1, LLVM 20.1.8, CMake 4.5, Ninja 1.13.2.
