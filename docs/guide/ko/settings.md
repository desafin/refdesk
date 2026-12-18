[English](../en/settings.md)

# 설정과 자료

## 메뉴가 기억하는 것

메뉴에서 고른 값 — **보기 ▸ 테마**, **쪽 색**, **스크롤 속도**, **Markdown 한 줄 길이**, **번역 모드**,
**번역 모델**, **편집 ▸ 캡처 설정** 의 형식과 폴더 — 은 바로
저장되고 설정 파일보다 우선한다. 설정 파일의 값으로 돌아가려면 **스크롤 속도** 의 **기본값으로** 나
**번역 모델** 의 **설정 파일의 모델로** 를 누른다.

## 설정 파일

메뉴에 없는 기본값은 `~/.config/refdesk/config.toml`(또는 `$XDG_CONFIG_HOME/refdesk/config.toml`,
Windows 는 `%APPDATA%\refdesk\config.toml`)에서 정한다. refdesk 는 시작할 때 이 파일을 읽기만 하고 쓰지 않는다. 직접 만들기 전에는 파일이 없다. 잘못된 값은
무시하고 기본값을 쓰며, TOML 로 읽을 수 없는 파일은 `config.toml.bad` 로 이름을 바꾸고 기본값으로 뜬다.

```toml
language = "ko"            # "auto"(데스크톱 언어를 따름), "en", "ko"
theme = "system"           # "system", "light", "dark"
restore_session = true     # 시작할 때 마지막 창과 탭을 다시 연다
default_zoom = "fit-width" # "fit-width", "fit-page", 또는 125 같은 백분율
scroll_speed = 2.5         # 0.25 ~ 10
texture_cache_mb = 2048    # 그린 쪽을 담아 둘 메모리(MiB)
markdown_line_length = "normal" # Markdown 문서의 쪽 폭: "narrow", "normal", "wide"

[capture]
scale = 2.0                # 캡처를 화면 배율의 몇 배로 그릴지
always_save = false        # 캡처할 때마다 파일로도 저장
# dir = "/경로/폴더"        # 캡처를 저장할 곳(기본 ~/Pictures/refdesk)
format = "png"             # "png" 또는 "jpeg"(.jpg 파일)
jpeg_quality = 90          # 1 ~ 100

[translate]
# 번역 안내 참고
```

`[translate]` 표는 [번역](translation.md#translate-설정-전체)에 있다. 파일을 고친 뒤에는 refdesk 를 다시
실행한다.

## refdesk 가 자료를 두는 곳

| 무엇 | Linux | Windows |
|---|---|---|
| 설정 | `~/.config/refdesk/config.toml` | `%APPDATA%\refdesk\config.toml` |
| 창·탭·자리(`session.json`), 문서마다 읽던 자리(`documents.json`), 메뉴에서 고른 값(`prefs.json`), 검색 기록, 책갈피·마크·하이라이트(`annotations.json`), 번역 캐시(`translations.json`) | `~/.local/state/refdesk/` | `%LOCALAPPDATA%\refdesk\` |
| 내장 번역 엔진의 모델 파일 | `~/.local/share/refdesk/models/` | `%LOCALAPPDATA%\refdesk\models\` |
| 저장한 캡처(**편집 ▸ 캡처 설정 ▸ 캡처 폴더 선택…** 으로 고른 폴더가 있으면 그곳) | `~/Pictures/refdesk/` | `사진\refdesk\` |
| 새 프로젝트 | `~/Documents/refdesk/<이름>/`(데스크톱의 문서 폴더) | `문서\refdesk\<이름>\` |
| 프로젝트 자체의 자료: 이름(`refdesk-project.toml`), 백그라운드 번역과 휴지통(`.refdesk/`) | 프로젝트 폴더 안 | 프로젝트 폴더 안 |

`%APPDATA%` 는 보통 `C:\Users\<사용자>\AppData\Roaming`, `%LOCALAPPDATA%` 는
`C:\Users\<사용자>\AppData\Local` 이다. 탐색기 주소 표시줄에 그대로 입력하면 열린다.

Linux 에서는 `XDG_CONFIG_HOME`, `XDG_STATE_HOME`, `XDG_DATA_HOME` 이 설정되어 있으면 그 폴더를 따른다
(Windows 는 쓰지 않는다). 파일은 임시
파일에 쓴 뒤 바꿔 넣으므로 도중에 죽어도 깨진 파일이 남지 않는다. 읽을 수 없는 자료 파일은 `.bad` 로 남기고
빈 자료로 시작한다.

처음부터 다시 시작하려면 refdesk 를 끝내고 `~/.local/state/refdesk/`(Windows 는 `%LOCALAPPDATA%\refdesk\`
에서 `models` 를 뺀 파일)를 지운다. refdesk 를 지워도 이 폴더들은 지워지지 않는다. 필요 없으면 직접 지운다.
