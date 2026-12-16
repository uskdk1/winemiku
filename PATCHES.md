# 패치 설명

`patches/*.patch`는 Wine(wine-staging), `patches/dxvk/*.patch`는 DXVK에 얹는다. 이름순으로 적용한다.

**쌓는 순서 (2026-12, Wine 11.23)**: nixpkgs 의 wine-staging 11.23 → `patches/uwp/*.patch` → `patches/00NN-*.patch`.

- `patches/uwp/` 는 [designgears/wine-uwp](https://github.com/designgears/wine-uwp) (LGPL-2.1, 1d9cf42) 의 Wine 변경이다. 스토어(UWP) 앱을 위한 DirectComposition·합성 스왑체인·앱 모델 호스트(`wineuwp`) 등. 영역(모듈·`include`·`server`·`build`)마다 패치 하나.
  wine-uwp 는 11.22 원본 기준이라 11.23 원본 → staging 11.23 순으로 `git rebase` 해서 옮겼다. 충돌은 **staging 쪽을 우선**했고, 덧붙이기 충돌은 둘 다 넣었다.
  staging 판으로 안 되는 것만 wine-uwp 판을 썼다: `dcomp` 모듈 전체(staging 판엔 `DllGetActivationFactory` 가 없어 `windows.ui.dll` 이 Windows.UI.Composition 을 못 만든다)와 `dxgi` `CreateSwapChainForComposition`, `windows.storage` 의 `storagefile.c`(staging 판은 전부 `E_NOTIMPL`).
  서버 요청은 staging 의 요청 번호를 바꾸지 않게 모두 `protocol.def` 끝에 둔다 (패치된 모듈만 빌드하므로, 다시 빌드하지 않는 모듈과 번호가 맞아야 한다).
  `libs/vkd3d` 변경(D3D12 펜스)은 모듈이 아니라 빠져 있다.
  wine-uwp 가 기존 Wine 파일의 원래 저작권 줄·보증 부인 문구를 바꿔 놓은 두 곳(`server/alpc.c`, `include/windows.security.authorization.appcapabilityaccess.idl`)은
  LGPL 2.1 §1 에 맞게 되살렸다 (`server.patch`, `include.patch`, 주석만 다름). 라이선스 정리는 [README](README.md#라이선스).
- Microsoft 의 DLL·패키지는 저장소에 없다. 스토어 앱을 돌리려면 Windows 11 평가판 ISO 에서 로컬로 추출한 파일이 필요하다 (TODO.md).
- 패치에는 생성 파일(`configure`, `include/wine/server_protocol.h`, `server/request_*.h`)을 넣지 않고 flake 가 패치 뒤에 `autoreconf -f`·`tools/make_requests` 로 다시 만든다.
- 패치는 통합 트리에서 `scripts/wm-uwp-patches.sh` 로 뽑는다 (트리 구성은 그 스크립트 머리말).
- 예전 0017(지연 로드 실패 처리)은 wine-uwp 가 같은 수정을 갖고 있어 뺐고, 0018(패키지 정체성)은 wine-uwp 의 구현과 겹쳐 뺐다 (아래 절은 기록으로 남김).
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
| [0008](#0008-winewayland-surface) | winewayland.drv (`wayland_surface.c`) | layer-shell 트레이 메뉴/캐처, 알림 팝업 오버레이 레이어, subsurface 재부착·커서 상속, 미매핑 커밋 방지, geometry, configure 상태·ack 판정·size-limits 는 `winewayland-rs` |
| [0009](#0009-winewayland-pointer) | winewayland.drv (`wayland_pointer.c`) | 전체 화면 `ClipCursor` 완화, 컴포지터 그랩 버튼 해제, 트레이 메뉴 캐처 포인터 처리 |
| [0010](#0010-winewayland-window) | winewayland.drv (`window.c`, `waylanddrv.h`) | `winewayland-rs` 창 정책·configure 상태 머신·크기 제한 어댑터, 그랩 헬퍼, 빈 창·팝업 owner, 알림 팝업 오버레이·최소화 창 미매핑 |
| [0011](#0011-win32u-window-from-point-iconic-client) | win32u (`window.c`) | `WindowFromPoint` 데스크톱 폴백 NULL 반환, 최소화(`WS_MINIMIZE`) 창 client rect 비움 |
| [0012](#0012-win32u-vulkan-present) | win32u (`vulkan.c`, `window.c`) | 빈/숨긴 창 Vulkan present 생략(fence 시그널), 숨기기 전 진행 중 present 대기 (DXVK FIFO 멈춤 방지) |
| [0013](#0013-uiautomationcore-pattern-properties) | uiautomationcore (`uia_client.c`, `uia_com_client.c`, `uia_ids.c`) | `ValuePattern`·`LegacyIAccessible` 문자열 프로퍼티 및 `GetCurrentPropertyValue` 지원 |
| [0014](#0014-gdiplus) | gdiplus (`brush.c`, `graphics.c`) | 선형 그라데이션 회전 구현·경계 색 감김, 경로 그라데이션 브러시 변환 |
| [0015](#0015-winewayland-hwnd-frames) | wineserver (`window.c`, 프로토콜), win32u (`dce.c`), winewayland.drv (`hwnd_frames.c`), `gdi_driver.h`, `hwnd_dmabuf.h` | 다른 프로세스의 최상위 창 아래에 있는 창, 다른 프로세스 창이 owner 인 팝업에 그린 GDI 그림 표시 (GE-Proton wineland 구조) |
| [0016](#0016-win32u-bitmap-sfnt-outline-metrics) | win32u (`font.c`, `freetype.c`, `ntgdi_private.h`) | 비트맵 strike 만 있는 sfnt 폰트(CBDT 컬러 이모지)도 `GetOutlineTextMetrics` 가 값을 돌려줌 (LINE 채팅창 크래시) |
| ~~0017~~ | ntdll (`loader.c`), kernelbase (`loader.c`, `memory.c`), `winbase.h` | (빠짐: wine-uwp 에 같은 수정) 지연 로드 실패 처리를 Windows 와 맞춤, `SetProcessValidCallTargets` (.NET Native 스토어 앱 시작) |
| ~~0018~~ | kernelbase (`appmodel.c`, `version.c`), `appmodel.h` | (빠짐: wine-uwp 의 구현과 겹침) 패키지 정체성: `wm-appx run` 이 넘긴 패키지 그래프로 `GetCurrentPackage*` 등에 답함 |
| [0019](#0019-wineuwp-view-min-size) | wineuwp (`main.c`, wine-uwp 의 앱모델 호스트) | 스토어 앱 창의 최소 크기 (`ApplicationView.SetPreferredMinSize`), 아주 작게 줄였다 키우면 계산기가 멈추던 문제 |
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
- subsurface 창은 `WindowPosChanged` 에서 바로 다시 배치한다(0010). 위치만 바뀌면 다시 그릴 일이 없어 flush 를 기다리면 안 옮겨진다. niri 는 하위 표면도 commit 해야 새 위치를 보이므로 부모에 이어 자신도 commit 한다. 주인 창만 옮겨진 경우는 아직 따라가지 않는다.
- 최대화 창 geometry를 `rcWork`로 클리핑한다. `xdg_toplevel_set_min/max_size`에 보낼 값과 "바뀔 때만 전송"(niri configure 루프 방지) 판단은 `winewayland-rs`(`winewayland_win_state_size_limits`)가 하고, C는 결과만 보낸다. configure 상태(pending/requested/processing/current)와 어느 configure 를 ack 할지(`winewayland_win_state_ack_for_commit`)도 `winewayland-rs` 가 갖는다.
- owner 없는 최상위 도구 팝업(카카오톡 알림 등)용 포커스를 뺏지 않는 `wlr-layer-shell` 오버레이 역할(`wayland_surface_make_overlay_layer`). 앵커·마진은 `winewayland-rs` `compute_overlay_layer_layout`.
- 의도적으로 미매핑된 창의 `set_window_surface_contents`는 최신 버퍼만 보관하고 `committed = TRUE`(flush 스핀 방지), `wayland_client_surface_attach`는 `wl_subsurface` 파괴 전 `wl_surface_attach(NULL)`+`commit`으로 마지막 Vulkan 버퍼 해제를 보장한다.
- `wayland_surface` 가 `WinState` 를 소유한다(`rs_state`, surface 와 함께 만들고 해제). `wayland_surface_clear_role` 이 `winewayland_win_state_role_cleared` 로 configure 상태·컴포지터 전체화면·크기 제한 캐시·최소 추적 크기를 모두 초기화한다.
- `wayland_surface_reconfigure` 끝에서 `wayland_frames_update`(0015)를 불러, 다른 프로세스가 그리는 자식 창의 위치가 최상위 창의 commit 과 함께 적용되게 한다 (크기 조절 중 어긋나지 않음).

**확인**: `WINEDEBUG=+waylanddrv`에서 `using overlay layer`, `skipping map for minimized window` 로그.

---

## 0009 winewayland-pointer

**문제**: 화면 전체를 덮는 `ClipCursor`가 포인터를 가두고, 컴포지터로 이동/크기조절 grab을 넘긴 뒤 앱이 버튼 해제를 못 받아 마우스를 잡은 채 멈추며, 트레이 메뉴 캐처 클릭 시 캡처 없는 팝업이 닫히지 않는다.

**수정** (`dlls/winewayland.drv/wayland_pointer.c`)
- 화면 전체를 덮는 `ClipCursor`는 포인터 제약을 걸지 않는다.
- 컴포지터 그랩 전환 후 `MOUSEEVENTF_LEFTUP`을 합성하는 `wayland_pointer_release_left_button()` 추가.
- 트레이 메뉴 캐처 클릭 시 메뉴 바깥 좌표 이동 및 캡처 없는 팝업에 `WM_CANCELMODE` 전송.
- 커서 모양은 `get_cursor_shape`(알아내기)와 `wayland_pointer_apply_shape`(적용)로 나눠, 자기 커서·다른 프로세스 커서·메뉴 캐처가 같이 쓴다.

---

## 0010 winewayland-window

**문제**: 팝업/그림자/장식 창의 managed 오판, 0×0 빈 창(Delphi `TApplication`) 매핑, owner 없는 팝업의 독립 창화, 앱 자체 드래그 이동, 크기·전체화면·최대화·리사이즈 configure 상태 전이 충돌, 카카오톡 알림 팝업의 타일링·포커스 탈취와 겹친 알림의 잘못된 부착, 트레이로 숨긴 창이 `SW_SHOWMINNOACTIVE`로 다시 튀어나옴, 트레이에서 다시 연 창의 최소 크기 소실.

**수정** (`dlls/winewayland.drv/window.c`, `waylanddrv.h`, `winewayland_rs.h`, `rust/crates/winewayland-rs/src/{geom,policy,window_state,toplevel,owner}.rs` — 상세는 [rust/PATCHES.md](rust/PATCHES.md#winewayland-rs) 참고)
- `winewayland-rs` 의 C 선언(함수·구조체·상수)은 `winewayland_rs.h` 한 곳에 둔다. 다른 패치가 쓰는 SNI·frames 선언도 여기 있다. 사각형은 `struct wayland_rs_rect` 하나다.
- `managed`/`resizeable`, 팝업 부착(`can_attach_popup_to_toplevel`: 관리 창에만), 독립 오버레이 팝업 판정, 최소화 창 미매핑(`should_skip_minimized_map`)은 `winewayland-rs` 정책 함수를 부른다.
- `wayland_configure_window`는 입력을 모아 `WinState` 상태 머신(`winewayland_win_state_on_configure`)의 결정을 적용한다. configure 상태·컴포지터 전체화면·최소 추적 크기·크기 제한 캐시의 원본은 `WinState`(`wayland_surface` 소유)이고 C에는 복사본을 두지 않는다. 결정 실패 시에도 configure 크기로 리사이즈 후 ack, 배리어 이후 크기 불변 ack는 `processing` 의 serial 이 배리어를 낸 configure 와 같을 때만.
- `SC_MOVE`/`SC_SIZE`/앱 드래그 이동을 `wayland_start_compositor_grab()` 헬퍼로 통합한다.
- 0×0 빈 창 매핑 방지, owner 없는 팝업의 활성/근접 toplevel 부착, 트레이 메뉴 클릭 직후 layer-shell 전환을 수행한다.
- 그림자 창(owner 를 사방 64px 이내로 감싸는 테두리 없는 layered 창, `is_owner_shadow`)은 toplevel 이 아니라 owner 의 subsurface 로 붙이고 입력을 받지 않는다. owner 가 화면에 없으면 띄우지 않는다.
- 크기 고정 판정(`decide_window_resizeable`): 테두리 없는 창의 `WS_MAXIMIZEBOX` 는 owner 가 없을 때만(FL Studio 메인 창) 크기 조절 가능으로 본다. owner 가 있는 테두리 없는 창은 대화상자라 min=max 로 크기를 고정한다. WinForms `FormBorderStyle.None` 폼은 `MaximizeBox` 기본값 때문에 이 비트가 남아, 교보eBook 로그인 창(둥근 창 영역)이 niri 타일로 늘어나 영역 밖이 드러나고 웹뷰가 잘렸다.
- `WM_WAYLAND_FRAMES_WAKE`·`wayland_window_config.client_rect`(0015 가 씀), 창 이동·숨김·파괴 때 `wayland_frames_window_changed`/`_destroyed` 호출.

**확인**: `wm-rust-test` (`scenario_*`, `role_cleared_resets_everything`, `ack_for_commit_picks_processed_then_initial_then_current` 등).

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

## 0012 win32u-vulkan-present

**문제**
- 최소화(`0×0`) 창에서 DXVK(`VK_KHR_swapchain_maintenance1`)가 present할 때 present fence가 시그널되지 않아, 트레이에서 다시 열면 렌더 스레드가 `vkWaitForFences`에서 멈춘다.
- 카카오톡 알림 팝업이 사라지는 순간(또는 창을 트레이로 숨기는 순간) 앱 전체가 멈춘다.

**원인**
- 빈 창에 호스트 present를 보내거나, 조기 `VK_ERROR_OUT_OF_DATE_KHR` 반환 시 `VkSwapchainPresentFenceInfoKHR` fence를 시그널하지 않으면 DXVK가 스왑체인 재생성 시 그 fence를 무한 대기한다.
- 창을 숨기면 winewayland가 Wayland 표면을 내리는데, 그때 Qt 렌더 스레드의 present가 진행 중이면 Mesa(FIFO)가 이전 프레임의 `wl_surface.frame` 콜백을 기다린다. 화면에서 빠진 표면에는 컴포지터가 콜백을 보내지 않아 `dxvk-submit`이 `wl_display_poll`에서 영원히 멈추고, 렌더 스레드와(창을 숨길 때 렌더 스레드를 기다리는) 메인 스레드가 연쇄로 멈춘다.

**수정** (`dlls/win32u/{vulkan.c, window.c, win32u_private.h}`)
- acquire: 창 client rect가 없거나 비었거나, 숨기는 중·숨긴 창이거나, 스왑체인을 만든 뒤 숨겼다 보였으면(`unmap_serial` 불일치) `VK_ERROR_OUT_OF_DATE_KHR`.
- present: 같은 조건이면 호스트 present를 생략하되 wait semaphore 소비와 함께 present fence를 `vkQueueSubmit`으로 시그널하고 `VK_ERROR_OUT_OF_DATE_KHR`.
- toplevel별 present 상태(진행 중 present 수, 숨기는 중, `unmap_serial`)를 두고, `apply_window_pos`에서 숨김·최소화 전환이면 driver `WindowPosChanged` 전에 진행 중 present가 끝나길 최대 1.5초 기다린다 (niri는 가려진 표면에도 1Hz로 콜백을 보내므로 매핑된 동안에는 끝난다). 창 파괴(`detach_client_surfaces`)도 같다.

**확인**: `WINEDEBUG=+vulkan`의 `skipping present to empty/hidden window ..., signaling fence`, `WINEDEBUG=warn+win`에서 `timed out waiting for in-flight present`가 없어야 한다. 멈춤 조사 시 `scripts/wm-freeze-dump` 스택의 `wsi_wl_swapchain_queue_present > wl_display_poll`이 이 증상이다.

---

## 0013 uiautomationcore-pattern-properties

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

## 0014 gdiplus

**문제**: 교보eBook(.NET Framework) 리더가 그림자를 그리다 `System.NotImplementedException: LinearGradientBrush.RotateTransform`으로 종료한다.

**원인**: Wine의 `GdipRotateLineTransform`이 `NotImplemented`를 돌려주는 스텁이었다 (Scale·Translate·Multiply는 구현돼 있음).

**수정** (`dlls/gdiplus/brush.c`): 다른 변환 함수처럼 `GdipRotateMatrix(&brush->transform, ...)`를 호출한다.

**확인**: 교보eBook의 이용안내 창이 예외 없이 뜬다 (2026-12-07).

**그림자가 깨져 보이던 문제** (2026-12-08, `dlls/gdiplus/graphics.c`)
- 모서리: 경로 그라데이션 브러시를 `GdipSetPathGradientTransform` 으로 옮겨 네 곳을 칠하는데 변환이 무시돼 왼쪽 위만 그려졌다. 브러시 경로와 중심점에 변환을 적용한다.
- 얇은 진한 선: 90도 회전한 선형 그라데이션은 시작점의 위치가 부동소수점 오차로 0 바로 아래가 되어 끝 색으로 감겼다. 끝에 붙은 값은 시작으로 본다.
- 확인: 앱과 같은 순서로 그린 그림자의 불투명도 (모서리 `57 0 0 0` → `57 60 64 60`, 위쪽 바깥 줄 `100` → `0`)와 교보eBook 화면.

---

## 0015 winewayland-hwnd-frames

**문제**: 교보eBook 로그인 창의 WebView2처럼, **다른 프로세스**의 창 아래에 자식 창을 만들어 그리면 화면에 아무것도 안 나온다. 이전 구현(이름 있는 section + 윈도 메시지)은 창 크기 조절 때 자식 위치가 어긋나고 불안정했다.

**원인**: X11은 남의 창에 바로 그리지만 Wayland 버퍼는 프로세스 안에만 있다. win32u는 이런 창의 DC에 그릴 표면을 주지 않았다.

**수정** — 구조는 GE-Proton11-6 이 쓰는 wine-wineland(Erhan Bilgili, 브랜치 `wineland_20260713-reorg`)의 hwnd_dmabuf 다리를 따랐다 (`winewayland, win32u: Add cross-process dmabuf compositing`, `win32u: Forward foreign GDI window surfaces on Wayland`). GPU(dmabuf) 생산자는 가져오지 않았다. 호스트 그림 보존(punch-through)과 다른 프로세스의 owned 팝업은 아래처럼 직접 구현했다.
- wineserver (`server/window.c`, `protocol.def` 끝에 요청 5개, 프로토콜 974): 창마다 소켓쌍 채널을 두고, 생산자(`hwnd_dmabuf_get_channel`/`release_channel`)와 최상위 창 프로세스만 가져갈 수 있는 수신자 끝(`hwnd_dmabuf_claim_channel`)을 준다. `hwnd_list_dmabuf_frames` 는 최상위 창 아래에서 다른 프로세스가 그리는 창을 위→아래 순으로, 최상위 client 기준 좌표와 보이는 영역(창 영역·형제 가림 반영)과 함께 돌려준다. 요청을 끝에 붙여 다시 빌드하지 않는 모듈의 요청 번호는 그대로다 (ntdll·wineserver 는 0001 이 함께 빌드).
- `include/wine/hwnd_dmabuf.h`: release 구조체와 서버 요청 래퍼. 설명자·목록 구조체는 `protocol.def` (GE 와 같은 배치).
- `dlls/win32u/dce.c`: 최상위 창이 다른 프로세스인 창의 client DC 에 드라이버가 표면을 준다 (`window_surface_set_foreign_provider`, window DC 는 제외). `window_surface_register_foreign` 으로 그 표면을 idle flush 목록에 넣어, 수신자가 슬롯을 늦게 돌려줘 못 보낸 프레임을 다시 보낸다.
- `hwnd_frames.c` 생산자: 창마다 공유 메모리 슬롯 3개, 설명자와 슬롯 fd 를 `SCM_RIGHTS` 로 보내고 최상위 창을 깨운다 (`WM_WAYLAND_FRAMES_WAKE`). 크기가 바뀌면 새 표면(새 생산자 id·세대)을 만든다.
- `hwnd_frames.c` 수신자: 깨우거나 최상위 창이 reconfigure 할 때 서버 목록을 받아 창마다 입력을 받지 않는 `wl_subsurface`(+ viewport)에 슬롯을 `wl_shm` 버퍼로 얹고, 컴포지터가 놓으면 슬롯을 돌려준다. 붙이기 전에 밀린 프레임은 DROPPED, 사라진 창은 ORPHANED 로 돌려준다.
- 판정은 `winewayland-rs` `frames.rs` ([rust/PATCHES.md](rust/PATCHES.md)). C 는 소켓·section·Wayland 호출만 한다.
- **punch-through** (`window_surface.c`, `hwnd_frames.c`, `window.c`·`waylanddrv.h` 는 0010): view 의 `wl_subsurface` 는 부모 표면 **아래**에 `place_below` 로 둔다. 서버가 `hwnd_dmabuf_get_visible_region`(protocol 974)으로 준 창의 보이는 영역(형제 가림·최상위 client 기준)을 `frames.rs` `view_holes` 가 부모 표면 좌표 구멍으로 바꾸고, 부모의 window surface flush 가 그 구멍을 ARGB 투명(0)으로 뚫는다. 창 표면 버퍼는 늘 ARGB 이고(XRGB 로 첫 커밋을 한 표면이 나중에 ARGB 로 바뀌면 niri 가 그 아래 창을 계속 안 그린다), 불투명 영역은 `wl_surface.set_opaque_region`(표면 전체에서 구멍을 뺀 것)으로 알린다 (`set_window_surface_opaque_region`; 레이어드·모양 있는 창은 알파가 있어 지정하지 않음). 창 영역(`SetWindowRgn`, 둥근 모서리 등)으로 보이는 영역이 직사각형이 아니면 view 는 사각형마다 **조각**(서브서피스) 하나씩으로 나눠 같은 버퍼를 `viewport` 로 잘라 얹는다 (`view_pieces`: 조각은 최대 16개이고 그보다 많으면 이웃한 사각형을 합친다, 256개를 넘으면 경계 상자 하나). 경계 상자 하나로 얹으면 부모의 잘려 나간 모서리 자리로 view 가 비친다 (교보 로그인 창 아래 모서리에 회색 삼각형). 구멍이 바뀌면(버전) 전체를 다시 복사하고, 최상위 창 스레드가 idle 일 때 flush 하도록 표면을 dirty 로 표시한다 (`wayland_window_surface_invalidate`). 호스트가 자식 위에 그린 GDI 그림(자식이 가리지 않는 부분)과 같은 프로세스 자식 창이 형제 순서대로 보인다.
- **다른 프로세스의 owned 팝업** (`server/window.c`, `window_surface.c`, `hwnd_frames.c`, `window.c`·`waylanddrv.h` 는 0010): 웹뷰가 띄우는 링크 말풍선·툴팁(WS_POPUP, owner 가 교보 창)이 niri 에 따로 창으로 떴다. owner 사슬에서 처음 만나는 다른 프로세스 창의 최상위 창이 **호스트**가 되어, 팝업을 자기 위(`place_above`) 하위 표면으로 보인다. 팝업 프로세스는 Wayland 표면을 만들지 않고 window surface 를 생산자로 쓴다 (`wayland_create_hosted_popup_surface`; win32u 가 이미 idle flush 목록에 넣으므로 다시 넣지 않는다 — 두 번 넣으면 목록이 순환해 CPU 를 다 쓴다). 서버 `hwnd_list_dmabuf_frames` 는 호스트 아래 창 다음에 이런 팝업과 그 자손(웹뷰 GPU 프로세스의 자식 창)을 `HWND_DMABUF_FRAME_POPUP` 표시와 함께 준다. 팝업 쪽 표면은: 처음 만들 때 비어 있는(전부 0) 프레임은 보내지 않고(오래 안 띄우다 띄우면 검게 보였다), 128 단위 크기로 잡아 말풍선이 글자 따라 커질 때 생산자·채널을 새로 만들지 않으며(말풍선이 늘어날 때 깜빡임), 첫 그림에 알파가 있으면 ARGB 로 보낸다(앱이 칠하지 않은 가장자리가 검게 보이지 않게).
- 커서(`wayland_pointer.c`, 0009): 다른 프로세스의 커서 핸들은 읽을 수 없어서, 포인터 아래 창에 커서 모양을 물어본다.

**주의**: Wine 의 `TRACE` 인자는 채널이 꺼지면 평가되지 않는다. 생산자 id 를 만드는 호출(`winewayland_frames_producer_channel_opened`)이 `TRACE` 인자 안에 있어서, `WINEDEBUG` 없이는 id 가 0 이라 수신자가 모든 프레임을 버렸다 (고침: 호출을 밖으로 뺌).

**Wayland 프로토콜**: 2026-12-08 첫 시험에서 서버 목록 버그로 같은 창이 여러 번 와 `wl_subsurface.place_above(자기 자신)` 이 나갔고, smithay 0.7.0 이 프로토콜 오류 대신 패닉해 niri 가 죽었다 (smithay 쪽 보고서는 `.cache/handoff/smithay-subsurface-reorder-panic.md`). 지금은 쌓기 요청을 `frames.rs` 가 만들어 기준이 늘 부모이거나 같은 부모에 붙은 다른 view 이고, 같은 창이 두 번 오면 건너뛴다. `wp_viewport.set_source` 는 고정소수점으로 계산해 늘 버퍼 안에 있다. 단위 테스트로 고정.

**한계**: 자식 창이 반투명(알파)이면 합성되지 않는다 (불투명만). 다른 프로세스 owned 팝업은 처음 그림에 알파가 있을 때만 알파를 쓴다. 교보 링크 말풍선의 왼쪽 아래에 회색 삼각형이 남는다 (원인 미확인, 말풍선을 그리는 쪽 그림으로 보임). 구멍이 많은 창(32개 초과, 최상위 전체 256개 초과)은 경계 사각형으로 뭉쳐 그 사이 호스트 그림이 가려질 수 있다. GPU 로 그리는 생산자는 지원하지 않는다. 웹의 사용자 지정 커서는 화살표로 보인다.

**WebView2**: GPU 그리기는 되지 않는다. 시험한 prefix에서는 `msedgewebview2.exe`에만 내장 `dxgi`·`d3d11`·`d3d10core`를
쓰도록 DllOverrides(`HKCU\Software\Wine\AppDefaults\msedgewebview2.exe\DllOverrides`)를 넣는다. 패치가 아니라 prefix 설정이고, `scripts/gen-prefix-reg.py` 가 만들어 wiku 가 prefix 에 적용한다. GPU 경로가 실패한 뒤 소프트웨어 그리기로 넘어가서 처음 뜨는 데 오래 걸린다.

**확인** (2026-12-08, 중첩 niri 안에서): 1·2·3 프로세스가 자식 창에 그리는 시험 프로그램 6칸 표시와 크기 조절, 교보eBook 로그인 창 표시 (0010 의 고정 크기 판정과 함께). 로그는 `WINEDEBUG=+waylanddrv` (`producer_flush`, `wayland_frames_update`).

---

## 0016 win32u-bitmap-sfnt-outline-metrics

**문제**: LINE 26.7 은 채팅창을 열면 `Qt6Core.dll` 의 `QString::fromUtf16` 안에서 접근 위반으로 죽는다 (Wine 은 크래시 메시지 없이 `exit_code=0xC0000005` 만 남김).

**원인**: 시스템에 `Noto Color Emoji`(CBDT 비트맵 컬러 이모지 폰트)가 있다. Wine 은 이 폰트를 시스템 폰트 목록에는 올리지만 FreeType 은 outline 이 없다고 보고(`FT_IS_SCALABLE` 거짓, `units_per_EM`·bbox 가 0), 그래서 `GetOutlineTextMetricsW` 가 0 을 돌려줬다. LINE 의 Qt 는 0 을 확인하지 않고 빈 버퍼의 `OUTLINETEXTMETRICW` 이름 오프셋(쓰레기 값 1)에 버퍼 주소를 더해 `QString::fromWCharArray` 로 넘기고, 홀수 주소에 16바이트 정렬 SSE 로드(`pcmpeqw`)를 해서 죽는다. 실제 Windows 는 이런 sfnt 폰트에도 테이블(OS/2, hhea, head, post, name)에서 만든 값을 준다.

**수정**: 비트맵 strike 만 있는 sfnt 폰트용 별도 경로를 `GetOutlineTextMetrics` 에만 둔다.
- `freetype_set_outline_text_metrics` 는 의미를 그대로 둔다 ("TRUE = scalable 아웃라인 폰트". 폰트 열거(`get_face_enum_data`)의 `-lfHeight / otmEMSquare` 등 내부 5곳이 이 전제를 쓴다). 처음 시도한 대로 이 함수가 비트맵 폰트에도 TRUE 를 주게 하면 열거에서 0 나누기가 나서 LINE 이 시작하자마자 죽는다.
- 본체를 `freetype_set_outline_text_metrics_ex(font, bitmap_sfnt)` 로 빼고, `bitmap_sfnt` 가 참이면 non-scalable 이어도 sfnt 이면 계속한다. FreeType 이 0 으로 두는 `units_per_EM`·bbox 는 `head` 테이블에서 읽는다.
- 새 백엔드 훅 `get_bitmap_outline_text_metrics`(`freetype_get_bitmap_outline_text_metrics`): `font->otm` 과 `ntmAvgWidth` 를 저장해 두고 위 함수로 전체 구조체를 만든 뒤 복원한다. 비트맵 strike 의 텍스트 메트릭(`GetTextMetrics` 등)은 그대로이고, 이름 4개는 복사본이라 호출자가 해제한다.
- `font.c`: 이름 오프셋을 채우는 코드를 `copy_outline_text_metrics` 로 빼서 두 경로가 함께 쓴다. `font_GetOutlineTextMetrics` 는 scalable 이 아니면 바로 0 을 돌려주던 것을 새 훅을 먼저 시도하도록 바꿨다. .fon 같은 비-sfnt 비트맵 폰트는 전과 같이 0.

**확인**: 같은 조건의 시험 프로그램(`GetOutlineTextMetricsW` 로 `Noto Color Emoji`·Tahoma·Malgun Gothic·Arimo)에서 이모지가 `size=0` → `size=350`(이름 오프셋 232/282/266/316, 모두 짝수), 나머지 폰트는 그대로. LINE 26.7 채팅창을 열어도 더 이상 죽지 않는다. 로그는 `WINEDEBUG=+font`.

---

## 0017 store-apps-loader (빠짐)

**문제**: Windows 11 계산기(.NET Native UWP)가 `mrt100_app.dll` 초기화 중 접근 위반으로 죽는다 (`"mrt100_app.dll" failed to initialize`).

**원인**: 지연 로드(`LdrResolveDelayLoadedAPI`)가 Windows 와 세 가지가 달랐다.
- 실패 처리 훅에 넘기는 `DELAYLOAD_INFO` 에서 이름으로 import 한 경우에도 `Description.Ordinal`(32비트)만 썼다. `Name` 포인터와 공용체라 위쪽 32비트가 쓰레기로 남아, 훅이 이름을 비교하다 죽었다.
- DLL 로드 실패에도 훅을 이유 4(`dliFailGetProc`)로만 불렀다. 이유 3(`dliFailLoadLib`)으로 불러 다른 모듈을 받을 기회가 없었다.
- 훅이 NULL 을 돌려주면 그대로 NULL 을 반환해, 앱이 주소 0 으로 뛰었다. Windows 는 시스템 훅으로 넘기고 `ERROR_DELAY_LOAD_FAILED`(0x505) 예외를 낸다. `mrt100_app.dll` 은 디버거용 `mrt100.dll!GetManagedRuntimeService` 를 `__try` 로 부르고 이 코드만 잡아 기본값으로 넘어간다.
- 또 `SetProcessValidCallTargets`(CFG) 가 stub 이라 없었다. `mrt100_app.dll` 은 이 함수가 없으면 자기 훅으로 대체하지만 위 이름 버그 때문에 그 경로도 깨졌다.

**수정**:
- ntdll `LdrResolveDelayLoadedAPI`: `DELAYLOAD_INFO` 를 `fill_delayload_info` 로 채우며 이름이면 `Description.Name`. DLL 로드 실패 → 훅 이유 3, 돌려받은 모듈로 함수를 다시 찾음. 함수 찾기 실패 → 훅 이유 4. 훅이 NULL 이면 시스템 훅.
- kernelbase `DelayLoadFailureHook`: `EXCEPTION_WINE_STUB` 대신 `ERROR_DELAY_LOAD_FAILED` 예외 (ERR 로그는 그대로).
- kernelbase `SetProcessValidCallTargets`: Wine 은 CFG 를 강제하지 않으므로 모든 항목에 `CFG_CALL_TARGET_PROCESSED` 를 표시하고 성공. `winbase.h` 에 `CFG_CALL_TARGET_INFO` 추가.

**확인**: `wm-appx` 로 설치한 계산기 11.2607 을 의존 패키지 폴더를 `WINEPATH` 에 넣어 실행하면 .NET Native 런타임 초기화를 지나 앱 코드가 `Windows.UI.Xaml.Application` 을 활성화하는 데까지 간다 (그 다음은 XAML·MRT 가 없어 멈춤). 로그는 `WINEDEBUG=+seh,+loaddll,+combase`.

---

## 0018 kernelbase-appmodel (빠짐)

**문제**: 패키지 정체성 함수(`GetCurrentPackageFullName`·`FamilyName`·`Path`·`Id`·`Info`, `GetCurrentApplicationUserModelId`, `GetPackagePathByFullName`, `GetPackagesByPackageFamily`)가 모두 stub 이라, 스토어 앱이 자기 패키지·의존 프레임워크 폴더를 찾을 수 없다.

**원인**: Wine 에는 패키지 설치와 "프로세스에 패키지 붙이기"가 없다.

**수정**: 새 파일 `dlls/kernelbase/appmodel.c` 로 옮겨 구현한다 (`version.c` 의 stub 은 지움). 판단은 하지 않는다.
- 패키지 그래프는 호스트 도구 `wm-appx run`(`appx/src/graph.rs`)이 계산해 환경 변수로 넘긴다: `WINEMIKU_PACKAGE_GRAPH`(full name `;` 목록, 본 패키지가 처음), `WINEMIKU_PACKAGE_APP_ID`. 이름은 `graph.rs` 의 `ENV_*` 와 같아야 한다.
- 각 패키지의 경로·family·게시자·프레임워크/리소스 여부는 `wm-appx` 가 쓴 `HKCU\...\AppModel\Repository\Packages\<FullName>` 에서 읽는다. 본 패키지가 등록돼 있지 않으면 정체성 없음.
- `GetCurrentPackageInfo` 필터: `HEAD` = 본 패키지, `RESOURCE` = 리소스 패키지, `DIRECT`·`STATIC` = 프레임워크. 필터가 없으면 셋 다.
- `GetPackageFullName`·`FamilyName`·`GetApplicationUserModelId` 는 자기 프로세스만 (다른 프로세스는 "패키지 없음").
- `appmodel.h` 에 `PACKAGE_INFO`, `PACKAGE_FILTER_*`/`PACKAGE_PROPERTY_*`, 함수 선언 추가. 디버그 채널 `appmodel`.

**확인**: mingw 시험 프로그램을 `wm-appx env` 의 환경으로 돌리면 계산기 full name·family·경로·AUMID(`...!App`)·`PACKAGE_ID`(게시자 포함)·그래프 8개(플래그 0/2/1)가 나오고, 환경 변수 없이는 `APPMODEL_ERROR_NO_PACKAGE`. 로그는 `WINEDEBUG=+appmodel`.

---

## 0019 wineuwp-view-min-size

**문제**: 실제 niri 에서 계산기 창 가장자리를 끌어 아주 작게 줄였다가 다시 키우면 계산기만 완전히 멈춘다. 로그에는 `stowed exception hr 0x8000000b`(E_BOUNDS) 와 `hosted UWP, ignoring FailFast` 가 여러 번 나오고, 그 뒤 로더 잠금(fls) 교착.

**원인**: wine-uwp 의 앱모델 호스트(`wineuwp`)가 `ApplicationView` 최소 크기를 다루지 않았다. `SetPreferredMinSize` 는 아무것도 안 하고, `PreferredMinSize` 는 0x0, CoreWindow 에는 최소 크기 강제가 없다. 그래서 창이 몇 픽셀까지 줄어들고, XAML 이 레이아웃에서 E_BOUNDS 를 낸다. Windows 라면 fail-fast 로 끝날 일을 wine-uwp 는 무시하고 계속해, 상태가 깨진 채 멈춘다. wine-uwp 원본(11.22, 우리 패치 없음)에서도 같은 조작으로 예외 9회·숫자 표시칸이 비는 것이 재현돼 wine-uwp 자체 문제다.

**수정**: Windows 와 같은 규칙으로 최소 크기를 둔다.
- 기본 최소 view 크기 500x320 (96 dpi 기준 클라이언트 영역).
- `SetPreferredMinSize`: 0x0 이면 기본값, 아니면 너비 192..500, 높이 48..500 으로 잘라 저장. `PreferredMinSize` 는 저장한 값을 돌려준다.
- CoreWindow 서브클래스의 `WM_GETMINMAXINFO`: 원래 처리 뒤 최소 view 크기를 창 DPI 로 늘리고 `AdjustWindowRectExForDpi` 로 테두리를 더해 `ptMinTrackSize` 를 올린다. winewayland 는 이 값을 xdg_toplevel 최소 크기로 넘기므로 컴포지터 쪽 끌기도 막힌다.

**확인**: 화면 없는 sway 안 중첩 niri 에서 계산기를 띄우고 `SetWindowPos` 로 1200x850 → 40x40 → 1200x850 을 조금씩 끄는 시험 프로그램(`.cache/wine-uwp/tools/wresize.c`, `calc-niri-resize.sh`)으로, 고치기 전에는 예외 9회·숫자 표시칸 빔, 고친 뒤에는 창이 508x354 에서 멈추고 예외 0회·교착 없음·되돌린 뒤 화면 정상. 로그는 `WINEDEBUG=+wineuwp`.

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
- **이모지**: 시스템의 `Noto Color Emoji`는 컬러 비트맵(CBDT)이라 GDI로 그릴 수 없다. 글리프를 GDI(`GGO_GRAY8_BITMAP`)로 요청하면 컬러 비트맵을 1비트로 억지 변환한 듬성듬성한 점(전체의 7%)이 나오고, GDI 글꼴 엔진을 쓰는 Qt 앱(LINE)에서는 네모로 보인다 (DirectWrite 엔진 `QT_QPA_PLATFORM=windows:fontengine=directwrite` 도 마찬가지였다). Windows 앱은 이모지를 `Segoe UI Emoji` 이름으로 찾으므로 윤곽선이 있는 흑백 Noto Emoji(`noto-fonts-monochrome-emoji`, 가변 -> 고정 400)를 그 이름으로 등록한다. 이모지가 글자색 흑백으로 보인다. 컬러 이모지는 Wine `dwrite` 와 Qt 쪽 지원이 필요해서 하지 않았다.
- Wine의 DirectWrite는 레지스트리 `FontSubstitutes`를 보지 않고(GDI·Qt는 본다), `HKLM\...\Fonts`에 등록된 파일만 본다.
  그래서 대체가 아니라 **이름 자체를 바꿔 등록**한다.

### 레지스트리 ([scripts/gen-prefix-reg.py](scripts/gen-prefix-reg.py))

- 위 폰트 등록(`HKLM\...\Fonts`), `Replacements`, `FontSubstitutes`(굴림·돋움·바탕·궁서 → Malgun Gothic, `*체` → Noto Sans Mono CJK KR,
  `Helvetica Neue` → Malgun Gothic: LINE 설치기가 요청하고 `GetGlyphIndices`로 그려서 FontLink가 안 먹는다).
- `FontLink`: Tahoma, Segoe UI, Arial 등 한글이 없는 서양 UI 폰트에 한글 폴백 (GDI용).
- `HKCU\Software\Wine\Explorer\ShowSystray=0`: explorer의 대체 트레이 창 끄기 (0007이 바로 보낸다).
- `HKCU\Software\Wine\AppDefaults\msedgewebview2.exe\DllOverrides`: `dxgi`·`d3d11`·`d3d10core` = builtin (WebView2 의 GPU 프로세스가 DXVK 대신 내장 dxgi 를 쓰도록. wiku 의 전역 DXVK 토글보다 앱별 설정이 우선).

Wayland 드라이버(`Graphics=wayland`), DXVK DllOverrides, winemenubuilder 끄기는 wiku 토글이 이 파일 **다음에** 적용한다.
이 스크립트를 고치면 다음 실행 때 자동으로 다시 적용된다 (개발 셸에서는 `nix develop`을 다시 할 것).
