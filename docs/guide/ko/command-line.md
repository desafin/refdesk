[English](../en/command-line.md)

# 명령줄

여기 있는 것은 모두 메뉴로도 할 수 있다. 명령줄은 스크립트, 터미널, 파일 관리자 연동용이다.
`refdesk --help` 도 같은 요약을 보인다.

```text
refdesk [옵션] [폴더] [파일[#page=N]]...
refdesk --find 글 [폴더] [파일...]
refdesk --diff 이전.pdf 이후.pdf
refdesk --translate 글
```

| 옵션 | 하는 일 |
|---|---|
| `폴더` | 폴더를 탐색기에 연다(프로젝트면 프로젝트로) |
| `파일` | 파일을 탭으로 연다. `파일.pdf#page=12` 는 12쪽에서 연다 |
| `--find 글` | 연 뒤 열린 모든 문서에서 그 글을 찾는다 |
| `--diff A B` | PDF 두 개를 비교한다(A 가 이전, B 가 이후) |
| `--translate 글` | 설정된 엔진으로 번역해 출력하고 창 없이 끝낸다. 번역 설정 점검용 |
| `--no-restore` | 마지막 세션을 다시 열지 않는다(끝낼 때 저장은 한다) |
| `--no-single-instance` | 실행 중인 인스턴스에 넘기지 않고 따로 띄운다(개발용) |
| `-h`, `--help` | 사용법을 보인다 |
| `-V`, `--version` | 버전을 보인다 |
| `--` | 이 뒤의 인자는 모두 파일로 본다 |

refdesk 가 이미 실행 중이면 `refdesk 파일.pdf`(와 `--find`, `--diff`)는 실행 중인 인스턴스에 요청을
넘긴다. 파일은 그 창에 탭으로 열리고 새 창은 뜨지 않는다.

**편집 ▸ 위치 복사** 로 복사한 자리는 `경로#page=N` 꼴이라 명령줄에 그대로 넘길 수 있다.

Windows 의 설치 프로그램은 `refdesk.exe` 를 `%LOCALAPPDATA%\Programs\refdesk` 에 두고 `PATH` 에는 넣지 않는다.
전체 경로로 실행하거나 `start refdesk 파일.pdf` 를 쓴다. refdesk 는 창 프로그램이라 터미널이 끝나기를 기다리지
않는다. PowerShell 에서는 `refdesk --help | Out-String` 처럼 하면 기다렸다가 다음 프롬프트 앞에 글을 보인다.
