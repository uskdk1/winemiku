# Rust 이식 모듈 설명

`rust/crates/*-rs`로 이식한 Wine 드라이버·DLL의 Linux 통신(D-Bus, Wayland 등) 구현을 정리한다.
아키텍처 원칙과 FFI 규약은 [README.md](README.md) 참고.

| 크레이트 | Wine 모듈 | 관련 패치 | 한 줄 |
|---|---|---|---|
| [wpnapps-rs](#wpnapps-rs) | `dlls/wpnapps` (`wpnapps.so`) | 0005 | `org.freedesktop.Notifications`(D-Bus) 클라이언트를 `zbus`로 이식 (`libdbus` 제거) |
| [winewayland-rs](#winewayland-rs) | `dlls/winewayland.drv` (`winewayland.so`) | 0007, 0008, 0010 | SNI 트레이(`zbus`) + 창·오버레이·최소화 정책 + 크기·전체화면 상태 머신 이식 |

---

## wpnapps-rs

- **대상 모듈**: `dlls/wpnapps/unixlib.c`, `dlls/wpnapps/Makefile.in` (`patches/0005-wpnapps-freedesktop-notifications.patch`)
- **기존 구현**: 구 `libdbus` C 구현(348줄) 대체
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
- **C 선언**: `dlls/winewayland.drv/winewayland_rs.h` (`patches/0010`). FFI 함수·`repr(C)` 구조체·공유 상수를 바꾸면 이 헤더도 같이 고친다. 상수는 `c_consts_tests.rs` 가 개발 트리의 헤더와 대조한다 (트리가 없으면 건너뜀). 함수와 구조체는 대조하지 못한다.
- **완료된 이식**
  1. **SNI 트레이 (`systray.rs`, `patches/0007-winewayland-systray-sni.patch`)**:
     - 기존 `wayland_systray.c` 990줄의 `libdbus` C 구현을 `zbus 5` (`#[zbus::interface(name = "org.kde.StatusNotifierItem")]`)로 이식하고 C 어댑터 380줄로 축소.
     - 아이콘별 독립 세션 버스 연결(`org.kde.StatusNotifierItem-<pid>-<n>`), `StatusNotifierWatcher` 감시·자동 재등록, `ClickTracker`(50ms 중복 무시 + 더블클릭 승격) 포함.
     - 모든 `NtUser*` 호출(클릭 전달, 데스크톱 속성 기록, 창 생존 확인)은 TEB가 있는 Wine systray 스레드(`waylanddrv_unix_systray_run`)에서 실행하며, `winewayland_sni_poll_click`의 `Condvar::wait_timeout` 구간은 `catch_unwind` 바깥에서 실행.
     - **런타임 의존성 변화**: `winewayland.so`에서 `libdbus-1` 동적 의존성 제거.
     - **검증**: `wm-rust-test` (`click_tracker_*` 단위 테스트 3개 통과), `ldd override/lib/wine/x86_64-unix/winewayland.so`, `./prefix` LINE 트레이 아이콘·우클릭 메뉴·클릭/더블클릭 확인.
  2. **창 관리 Phase 1 (`geom.rs`, `policy.rs`, `patches/0010-winewayland-window.patch`)**:
     - `is_window_managed`, `resizeable`, 모니터 내 클램핑을 그림자 실행 불일치 0건 확인 후 Rust로 전환.
     - `SC_MOVE`, `SC_SIZE`, 앱 드래그 이동 3곳의 컴포지터 그랩을 C 헬퍼 `wayland_start_compositor_grab()`으로 통합해 `release_left_button` 경로 일원화.
     - **검증**: `wm-rust-test` (`geom::tests` 3개, `policy::tests` 5개 통과), `./prefix` LINE 그림자 실행 0 mismatch 확인.
  3. **크기·전체화면 상태 머신 Phase 2 (`window_state.rs`, `patches/0010-winewayland-window.patch`)**:
     - `wayland_configure_window()`의 전체화면 진입/이탈, 최대화 판정·refit, `SC_RESTORE` 우회, 모니터 내 클램핑, 크기 불변 즉시 ack/commit 판단을 `WinState` 상태 머신으로 통합 (`window.c`에서 268줄 축소).
     - `WinState`는 `wayland_surface`가 소유하고 `win_data_mutex` 아래에서만 접근, `SetRawWindowPos`는 명령 배치 마지막의 배리어 명령으로 분리.
     - **검증**: `wm-rust-test` 6개 핵심 회귀 시나리오 통과 (`scenario_1`~`scenario_6`), `./prefix` LINE 그림자 실행 0 mismatch 확인 후 전환.
     - **configure 상태의 단일 출처 (`patches/0008`, `patches/0010`)**: pending → requested → processing → current 네 단계와 ack 판정(`ack_for_commit`: 처리된 것 → 첫 configure → 현재 값 순서)을 `WinState` 로 옮기고 C `struct wayland_surface_config` 필드를 삭제. `AfterSetRawWindowPos` 는 판정만 하고 값은 옮기지 않는다(옮기면 C 가 ack 를 보내지 않게 된다). `WinState` 는 `wayland_surface` 가 소유해 `clear_role` 이 바로 초기화하므로 `role_generation` 동기화는 삭제. 창 설정(`WindowConfig`)은 보관하지 않고 configure 때 인자로 받는다. `on_configure` 실패 시에도 configure 크기로 기본 리사이즈 후 ack. `map_rect_to_surface` 는 C 처럼 변마다 반올림(분수 배율 1px 차이), 전체화면 configure 는 항상 호환.
     - **xdg 최소/최대 크기 캐시 (`patches/0008`, `patches/0010`)**: `wayland_surface_reconfigure_geometry`의 min/max 결정·변경분만 전송(niri configure 루프 방지)과 상태 전환 시 제한 해제, `WM_GETMINMAXINFO` 최소 추적 크기를 `WinState`로 이전 (FFI `winewayland_win_state_size_limits`/`plan_state_sync`/`set_min_track`). C `wayland_surface`의 `min/max_width`·`min_track_size`·`min_track_queried` 필드 삭제. 보낸 적 없음(옛 `-1`)은 `Option::None`으로 표현.
     - **C·Rust 중복 정리**: 컴포지터 전체화면 상태는 `WinState`에만 두고 C는 `winewayland_win_state_compositor_fullscreen`/`set_win32_fullscreen`으로 묻고 알린다 (C `compositor_fullscreen`·`unfullscreen_rect` 복사본, `WinPosChanged` 이벤트 삭제). 쓰이지 않던 `ToggleMaximizeStyle`(WS_MAXIMIZE 비트는 C가 최신 스타일로 맞춤)·`winewayland_geom_clamp_to_monitor`·`winewayland_rs_abi_version` 삭제.
  4. **오버레이 팝업·최소화 매핑 정책 (`geom.rs`, `policy.rs`, `patches/0008-winewayland-surface.patch`, `patches/0010-winewayland-window.patch`)**:
     - `can_attach_popup_to_toplevel`(unmanaged 팝업 재부착 방지), `is_standalone_overlay_popup`(독립 알림 팝업 판정), `should_skip_minimized_map`(최소화 미매핑 유지), `compute_overlay_layer_layout`(모니터별 `wlr-layer-shell` 앵커·마진 계산) 추가.
     - **검증**: `wm-rust-test` 전체 28개 단위 테스트 통과, 카카오톡 알림 팝업 배치·중첩 및 트레이 숨김/복귀 확인.
  5. **owner 그림자 창 (`policy.rs`, `patches/0010-winewayland-window.patch`)**:
     - `is_owner_shadow` 추가, `ManagedInput.is_owner_shadow` 면 이전에 managed 였어도 비관리. .NET WinForms 식 그림자 폼이 owner 와 따로 떠다니던 문제.
     - **검증**: `wm-rust-test`, 교보eBook 로그인·종료 팝업 그림자.
  6. **표면 역할·클릭 통과 결정 (`policy.rs`, `patches/0010-winewayland-window.patch`)**:
     - `window.c` `wayland_win_data_create_wayland_surface` 의 분기 사슬을 `decide_surface` 로 이전. C 는 입력 수집과 Wayland 호출만 함. 트레이 메뉴 위치는 조회가 값을 소모하므로 `wants_tray_menu_pos` 가 참일 때만 C 가 읽어 넘김. 안 쓰게 된 FFI(`is_overlay_popup`, `should_skip_minimized_map`) 삭제.
     - **검증**: `wm-rust-test`, 이전 C 분기와 입력 1,048,576 조합 대조 불일치 0건.
  7. **toplevel 상태·owner 결정 (`toplevel.rs`, `owner.rs`, `patches/0010-winewayland-window.patch`)**:
     - 최대화·전체화면 판정, 상태 해제·설정 순서, configure 후 최대화 스타일 맞춤을 `toplevel.rs` 로, owner·팝업 부착 대상 선택과 앱 자체 드래그 판정을 `owner.rs` 로 이전. C 는 창 목록 순회·사각형 수집과 Win32/Wayland 호출을 함.
     - **검증**: `wm-rust-test`, 이전 C 와 159,752 조합 대조 불일치 0건.
  8. **다른 프로세스 창 표시 (`frames.rs`, `patches/0015-winewayland-hwnd-frames.patch`)**:
     - 구조는 GE-Proton 의 wine-wineland hwnd_dmabuf 다리(Erhan Bilgili)를 따름. 이전 `foreign.rs`(이름 있는 section) 를 대체.
     - 생산자: 슬롯 링 3개, 생산자 id·세대, 슬롯별 손상 영역(처음은 전체 복사), release token 대조, 설명자 채우기. C 가 갖는 객체는 `Mutex<Producer>` (그리는 스레드와 표면을 버리는 스레드가 함께 씀). 창별 표면 재사용 판정(`ProducerRegistry`).
     - 수신자: 설명자 검증(크기·stride·fd 크기·형식·안정 슬롯), (생산자, 세대, 슬롯) 별 버퍼 캐시, 생산자 교체 시 옛 버퍼 정리, DROPPED/ORPHANED/FAILED/PRESENTED release, 컴포지터 release → 생산자 release, 가렸다 다시 보일 때 재부착, 목록에 없는 view 정리.
     - 배치(`compute_geometry`): 최상위 client 영역과 서버가 준 보이는 영역으로 자르고, 크기 조절 중 버퍼 크기가 다르면 창 크기로 늘림. i64 로 계산하고 viewport 출처는 `wl_fixed_t` 정수로 늘 버퍼 안.
     - 쌓기(`restack_plan`, `Consumer::restack`): view 는 부모 표면 아래에 두고(`place_below`), 같은 부모에 붙은 이 최상위 창의 view 만, 중복 없이, 기준은 부모 또는 앞서 놓은 다른 view. 자기 자신 기준 `place_above` 로 smithay 0.7 이 패닉해 niri 가 죽은 사고(2026-12-08)의 회귀 테스트 포함.
     - 조각(`view_pieces`): 서버가 준 보이는 영역 사각형마다 `compute_geometry` 를 다시 불러 하위 표면 조각을 만든다. 사각형이 경계 상자를 빈틈없이 채우면 하나, `MAX_PIECES`(16) 보다 많으면 `merge_rects` 로 이웃끼리 합치고 `MAX_MERGE_RECTS`(256) 를 넘으면 경계 상자 하나. 조각마다 출처가 버퍼 안·도착지가 양수 크기인 불변식은 그대로이고 단위 테스트로 고정.
     - 다른 프로세스 owned 팝업: `policy::is_hosted_popup`(WS_POPUP, 캡션·시스템 메뉴·APPWINDOW 없음)이 참이면 팝업은 자기 Wayland 표면 없이 owner 의 최상위 창이 하위 표면으로 보인다. 서버 목록의 `FRAME_POPUP` 항목은 `compute_geometry` 가 최상위 client 로 자르지 않고(팝업은 owner 밖으로 나갈 수 있음) 버퍼가 크면 client 크기만큼 잘라 쓴다. 쌓기는 `restack_popups`(부모 **위**, 아래→위 순서, 부모 아래 view 와 키가 다름).
     - 구멍(punch-through): `view_holes`(서버의 보이는 영역 → 부모 표면 좌표, 최상위·자식 client 로 자르고 빈 사각형 버림, 창당 32·전체 256 초과는 경계 사각형), `Consumer::commit_holes`(붙어 있고 보이는 view 만 모음, 버전 관리), `holes_applied`(모르는 버전은 반영으로 치지 않음).
     - **검증**: `wm-rust-test` (`frames::tests` 30여 개, 팝업 배치·쌓기·ARGB 형식: FFI 구조체 크기, 링·토큰, 캐시, 독 값·경계값 1천여 조합의 배치 불변식), 중첩 niri 에서 시험 프로그램·교보eBook.
  9. **크기 고정 판정 (`policy.rs`, `patches/0010-winewayland-window.patch`)**: `decide_window_resizeable(style, has_owner)` — 테두리 없는 창의 `WS_MAXIMIZEBOX` 는 owner 가 없을 때만 크기 조절 가능. 교보eBook 로그인 창(WinForms 테두리 없는 owned 폼)이 타일로 늘어나던 문제. 테스트 `owned_borderless_dialog_keeps_its_size`.
  10. **끌어 놓기 (`dnd.rs`, `patches/0017-winewayland-drag-drop.patch`)**:
     - `text/uri-list` → 이 컴퓨터의 Unix 경로 목록(`winewayland_dnd_uri_list_paths`, NUL 로 끝나는 경로를 이어 씀, 출력 버퍼는 입력 크기 + 1 이면 충분), Win32 대상에게 허락할 효과(`winewayland_dnd_allowed_effects`: 복사 우선), 대상 효과 → Wayland action 하나(`winewayland_dnd_action_for_effect`, `set_actions(a, a)` 가 늘 유효), 드롭 뒤 `finish` 여부(`winewayland_dnd_should_finish`). C 는 파이프 읽기, DOS 경로 변환·`DROPFILES` 조립, user32 드롭 호출, Wayland 요청만 한다.
     - **검증**: `wm-rust-test` (`dnd::tests` 15개: URI 꼴·호스트·`%` 처리·NUL, FFI 버퍼 크기, 모든 효과×소스 조합의 action 유효성, 프로토콜이 허락하는 경우에만 `finish`), 카카오톡 파일 드롭.
- **다음 개선·검토 메모**
  - `compositor_fullscreen`이 앱의 일시적 크기 변경으로 조기 해제되는 현상(`window.c` 기존 동작)과 `wayland_learn_work_area()`의 `rcWork` 바 위치 추측 한계는 별도 커밋으로 개선 예정.
  - 배포(CI/Cachix) 연결 시 `wiku/lib/mkWine.nix`에 `moduleAttrs ? (_: { })` 옵션 추가 필요.
