# refdesk 구조 개요

refdesk 가 어떻게 짜여 있는지 그림으로 보는 문서다. 처음 코드를 읽는 사람이 어디에 무엇이 있고 무엇이 무엇을
부르는지 잡는 데 쓴다. 지켜야 할 규칙(R-1 ~ R-12)과 모듈별 계약은 [ARCHITECTURE.md](ARCHITECTURE.md) 에 있고,
각 절 끝에 그 문서의 해당 절을 적었다.

1. [전체 구조](#1-전체-구조)
2. [스레드](#2-스레드)
3. [한 프레임](#3-한-프레임)
4. [문서를 열어 화면에 그리기까지](#4-문서를-열어-화면에-그리기까지)
5. [번역](#5-번역)
6. [저장](#6-저장)
7. [단일 인스턴스](#7-단일-인스턴스)
8. [운영체제 계층](#8-운영체제-계층)
9. [빌드와 릴리스](#9-빌드와-릴리스)

## 1. 전체 구조

크레이트는 둘이다. `refdesk-core` 는 판단과 작업을, `refdesk`(app) 는 화면과 입력을 맡는다.

![크레이트 둘과 그 모듈, 바깥 라이브러리](images/architecture/structure.svg)

파란 칸은 app 의 모듈, 초록 칸은 core 의 모듈이고, 점선 칸은 바깥 라이브러리와 운영체제다.
의존은 위에서 아래로만 간다. app 은 core 를 쓰고, core 는 app 을 모른다.

- **core 는 화면을 모른다.** egui·eframe·winit 에 의존하지 않는다(R-4). 히스토리 규칙, 배치 계산, 찾기, 비교 같은
  판단 로직은 core 에 두고 창 없이 단위 테스트한다(R-10). app 은 그리기와 입력 연결만 한다.
- **바깥 라이브러리는 한 곳에서만 닿는다.**

  | 닿는 것 | 닿는 곳 | 규칙 |
  |---|---|---|
  | MuPDF | `crates/core/src/engine/backend.rs` | R-2 |
  | egui_dock | `crates/app/src/windows/dock.rs` | R-3 |
  | 운영체제마다 다른 코드 | 두 크레이트의 `platform` 모듈 | R-11 |
  | 인터넷 주소 (번역 모델 받기) | `crates/core/src/models/http.rs` | R-12 |

- app 의 `platform` 도 운영체제에 닿는다(클립보드, 다른 프로그램 띄우기). 그림에는 core 쪽 선만 그렸다([8절](#8-운영체제-계층)).

자세히: ARCHITECTURE [§1](ARCHITECTURE.md#1-불변-규칙), [§2](ARCHITECTURE.md#2-작업-공간),
[§4](ARCHITECTURE.md#4-core--모듈과-계약), [§5](ARCHITECTURE.md#5-app--구조).

## 2. 스레드

UI 스레드는 MuPDF 를 부르지 않고, 아무것도 기다리지 않는다(R-1). 오래 걸리는 일은 모두 작업 스레드가 한다.

![UI 스레드와 작업 스레드가 요청과 결과를 주고받는 순서](images/architecture/threads.svg)

- 요청은 바로 돌아온다. 결과는 작업 스레드가 놓아 두고, UI 스레드가 다음 프레임에 꺼낸다.
- 작업 스레드는 **결과를 먼저 놓고 그다음에** 다시 그리기를 요청한다. 순서가 바뀌면 깨어난 프레임이 빈손으로 돌아간다.
- UI 스레드가 한 번 시키고 결과를 한 번 받는 일(파일 선택기, 글 복사, 파일 지문 등)은 모두 `crates/app/src/task.rs` 의 `Background` 가 이 순서로 한다.

| 스레드 (이름) | 수 | 하는 일 |
|---|---|---|
| 문서 작업자 (`refdesk-document`) | 열린 문서마다 하나 | MuPDF 문서를 가진다. 쪽 그리기, 글과 링크 뽑기 |
| 찾기 (`refdesk-search`), 비교 (`refdesk-diff`) | 작업마다 | 문서 작업자에게서 쪽의 글을 받아(기다린다) 찾고 비교한다 |
| 번역 (`refdesk-translate`), 미리 번역 (`refdesk-pretranslate`) | 작업마다 | 번역 백엔드에 글을 보내고 조각을 받는다 |
| 내장 엔진 (`refdesk-llama`) | 하나 | 번역 모델을 메모리에 올려 두고 추론한다 |
| IPC 수신 (`ipc-listener`) | 하나 | 나중에 실행한 refdesk 의 요청을 받는다 |
| 폴더 훑기와 감시 (`refdesk-workspace-scan`, `-watch`) | 작업 폴더가 열려 있는 동안 | 탐색기에 보일 문서 목록을 만들고 바뀌면 알린다 |
| 파일 일 (`fingerprint`, `refdesk-import` 등) | 일이 있을 때 | 파일 지문, 프로젝트로 가져오기, 세션·표시·번역 기억 저장, 번역 기억 읽기, 캡처 저장 |
| 파일·폴더 선택기 (`file-dialog`, `folder-dialog`) | 열려 있는 동안 | 운영체제의 선택 창을 띄우고 고른 경로를 돌려준다 |

자세히: ARCHITECTURE [§4.2](ARCHITECTURE.md#42-engine--core-와-app-의-주-접점), [§5.16](ARCHITECTURE.md#516-백그라운드-작업과-지연-저장-wp-110-wp-111), [§8](ARCHITECTURE.md#8-테스트-규약).

## 3. 한 프레임

화면을 한 번 그리는 동안 UI 스레드는 세 단계를 차례로 밟는다.

![logic, ui, dispatch 세 단계와 AppState](images/architecture/frame.svg)

- **앱 구조(문서, 탭, 창 목록)를 바꾸는 곳은 `dispatch` 뿐이다**(R-6). 위젯은 `Action` 을 큐에 넣기만 한다.
  그래서 `dispatch` 는 창을 띄우지 않고 테스트한다.
- 위젯이 자기 뷰의 스크롤 위치와 줌을 직접 고치는 것은 된다. 그것은 구조가 아니라 그 뷰의 내용이다.
- 모든 사용자 동작은 명령 표(`commands.rs`)의 한 줄이다. 메뉴, 우클릭 메뉴, 명령 팔레트, 단축키가 모두 그 표를 읽는다.

자세히: ARCHITECTURE [§5.1](ARCHITECTURE.md#51-상태), [§5.2](ARCHITECTURE.md#52-action-과-프레임-흐름-r-6),
[§5.3](ARCHITECTURE.md#53-명령과-단축키).

## 4. 문서를 열어 화면에 그리기까지

![UI 스레드, 문서 작업자, 텍스처 캐시 사이의 순서](images/architecture/open-render.svg)

- **렌더 요청은 "지금 이것이 필요하다"는 선언이다.** 뷰는 필요한 동안 매 프레임 다시 요청한다. 250ms 동안 다시 오지
  않은 요청은 작업자가 버리므로, 빠르게 스크롤해 지나친 쪽은 그려지지 않는다.
- 작업자는 우선순위가 높은 것부터, 같은 우선순위면 최근 요청부터 처리한다. 화면에 보이는 쪽이 찾기나 비교보다 먼저다.
- **텍스처 캐시는 두 층이다.** 모든 쪽을 낮은 배율로 그려 둔 미리보기와, 지금 배율로 그린 선명한 그림(오래 안 쓴 것부터
  버린다)이다. 선명한 그림이 아직 없으면 미리보기를 늘려 그리므로 빈 쪽이 보이지 않는다.
- 파일이 바뀌어 다시 읽으면 세대 번호가 올라가고, 옛 세대의 요청과 결과는 버린다(R-7).

Markdown 은 HTML 로 바꾼 뒤 MuPDF 의 HTML 엔진으로 연다. 그다음은 PDF 와 같은 쪽이라, 뷰, 찾기, 비교, 번역을 그대로 쓴다.

![PDF 와 Markdown 이 같은 쪽으로 모이는 길](images/architecture/document-kinds.svg)

자세히: ARCHITECTURE [§4.2](ARCHITECTURE.md#42-engine--core-와-app-의-주-접점),
[§4.17](ARCHITECTURE.md#417-markdown--markdown-을-쪽으로-wp-98-md-1--9), [§5.5](ARCHITECTURE.md#55-pdf-뷰-위젯),
[§5.6](ARCHITECTURE.md#56-텍스처-캐시).

## 5. 번역

![번역 팝업과 미리 번역에서 백엔드까지](images/architecture/translate.svg)

- **백엔드는 갈아 끼운다.** app 은 `TranslateBackend` 트레이트만 안다. `config.toml` 의 `[translate] backend` 로
  Ollama(기본), OpenAI 호환 서버, 내장 엔진 가운데 하나를 고른다.
- **서버에 닿지 않으면 로컬 대체 모델로 넘어간다**(`offline_fallback`, 기본 켜짐). 내장 엔진이 모델 폴더의 `.gguf` 파일로 번역한다.
- 내장 엔진은 `embedded` 기능으로 빌드했을 때만 들어간다. 릴리스에서 받는 실행 파일에는 들어 있다.
- 서버의 기본 주소는 이 PC(`127.0.0.1`)다. HTTP 는 항상 작업 스레드에서 부른다.
- 미리 번역은 프로젝트 문서를 문장 단위로 번역해 `.refdesk/translations/` 에 둔다. 사용자가 띄운 팝업의 번역이 도는 동안은 다음 문장을 보내지 않는다.

자세히: ARCHITECTURE [§4.14](ARCHITECTURE.md#414-translate--로컬-모델에-번역-묻기-wp-80-tr-5--8),
[§4.16](ARCHITECTURE.md#416-pretranslate--미리-번역해-두기-wp-92-tr-15--19), [§5.12](ARCHITECTURE.md#512-번역-wp-81-tr-1--4-7).

## 6. 저장

사용자 데이터 파일은 모두 같은 방법으로 쓰고 읽는다(R-8). 쓰다가 꺼져도 반쪽 파일이 남지 않고, 깨진 파일 때문에 앱이 안 뜨는 일이 없다.

![쓸 때와 읽을 때의 순서](images/architecture/storage.svg)

세션, 표시, 번역 기억은 마지막으로 바뀐 뒤 2~5초에 작업 스레드가 쓴다. 쓰기에 실패하면 다시 쓰고, 앱을 끝낼 때 아직 못 쓴 것을 쓴다.

설정 폴더에는 사람이 고치는 `config.toml` 하나가 있고, 앱은 그것을 읽기만 한다. 앱이 쓰는 파일은 상태 폴더에 있다.

| 상태 폴더의 파일 | 내용 |
|---|---|
| `prefs.json` | 메뉴에서 바꾼 설정. 값이 있으면 `config.toml` 보다 우선한다 |
| `session.json` | 마지막에 열려 있던 창, 탭, 배치 |
| `documents.json` | 문서마다 보던 위치와 줌. 최근 문서 목록도 여기서 나온다 |
| `annotations.json` | 책갈피, 마크, 하이라이트 |
| `search_history.json`, `translations.json` | 검색 기록, 번역 기억 |

| 운영체제 | 설정 폴더 | 상태 폴더 |
|---|---|---|
| Linux | `~/.config/refdesk` | `~/.local/state/refdesk` |
| Windows | `%APPDATA%\refdesk` | `%LOCALAPPDATA%\refdesk` |

프로젝트에 딸린 것은 프로젝트 폴더 안에 둔다. `refdesk-project.toml` 은 프로젝트 표시이고, `.refdesk/` 에는
미리 번역한 것과 휴지통이 들어간다.

- 위치는 화면 픽셀이 아니라 페이지 공간의 `Location`(쪽, x, y)으로만 저장한다(R-5).
- 창 배치는 egui_dock 의 형식이 아니라 자체 `LayoutNode` 로 저장한다. 도킹 라이브러리를 올려도 세션 파일이 읽힌다.

자세히: ARCHITECTURE [§3](ARCHITECTURE.md#3-좌표와-단위), [§4.10](ARCHITECTURE.md#410-store--저장),
[§5.16](ARCHITECTURE.md#516-백그라운드-작업과-지연-저장-wp-110-wp-111).

## 7. 단일 인스턴스

refdesk 는 하나만 뜬다. 나중에 실행한 것은 열 파일을 먼저 뜬 것에 넘기고 끝난다.

![새로 실행한 refdesk 가 실행 중인 refdesk 에 요청을 넘기는 순서](images/architecture/single-instance.svg)

- 통로는 Linux 에서 유닉스 소켓, Windows 에서 이 사용자만 쓸 수 있는 이름 있는 파이프다. 주고받는 것은 한 줄 JSON 이고 1초 안에 끝난다.
- `--no-single-instance` 를 주면 넘기지 않고 새로 뜬다. 확인용으로 띄울 때 쓴다.

자세히: ARCHITECTURE [§4.11](ARCHITECTURE.md#411-ipc--단일-인스턴스).

## 8. 운영체제 계층

`#[cfg(unix)]`·`#[cfg(windows)]`, `std::os::*`, `windows-sys` 를 쓰는 코드는 두 `platform` 모듈 안에만 있다(R-11).
다른 모듈은 그 함수를 부른다.

![다른 모듈이 platform 을 거쳐 운영체제별 구현에 닿는 길](images/architecture/platform.svg)

- 경로 비교, 파일 이름 규칙, 열면 위험한 파일 형식 같은 **판단**은 운영체제와 상관없이 도는 순수 함수로 두어, Linux 와 Windows 규칙을 양쪽에서 다 테스트한다.
- `unix.rs` 와 `windows.rs` 에는 실제로 운영체제를 부르는 코드만 남긴다.

자세히: ARCHITECTURE [§4.18](ARCHITECTURE.md#418-platform--운영체제마다-다른-것-windows-지원-port-1--11).

## 9. 빌드와 릴리스

![PR 에서 GitHub 릴리스까지](images/architecture/release.svg)

- 릴리스 작업은 테스트를 다시 돌리지 않는다. 태그가 붙은 커밋의 CI 가 통과했는지만 확인하고 묶음을 만든다.
- 로컬에서 쓰는 게이트:

  | 명령 | 하는 일 |
  |---|---|
  | `scripts/check.sh` | Linux 게이트: fmt, clippy, test |
  | `scripts/win-vm.sh check` | Windows 가상 머신에서 같은 게이트 |
  | `scripts/verify-in-container.sh` | 릴리스 묶음을 깨끗한 컨테이너에서 만들고 설치해 본다 |

자세히: ARCHITECTURE [§9](ARCHITECTURE.md#9-windows-빌드와-확인), [RELEASING.md](RELEASING.md).

## 그림 고치기

그림의 원본은 `docs/images/architecture/*.mmd`([Mermaid](https://mermaid.js.org/))다. 고친 뒤 SVG 를 다시 만들어 함께 커밋한다.

```sh
scripts/render-diagrams.sh          # 원본이 바뀐 그림만 다시 만든다
scripts/render-diagrams.sh --check  # 낡은 그림이 있으면 알려 준다
```

- Mermaid 가 만든 SVG 를 그대로 쓰지 않고 PDF 를 거쳐 단순한 SVG 로 바꾼다. refdesk 의 Markdown 보기(MuPDF)가
  Mermaid SVG 의 스타일 시트와 HTML 라벨을 그리지 못하기 때문이다. 필요한 도구는 스크립트 머리말에 있다.
- 그림 하나의 폭은 800px 를 넘기지 않는다. 넘으면 쪽 폭에 맞춰 줄면서 글자가 작아진다. 가로로 길어지면 세로 배치(`flowchart TB`)로 바꾼다.
  칸을 줄 맞춰 늘어놓는 그림은 흐름도보다 격자(`block-beta`, `structure.mmd`)가 다루기 쉽다.
- 색과 글꼴은 `docs/images/architecture/mermaid.json` 에서 정한다.
