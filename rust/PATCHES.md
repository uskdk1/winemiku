# Rust 이식 모듈 설명

`rust/crates/*-rs`로 이식한 Wine 드라이버·DLL의 Linux 통신(D-Bus, Wayland 등) 구현을 정리한다.
아키텍처 원칙과 FFI 규약은 [README.md](README.md) 참고.

| 크레이트 | Wine 모듈 | 관련 패치 | 한 줄 |
|---|---|---|---|
| [wpnapps-rs](#wpnapps-rs) | `dlls/wpnapps` (`wpnapps.so`) | 0027, 0028 | `org.freedesktop.Notifications`(D-Bus) 클라이언트를 `zbus`로 이식 (`libdbus` 제거) |
| [winewayland-rs](#winewayland-rs) | `dlls/winewayland.drv` (`winewayland.so`) | 준비 중 | `winewayland.drv` Linux 통신부 이식용 스캐폴드 (`wayland_systray` 등 예정) |

---

## wpnapps-rs

- **대상 모듈**: `dlls/wpnapps/unixlib.c`, `dlls/wpnapps/Makefile.in` (`patches/0028-wpnapps-rust-dbus.patch`)
- **기존 구현**: `patches/0027-wpnapps-freedesktop-notifications.patch`의 `libdbus` C 구현(348줄)
- **FFI 경계**
  - C → Rust:
    - `winemiku_rs_set_logger(cb)`: `WINEDEBUG=+wpnapps` 로그 콜백 등록
    - `wpnapps_rs_notify(app_name, summary, body, image_path, replaces_id, *out_id)`
    - `wpnapps_rs_close(id)`
    - `wpnapps_rs_wait_event(timeout_ms, *out_type, *out_id, *out_reason)`
  - Rust 내부: `zbus 5` (`async-io`, `blocking-api`)로 세션 D-Bus 연결, 백그라운드 `wpnapps-dbus` 스레드가 `ActionInvoked`/`NotificationClosed` 시그널을 구독해 `Condvar` 기반 이벤트 큐(64개 링)에 적재, 연결 끊김 시 자동 재연결.
  - Wine 종료 시 `SIGUSR1` → `pthread_exit`(forced-unwind) 충돌을 막기 위해 `wait_pop` 블로킹 대기 구간은 `catch_unwind` 바깥에서 실행.
- **런타임 의존성 변화**: `libdbus-1` 동적 의존성 제거 (`ntdll.so`, `libdl`, `libm`, `libgcc_s`, `libc`만 링크).
- **검증**:
  - 단위 테스트: `wm-rust-test` (`event_queue_fifo_and_bounded`, `event_queue_timeout_returns_none`)
  - 실사용 확인: 개발용 `./prefix`에서 `WINEDEBUG=+wpnapps`로 LINE 메시지 알림 표시 및 클릭 활성화 확인

---

## winewayland-rs

- **대상 모듈**: `dlls/winewayland.drv`
- **상태**: 초기 스캐폴드(`winewayland_rs_abi_version`)만 구성. 다음 이식 후보: `wayland_systray`(0004/0007/0025, SNI D-Bus).
