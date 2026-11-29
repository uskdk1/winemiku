# Rust 이식 모듈 설명

`rust/crates/*-rs`로 이식한 Wine 드라이버·DLL의 Linux 통신(D-Bus, Wayland 등) 구현을 정리한다.
아키텍처 원칙과 FFI 규약은 [README.md](README.md) 참고.

| 크레이트 | Wine 모듈 | 관련 패치 | 한 줄 |
|---|---|---|---|
| [wpnapps-rs](#wpnapps-rs) | `dlls/wpnapps` (`wpnapps.so`) | 0027, 0028 | `org.freedesktop.Notifications`(D-Bus) 클라이언트를 `zbus`로 이식 (`libdbus` 제거) |
| [winewayland-rs](#winewayland-rs) | `dlls/winewayland.drv` (`winewayland.so`) | 0004, 0029 | SNI 트레이(`org.kde.StatusNotifierItem`)를 `zbus`로 이식 (`libdbus` 제거) |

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

- **대상 모듈**: `dlls/winewayland.drv` (`winewayland.so`)
- **완료된 이식**
  1. **SNI 트레이 (`systray.rs`, `patches/0029-winewayland-rust-sni.patch`)**:
     - 기존 `wayland_systray.c` 990줄의 `libdbus` C 구현을 `zbus 5` (`#[zbus::interface(name = "org.kde.StatusNotifierItem")]`)로 이식하고 C 어댑터 380줄로 축소.
     - 아이콘별 독립 세션 버스 연결(`org.kde.StatusNotifierItem-<pid>-<n>`), `StatusNotifierWatcher` 감시·자동 재등록, `ClickTracker`(50ms 중복 무시 + 더블클릭 승격) 포함.
     - 모든 `NtUser*` 호출(클릭 전달, 데스크톱 속성 기록, 창 생존 확인)은 TEB가 있는 Wine systray 스레드(`waylanddrv_unix_systray_run`)에서 실행하며, `winewayland_sni_poll_click`의 `Condvar::wait_timeout` 구간은 `catch_unwind` 바깥에서 실행.
     - **런타임 의존성 변화**: `winewayland.so`에서 `libdbus-1` 동적 의존성 제거.
     - **검증**: `wm-rust-test` (`click_tracker_*` 단위 테스트 3개 통과), `ldd override/lib/wine/x86_64-unix/winewayland.so`, `./prefix` LINE 트레이 아이콘·우클릭 메뉴·클릭/더블클릭 확인.
- **다음 이식 예정 / 설계 메모**
  2. **크기·전체화면 상태 머신 (`window.c` `wayland_configure_window`, 0009/0010/0013/0021/0022/0024)**:
     - Functional Core (`step(&mut WinState, Event) -> Vec<Command>`) + Imperative Shell(C 어댑터).
     - `SurfaceRect` / `Win32Rect` Newtype으로 좌표계(DPI/분수 스케일) 혼동 컴파일 타임 차단.
     - `LearnWorkArea`는 C 전처리에서 최신 `(monitor, work, work_moved)`를 구해 `Event::Configure`에 전달.
     - `Box<WinState>`를 `struct wayland_surface`에 불투명 포인터로 부착해 수명·per-window 락을 1:1 동기화.
     - 6개 핵심 회귀 시나리오(FL Studio 테두리 없는 최대화/복원, 컴포지터 전체화면→복원, 전체화면→최대화 프레임 오버행 유지, 크기 없는 unmaximize→`SC_RESTORE`, niri min/max configure 루프, 최소 크기 불변 시 ack 정체)를 `cargo test`로 고정.
