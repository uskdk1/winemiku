# Rust 이식 모듈 설명

`rust/crates/*-rs`로 이식한 Wine 드라이버·DLL의 Linux 통신(D-Bus, Wayland 등) 구현을 정리한다.
아키텍처 원칙과 FFI 규약은 [README.md](README.md) 참고.

| 크레이트 | Wine 모듈 | 관련 패치 | 한 줄 |
|---|---|---|---|
| [wpnapps-rs](#wpnapps-rs) | `dlls/wpnapps` (`wpnapps.so`) | 0027, 0028 | `org.freedesktop.Notifications`(D-Bus) 클라이언트를 `zbus`로 이식 (`libdbus` 제거) |
| [winewayland-rs](#winewayland-rs) | `dlls/winewayland.drv` (`winewayland.so`) | 0004, 0029, 0030 | SNI 트레이(`zbus`) + 창 정책(`managed`/`resizeable`/클램핑) 이식 |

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
  2. **창 관리 Phase 1 (`geom.rs`, `policy.rs`, `patches/0030-winewayland-rust-policy-grab.patch`)**:
     - `is_window_managed` (`0003`, `0014`, `0023`, `0026`), `resizeable` (`0013`), 모니터 내 클램핑(`0021`)을 그림자 실행 불일치 0건 확인 후 Rust로 전환.
     - `SC_MOVE`, `SC_SIZE`, 앱 드래그 이동(`0018`) 3곳의 컴포지터 그랩을 C 헬퍼 `wayland_start_compositor_grab()`으로 통합해 `release_left_button` 경로 일원화.
     - **검증**: `wm-rust-test` (`geom::tests` 3개, `policy::tests` 5개 통과), `./prefix` LINE 그림자 실행 0 mismatch 확인.
- **다음 이식 예정 / 설계 메모**
  3. **크기·전체화면 상태 머신 Phase 2 (`window.c` `wayland_configure_window`, 0009/0010/0013/0021/0022/0024)**:
     - **그림자 실행 우선**: 먼저 버그까지 1:1 동일하게 옮겨 불일치 0을 확인한 뒤, 동작 개선은 별도 커밋으로 분리.
     - **소유자·락**: `WinState`는 `wayland_surface`가 아닌 `wayland_win_data`가 소유(역할 전환 시 `RoleCleared` 이벤트 전달). 착수 전 `requested` 접근 락(Wayland 이벤트 스레드 vs 앱 스레드) 확인 필수.
     - **재진입 배리어**: `SetRawWindowPos`는 항상 명령 배치의 마지막에 두고, 이후 판단은 `AfterSetRawWindowPos` 이벤트의 다음 `step()`에서 수행. 고정 명령 배열 오버플로는 명시적 에러 반환.
     - **리베이스 비용 완화**: `wayland_configure_window` 본문 통교체보다 위치·플래그 결정 지점에 `rust_decide_*()` 훅 삽입 방식 우선 검토.
     - **별도 과제**: `wayland_learn_work_area()`의 `rcWork` 바 위치 추측 한계는 Phase 2에서 별도 이슈로 다룸.
     - 6개 핵심 회귀 시나리오(FL Studio 테두리 없는 최대화/복원, 컴포지터 전체화면→복원, 전체화면→최대화 프레임 오버행 유지, 크기 없는 unmaximize→`SC_RESTORE`, niri min/max configure 루프, 최소 크기 불변 시 ack 정체)를 `cargo test`로 고정.
