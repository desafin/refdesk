---
title: Process Manager API
version: 1.1
---

# Process Manager API 1.1

이 문서는 **Process Manager** 의 공개 인터페이스를 설명한다. The manager starts, stops and
supervises processes declared in the manifest. 자세한 설치 방법은 [설치](#설치) 절을, 전체 단축키는
[키 목록](../../docs/guide/en/shortcuts.md)을 본다. Upstream: <https://example.com/process-manager>.

## 개요

![상태 전이](img/states.svg)

![빌드 상태](https://img.shields.io/badge/build-passing-green)

- 프로세스는 `Idle` → `Starting` → `Running` → `Terminating` 순서로 바뀐다.
- 상태가 바뀔 때마다 `StateChanged` 이벤트를 보낸다[^events].
  - 중첩된 목록 항목 (nested item)
  - ~~더 이상 쓰지 않는 항목~~
- [x] 시작 요청 처리
- [ ] 재시작 정책 (planned)

> **주의:** `Terminate()` 는 되돌릴 수 없다. A terminated process must be started again with a
> new `ProcessId`.

## 설치

```sh
cargo install process-manager --locked --features "watchdog,journal,metrics" --root /opt/process-manager --target x86_64-unknown-linux-gnu
pm --config /etc/pm/manifest.toml
```

## 함수

| 함수 | 반환 | 설명 |
|---|---|---|
| `Start(id)` | `Result<(), StartError>` | 프로세스를 시작한다. Already running → `StartError::Busy` |
| `Stop(id, timeout)` | `Result<ExitCode, StopError>` | 정해진 시간 안에 끝나지 않으면 강제로 끝낸다 |
| `State(id)` | `ProcessState` | 현재 상태 |

### Start

```rust
pub fn start(&mut self, id: ProcessId) -> Result<(), StartError> {
    let entry = self.table.get_mut(&id).ok_or(StartError::Unknown(id))?;
    if entry.state != ProcessState::Idle { return Err(StartError::Busy); }
    entry.spawn()
}
```

![단축키 화면](img/shortcuts.png)

### Stop

`Stop` 은 먼저 `SIGTERM` 을, `timeout` 이 지나면 `SIGKILL` 을 보낸다. Ctrl+F 로 찾을 수 있는
문장: watchdog interval.

1. 첫째
2. 둘째
3. 셋째

---

## 부록 A. 오류 코드

| 코드 | 이름 |
|---:|:---|
| 1 | `E_UNKNOWN` |
| 2 | `E_BUSY` |
| 3 | `E_TIMEOUT` |

<details><summary>HTML 조각</summary>그대로 둔 HTML 은 MuPDF 가 아는 만큼만 보인다.</details>

수식: $E = mc^2$ 는 그대로 보인다.

[^events]: 이벤트는 등록 순서대로 전달된다. Events are delivered in registration order.
