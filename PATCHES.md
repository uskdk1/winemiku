# 패치 설명

`patches/*.patch`는 Wine(wine-staging), `patches/dxvk/*.patch`는 DXVK에 얹는다. 이름순으로 적용한다.
`winewayland.drv`와 `wpnapps`의 Linux 통신(D-Bus) 및 창 정책·상태 머신 본체는 `rust/` 워크스페이스에 있으며, 세부 설계·FFI 경계는 [rust/PATCHES.md](rust/PATCHES.md)와 [rust/README.md](rust/README.md)에 정리한다.
마지막 절은 패치가 아니라 prefix에 넣는 레지스트리·폰트 설명이다.

각 패치마다 **문제**, **원인**, **수정**, **확인·끄기** 순서로 적는다. 로그는 `WINEDEBUG=<채널> wm-run app.exe`.

| 패치 | 모듈 | 한 줄 |
|---|---|---|
| [0001](#0001-uac-normal-user) | ntdll, shell32, server | 일반 실행을 앱에 "관리자 아님"으로 보고 |
| [0002](#0002-wintrust-builtin-signature) | wintrust | 내장 DLL에 가짜 "Microsoft Windows" 서명 |
| [0003](#0003-gdi32-setbkmode-invalid) | gdi32 | `SetBkMode`에 이상한 값을 주면 투명으로 |
| [0004](#0004-win32u-placement-unset-pos) | win32u | `SetWindowPlacement`의 (-1,-1) 위치는 "지정 안 함" |
| [0005](#0005-wpnapps-freedesktop-notifications) | wpnapps | WinRT Toast 알림(`XmlDocument`·`ToastNotification`) + `wpnapps-rs` D-Bus(`zbus`) 어댑터 |
| [0006](#0006-winewayland-display) | winewayland.drv (`display.c`) | 최대화 크기에서 작업 영역(`rcWork`) 학습, 단일 모드 출력 `DM_POSITION` 보존 |
| [0007](#0007-winewayland-systray-sni) | winewayland.drv (`wayland_systray.c` 등) | 트레이 아이콘 SNI(`winewayland-rs` `zbus`) 어댑터 및 `wlr-layer-shell` 등록 |
| [0008](#0008-winewayland-surface) | winewayland.drv (`wayland_surface.c`) | layer-shell 트레이 메뉴/캐처, subsurface 재부착·커서 상속, 미매핑 커밋 방지, geometry/size-limits |
| [0009](#0009-winewayland-pointer) | winewayland.drv (`wayland_pointer.c`) | 전체 화면 `ClipCursor` 완화, 컴포지터 그랩 버튼 해제, 트레이 메뉴 캐처 포인터 처리 |
| [0010](#0010-winewayland-window) | winewayland.drv (`window.c`, `waylanddrv.h`) | `winewayland-rs` 창 정책·configure 상태 머신 어댑터, 그랩 헬퍼, 빈 창·팝업 owner 처리 |
| [0011](#0011-win32u-window-from-point-iconic-client) | win32u (`window.c`) | `WindowFromPoint` 데스크톱 폴백 NULL 반환, 최소화(`WS_MINIMIZE`) 창 client rect 비움 |
| [0012](#0012-win32u-vulkan-empty-surface-present) | win32u (`vulkan.c`) | 빈/최소화 창 Vulkan acquire·present 조기 `OUT_OF_DATE` 반환 및 present fence 시그널 |
| [0013](#0013-winewayland-overlay-and-minimized-unmap) | winewayland.drv (`wayland_surface.c`, `window.c`, `waylanddrv.h`) | 독립 알림 팝업 `wlr-layer-shell` 오버레이, 최소화 창 미매핑 유지, subsurface 분리 전 버퍼 해제 |
| [0014](#0014-uiautomationcore-pattern-properties) | uiautomationcore (`uia_client.c`, `uia_com_client.c`, `uia_ids.c`) | `ValuePattern`·`LegacyIAccessible` 문자열 프로퍼티 및 `GetCurrentPropertyValue` 지원 |
| [0015](#0015-winewayland-rs-role-reset-configure-fallback) | winewayland.drv (`window.c`, `wayland_surface.c`, `waylanddrv.h`) | 역할 해제 시 `winewayland-rs` 상태 동기화(`role_generation`), configure 실패 시에도 ack, 배리어 ack serial 확인 |
| [0016](#0016-winewayland-rs-size-limits) | winewayland.drv (`wayland_surface.c`, `window.c`, `waylanddrv.h`) | xdg 최소/최대 크기 캐시·제한 해제·최소 추적 크기를 `winewayland-rs`로 이전 |
| [0017](#0017-win32u-present-unmap-sync) | win32u (`window.c`, `vulkan.c`) | 창을 숨기기 전 진행 중인 Vulkan present 대기, 숨긴 창 present 생략 (DXVK FIFO 멈춤 방지) |
| [dxvk 0001](#dxvk-0001-d3d11-auto-generate-mips) | DXVK d3d11 | 큰 이미지를 작게 그릴 때 숨은 mipmap |

---

## 0001 uac-normal-user

**문제**: 관리자 여부를 검사하는 앱이 일반 실행인데도 "관리자 권한으로 실행됨" 경고를 띄운다.

**원인**: Wine은 일반 실행(Limited 토큰) 프로세스에도 Administrators 그룹을 enabled로, 무결성 수준을 High로 보고한다.
Windows의 UAC는 일반 실행 토큰에서 Administrators를 deny-only로 바꾸고 무결성을 Medium으로 둔다.

**수정**
- `server/token.c`: Limited 토큰의 `TokenGroups`에서 Administrators를 `SE_GROUP_USE_FOR_DENY_ONLY`로 **보고만** 한다.
- `dlls/ntdll/unix/security.c`: `TokenIntegrityLevel`을 Limited면 Medium, 그 외 High로.
- `dlls/shell32/shellord.c`: `IsUserAnAdmin`이 deny-only·비활성 그룹을 세지 않게.

---

## 0002 wintrust-builtin-signature

**문제**: LINE 설치기가 `Security verification failed ... gdiplus.dll NO_SIGNATURE`로 멈춘다.

**원인**: 시스템 DLL이 "Microsoft Windows" 서명을 가졌는지 검사하는 앱이 있는데, Wine 내장 DLL에는 서명이 없다.

**수정**: Wine 설치 폴더(및 `WINEMIKU_SIGNED_DLL_DIRS`의 DXVK DLL)와 바이트 단위로 같은 파일에만 가짜 서명을 돌려주고 검증을 통과시킨다.

---

## 0003 gdi32-setbkmode-invalid

**문제**: 일부 Win32 앱이 `SetBkMode`에 유효하지 않은 값을 넘겼을 때 배경이 불투명으로 칠해진다.

**수정** (`dlls/gdi32/dc.c`): `SetBkMode`에 잘못된 값이 들어오면 `TRANSPARENT`로 처리한다.

---

## 0004 win32u-placement-unset-pos

**문제**: `SetWindowPlacement`에 `(-1, -1)`을 넘겨 "위치 지정 안 함"을 의도한 창이 화면 밖으로 이동한다.

**수정** (`dlls/win32u/window.c`): `(-1, -1)` 위치를 미지정으로 취급한다.

---

## 0005 wpnapps-freedesktop-notifications

**문제**: LINE 등 Windows 10/11 WinRT Toast 알림 API를 쓰는 앱에서 데스크톱 알림이 뜨지 않는다.

**수정** (`dlls/wpnapps/*`, `rust/crates/wpnapps-rs/` — 상세는 [rust/PATCHES.md](rust/PATCHES.md#wpnapps-rs) 참고)
- `wpnapps.dll`에 `Windows.Data.Xml.Dom.XmlDocument`와 `ToastNotification`/`IToastNotifier::Show`를 구현하고 STA `HWND_MESSAGE` 디스패치로 `Activated`/`Dismissed` 및 `INotificationActivationCallback::Activate`를 연결한다.
- `unixlib.c`는 `libwpnapps_rs.a`(`zbus 5`) 정적 라이브러리 호출만 담당하는 얇은 C 어댑터로, `libdbus` 동적 의존성이 없다.

**확인**: `WINEDEBUG=+wpnapps`에서 `Notify ... id=N`, 클릭 시 `ActionInvoked` → `INotificationActivationCallback::Activate returned 0`.

---

## 0006 winewayland-display

**문제**
- Wayland는 바(패널)가 차지하는 작업 영역(`rcWork`)을 알려주지 않아 최대화 시 창이 바 아래로 깔리거나 크기가 어긋난다.
- 단일 모드만 제공하는 보조 출력에서 `DM_POSITION`이 누락되어 보조 모니터의 `rcMonitor`/`rcWork`가 붕괴한다.

**수정** (`dlls/winewayland.drv/display.c`)
- 최대화된 창 크기에서 모니터별 `rcWork`를 학습·갱신하는 `wayland_set_work_area()`를 추가한다.
- 단일 모드 출력에서도 `DM_POSITION`을 보존한다.

---

## 0007 winewayland-systray-sni

**문제**: Wayland에는 XEmbed 트레이가 없어 카카오톡·LINE처럼 트레이로 숨는 앱의 아이콘이 보이지 않는다.

**수정** (`dlls/winewayland.drv/wayland_systray.c`, `Makefile.in`, `dllmain.c`, `unixlib.h`, `wayland.c`, `waylanddrv_main.c`, `wlr-layer-shell-unstable-v1.xml`, `rust/crates/winewayland-rs/src/systray.rs` — 상세는 [rust/PATCHES.md](rust/PATCHES.md#winewayland-rs) 참고)
- `explorer.exe`가 받는 `Shell_NotifyIcon`을 `libwinewayland_rs.a`(`zbus 5`)를 통해 `org.kde.StatusNotifierItem` D-Bus 객체로 발행한다 (`libdbus` 의존성 없음).
- `wayland_systray.c`는 `HICON` → ARGB32 변환과 TEB가 필요한 `NtUser*` 클릭 전달·데스크톱 메뉴 좌표 기록·창 생존 확인만 담당한다.

**확인·끄기**: `WINEDEBUG=+systray`, 끄기 `WINE_WAYLAND_SNI=0`.

---

## 0008 winewayland-surface

**문제**: 트레이 메뉴 위치 지정/바깥 클릭 닫기, owner surface 재생성 시 subsurface 소실(FL Studio 즉시 종료), 역할 없는 숨은 surface 버퍼 커밋(LINE 멈춤), 최대화 `rcWork` 클리핑 및 niri min/max configure 루프 등 Wayland 서피스 수명·기하 문제.

**수정** (`dlls/winewayland.drv/wayland_surface.c`)
- 트레이 메뉴용 `wlr-layer-shell` 오버레이 및 전 출력 클릭 캐처(wayle 등 좌표 `0,0` 바 프로브 포함) 구현.
- owner 재생성 시 subsurface 재부착 및 부모 커서 상속, 역할 없는 surface 커밋 방지·역할 해제 전 버퍼 분리.
- 최대화 창 geometry를 `rcWork`로 클리핑하고 `xdg_toplevel_set_min/max_size`는 바뀔 때만 전송.

---

## 0009 winewayland-pointer

**문제**: 화면 전체를 덮는 `ClipCursor`가 포인터를 가두고, 컴포지터로 이동/크기조절 grab을 넘긴 뒤 앱이 버튼 해제를 못 받아 마우스를 잡은 채 멈추며, 트레이 메뉴 캐처 클릭 시 캡처 없는 팝업이 닫히지 않는다.

**수정** (`dlls/winewayland.drv/wayland_pointer.c`)
- 화면 전체를 덮는 `ClipCursor`는 포인터 제약을 걸지 않는다.
- 컴포지터 그랩 전환 후 `MOUSEEVENTF_LEFTUP`을 합성하는 `wayland_pointer_release_left_button()` 추가.
- 트레이 메뉴 캐처 클릭 시 메뉴 바깥 좌표 이동 및 캡처 없는 팝업에 `WM_CANCELMODE` 전송.

---

## 0010 winewayland-window

**문제**: 팝업/그림자/장식 창의 managed 오판, 0×0 빈 창(Delphi `TApplication`) 매핑, owner 없는 팝업의 독립 창화, 앱 자체 드래그 이동, 그리고 크기·전체화면·최대화·리사이즈 configure 상태 전이 충돌.

**수정** (`dlls/winewayland.drv/window.c`, `waylanddrv.h`, `rust/crates/winewayland-rs/src/{geom,policy,window_state}.rs` — 상세는 [rust/PATCHES.md](rust/PATCHES.md#winewayland-rs) 참고)
- `managed`/`resizeable`/모니터 클램핑과 `wayland_configure_window` 상태 머신을 `winewayland-rs`로 위임한다 (`WinState`는 `wayland_win_data`가 소유).
- `SC_MOVE`/`SC_SIZE`/앱 드래그 이동을 `wayland_start_compositor_grab()` 헬퍼로 통합한다.
- 0×0 빈 창 매핑 방지, owner 없는 팝업의 활성/근접 toplevel 부착, 트레이 메뉴 클릭 직후 layer-shell 전환을 수행한다.

---

## 0011 win32u-window-from-point-iconic-client

**문제**
- 카카오톡 "전체화면에서 알림받기"를 끈 상태에서 화면 전체를 덮는 창이 없는데도 알림 팝업·알림음이 울리지 않는다.
- 트레이로 숨긴 창에 `SW_SHOWMINNOACTIVE`가 호출될 때 최소화(`WS_MINIMIZE`) 상태인데도 non-empty client rect가 남아 DXVK가 숨은 창에 계속 present를 시도한다.

**원인**
- `NtUserWindowFromPoint`가 빈 데스크톱 좌표에서 `NULL` 대신 데스크톱 HWND를 반환해, 앱이 화면 네 모서리를 검사할 때 데스크톱 창을 전체화면 창으로 오판한다(MSDN 명세상 창이 없으면 `NULL`).
- Windows에서는 최소화(`WS_MINIMIZE`) 창의 `GetClientRect`가 빈 `0×0` 사각형이지만, Wine `calc_ncsize`는 `WM_NCCALCSIZE` 결과를 그대로 유지한다.

**수정** (`dlls/win32u/window.c`)
- `NtUserWindowFromPoint`: `window_from_point()`가 데스크톱 창으로 폴백하면 `0`(`NULL`)을 반환한다.
- `calc_ncsize`: `is_iconic(winpos->hwnd)`이면 `new_rects->client`를 `{left, top, left, top}`(`0×0`)으로 설정한다.

---

## 0012 win32u-vulkan-empty-surface-present

**문제**: 최소화(`0×0`)·숨김 상태 창에서 DXVK(`VK_KHR_swapchain_maintenance1`)가 스왑체인 acquire/present를 시도할 때 present fence가 시그널되지 않아, 이후 트레이에서 창을 다시 열면 렌더 스레드가 `vkWaitForFences`에서 영원히 멈춘다.

**원인**: `win32u_vkAcquireNextImage(2)KHR` / `win32u_vkQueuePresentKHR`가 빈 창에 호스트 present를 보내거나, 조기 `VK_ERROR_OUT_OF_DATE_KHR` 반환 시 `VkSwapchainPresentFenceInfoKHR`의 fence를 시그널하지 않고 `VK_NULL_HANDLE`로 submit하면 DXVK가 스왑체인 재생성 시 그 fence를 무한 대기한다.

**수정** (`dlls/win32u/vulkan.c`)
- `win32u_vkAcquireNextImage2KHR` / `win32u_vkAcquireNextImageKHR`: 창 client rect가 없거나 비어 있으면 `VK_ERROR_OUT_OF_DATE_KHR`를 반환한다.
- `win32u_vkQueuePresentKHR`: 단일 스왑체인 대상 창의 client rect가 비어 있으면 호스트 present를 생략하되, wait semaphore 소비와 함께 `VkSwapchainPresentFenceInfoKHR` fence를 `vkQueueSubmit`으로 시그널하고 `VK_ERROR_OUT_OF_DATE_KHR`를 반환한다.

**확인**: `WINEDEBUG=+vulkan`에서 `skipping present to empty window ..., signaling fence 0x...` 로그로 확인.

---

## 0013 winewayland-overlay-and-minimized-unmap

**문제**
- 카카오톡 알림 팝업이 타일링 컴포지터(niri)에 일반 창으로 타일링되거나 키보드 포커스를 뺏고, 여러 알림이 겹칠 때 이전 알림에 subsurface로 잘못 붙어 멈춘다.
- 트레이로 숨긴 메인 창에 알림이 오며 `SW_SHOWMINNOACTIVE`가 호출될 때 niri에 빈 창이 다시 튀어나오거나, GDI flush가 무한 반복되고 숨김 시 Vulkan subsurface 버퍼가 해제되지 않아 fence가 안 풀린다.

**원인**
- owner 없는 최상위 도구 팝업(`WS_EX_TOPMOST | WS_EX_TOOLWINDOW`)이 일반 `xdg_toplevel`로 매핑되거나 unmanaged 팝업에 재부착됐다.
- 숨은 창에 `WS_VISIBLE | WS_MINIMIZE`가 설정될 때 역할 없는 상태를 유지하지 않고 toplevel을 다시 만들었고, 역할 없는 surface의 GDI flush에서 `committed = FALSE`를 돌려 dirty 영역이 비워지지 않았다.
- `wayland_client_surface_attach(client, NULL, NULL)`이 `wl_surface_attach(NULL)` + `commit` 없이 `wl_subsurface_destroy`를 호출해 컴포지터가 `wl_buffer.release`를 보내지 않았다.

**수정** (`dlls/winewayland.drv/{wayland_surface.c, window.c, waylanddrv.h}`, `rust/crates/winewayland-rs/src/{policy.rs, geom.rs}`)
- `winewayland-rs`에 `can_attach_popup_to_toplevel`, `is_standalone_overlay_popup`, `should_skip_minimized_map`, `compute_overlay_layer_layout` 정책·배치 함수를 추가하고 `window.c`에 연결한다.
- `wayland_surface.c`에 포커스를 뺏지 않고 지정 모니터 위치에 배치하는 `wlr-layer-shell` 오버레이 역할(`wayland_surface_make_overlay_layer`)을 추가한다.
- 의도적으로 미매핑된 창(`!has_role_obj`)의 `set_window_surface_contents`는 최신 버퍼만 보관하고 `committed = TRUE`를 반환해 flush 스핀을 막는다.
- `wayland_client_surface_attach`에서 `wl_subsurface` 파괴 전 `wl_surface_attach(NULL)` + `commit`으로 마지막 Vulkan/GL 버퍼 해제를 보장한다.

**확인**: `WINEDEBUG=+waylanddrv`에서 `using overlay layer`, `skipping map for minimized window` 로그로 확인.

---

## 0014 uiautomationcore-pattern-properties

**문제**: Qt6(카카오톡 등) UI Automation 프로바이더의 `Edit`/`TextArea` 컨트롤에서 `UIA_ValueValuePropertyId` 등 패턴 기반 문자열 프로퍼티를 읽을 수 없다.

**원인**
- `uia_ids.c`에 `UIA_ValueValuePropertyId`, `UIA_IsValuePatternAvailablePropertyId`, `UIA_IsTextPatternAvailablePropertyId`, `UIA_LegacyIAccessible{Name,Value,Description}PropertyId`의 패턴 메타데이터(`PROP_TYPE_PATTERN_PROP`, 타입, 패턴 ID)가 비어 있었다.
- `uia_client.c`의 `uia_provider_get_pattern_prop_val()`에 `IValueProvider_get_Value` 및 `ILegacyIAccessibleProvider` 문자열 조회 케이스가 빠져 있었고, `uia_com_client.c`의 `GetCurrentPropertyValue`가 `E_NOTIMPL` 스텁이었다.

**수정** (`dlls/uiautomationcore/{uia_ids.c, uia_client.c, uia_com_client.c}`)
- `uia_ids.c`: 위 6개 프로퍼티에 `PROP_TYPE_PATTERN_PROP`, 반환 타입, 패턴 ID를 등록한다.
- `uia_client.c`: `uia_provider_get_pattern_prop_val()`에 `IValueProvider_get_Value`, 패턴 가용성(`TRUE`), `ILegacyIAccessibleProvider_get_{Name,Value,Description}` 조회를 추가한다.
- `uia_com_client.c`: `uia_element_GetCurrentPropertyValue()`를 `uia_element_GetCurrentPropertyValueEx(..., FALSE, ...)`로 위임한다.

**확인**: `WINEDEBUG=+uiautomation` 및 `IUIAutomationElement::GetCurrentPropertyValue(UIA_ValueValuePropertyId, ...)`로 Qt6 `TextArea` 본문 텍스트 조회 확인.

---

## 0015 winewayland-rs-role-reset-configure-fallback

**문제**: 트레이로 숨겼다 다시 연 창이 앱 최소 크기보다 작게 줄어들고, 컴포지터 전체화면 상태에서 숨겼다 열면 예전 위치로 튄다.

**원인**: C `wayland_surface_clear_role`/`make_toplevel`은 `compositor_fullscreen`·`min_track_queried` 등을 초기화하는데, `winewayland-rs`의 `WinState`는 표면이 파괴될 때만 초기화돼 남은 값으로 판단했다. 또 `on_configure`가 실패하면 configure를 ack하지 않고 돌아갔다.

**수정** (`dlls/winewayland.drv/{window.c, wayland_surface.c, waylanddrv.h}`, `rust/crates/winewayland-rs/src/window_state.rs`)
- `wayland_surface_clear_role`이 `role_generation`을 올리고 FFI로 넘겨, 바뀌면 Rust도 `RoleCleared`로 초기화한다.
- `on_configure` 실패 시 configure 크기로 기본 리사이즈 후 ack.
- 배리어 이후 크기 불변 ack는 C의 현재 `processing.serial`이 배리어를 낸 configure와 같을 때만 (앱이 메시지 루프를 돌아 끼어든 configure를 잘못 ack하지 않게).

**확인**: `wm-rust-test` (`role_cleared_by_c_resets_state_on_next_configure` 등).

---

## 0016 winewayland-rs-size-limits

**문제·원인**: 이식 작업. `wayland_surface_reconfigure_geometry`의 xdg min/max 크기 결정과 캐시가 C에 남아 있었다.

**수정** (`dlls/winewayland.drv/{wayland_surface.c, window.c, waylanddrv.h}`, `rust/crates/winewayland-rs/src/window_state.rs`)
- min/max 결정·"바뀐 값만 보내기"(niri configure 루프 방지), 상태 전환 전 제한 해제, `WM_GETMINMAXINFO` 최소 추적 크기를 `WinState`로 옮기고 C는 결과만 `xdg_toplevel_set_min/max_size`로 보낸다.
- C `wayland_surface`의 `min/max_width`·`min_track_size`·`min_track_queried`를 지우고 `win_data` 소유 `rs_state`를 빌려 쓴다.

**확인**: `wm-rust-test` (`scenario_5`, `fixed_size_window_limits_and_lift_on_state_change`, `size_limits_ffi_resets_cache_for_new_toplevel`).

---

## 0017 win32u-present-unmap-sync

**문제**: 카카오톡 알림 팝업이 시간이 지나 사라지는 순간(또는 창을 트레이로 숨기는 순간) 앱 전체가 멈춘다.

**원인**: 창을 숨기면 winewayland가 Wayland 표면을 내리는데, 그때 Qt 렌더 스레드의 DXVK present가 진행 중이면 Mesa(FIFO)가 이전 프레임의 `wl_surface.frame` 콜백을 기다린다. 화면에서 빠진 표면에는 컴포지터가 콜백을 보내지 않아 `dxvk-submit`이 `wl_display_poll`에서 영원히 멈추고, 렌더 스레드와(창을 숨길 때 렌더 스레드를 기다리는) 메인 스레드가 연쇄로 멈춘다. 0012는 client rect가 빈 창만 막았다.

**수정** (`dlls/win32u/{window.c, vulkan.c, win32u_private.h}`)
- toplevel별 present 상태(진행 중 present 수, 숨기는 중, `unmap_serial`)를 둔다.
- `apply_window_pos`에서 숨김·최소화 전환이면 driver `WindowPosChanged` 전에 진행 중 present가 끝나길 최대 1.5초 기다린다 (niri는 가려진 표면에도 1Hz로 콜백을 보내므로 매핑된 동안에는 끝난다). 창 파괴(`detach_client_surfaces`)도 같다.
- 숨기는 중이거나 숨긴 창의 present는 0012와 같은 방식으로 생략(fence 시그널, `OUT_OF_DATE`)하고, acquire도 `OUT_OF_DATE`. 다시 보이면 `unmap_serial`이 달라져 DXVK가 스왑체인을 새로 만든다.

**확인**: `WINEDEBUG=warn+win`에서 `timed out waiting for in-flight present`가 없어야 한다. 멈춤 조사 시 `scripts/wm-freeze-dump`의 스택에서 `wsi_wl_swapchain_queue_present > wl_display_poll`이 이 증상이다.

---

## dxvk 0001 d3d11-auto-generate-mips

**문제**: 카카오톡 광고 이미지(1200×600을 약 120×60으로)가 자글자글하다.

**원인**: Qt Quick이 큰 이미지를 mipmap 없이 bilinear 샘플러로 작게 줄여 그린다. 윈도우에서는 이 광고를 WebView2가 그리는데,
Wine에는 DirectComposition이 없어서 WebView2가 못 그리고 Qt 이미지로 떨어진다.

**수정**: 옵션 `d3d11.autoGenerateMips`.
- 크고(single-level, shader-resource 전용, RGBA8) 샘플만 하는 텍스처에 **숨은 mip 체인**을 붙이고, 텍스처가 쓰일 때마다 다시 만든다 (`AutoGenerateMips`: `CopyImage`, `UpdateImage` 뒤에 호출).
- D3D11 쪽 설명은 그대로 1 레벨이라 앱의 subresource 번호 계산은 안 바뀐다. 셰이더 뷰만 숨은 체인 전체를 본다.
- `MinLOD = MaxLOD = 0`인 샘플러(Qt RHI가 "mipmap 없음"이라고 말하는 방식)는 숨은 체인이 있는 텍스처에서만 LOD 범위를 푼다.
- `config.cpp`의 앱 프로필로 `KakaoTalkUI.exe`에서만 자동으로 켜진다.

**끄기·켜기**: `DXVK_CONFIG="d3d11.autoGenerateMips = False" wm-run ...` (다른 앱에서 켜려면 `= True`).

nixpkgs의 DXVK 버전이 바뀌면 이 패치를 새 버전에 맞춰 다시 만들어야 할 수 있다.

---

## prefix 레지스트리·폰트

패치가 아니라 prefix에 넣는 것들이다. Nix가 빌드하고 wiku가 prefix에 적용한다 (`flake.nix`의 `prefix.reg`, `prefix.fonts`).

### 폰트 ([scripts/gen-fonts.py](scripts/gen-fonts.py))

앱은 폰트를 **이름**으로 찾는다. Wine에 그 이름이 없으면 엉뚱한 폰트로 빠진다.

- **한글**: 맞는 이름이 없으면 시스템의 **가변** Noto CJK로 빠지는데, Wine은 가변 폰트를 제대로 못 다뤄 글자 간격이 벌어진다.
  → 고정 굵기(400/700)로 뽑은 Noto Sans CJK KR을 `Malgun Gothic` 이름으로 등록한다.
- **영어·숫자**: Wine 내장 Tahoma·Arial은 Wine이 만든 대체품이라 작은 글씨가 깨진다 (카카오톡이 영어·숫자를 이 둘로 그린다).
  → 내장본을 runtime에서 **뺀다** (`flake.nix`의 `runtimeHook`). Wine은 같은 이름의 폰트가 있으면 Replacements를 무시하기 때문이다.
  → `Replacements`로 Tahoma → DejaVu Sans, Arial → Arimo(Arial과 글자 폭이 같다). Noto Sans는 `Segoe UI` 이름으로.
- Wine의 DirectWrite는 레지스트리 `FontSubstitutes`를 보지 않고(GDI·Qt는 본다), `HKLM\...\Fonts`에 등록된 파일만 본다.
  그래서 대체가 아니라 **이름 자체를 바꿔 등록**한다.

### 레지스트리 ([scripts/gen-prefix-reg.py](scripts/gen-prefix-reg.py))

- 위 폰트 등록(`HKLM\...\Fonts`), `Replacements`, `FontSubstitutes`(굴림·돋움·바탕·궁서 → Malgun Gothic, `*체` → Noto Sans Mono CJK KR,
  `Helvetica Neue` → Malgun Gothic: LINE 설치기가 요청하고 `GetGlyphIndices`로 그려서 FontLink가 안 먹는다).
- `FontLink`: Tahoma, Segoe UI, Arial 등 한글이 없는 서양 UI 폰트에 한글 폴백 (GDI용).
- `HKCU\Software\Wine\Explorer\ShowSystray=0`: explorer의 대체 트레이 창 끄기 (0007이 바로 보낸다).

Wayland 드라이버(`Graphics=wayland`), DXVK DllOverrides, winemenubuilder 끄기는 wiku 토글이 이 파일 **다음에** 적용한다.
이 스크립트를 고치면 다음 실행 때 자동으로 다시 적용된다 (개발 셸에서는 `nix develop`을 다시 할 것).
