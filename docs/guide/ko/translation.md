[English](../en/translation.md)

# 번역

refdesk 는 읽는 동안 단어나 글을 번역한다. 스스로 번역하지는 않고 번역 엔진 — Ollama, 다른 서버, 또는
refdesk 안에서 돌리는 모델 파일 — 에 묻는다. 먼저 엔진을 준비한다([번역 엔진 설정](#번역-엔진-설정)).
따로 정하지 않으면 한국어로 번역한다.

## 번역 모드

1. **보기 ▸ 번역 모드**(`F2`)를 누르거나 상태 표시줄의 **번역** 을 누른다. 엔진을 불러오는 동안 팝업에
   **모델 준비 중…** 이 나온다.
2. 단어 위에 포인터를 둔다. 그 단어의 뜻이 팝업으로 뜬다. 단어가 든 문장을 문맥으로 함께 쓴다. 포인터를
   옮기거나 스크롤·클릭·키 입력을 하면 닫힌다.
3. 문장이나 문단을 끌어 선택한다. 마우스를 놓으면 선택한 글 가까이에 팝업이 뜨고 번역이 오는 대로
   채워진다. 선택을 풀거나 `Esc` 를 누를 때까지 남는다. **복사** 로 번역을 복사한다.
4. `F2` 를 다시 누르면 번역 모드가 꺼진다. 켜 둔 상태는 다시 실행해도 기억한다.

링크 위에서는 단어 팝업보다 링크 미리보기가 먼저다.

<img src="../../images/translate-selection.png" width="800" alt="선택한 문장 아래의 번역 팝업">

## 선택한 글을 한 번 번역하기

번역 모드가 꺼져 있어도 글을 선택하고 **편집 ▸ 선택한 글 번역**(`Shift+F2`)을 누르거나, 선택한 글을
오른쪽 클릭해 **번역** 을 누르면 번역한다.

식별자, 숫자, 단위는 그대로 둔다. 선택이 아주 길면 앞부분만 번역하고 팝업에 **앞부분만 번역했습니다** 가
나온다. 번역은 기억해 두므로 같은 글은 다음에 바로 나온다.

## 백그라운드 번역

[프로젝트](projects.md)에서는 문서를 문장 단위로 미리 번역해 둘 수 있다. 그러면 선택한 글의 번역이
기다림 없이 나온다.

1. 프로젝트를 열고 **보기 ▸ 백그라운드 번역** 을 누른다. (프로젝트가 아니면 쓸 수 없다.)
2. 상태 표시줄에 **번역 준비 42%** 처럼 진행이 나온다. 포인터를 올리면 문서, 쪽, 남은 시간이 나오고,
   누르면 일시 정지하거나 다시 시작한다.
3. 지금 읽는 문서를 지금 쪽부터 먼저 하고, 다음에 열린 다른 문서, 그다음 프로젝트의 나머지를 한다. 직접
   요청한 번역이 언제나 먼저다. 배터리로 쓰는 동안에는 멈춘다.
4. **보기 ▸ 미리 번역한 것 지우기** 는 물어본 뒤 미리 번역한 것을 지운다.

미리 번역한 것은 프로젝트 폴더의 `.refdesk/translations/` 에 저장된다. 모델을 바꾸면 새 모델로 다시
번역한다.

## 모델 고르기

**보기 ▸ 번역 모델 ▸** 에 서버가 가진 모델 목록이 나온다. 하나를 고르면 그때부터 그 모델을 쓴다.
**설정 파일의 모델로** 는 `config.toml` 의 모델로 돌아가고, **목록 새로 고침** 은 서버에 다시 묻는다.

## 번역이 안 될 때

팝업과 상태 표시줄이 무엇이 문제인지 알려 준다. 예:

- **번역 서버에 닿지 않습니다. Ollama 가 실행 중인지 확인하세요** — Ollama 를 실행하거나 `endpoint`
  설정을 확인한다.
- **모델 … 이 없습니다. 터미널에서 받으세요: ollama pull …** — 모델을 받는다.
- **번역 서버에 연결할 수 없어 로컬 모델로 전환하려 했지만 실패했습니다** — [로컬 대체 모델](#로컬-대체-모델)
  참고.
- **모델 파일이 없습니다** — 내장 엔진이나 로컬 대체 모델이 쓸 모델 파일을 받는다([모델 받기](#모델-받기)).
  팝업의 **모델 받기…** 단추로 바로 받기 화면을 열 수 있다.

## 번역 엔진 설정

설정은 `~/.config/refdesk/config.toml` 의 `[translate]` 표에 있다([설정과 자료](settings.md) 참고). 파일을
고친 뒤에는 refdesk 를 다시 실행한다. 번역할 글은 설정한 서버로 보내지므로 신뢰하는 서버만 쓴다.

### Ollama (기본)

[Ollama](https://ollama.com/download)를 설치한 뒤 기본 모델을 받는다.

```sh
ollama pull translategemma:4b
```

같은 컴퓨터에서 Ollama 가 돌고 있으면 따로 설정할 것이 없다. 기본 주소는 `http://127.0.0.1:11434`,
기본 모델은 `translategemma:4b` 다.

### OpenAI 호환 서버

OpenAI 채팅 API(`/v1/chat/completions`)를 갖춘 서버라면 무엇이든 쓴다. 이 컴퓨터의 llama.cpp
`llama-server`, LM Studio, vLLM, 또는 HTTPS 로 닿는 온라인 서비스.

```toml
[translate]
backend = "openai"
endpoint = "https://api.example.com"   # 기본: http://127.0.0.1:8080
model = "모델 이름"
api_key_env = "OPENAI_API_KEY"         # 선택: 환경 변수의 이름
```

`api_key_env` 는 키가 든 환경 변수의 이름이다. refdesk 는 그 값을 bearer 토큰으로 보내며 키를 따로
저장하지 않는다. refdesk 를 띄우는 환경에 그 변수를 설정해 둔다.

### 내장 엔진

refdesk 는 서버 없이 GGUF 모델 파일을 직접 돌릴 수도 있다. 릴리스에서 받은 실행 파일에는 이 엔진이 들어
있다. Linux 에서는 프로세서에서 돌고, Windows 에서는 그래픽 드라이버가 Vulkan 을 지원하면 그래픽 카드에서,
아니면 프로세서에서 돈다. 직접 빌드할 때는 [소스에서 빌드](building.md#내장-번역-엔진)를 본다.

```toml
[translate]
backend = "embedded"
model = "translategemma-4b-it.Q4_K_M"   # ~/.local/share/refdesk/models/ 의 파일 (.gguf 는 빼도 된다)
gpu_layers = "all"                     # GPU 빌드에서만. 0 = 프로세서만
```

모델 파일은 `~/.local/share/refdesk/models/`(Windows 는 `%LOCALAPPDATA%\refdesk\models\`)에 두거나
`models_dir` 로 정한다. 기본 모델은 refdesk 안에서 받는다([모델 받기](#모델-받기)). 번역 모드를 끄거나
한동안 쓰지 않으면 모델을 내린다.

릴리스의 내장 엔진은 AVX2 를 지원하는 프로세서(대개 2013년 이후의 PC)가 있어야 한다. 그보다 오래된 프로세서나
일부 Atom·Celeron 에서는 내장 엔진으로 번역을 시작할 때 refdesk 가 닫힐 수 있다. 그럴 때는 Ollama 나 다른
서버를 쓴다.

### 로컬 대체 모델

`backend = "ollama"` 나 `"openai"` 일 때 서버에 닿지 않으면 refdesk 는 로컬 모델 파일로 바꿔 번역한다.
이때 상태 표시줄에 **로컬 대체 모델 사용 중** 이 나온다. 모델 파일은 내려받는 꾸러미에 들어 있지 않다.
[모델 받기](#모델-받기)로 받는다.

대체를 끄려면 `offline_fallback = false` 로 둔다.

### 모델 받기

내장 엔진과 로컬 대체 모델이 쓰는 기본 모델(TranslateGemma 4B, 약 2.5GB)은 refdesk 안에서 받는다.
**보기 ▸ 번역 모델 ▸ 모델 받기…** 나 명령 팔레트의 **모델 받기…** 를 고르면 받기 화면이 뜬다. 같은 화면을
이렇게도 열 수 있다(이미 refdesk 가 떠 있으면 그 창에서 열린다).

- Windows: 시작 메뉴의 **refdesk ▸ 번역 모델 설치**, 설치 프로그램 마지막 화면의 **번역 모델 받기**
- Linux: `.deb` 로 설치했으면 `refdesk-install-model`, 압축을 푼 릴리스 폴더에서는 `./install-model.sh`
- 어디서나: `refdesk --install-model`

받기 화면은 모델 이름·크기·출처와 라이선스([Gemma 약관](https://ai.google.dev/gemma/terms), 누르면
브라우저로 열린다)를 보인다. 이 모델은 refdesk 에 포함되지 않은 제3자 모델이고, **동의하고 받기** 를 누르면
그 약관에 동의하는 것이다. 동의는 기억하지 않고 받을 때마다 묻는다.

받는 동안에도 refdesk 를 그대로 쓸 수 있다. 상태 표시줄에 진행(백분율, 받은 양/전체)과 **멈추기** 가
나오고, 받기 화면은 닫아도 받기는 계속된다. 멈추거나 refdesk 를 닫거나 연결이 끊기면 받은 만큼 남고, 다음에
받으면 이어 받는다. 다 받으면 크기와 SHA-256 을 확인한 뒤에만 모델 폴더에 넣는다(틀리면 지우고 알린다).
넣은 모델은 다시 시작하지 않아도 바로 쓴다. 모델 폴더에 같은 이름의 다른 파일이 있으면 덮어쓰지 않고
알린다. 디스크 공간이 모자라면 시작하기 전에 알린다.

refdesk 가 인터넷에 접속하는 것은 이 받기뿐이다. 모델은 이 PC 가 Hugging Face 에서 HTTPS 로 직접 받는다.
프록시가 필요하면 환경 변수 `HTTPS_PROXY`(또는 `ALL_PROXY`)에 주소를, 거치지 않을 곳은 `NO_PROXY` 에
적는다. Windows 의 프록시 설정(인터넷 옵션)은 읽지 않는다.

### `[translate]` 설정 전체

| 설정 | 기본값 | 뜻 |
|---|---|---|
| `backend` | `"ollama"` | `"ollama"`, `"openai"`, `"embedded"` |
| `endpoint` | 백엔드마다 | 서버 주소, `http://` 또는 `https://` |
| `model` | `"translategemma:4b"` | 서버의 모델 이름, `"embedded"` 에서는 모델 파일 |
| `api_key_env` | 없음 | bearer 토큰이 든 환경 변수(OpenAI 호환 서버) |
| `target` | `"ko"` | 대상 언어 코드(`ko`, `en`, `ja`, …) |
| `offline_fallback` | `true` | 서버에 닿지 않으면 로컬 모델 쓰기 |
| `fallback_model` | `"translategemma-4b-it.Q4_K_M.gguf"` | 로컬 대체 모델 파일 |
| `keep_alive_minutes` | `30` | 마지막 요청 뒤 모델을 올려 두는 시간(Ollama 와 내장 엔진) |
| `word_with_sentence` | `true` | 단어 팝업이 단어가 든 문장도 번역 |
| `passage_prompt` | 내장 | 글 번역 지시문. `{text}` 를 꼭 넣고 `{target}` 을 쓸 수 있다 |
| `word_prompt` | 내장 | 단어 번역 지시문. `{word}` 를 꼭 넣고 `{sentence}`, `{target}` 을 쓸 수 있다 |
| `models_dir` | `~/.local/share/refdesk/models`(Windows `%LOCALAPPDATA%\refdesk\models`) | GGUF 파일 폴더(내장 엔진) |
| `gpu_layers` | `"all"` | GPU 에 올릴 층, 또는 `0`(내장 엔진) |
| `threads` | `0` | 프로세서 스레드. `0` 은 코어의 절반, 최대 16(내장 엔진) |
| `context_tokens` | `4096` | 문맥 크기(토큰, 내장 엔진) |
| `pretranslate_on_battery` | `false` | 배터리로 쓰는 동안에도 백그라운드 번역 계속 |

터미널에서 설정을 점검하려면 [명령줄](command-line.md)의 `--translate` 를 본다.
