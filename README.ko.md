<img src="assets/refdesk.svg" width="96" alt="refdesk 아이콘">

# refdesk

[English](README.md)

큰 기술 PDF와 Markdown 문서 여러 개를 나란히 읽고 비교하는 Linux·Windows 데스크톱 뷰어.
Rust, MuPDF, egui로 만들었다.

<img src="docs/images/overview.png" width="900" alt="문서 두 개를 나란히 띄운 refdesk">

## 빠른 시작

refdesk 는 64비트 Linux(Ubuntu 24.04 이상. GNOME Wayland 에서 확인한다)와 64비트 Windows 11, Windows 10 22H2
에서 돈다.

### Linux

[Releases](https://github.com/desafin/refdesk/releases)에서 `refdesk-<버전>-x86_64-linux.tar.gz` 를 받은 뒤:

```sh
tar xzf refdesk-<버전>-x86_64-linux.tar.gz
cd refdesk-<버전>
./bin/refdesk
```

선택: `./install.sh` 는 refdesk 를 아이콘과 함께 프로그램 메뉴에 등록한다(`--set-default` 를 붙이면
기본 PDF 뷰어로도 정한다). Debian/Ubuntu 에서는 `.deb` 로 설치해도 된다: `sudo apt install ./refdesk_<버전>_amd64.deb`.
릴리스 빌드는 glibc 2.39 이상(Ubuntu 24.04 이상)이 필요하다.

### Windows

[Releases](https://github.com/desafin/refdesk/releases)에서 `refdesk-<버전>-x86_64-windows-setup.exe` 를 받아
실행한다. 관리자 권한 없이 내 계정에 설치하고, 시작 메뉴와 PDF·Markdown 파일의 **연결 프로그램** 목록에
refdesk 를 넣는다. 또는 `refdesk-<버전>-x86_64-windows.zip` 을 받아 아무 곳에나 풀고 `refdesk.exe` 를 실행한다.

- refdesk 에는 서명이 없어서 처음에 **Windows의 PC 보호** 창이 뜰 수 있다. **추가 정보** 를 누르고 **실행** 을
  누른다.
- 기본 PDF 뷰어로 정하려면: **설정 ▸ 앱 ▸ 기본 앱 ▸ refdesk**, 또는 PDF 를 오른쪽 클릭 ▸ **연결 프로그램** ▸
  **다른 앱 선택** ▸ **refdesk** ▸ **항상**. 설치 프로그램은 기본 앱을 바꾸지 않는다.
- 내장 번역 엔진은 모델이 있어야 한다: 라이선스에 동의하면 refdesk 가 받는다(**보기 ▸ 번역 모델 ▸ 모델 받기…**,
  또는 시작 메뉴의 **번역 모델 설치**).
- 제거(**설정 ▸ 앱 ▸ 설치된 앱**)는 프로그램만 지우고 `%APPDATA%\refdesk`, `%LOCALAPPDATA%\refdesk` 의 자료는
  남긴다. ([자세히](docs/guide/ko/getting-started.md#windows))

그다음은 모두 앱 안에서 한다. **도움말 ▸ 시작하기** 가 첫 단계를 안내한다.

## 첫 5분

1. **폴더 열기**: **파일 ▸ 폴더 열기…**(`Ctrl+Shift+O`). 폴더의 PDF 와 Markdown 파일이 왼쪽
   탐색기에 나온다.
   ([자세히](docs/guide/ko/getting-started.md#파일과-폴더-열기))
2. **문서 고르기**: 탐색기에서 문서를 누른다. 탐색기 아래에 목차가 나오고, 제목을 누르면 그곳으로 간다.
   ([자세히](docs/guide/ko/reading.md#목차와-절-경로))
3. **링크 미리 보기**: 링크 위에 포인터를 둔다. 목적지가 팝업으로 보이고, 핀을 누르면 남겨 둔다. 링크를
   누르면 그곳으로 가고, `Alt+←` 로 돌아온다. ([자세히](docs/guide/ko/reading.md#링크와-미리보기))
4. **모두 찾기**: **편집 ▸ 모든 문서에서 찾기**(`Ctrl+Shift+F`)를 누르고 입력한다. 열린 모든 문서의
   결과가 사이드바에 나온다. ([자세히](docs/guide/ko/search.md#열린-모든-문서에서-찾기))
5. **번역하기**: **보기 ▸ 번역 모드**(`F2`)를 켜고 문장을 끌어 선택한다. Ollama 같은 번역 엔진이 있어야
   한다. ([자세히](docs/guide/ko/translation.md))

<img src="docs/images/start-page.png" width="420" alt="처음 실행했을 때의 시작 화면"> <img src="docs/images/link-preview.png" width="420" alt="고정한 링크 미리보기">

## 주요 기능

- **여러 문서 읽기**: 탭, 분할(**탭 ▸ 오른쪽으로 분할**), 여러 창(**창 ▸ 새 창으로 분리**). 세션과 문서마다
  읽던 자리를 복원한다.
- **참조 따라가기**: 고정할 수 있는 링크 미리보기, 링크 힌트(**이동 ▸ 링크 힌트**), 원래 자리로 돌아오는
  **이동 ▸ 뒤로**.
- **통합 검색**: 한 문서(**편집 ▸ 찾기…**) 또는 열린 모든 문서를 한꺼번에. 옵션, 범위, 기록.
- **버전 비교**: **보기 ▸ 문서 비교…** 가 두 판을 글 기준으로 맞추고 변경을 절별로 보인다.
- **읽으며 번역**: 포인터 아래 단어나 선택한 글을 Ollama, OpenAI 호환 서비스, 내장 엔진으로 번역한다.
  프로젝트는 백그라운드에서 미리 번역한다.
- **프로젝트와 표시**: 문서를 모으는 프로젝트(**파일 ▸ 새 프로젝트…**), 책갈피·마크·메모 달린
  하이라이트. 파일은 바꾸지 않는다.
- **Markdown 도 읽기**: `.md` 파일을 목차·링크·그림이 있는 쪽으로 열고, 위의 기능이 모두 된다.

<img src="docs/images/compare.png" width="900" alt="한 문서의 두 판을 비교한 화면과 변경 목록">

<img src="docs/images/find-all.png" width="440" alt="열린 모든 문서에서 찾은 결과"> <img src="docs/images/translate-selection.png" width="440" alt="선택한 문장과 그 번역">

<img src="docs/images/marks.png" width="440" alt="하이라이트와 표시 보기"> <img src="docs/images/projects.png" width="440" alt="최근 프로젝트와 프로젝트의 탐색기">

스크린샷에는 [`assets/demo/`](assets/demo/)의 가상 PDF를 사용했다. 더 자세한 것은
[사용 안내](docs/guide/ko/index.md)에 있다.

## 사용 안내

| 주제 | |
|---|---|
| [시작하기](docs/guide/ko/getting-started.md) | 실행, 시작 화면, 파일과 폴더 열기, 창의 구성 |
| [읽기](docs/guide/ko/reading.md) | 탭·분할·여러 창, 줌, 링크, 목차, 기록, 썸네일, 복사, Markdown 문서 |
| [찾기](docs/guide/ko/search.md) | 문서 안에서 찾기와 열린 모든 문서에서 찾기 |
| [책갈피·마크·하이라이트](docs/guide/ko/marks.md) | PDF 밖에 남기는 자리와 메모 |
| [버전 비교](docs/guide/ko/compare.md) | 두 판을 나란히, 변경 목록 |
| [프로젝트](docs/guide/ko/projects.md) | 문서 모으기와 가져오기, 프로젝트 휴지통 |
| [번역](docs/guide/ko/translation.md) | 번역 쓰기와 번역 엔진 설정 |
| [단축키](docs/guide/ko/shortcuts.md) | 모든 단축키를 메뉴별로 |
| [설정과 자료](docs/guide/ko/settings.md) | 설정 파일과 자료를 두는 곳 |
| [명령줄](docs/guide/ko/command-line.md) | 터미널에서 띄울 때의 옵션 |
| [소스에서 빌드](docs/guide/ko/building.md) | refdesk 와 내장 번역 엔진 빌드 |

자주 쓰는 단축키(전체는 **도움말 ▸ 단축키**, `F1`):

| 단축키 | 기능 |
|---|---|
| `Ctrl+O` / `Ctrl+Shift+O` | 파일 / 폴더 열기 |
| `Ctrl+P` / `Ctrl+Shift+P` | 빠른 열기 / 명령 팔레트 |
| `Ctrl+F` / `Ctrl+Shift+F` | 이 문서에서 / 모든 문서에서 찾기 |
| `Alt+←` / `Alt+→` | 뒤로 / 앞으로 |
| `Ctrl+D` / `Ctrl+H` | 책갈피 / 하이라이트 |
| `F2` / `Shift+F2` | 번역 모드 / 선택한 글 번역 |
| `Ctrl+\` | 오른쪽으로 분할 |
| `F1` | 단축키 |

## 알려진 한계

- x64 의 Linux 와 Windows 만 지원한다(ARM64 없음). Linux 는 Ubuntu의 GNOME Wayland에서 주로 확인했다.
- Wayland에서는 파일 관리자에서 끌어다 놓을 수 없다. 열기 메뉴나 프로젝트 가져오기를 사용한다.
  Windows 에서는 탐색기에서 끌어 놓은 파일이 열린다.
- Windows 에서는 창의 화면 위치를 복원하지 않고, 받는 파일에 서명이 없다.
- 릴리스의 내장 번역 엔진은 AVX2 를 지원하는 프로세서(대개 2013년 이후의 PC)가 있어야 한다. 그보다 오래된
  프로세서에서는 Ollama 나 다른 서버를 쓴다.
- 단축키 변경은 지원하지 않는다.
- PDF 내용이 바뀌어도 하이라이트는 기존 쪽 위치에 남는다.
- 비교는 텍스트 기반이라 그림 안의 변경은 찾지 못한다.
- 문서 편집과 인쇄는 지원하지 않는다.

## 라이선스와 참고 자료

AGPL-3.0-or-later. 자세한 내용은 [`LICENSE`](LICENSE)와
[`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md)(Linux),
[`THIRD-PARTY-NOTICES-windows.md`](THIRD-PARTY-NOTICES-windows.md)(Windows)를 참고한다. 시연 PDF는 가상 문서다.

설계 참고 프로젝트와 라이선스는 [`docs/REFERENCES.md`](docs/REFERENCES.md)에 정리했다.
