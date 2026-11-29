# 패치 설명

`patches/*.patch`는 Wine(wine-staging), `patches/dxvk/*.patch`는 DXVK에 얹는다. 이름순으로 적용한다.
(0002는 winemenubuilder의 `Exec=`를 바꾸는 패치였는데, wiku가 메뉴를 직접 만들면서 필요 없어져 지웠다. 번호는 그대로 둔다.)
마지막 절은 패치가 아니라 prefix에 넣는 레지스트리·폰트 설명이다.

각 패치마다 **문제**, **원인**, **수정**, **확인·끄기** 순서로 적는다. 로그는 `WINEDEBUG=<채널> wm-run app.exe`.

| 패치 | 모듈 | 한 줄 |
|---|---|---|
| [0001](#0001-uac-normal-user) | ntdll, shell32, server | 일반 실행을 앱에 "관리자 아님"으로 보고 |
| [0003](#0003-winewayland-noactivate-popup) | winewayland.drv | 메뉴·툴팁 팝업이 포커스를 뺏지 않게 |
| [0004](#0004-winewayland-systray-sni) | winewayland.drv | 트레이 아이콘을 StatusNotifierItem(D-Bus)으로 |
| [0005](#0005-wintrust-builtin-signature) | wintrust | 내장 DLL에 가짜 "Microsoft Windows" 서명 |
| [0006](#0006-gdi32-setbkmode-invalid) | gdi32 | `SetBkMode`에 이상한 값을 주면 투명으로 |
| [0007](#0007-winewayland-systray-menu-probe) | winewayland.drv | 바가 클릭 좌표를 안 주면(wayle) 트레이 메뉴를 포인터 위치에 |
| [0008](#0008-win32u-placement-unset-pos) | win32u | `SetWindowPlacement`의 (-1,-1) 위치는 "지정 안 함" |
| [0009](#0009-winewayland-maximize-work-area) | winewayland.drv | 작업 영역(바 제외)을 최대화 크기에서 배우고, 최대화·복원을 Windows처럼 |
| [0010](#0010-winewayland-unfullscreen-size) | winewayland.drv | 컴포지터가 전체화면을 풀면 창을 이전 크기로 |
| [0011](#0011-winewayland-subsurface-reparent) | winewayland.drv | owner surface가 새로 만들어지면 subsurface를 다시 붙이기 (FL Studio 즉시 종료) |
| [0012](#0012-borderless-maximized-not-fullscreen) | winewayland.drv | 테두리 없는 최대화(버튼) 창은 전체화면 대신 최대화 |
| [0013](#0013-winewayland-size-limits) | winewayland.drv | 최대화 버튼 창은 크기 조절 가능, xdg 크기 제한은 바뀔 때만 보내기 |
| [0014](#0014-winewayland-keep-managed) | winewayland.drv | 보이는 동안 관리 창은 관리 창으로 유지 (팝업 순간이동) |
| [0015](#0015-winewayland-empty-window) | winewayland.drv | 크기 0인 창(Delphi `TApplication`)은 화면에 안 띄우기 |
| [0016](#0016-winewayland-screen-clip) | winewayland.drv | 화면 전체를 덮는 `ClipCursor`는 가두지 않기 |
| [0017](#0017-winewayland-popup-owner) | winewayland.drv | owner 없는 팝업(말풍선·로고)은 바로 아래 창에 붙이기 |
| [0018](#0018-winewayland-app-drag-move) | winewayland.drv | 버튼을 누른 채 앱이 창을 옮기면 컴포지터 이동으로 넘기기 |
| [0019](#0019-winewayland-popup-active-owner) | winewayland.drv | 활성 창 위에 뜬 비관리 팝업은 활성 창의 subsurface로 |
| [0020](#0020-winewayland-unmapped-surface-commit) | winewayland.drv | 역할 없는 숨은 surface에 버퍼 커밋 방지, 역할 해제 전 버퍼 분리 (LINE 멈춤) |
| [0021](#0021-winewayland-compositor-fullscreen) | winewayland.drv | 컴포지터 전체화면 유지·복원, 최대화 `rcWork` 클리핑·DPI 보정, 리사이즈 화면 안 보정 |
| [0022](#0022-winewayland-resize-min-size-ack) | winewayland.drv | 최소 크기(`WM_GETMINMAXINFO`) 전달, 크기 불변 configure 즉시 ack, `SC_MOVE`/`SC_SIZE` 버튼 해제 |
| [0023](#0023-winewayland-topmost-popup) | winewayland.drv | 테두리 없는 `WS_EX_TOPMOST` 팝업을 비관리(subsurface)로, 새 subsurface는 부모 커서 상속 |
| [0024](#0024-winewayland-single-mode-pos) | winewayland.drv | 단일 모드 출력의 `DM_POSITION` 보존 (보조 모니터 `rcMonitor`/`rcWork` 붕괴 방지) |
| [0025](#0025-winewayland-systray-menu-dismiss) | winewayland.drv | 트레이 메뉴 캐처에서 캡처 없는 팝업 닫기, 그림자 창 가로채기 방지, 전 출력 캐처·커서 유지 |
| [0026](#0026-winewayland-shadow-decoration) | winewayland.drv | 그림자·장식 창(`WS_POPUP \| WS_CHILD` 등)이 독립 창으로 뜨거나 다른 창에 재부착되지 않게 |
| [0027](#0027-wpnapps-freedesktop-notifications) | wpnapps | WinRT Toast 알림(`XmlDocument`·`ToastNotification`)을 `org.freedesktop.Notifications`(D-Bus)로 전달하고 클릭 콜백 연결 |
| [0028](#0028-wpnapps-rust-dbus) | wpnapps | `wpnapps.so`의 D-Bus 알림 구현을 Rust(`wpnapps-rs`, `zbus`)로 이식하고 `libdbus` 의존성 제거 |
| [0029](#0029-winewayland-rust-sni) | winewayland.drv | `wayland_systray` SNI D-Bus 구현을 Rust(`winewayland-rs`, `zbus`)로 이식하고 `libdbus` 의존성 제거 |
| [0030](#0030-winewayland-rust-policy-grab) | winewayland.drv | 창 정책(`managed`/`resizeable`/클램핑)을 Rust(`winewayland-rs`)로 이식, 컴포지터 그랩 헬퍼 통합 |
| [0031](#0031-winewayland-rust-configure) | winewayland.drv | `wayland_configure_window` 크기·전체화면·최대화 상태 머신을 Rust(`winewayland-rs`)로 이식 |
| [dxvk 0001](#dxvk-0001-d3d11-auto-generate-mips) | DXVK d3d11 | 큰 이미지를 작게 그릴 때 숨은 mipmap |

---

## 0001 uac-normal-user

**문제**: 관리자 여부를 검사하는 앱이 일반 실행인데도 "관리자 권한으로 실행됨" 경고를 띄운다.

**원인**: Wine은 일반 실행(Limited 토큰) 프로세스에도 Administrators 그룹을 enabled로, 무결성 수준을 High로 보고한다.
Windows의 UAC는 일반 실행 토큰에서 Administrators를 deny-only로 바꾸고 무결성을 Medium으로 둔다.

**수정**
- `server/token.c`: Limited 토큰의 `TokenGroups`에서 Administrators를 `SE_GROUP_USE_FOR_DENY_ONLY`로 **보고만** 한다.
  접근 검사에 쓰는 실제 그룹은 그대로다. Wine의 기본 레지스트리 ACL이 Administrators에게만 쓰기를 주기 때문에 여기까지 바꾸면 앱이 레지스트리에 못 쓴다.
- `dlls/ntdll/unix/security.c`: `TokenIntegrityLevel`을 Limited면 Medium, 그 외 High로 (원래는 항상 High).
- `dlls/shell32/shellord.c`: `IsUserAnAdmin`이 deny-only·비활성 그룹을 세지 않게 (Windows와 같게).

관리자로 띄운 것(`runas`, `requireAdministrator` 매니페스트)은 전처럼 Full 토큰이라 관리자다.

---

## 0003 winewayland-noactivate-popup

**문제**: 카카오톡에서 우클릭 메뉴가 뜨자마자 사라진다.

**원인**: Wayland에서 새 `xdg_toplevel`은 무조건 키보드 포커스를 가져간다. Qt의 테두리 없는 메뉴는 `WS_EX_NOACTIVATE`인데도 `WS_CAPTION`을 달고 있어서
winewayland가 "관리되는 창"(xdg_toplevel)으로 만들었고, 메뉴가 활성 창이 되자 Qt가 포커스를 잃었다고 보고 메뉴를 닫았다.

**수정** (`dlls/winewayland.drv/window.c`, `is_window_managed`): `WS_POPUP` + `WS_EX_NOACTIVATE`인 창은 관리하지 않는다.
그러면 메인 창의 subsurface로 뜨고 포커스를 건드리지 않는다. 메뉴, 툴팁, 콤보 박스 목록이 여기 해당한다.

---

## 0004 winewayland-systray-sni

**문제**: Wayland에는 XEmbed 트레이가 없다. 카카오톡·LINE처럼 트레이로 숨는 앱의 아이콘이 어디에도 안 보이고,
explorer의 대체 트레이 창은 Wayland에서 진짜 창이 되어 포커스를 뺏는다.

**수정**: explorer가 `Shell_NotifyIcon`으로 받는 아이콘을 `org.kde.StatusNotifierItem`(SNI) D-Bus 객체로 내보낸다.
waybar, KDE Plasma, AGS/quickshell 등 SNI를 보는 바에 뜬다. 새 파일 `dlls/winewayland.drv/wayland_systray.c`.

- **구조**: explorer 프로세스에서만 systray 스레드 하나가 돈다. 아이콘마다 세션 버스 연결과 well-known 이름을 따로 가져서, 아이콘 제거 = 그 연결 닫기다
  (호스트는 이름 주인이 사라진 항목을 지운다). `NotifyIcon` 호출은 아이콘 데이터만 바꾸고 스레드를 깨운다.
  아이콘은 SNI가 원하는 non-premultiplied big-endian ARGB32로 바꿔 보낸다.
- **클릭**: Windows 트레이처럼 앱에 전달한다. `Activate` = 왼쪽 클릭, 더블클릭 시간 안의 두 번째 `Activate` = 더블클릭(카카오톡은 이때 창을 띄운다),
  `SecondaryActivate` = 우클릭, 가운데 버튼도. waybar는 두 번째 누름에 `Activate`를 두 번 보내서 50ms 안의 중복은 버린다.
- **트레이 메뉴**: Wayland에서는 클라이언트가 창 위치를 정할 수 없고, 메뉴 밖 클릭도 전달되지 않는다. 그래서
  - 클릭 직후(2초 안) 그 앱이 띄우는 첫 팝업을 layer-shell(overlay) 표면으로 만들어, 클릭한 곳·바 바로 아래에 띄운다 (`wayland_surface_make_layer`).
  - 그 아래에 투명한 막(top 레이어, 바는 안 덮음)을 깐다. 막을 클릭하면 메뉴 밖 좌표의 클릭으로 앱에 보내서 메뉴가 닫힌다.
  - 클릭 위치는 explorer가 데스크톱 창 속성 `__wine_tray_*`에 적고, 아이콘 주인 프로세스가 읽는다 (`wayland_systray_take_menu_pos`).
- **바가 나중에 켜져도** `StatusNotifierWatcher`를 지켜보다 다시 등록한다. 세션 버스가 없으면 explorer의 기본 트레이로 돌아간다 (`WAYLAND_NotifyIcon`이 -1).
- 빌드에 D-Bus가 필요하다 (`Makefile.in`에 `DBUS_CFLAGS`/`DBUS_LIBS`). 프로토콜 `wlr-layer-shell-unstable-v1.xml` 추가.

**확인·끄기**: `WINEDEBUG=+systray`. 끄기 `WINE_WAYLAND_SNI=0`.
explorer의 대체 트레이 창은 prefix 레지스트리 `HKCU\Software\Wine\Explorer\ShowSystray=0`으로 계속 꺼 둔다 ([아래](#prefix-레지스트리폰트) 참고).

---

## 0005 wintrust-builtin-signature

**문제**: LINE 설치기가 `Security verification failed ... gdiplus.dll NO_SIGNATURE`로 멈춘다.
시스템 DLL이 "Microsoft Windows" 서명을 가졌는지 검사하는 앱이 있는데, Wine 내장 DLL에는 서명이 없다.

**수정**: **Wine 설치 폴더의 내장 DLL과 바이트 단위로 같은 파일**에만 가짜 서명을 돌려주고 검증을 통과시킨다.

- `WINTRUST_IsWineBuiltinFile` (`crypt.c`): 파일이 다음 중 하나면 참.
  1. `Wine builtin DLL` 표식이 있고, `WINEDLLDIR<n>/<arch>-windows/<이름>` 또는 `WINEDLLDIR<n>/<이름>`과 내용이 같다.
  2. 표식이 없는 native DLL이지만, `WINEMIKU_SIGNED_DLL_DIRS`(`:`로 구분한 유닉스 디렉터리)의 같은 이름 파일과 내용이 같다.
     wiku가 이 변수를 DXVK DLL 폴더로 넘겨서, prefix에 복사된 `dxgi.dll`·`d3d11.dll` 등도 통과한다.
- `ImageGetCertificateData`: 서명이 없는 그런 파일에 `builtin_sig.h`의 PKCS#7 SignedData를 돌려준다.
- `softpub.c`: 그 파일에 한해 `TRUST_E_BAD_DIGEST`(가짜 서명은 파일 해시를 담지 않는다)와 인증서 체인 오류를 성공으로 바꾼다. 그래서 `WinVerifyTrust`가 성공한다.

**인증서**: 자체 서명이고 `OU=Wine builtin (not a real Microsoft certificate)`가 붙어 있다. 신뢰된 루트에 연결되지 않고,
개인키는 더미 파일에 서명한 직후 버렸다. 앱이 보는 이름만 있을 뿐 다른 것에 서명할 수 없다.
내장 DLL 표식만 흉내 낸 파일이나 수정된 파일은 내용이 다르므로 전과 같이 실패한다.

**확인**: `WINEDEBUG=+wintrust`.

---

## 0006 gdi32-setbkmode-invalid

**문제**: LINE 설치기의 "설치" 버튼 글자가 흰 사각형으로 나온다.

**원인**: 설치기가 `SetBkMode`에 모드가 아니라 색상값을 넘긴다. Windows는 OPAQUE/TRANSPARENT 외의 값을 거부하지 않고 투명으로 그리는데,
Wine은 `ERROR_INVALID_PARAMETER`로 거부해서 기본값 OPAQUE가 남았다.

**수정** (`dlls/gdi32/dc.c`): 그런 값은 `WARN`을 남기고 TRANSPARENT로 저장한다.

**확인**: `WINEDEBUG=warn+gdi`.

---

## 0007 winewayland-systray-menu-probe

**문제**: 바를 waybar에서 wayle로 바꾸니 카카오톡 트레이 우클릭 메뉴가 첫 모니터 왼쪽 위 구석에 뜬다.

**원인**: 0004는 SNI 호스트가 `ContextMenu(x, y)`로 넘기는 좌표에 메뉴를 놓는다. waybar는 실제 화면 좌표를 보내지만
wayle(0.7.1)은 모든 클릭에 `(0, 0)`을 보낸다. (0, 0)은 첫 출력의 왼쪽 위다.

**수정** (`wayland_surface.c`, `wayland_pointer.c`): 좌표가 (0, 0)이면 모르는 것으로 보고 포인터 위치를 쓴다.
Wayland에서 전역 포인터 위치는 알 수 없지만, 클릭 직후 포인터는 아직 아이콘 위에 있다.
- 메뉴 창의 layer 표면을 바로 만들지 않고(`layer_pending`), 0004의 투명 막(catcher)을 **모든 출력에** overlay 레이어·exclusive zone -1로 깐다.
  바까지 덮으므로 컴포지터가 포인터 enter를 막에 보내고, 그 표면 좌표가 곧 출력 좌표다 (`wayland_surface_catcher_enter`).
- 거기에 메뉴의 layer 표면을 만들고 바로 첫 commit을 한다. 다른 출력의 막은 지우고, 남은 막은 전처럼 top 레이어·exclusive zone 0으로 되돌린다.
- 막 생성이 실패하면(viewporter 없음 등) 전처럼 첫 출력의 (0, 0)에 띄운다. 컴포지터가 새 표면에 enter를 안 보내면 마우스를 움직일 때 뜬다.
- 막은 여러 개가 될 수 있어 `wayland_catcher` 목록으로 바꿨고, 포인터의 `focused_catcher`는 BOOL에서 그 `wl_surface`로 바꿨다 (어느 막을 지우는지 구분).

좌표를 제대로 주는 바(waybar)는 전과 같은 경로다.

**확인**: `WINEDEBUG=+systray,+waylanddrv`에서 `position unknown, probing on N outputs` → `wayland_surface_catcher_enter ... tray menu at (x,y) in output ...`.
바 없이 재현: `busctl --user call org.kde.StatusNotifierItem-<pid>-1 /StatusNotifierItem org.kde.StatusNotifierItem ContextMenu ii 0 0`.

---

## 0008 win32u-placement-unset-pos

**문제**: 카카오톡을 최대화하면 창이 (0,0)으로 옮겨져 오른쪽·아래로 모니터 밖으로 삐져나간다 (0009의 증상 중 하나).

**원인**: Qt는 최대화될 때마다 `GetWindowPlacement`로 받은 값을 `SetWindowPlacement`로 되돌려 준다. 그 안의 `ptMaxPosition`은 (-1,-1), 즉
"지정 안 함"인데, Wine은 이를 화면 안으로 보정해 (0,0)으로 만들고 **최대화된 창을 거기로 옮긴다**. Windows는 (-1,-1)을 무시한다.

**수정** (`dlls/win32u/window.c`, `set_window_placement`): `ptMinPosition`·`ptMaxPosition`이 (-1,-1)이면 그 부분을 적용하지 않는다.

---

## 0009 winewayland-maximize-work-area

**문제**: 카카오톡을 최대화하면 엉망이 된다. 창이 CPU를 먹으며 떨고(configure 반복), 1초쯤 뒤 스스로 최대화가 풀리는데
크기는 화면 전체라 최대화 버튼을 두 번 눌러야 "복원"이 뜨고, 그 상태에서 창 안에 들어가면 마우스가 못 빠져나오고(커서 가두기),
최대화 창을 끌어서 떼도 같은 상태가 된다.

**원인**: Wine은 Wayland에서 **작업 영역**(바를 뺀 영역)을 몰라 작업 영역 = 모니터 전체로 보고한다. Windows에서 최대화 창의 클라이언트
영역은 작업 영역이고 Qt(프레임 없는 창)는 `WM_NCCALCSIZE`에서 그 크기를 고집하는데, 컴포지터(niri)는 바를 뺀 1920×1045를 준다.
Wine은 창을 컴포지터 크기로 줄이고, 앱은 다시 작업 영역 크기로 되돌리고, 그 사이에 `set_min_size/max_size`가 (0,0)과 창 크기 사이를
오가며 niri가 매번 configure를 보내 루프가 된다. 그러다 컴포지터가 최대화를 풀면 Wine은 `WS_MAXIMIZE` 비트만 지우고 크기는 그대로 둬서
"화면 크기의 일반 창"이 되고, win32u는 모니터를 덮는 창을 전체화면 앱으로 보고 커서를 가두고 크기를 고정한다.

**수정**
- **작업 영역 학습** (`display.c`, `window.c`): Wayland에는 작업 영역을 묻는 요청이 없지만, 표준 xdg-shell이 필요한 것을 알려 준다.
  컴포지터가 **최대화 상태로 보내는 `xdg_toplevel.configure`의 크기**가 곧 그 모니터의 작업 영역 크기다.
  앱 프로세스가 그 크기를 받으면(`wayland_learn_work_area`) 데스크톱 프로세스(explorer, 디스플레이 장치를 등록하는 쪽)에
  `WM_WAYLAND_SET_WORK_AREA`로 알리고, explorer가 모니터별로 기억해 `rcWork`로 다시 등록한다 (`wayland_set_work_area`).
  그 뒤에 창을 맞추므로 Win32 최대화 창의 클라이언트 = 작업 영역 = 컴포지터의 최대화 크기라 다툴 게 없다.
  - 그 세션에서 **처음 최대화하기 전까지는** 작업 영역 = 모니터 전체다. 첫 최대화 때 작업 영역이 바뀌면, 이미 옛 작업 영역에 맞춰
    최대화된 창은 바뀐 만큼 옮기고 줄인다 (Windows가 작업 영역이 바뀔 때 최대화 창에 하는 것과 같다).
  - 위치는 알 수 없어 바가 **위·왼쪽**에 있다고 보고, 트레이를 아래쪽에서 클릭한 적이 있으면 아래로 본다.
  - 특정 컴포지터 확장(wlr-layer-shell 등)을 쓰지 않는다. `xdg_toplevel.configure_bounds`도 쓰지 않는다: 컴포지터마다 뜻이 달라서
    (작업 영역 / 출력 전체 / niri는 gap을 뺀 크기이고 창 상태에 따라 바뀐다) 최대화 크기와 맞는다는 보장이 없다.
- `wayland_configure_window` (`window.c`): 최대화 configure 때 클라이언트 크기가 이미 같으면 크기를 바꾸지 않는다.
  컴포지터가 최대화를 풀었는데(끌어서 뗌) 크기를 안 주면 `WS_MAXIMIZE`만 지우지 않고 `SC_RESTORE`로 제대로 복원한다 (최소화 복원과 같은 경로).
- `WAYLAND_WindowPosChanged`: 굵은 테두리(`WS_THICKFRAME`) 창은 모니터를 덮어도 크기 조절 가능으로 둔다 (min/max 고정 안 함).
- `wayland_win_data_get_config`: 제목줄·굵은 테두리가 있는 창이 모니터 크기여도 xdg 전체화면으로 보내지 않는다 (일반 창으로 두어 옮기고 줄일 수 있게).

**확인**: `WINEDEBUG=+waylanddrv`에서 최대화할 때 `wayland_learn_work_area ... maximized size WxH` →
`wayland_set_work_area monitor=0,0 work area WxH (changed)` → `wayland_add_device_monitor ... rc_work=(0,35)-(1920,1080)`.
컴포지터가 보는 창 크기(niri면 `niri msg windows`)와 `GetClientRect`가 같아야 한다. 끄기: 없음.

---

## 0010 winewayland-unfullscreen-size

**문제**: 컴포지터 단축키로 창을 전체화면으로 했다가 풀면(다시 누르거나 끌어서) 창이 모니터 크기 그대로 남고,
크기를 조절하기 전까지 마우스가 창 안에 갇힌다.

**원인**: Win32에는 전체화면 상태가 없어서, 컴포지터가 전체화면으로 만들면 Wine은 창을 모니터 크기로 키우기만 한다.
풀 때 컴포지터는 xdg-shell대로 상태 없는 `configure`에 이전 크기를 담아 보내는데, Wine은 상태 없는 configure의 크기를
(쓸데없는 크기 변경을 피하려고) 무시한다. 그래서 "모니터 크기의 일반 창"이 남고, win32u는 그것을 전체화면 앱으로 보고 커서를 가둔다.

**수정** (`dlls/winewayland.drv/window.c`, `wayland_configure_window`): 직전 상태가 전체화면이었고 새 configure에 전체화면이 없으면
그 configure의 크기를 따른다. 컴포지터가 크기를 주지 않으면(0×0) 전체화면이 되기 직전에 기억해 둔 크기(`unfullscreen_size`)로 되돌린다.

**확인**: `WINEDEBUG=+waylanddrv`에서 `leaving fullscreen, size WxH`.

---

## 0011 winewayland-subsurface-reparent

**문제**: FL Studio 2026이 시작하자마자 꺼진다 (창이 잠깐 보이거나 아무것도 안 뜬다).
`WAYLAND_DEBUG=client`에 `wl_subsurface#N: error 0: Provided surface is not a sibling or parent.`,
Wine 로그에 `wayland_read_events_thread Failed to read events from the compositor, terminating process`.

**원인**: 소유자(owner)가 있는 창은 owner의 wl_surface에 붙은 `wl_subsurface`가 된다. owner 창의 역할이 바뀌면
(예: toplevel → subsurface) Wine은 owner의 wayland surface를 **새로 만드는데**, 자식 쪽은 owner **hwnd**만 비교해서
"이미 붙어 있음"으로 넘어간다. 그래서 자식은 파괴된 옛 surface에 붙은 채로 남고, 다음 그리기 때 새 owner surface를 기준으로
`place_above`를 보내 프로토콜 에러가 나며 컴포지터가 연결을 끊는다 (FL의 스플래시 창이 그 자식이었다).
surface 주소는 재사용될 수 있어서(실제로 같은 주소로 다시 할당됐다) 포인터 비교로는 알 수 없다.

**수정** (`dlls/winewayland.drv/wayland_surface.c`, `waylanddrv.h`): wayland surface마다 고유 `id`를 주고, subsurface가
붙을 때 owner의 id를 기억한다(`owner_id`). `wayland_surface_make_subsurface`는 hwnd와 id가 모두 같을 때만 건너뛰고,
`wayland_surface_reconfigure_subsurface`는 owner의 id가 바뀌었으면 새 owner surface에 다시 붙인 뒤 배치한다.

**확인**: `WINEDEBUG=+waylanddrv`에서 `reattaching to new owner surface`, 프로토콜 에러 없이 FL Studio 메인 창이 뜬다.

---

## 0012 borderless-maximized-not-fullscreen

**문제**: FL Studio가 켜자마자 전체화면이 되고(바가 가려짐), 빠져나올 수 없으며 마우스가 창 안에 갇힌다.
팝업(Welcome, 설정)이 메인 창 뒤에 깔려 알탭으로 골라야 한다.

**원인**: FL 메인 창은 제목줄 없는 팝업(`WS_POPUP | WS_MINIMIZEBOX | WS_MAXIMIZEBOX`)이고 시작할 때 작업 영역 크기로 맞춘다
(최대화 상태로 뜰 때도, 최대화 표시 없이 크기만 맞출 때도 있다). 그런데 Wine은 첫 최대화 전까지 작업 영역을 모르니(0009)
모니터 전체를 작업 영역으로 보고, 그래서 FL 창이 모니터 크기가 된다. 이렇게 모니터를 덮는 창을 두고
winewayland는 제목줄이 있을 때만 최대화로 보고 나머지는 xdg 전체화면으로 보낸다(`wayland_win_data_get_config`).
win32u도 같은 기준으로 커서를 모니터 안에 가둔다(`clip_fullscreen_window`, 모니터가 하나일 때만. 커서가 보이면 0016이 이 클립을 버린다).
게다가 굵은 테두리가 없으니 min=max=모니터 크기로 고정되어
컴포지터가 최대화 크기로 줄일 수도 없다.

**수정**
- `wayland_win_data_get_config` (`dlls/winewayland.drv/window.c`): 모니터를 덮는 창이 `WS_MAXIMIZE`이거나, 제목줄이 없고 `WS_MAXIMIZEBOX`가 있으면
  전체화면이 아니라 **최대화**로 보낸다. 게임의 전체화면 창(SDL 등)은 최대화 버튼을 켜지 않는다.
  컴포지터가 최대화 크기를 주면 0009가 작업 영역을 배우고 창을 그 크기로 맞춘다.
- `WAYLAND_WindowPosChanged`: 최대화 창과, 모니터를 덮는 최대화 버튼 있는 창은 크기 고정(min=max)에서 뺀다
  (0013에서 최대화 버튼 있는 창 전체로 넓혔다).

**확인**: `WAYLAND_DEBUG=client`에 `set_fullscreen`이 없고 `set_maximized` → `wayland_learn_work_area ... maximized size 1920x1045`.
FL 메인 창이 바 아래 영역(1920×1045)에 맞고, 마우스가 밖으로 나간다.

---

## 0013 winewayland-size-limits

**문제**: FL Studio 메인 창을 최대화에서 풀면 크기를 줄이기만 하고 키울 수 없다. 창들이 정신없이 다시 그려지고,
설정 창 클릭이 안 먹는다.

**원인**
- 굵은 테두리(`WS_THICKFRAME`)가 없는 창은 크기 조절 불가로 보고 xdg min=max를 현재 크기로 고정한다.
  FL처럼 테두리 없이 크기 조절을 직접 처리하는 앱의 메인 창도 여기에 걸린다.
- Wine은 창을 갱신할 때마다 `set_min_size`/`set_max_size`를 보내고, 상태를 갱신할 때마다(`wayland_surface_update_state_toplevel`)
  고정을 (0,0)으로 풀었다가 다시 건다. niri는 이 요청마다 configure로 답해서 루프가 된다 (한 창에 수천 번).

**수정** (`dlls/winewayland.drv/window.c`, `wayland_surface.c`, `waylanddrv.h`)
- `WS_MAXIMIZEBOX`가 있는 창은 크기 조절 가능으로 본다 (최대화할 수 있는 창이면 크기도 바꿀 수 있다).
- 마지막으로 보낸 크기 제한을 기억해 두고(`size_limit_width/height`), 값이 바뀔 때만 보낸다.
- 상태 갱신 때의 제한 해제는 실제로 최대화/전체화면/최소화 요청을 보낼 때만 한다.

**확인**: `WAYLAND_DEBUG=client`에서 창마다 `set_min_size`/`set_max_size`가 처음 한 번씩만 나오고, 같은 값이 반복되지 않는다.

---

## 0014 winewayland-keep-managed

**문제**: FL Studio 시작 팝업(Welcome)이 떠 있을 때 메인 창을 클릭하면 팝업이 다른 자리로 순간이동한다.

**원인**: 제목줄 없는 팝업(`WS_POPUP`만)은 `is_window_managed`가 **활성 창일 때만** 관리 창으로 본다. 메인 창을 클릭해 팝업이
비활성이 되면 다음 `WindowPosChanged`에서 관리 안 함으로 바뀌어 xdg_toplevel이 파괴되고 owner의 subsurface가 된다.
다시 활성화되면 새 xdg_toplevel이 만들어지고, Wayland에서는 클라이언트가 위치를 정할 수 없으니 컴포지터가 새로 배치한다.

**수정** (`dlls/winewayland.drv/window.c`, `WAYLAND_WindowPosChanged`): winex11처럼 보이는 동안 한 번 관리 창이 된 창은
숨겨질 때까지 관리 창으로 둔다. 처음부터 관리 안 하는 창(0003의 `WS_EX_NOACTIVATE` 팝업 메뉴 등)은 그대로다.

**확인**: `WAYLAND_DEBUG=client`에서 팝업이 떠 있는 동안 메인 창을 클릭해도 팝업의 `xdg_toplevel.destroy`/`get_toplevel`이 반복되지 않는다.

---

## 0015 winewayland-empty-window

**문제**: FL Studio를 켜면 이름 없는 투명창이 생긴다.

**원인**: Delphi 앱은 숨은 `TApplication` 창(크기 0×0, `WS_POPUP | WS_CAPTION`, 나중에 `WS_EX_NOACTIVATE`)을 "보이게" 띄운다.
Windows에서는 크기가 0이라 안 보이지만, Wine은 이를 xdg_toplevel로 만들고 컴포지터가 크기를 줘서 빈 투명창이 된다
(0014로 관리 창이 유지되면서 계속 남았다).

**수정** (`dlls/winewayland.drv/window.c`)
- `wayland_win_data_create_wayland_surface`: 창 크기가 비어 있으면 역할 없음(화면에 안 나옴).
  win32u는 0×0 창에도 128×128 창 표면을 만들어 주므로, 이게 없으면 toplevel이 된다.
- `WAYLAND_WindowPosChanged`: owner가 화면에 없으면(역할 없음, 예: TApplication이 owner인 Delphi 폼)
  거기에 subsurface로 붙이지 않고 toplevel로 띄운다 (붙이면 안 보인다).

**확인**: `WAYLAND_DEBUG=client`에서 `set_title("")`인 toplevel은 시작 스플래시 하나뿐이다.

---

## 0016 winewayland-screen-clip

**문제**: FL Studio의 Welcome 창 같은 팝업에서 클릭이 안 먹는다 (간헐적, 한참 뒤에 먹기도 한다).

**원인**: FL은 `ClipCursor`를 화면 전체((0,0)-(1920,1080))로 계속 호출한다. Windows에서는 아무것도 가두지 않는 셈이지만,
winewayland는 클립이 있으면 포그라운드 창 surface에 `zwp_confined_pointer`를 건다. 그래서 포그라운드가 아닌 창 위에서는
커서 위치가 틀어져(`WM_LBUTTONDOWN`의 화면 좌표 x가 계속 0) 앱이 엉뚱한 곳을 누른 것으로 본다.

**수정** (`dlls/winewayland.drv/wayland_pointer.c`, `WAYLAND_ClipCursor`): 커서가 보일 때 가상 화면 전체를 덮는 클립은
클립 없음으로 다룬다. 커서를 숨긴 클립은 그대로 포인터 잠금이다 (전체화면 게임의 마우스 시점).
win32u가 모니터를 덮는 창에 거는 전체화면 클립(`clip_fullscreen_window`, 모니터가 하나일 때만 걸고 그 영역은 가상 화면 전체)도
여기에 해당한다. 그래서 0012는 win32u를 고치지 않는다.

**확인**: `WAYLAND_DEBUG=client`에 `confine_pointer`가 없고, `WINEDEBUG=+win`의 `window_from_point`가 클릭한 위치를 가리킨다.
`WINEDEBUG=+cursor`에서 `covers the virtual screen, not confining`. 모니터가 여럿이면 가상 화면 전체를 덮는 클립만 해당한다.

---

## 0017 winewayland-popup-owner

**문제**: 카카오톡 채팅방에서 스크롤할 때 스크롤바 옆에 뜨는 날짜 말풍선("날짜 표시")이 별도 창으로 엉뚱한 곳에 뜨고 포커스를 가져간다.
FL Studio Settings의 About 페이지 로고도 별도의 이름 없는 창으로 뜬다.

**원인**: 둘 다 owner가 없는 비관리 팝업이다 (`WS_POPUP`, `WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TOPMOST`).
winewayland는 비관리 창을 owner의 subsurface로 붙이는데, owner가 없으면 win32u가 넘기는 `owner_hint`(창 왼쪽 위 모서리 바로 바깥
한 점에 있는 창)를 쓴다. 카카오톡 말풍선은 채팅방 창 오른쪽 가장자리에서 2px 바깥에 떠서 그 점이 빗나간다. 붙일 곳이 없으면
toplevel이 되고, Wayland에서는 클라이언트가 위치를 정할 수 없으니 컴포지터가 아무 데나 놓고 키보드 포커스를 준다.

**수정** (`dlls/winewayland.drv/window.c`, `find_popup_owner`): 비관리 팝업이 화면에 있는 owner를 못 찾으면, 같은 프로세스의 toplevel 중
z-order에서 그 팝업 바로 아래에 있고 팝업과 겹치거나 16px 안으로 닿는 창을 찾아 그 창의 subsurface로 붙인다.
어떤 창과도 닿지 않는 팝업(화면 구석 알림 등)은 전처럼 toplevel이다. 트레이 메뉴(0004)는 layer 표면이 먼저라 상관없다.

**확인**: `WINEDEBUG=+waylanddrv`에서 `attaching the popup to <hwnd>`, `WAYLAND_DEBUG=client`에 그 팝업의 `get_toplevel`이 없다.

---

## 0018 winewayland-app-drag-move

**문제**: FL Studio의 Welcome 창에서 클릭이 다시 안 먹는다. 창이 화면 밖에 있는 것으로 기록되고, 다음 실행 때도 그 자리에 뜬다.

**원인**: FL은 테두리 없는 창이라 윗부분을 끌면 SC_MOVE 없이 마우스를 따라 직접 `SetWindowPos`로 창을 옮긴다.
Wayland에서는 toplevel이 화면에서 안 움직이는데, 커서의 화면 좌표는 옮겨진 창 위치로 계산된다. 그래서 FL에는 커서가 창과 같이
움직인 것으로 보이고, FL이 창을 또 옮겨서 Win32 위치가 계속 미끄러진다. 화면 밖으로 나가면 커서 좌표가 가상 화면 가장자리로
잘려(`screen_xy=-58,1396`) 클릭이 엉뚱한 데 간다. FL은 이 위치를 레지스트리(`Windows\1920x1080x0\FruityLoopsMainForm`의 `Left`·`Top`)에
저장하고, Welcome 같은 창은 메인 창을 기준으로 띄운다.

**수정** (`dlls/winewayland.drv/window.c`, `WAYLAND_WindowPosChanged`): 왼쪽 버튼을 누른 채(포인터가 그 창 위) 앱이 보이는 toplevel을
크기는 그대로 두고 옮기면, SC_MOVE처럼 `xdg_toplevel.move`로 컴포지터에 넘긴다. 컴포지터가 잡고 있는 동안에는 진짜 버튼 뗌이 안 오므로
(`wayland_pointer_release_left_button`, `wayland_pointer.c`) Win32에 왼쪽 버튼 뗌을 보내 앱 쪽 드래그를 끝낸다.

이미 저장된 화면 밖 위치는 패치로 안 고쳐진다. prefix의 FL 레지스트리에서 그 `Left`·`Top`을 지워야 한다.

**확인**: `WINEDEBUG=+waylanddrv`에서 `moved by the app during a button press, starting an interactive move`, 창이 화면에서 따라 움직인다.

---

## 0019 winewayland-popup-active-owner

**문제**: FL Studio Settings의 드롭다운 목록이 메인 창에 붙어서 뜨거나 아예 안 뜬다.

**원인**: 드롭다운 목록(비관리 `WS_POPUP`)의 Win32 owner가 Settings가 아니라 메인 창이다. winewayland는 비관리 팝업을 owner의 subsurface로 붙이므로
목록이 메인 창 기준 위치에 그려지고, Settings가 메인 창을 덮고 있으면 그 밑에 깔린다. Windows에서는 화면 좌표대로 Settings 위에 그려진다.
FL은 목록을 먼저 (230,220)에 보이게 띄운 다음 Settings 안으로 옮긴다.

**수정** (`dlls/winewayland.drv/window.c`, `WAYLAND_WindowPosChanged`): 비관리 팝업이 그 스레드의 활성 창과 겹치거나 16px 안으로 닿으면
owner 대신 활성 창의 subsurface로 붙인다 (매번 다시 판정하므로 옮겨진 순간 Settings로 다시 붙는다). Wayland에서 toplevel 위치는 실제 화면 위치가
아니어서, 다른 창들의 위치보다 방금 클릭한 활성 창을 더 믿는다. 아니면 전처럼 owner, owner가 화면에 없으면 0017의 `find_popup_owner`.
owner가 곧 활성 창인 팝업(카카오톡 우클릭 메뉴 등)은 달라지지 않는다.

**확인**: `WINEDEBUG=+waylanddrv`에서 드롭다운 hwnd가 `attaching the popup to <Settings hwnd>`.

---

## 0020 winewayland-unmapped-surface-commit

**문제**: LINE에서 창 크기를 조절하거나 최대화·복원·전체화면 전환을 하면 UI 스레드가 영구적으로 멈춘다.

**원인**: LINE은 메인 창 주변에 8개의 그림자 창(`WS_EX_LAYERED`, subsurface)을 두고 최대화/전체화면 때 숨긴다.
- `wayland_surface_clear_role`이 `wl_subsurface`를 **먼저** 파괴한 뒤 `attach(NULL)` + `commit`을 보내서, 컴포지터(niri)가 부모를 잃은 고아 surface의 커밋을 무시해 기존 `wl_buffer`가 해제되지 않는다.
- 그 상태에서 LINE이 숨은 그림자 창을 다시 그리면(`UpdateLayeredWindow`), `wayland_surface_reconfigure`가 역할이 비어 있는 surface(`WAYLAND_SURFACE_ROLE_NONE` 또는 `xdg_surface`/`wl_subsurface`/`layer_surface`가 NULL)에도 `TRUE`를 돌려주어 역할 없는 `wl_surface`에 SHM 버퍼를 계속 커밋한다.
- 매핑되지 않은 surface는 컴포지터가 합성하지 않아 `wl_buffer.release`가 오지 않으므로, 버퍼 큐의 3개 버퍼가 모두 `busy`가 되고 4번째 flush의 `wayland_buffer_queue_get_free_buffer` → `wl_display_dispatch_queue`에서 영원히 블록된다.

**수정** (`dlls/winewayland.drv/wayland_surface.c`, `window.c`)
- `wayland_surface_clear_role`: 역할 객체(`wl_subsurface` 등)를 파괴하기 **전에** 붙어 있는 버퍼가 있으면 `wl_surface_attach(NULL)` + `wl_surface_commit`을 보내 컴포지터가 버퍼를 즉시 해제하게 한다.
- `wayland_surface_reconfigure`: 활성 역할이 없는 surface는 `FALSE`를 반환해 숨은 surface에 버퍼를 커밋하지 않는다 (최신 픽셀은 `data->window_contents`에 유지).
- `WAYLAND_WindowPosChanged`: 숨겨져 있던 창이 새로 `wl_subsurface`를 얻고 `data->window_contents`가 이미 있으면 `NtUserExposeWindowSurface`로 바로 flush한다.

**확인**: `WINEDEBUG=+waylanddrv`에서 숨은 그림자 창 갱신 시 `Wayland surface not configured yet, not flushing`이 나오고, 최대화·복원·전체화면을 반복해도 `wayland_buffer_queue_get_free_buffer`에서 멈추지 않는다.

---

## 0021 winewayland-compositor-fullscreen

**문제**
- 컴포지터 단축키로 일반 창(`WS_CAPTION | WS_THICKFRAME`), 최대화 창(`WS_MAXIMIZE`), 테두리 없는 `WS_MAXIMIZEBOX` 창을 전체화면으로 만들면, 이후 `WindowPosChanged` 때 `xdg_toplevel_unset_fullscreen`이 나가 전체화면이 풀리거나 창 위치가 `SWP_NOMOVE` 때문에 화면 밖(`(1182,332)-(3102,1412)`)으로 밀린다.
- 전체화면에서 빠져나올 때(`leaving_fullscreen`)도 기존 `SWP_NOSIZE` 가드가 걸려 창 크기가 바로 돌아오지 않고 이동 확정 뒤에야 줄어든다.
- 플로팅 창을 크게 리사이즈하면 가상 화면 밖으로 삐져나가 오른쪽·아래쪽 클릭이 어긋난다.
- 최대화 창의 `xdg_surface` geometry가 `rcWork` 대신 `rcMonitor`와 교집합을 구해 상단·좌측 바 아래 테두리가 노출되고 반대쪽 끝이 잘린다. 또 `wayland_learn_work_area`·`wayland_surface_get_rect_in_monitor`가 스레드 DPI 컨텍스트를 per-monitor aware로 바꾸지 않아 스케일 환경에서 좌표가 어긋날 수 있다.

**수정** (`dlls/winewayland.drv/waylanddrv.h`, `wayland_surface.c`, `window.c`)
- `compositor_fullscreen`과 `unfullscreen_rect`(원본 raw rect)로 컴포지터 전체화면을 추적한다. 창이 모니터를 덮는 동안 `wayland_win_data_get_config`가 `FULLSCREEN` 상태를 유지해 `unset_fullscreen`이 나가지 않게 하고, 전체화면/최대화 진입 시 모니터/작업 영역 원점으로 옮긴다.
- `leaving_fullscreen` 때 `SWP_NOSIZE` 가드가 `(state & FULLSCREEN)`일 때만 동작하도록 고치고, 저장된 위치·크기(최대화 창이면 테두리 포함 최대화 rect 또는 `SC_RESTORE`)를 즉시 복원한다.
- 리사이즈 결과가 모니터 밖으로 나가면 가상 화면 안으로 당겨 클릭 좌표가 잘리지 않게 한다.
- `wayland_surface_get_rect_in_monitor`는 최대화(`!FULLSCREEN`)일 때 `mi.rcWork`와 교집합을 구하고, `wayland_learn_work_area`·`wayland_configure_window`와 함께 `NTUSER_DPI_PER_MONITOR_AWARE`로 모니터 정보를 조회한다. 제목줄이 있는 최대화 창도 `rcWork` 교집합 크기로 비교하되 첫 최대화의 `work_changed` refit이 우선하도록 한다.

**확인**: `WINEDEBUG=+waylanddrv`에서 전체화면 진입 시 `window=(0,0)-(1920,1080),0x8`, 해제 시 즉시 이전 크기·위치로 복원, 최대화 시 `geometry=(4,4)-(1924,1049)`.

---

## 0022 winewayland-resize-min-size-ack

**문제**
- 가로·세로 중 한쪽이 앱의 최소 크기(예: LINE 364×490)에 도달한 채 드래그하면 크기 조절에 심한 렉이 걸린다.
- 드래그 크기 조절이 끝나는 순간(`RESIZING` → `0`)의 최종 크기가 무시된다.
- 일반 제목줄 이동(`SC_MOVE`)이나 테두리 크기 조절(`SC_SIZE`) 뒤 컴포지터 그랩이 버튼 뗌을 가져가 Win32 쪽 `VK_LBUTTON` 상태와 `button_serial`이 남는다.

**원인**
- 앱이 `WM_GETMINMAXINFO`로 최소 크기를 고정해 Win32 창 크기가 이전과 같으면 재그리기가 일어나지 않아 `set_window_surface_contents` → `xdg_surface_ack_configure`가 나가지 않고, 컴포지터(niri)가 ack를 기다리며 다음 resize configure를 지연시킨다. 또한 `xdg_toplevel_set_min_size`를 항상 `0×0`으로 보내 컴포지터가 최소 크기를 모른다.
- `wayland_configure_window`가 `state == 0`이면 크기를 `0×0`으로 버려 `RESIZING` 종료 시점의 최종 크기도 무시한다.

**수정** (`dlls/winewayland.drv/waylanddrv.h`, `wayland_surface.c`, `window.c`)
- 크기 제한 캐시를 `min_width`/`min_height`와 `max_width`/`max_height`로 분리하고, 상태 전환 시 제한 해제는 `max` 제한이 걸린 경우에만 보낸다.
- 최초 configure 및 `RESIZING` 시작(`needs_enter_size_move`) 시 `WM_GETMINMAXINFO`의 `ptMinTrackSize`를 읽어 `xdg_toplevel_set_min_size`로 전달한다.
- `wayland_configure_window`에서 `surface->resizing`이 끝나며 `state == 0`이 되는 마지막 configure의 크기도 반영하고, `NtUserSetRawWindowPos` 뒤 창 크기가 변하지 않았는데 `processing`이 미-ack 상태이고 기존 버퍼 크기가 일치하면 즉시 `wayland_surface_reconfigure` + `wl_surface_commit`으로 ack한다.
- `WAYLAND_SysCommand`에서 `xdg_toplevel_move`/`xdg_toplevel_resize`를 시작했을 때도 `wayland_pointer_release_left_button`으로 왼쪽 버튼 상태를 정리한다.

**확인**: `WINEDEBUG=+waylanddrv`에서 `min_track_size=364x490`, 최소 크기에 닿은 채 드래그해도 끊김 없이 부드럽게 동작.

---

## 0023 winewayland-topmost-popup

**문제**
- LINE에서 채팅창 우클릭 메뉴나 왼쪽 아래 점 3개 메뉴가 별도 창으로 엉뚱한 위치에 뜬다.
- 메뉴가 커서 바로 아래에 subsurface로 뜰 때 마우스 커서가 잠깐 사라졌다가 다시 나타난다.

**원인**
- LINE(Qt6)의 커스텀 컨텍스트 메뉴는 `WS_POPUP | WS_EX_LAYERED | WS_EX_TOPMOST`이지만 `WS_EX_NOACTIVATE` 없이 생성되고 `SWP_NOACTIVATE` 없이 표시된다. `is_window_managed`가 이를 활성 관리 창(`xdg_toplevel`)으로 분류해 컴포지터가 임의 위치에 배치한다.
- 새 subsurface가 커서 아래에 나타나 `wl_pointer.enter`를 받을 때 `surface->hcursor`가 아직 `NULL`이라 `wayland_set_cursor`가 커서를 숨겼다가 `WM_SETCURSOR` 뒤에 다시 그린다.

**수정** (`dlls/winewayland.drv/window.c`, `wayland_surface.c`)
- `is_window_managed`: 전체화면이 아니고 `WS_CAPTION`·`WS_THICKFRAME`·`WS_SYSMENU`·`WS_EX_APPWINDOW`가 모두 없는 `WS_POPUP` + `WS_EX_TOPMOST` 창은 `SWP_NOACTIVATE`나 활성 여부와 무관하게 비관리(subsurface)로 분류한다.
- `wayland_surface_make_subsurface`: `surface->hcursor`가 비어 있으면 부모(`owner->hcursor`)의 커서를 초기값으로 물려받는다.

**확인**: `WINEDEBUG=+waylanddrv`에서 메뉴 hwnd가 `wayland_surface_make_subsurface`로 붙고, 우클릭 시 커서가 깜빡이지 않는다.

---

## 0024 winewayland-single-mode-pos

**문제**: 듀얼 모니터 환경에서 LINE(Qt6)의 우클릭·점 3개 메뉴가 세로는 맞는데 가로만 창 오른쪽 끝(`1919 - 너비`)으로 밀린다.

**원인**: niri처럼 `wl_output`이 현재 모드 1개만 보고하는 컴포지터에서 보조 모니터(`HDMI-A-1`)의 `modes_count == 1`이 된다. `win32u/sysparams.c`의 `add_modes`는 `modes_count == 1`일 때 `physical = *modes`를 현재 모드로 쓰는데, `wayland_add_device_modes`가 `current`에만 `DM_POSITION`을 넣고 `modes[0]`에는 넣지 않아 보조 모니터 위치가 `(0,0)`으로 덮어쓰인다. 그 결과 `DISPLAY2`의 `rcMonitor`가 `(0,0)-(1920,1080)`으로 주 모니터와 겹치고 `rcWork`는 교집합이 비어버린 `(1920,0)-(1920,1080)`이 되어 Qt6 팝업 클램핑이 가로 좌표를 `1919 - 너비`로 밀어낸다.

**수정** (`dlls/winewayland.drv/display.c`, `wayland_add_device_modes`): 출력의 모드가 1개뿐일 때(`modes_count == 1`) `modes[0]`에도 `DM_POSITION`과 `current.dmPosition`을 채워 보조 모니터 좌표가 보존되도록 한다.

**확인**: `WINEDEBUG=+system`에서 보조 모니터가 `set_winstation_monitors ... virt (1920,0)-(3840,1080)`으로 등록되고, LINE 팝업 메뉴가 가로·세로 모두 클릭한 위치에 뜬다.

---

## 0025 winewayland-systray-menu-dismiss

**문제**
- LINE(Qt6) 트레이 우클릭 메뉴를 띄운 뒤 바깥(또는 다른 모니터)을 클릭해도 메뉴가 닫히지 않고, 투명 클릭 캐처가 남아 모니터 입력이 막힌다.
- 트레이 클릭 직후 LINE 메인 창이 열리거나 갱신되면 마우스 커서가 사라지고 화면 전체 마우스 입력이 먹통이 된다.

**원인**
- `wayland_win_data_create_wayland_surface`가 `WS_POPUP` 비트만 보고 트레이 메뉴용 layer surface를 배정해, LINE 메인 창의 그림자 창(`WS_POPUP | WS_CHILD`, `WS_EX_LAYERED | WS_EX_TOOLWINDOW`)이 트레이 메뉴 슬롯과 전체 화면 투명 캐처를 가로챈다. 그림자 창은 닫히지 않고 `hcursor`도 없어 캐처가 영구적으로 남고 커서가 숨겨진다.
- `pointer_handle_button`의 캐처 클릭 처리(`move_cursor_out_of_menu` + `NtUserSendHardwareInput`)는 메뉴가 `SetCapture`를 잡고 있을 때만 `win32u`(`process_mouse_message`)가 바깥 좌표를 메뉴로 전달한다. LINE 트레이 메뉴처럼 마우스 캡처 없이 활성 상태(`hwndActive == hwnd`, `hwndCapture == NULL`)로 떠 있는 Qt6 팝업은 바깥 좌표 클릭이 버려져 닫히지 않는다.
- `wayland_surface_catcher_enter`가 다른 출력의 캐처를 지워 반대쪽 모니터 클릭을 못 받고, `pointer_handle_enter`가 캐처 위에서도 메뉴의 빈 `hcursor`를 적용해 커서를 숨긴다.

**수정** (`dlls/winewayland.drv/window.c`, `wayland_pointer.c`, `wayland_surface.c`)
- `wayland_win_data_create_wayland_surface`: `(style & (WS_POPUP | WS_CHILD)) == WS_POPUP`이고 `WS_EX_TRANSPARENT`가 아닐 때만 트레이 메뉴 layer surface를 배정해 그림자 창 등의 가로채기를 막는다.
- `pointer_handle_button`: 캐처 클릭(`PRESSED`) 시 메뉴 스레드에 마우스 캡처(`info.hwndCapture`)가 없으면 기존 바깥 클릭 전달에 더해 `WM_CANCELMODE`를 보내고, 포그라운드 창이 메뉴면 `NtUserSetForegroundWindow(NtUserGetDesktopWindow())`로 비활성화한다.
- `pointer_handle_enter`: 캐처 진입 시 `wp_cursor_shape_device_v1`으로 기본 커서(`DEFAULT`)를 유지해 커서가 사라지지 않게 한다.
- `wayland_surface_catcher_enter`: 프로브 종료 시 다른 출력의 캐처를 지우지 않고 일반 `top` 레이어로 전환해 다중 모니터 어디를 클릭해도 메뉴가 닫히게 한다.

**확인**: `WINEDEBUG=+cursor,+waylanddrv`에서 바깥 클릭 시 `no capture on catcher click ... dismissing menu`가 찍히고 메뉴가 즉시 닫힌다.

---

## 0026 winewayland-shadow-decoration

**문제**
- LINE에서 메인 창과 채팅방을 함께 띄우거나 포커스를 바꿀 때, 창 주변의 그림자 창(`11px` 테두리·모서리)이 제 주인 창을 잃고 다른 창 주변의 엉뚱한 위치에 붙거나 `11×11` 크기의 독립 창으로 뜬다.

**원인**
- LINE의 8개 그림자 창은 `WS_POPUP | WS_CHILD`(테두리·제목줄 없음) 스타일에 `GW_OWNER`로 자신의 주인 창을 가진다.
- `is_window_managed`가 `(style & (WS_CHILD | WS_POPUP)) == WS_CHILD`만 비관리로 걸러서, `WS_POPUP | WS_CHILD` 그림자 창이 `SWP_NOACTIVATE` 없이 갱신되거나 클릭·활성화되면 `managed = TRUE`가 되어 `owner_hint`를 무시하고 독립 `xdg_toplevel` 창이 된다.
- 비관리 상태일 때도 `0019`(`WAYLAND_WindowPosChanged`)가 `WS_POPUP | WS_VISIBLE`이기만 하면 `WS_CHILD`를 거르지 않아, 다른 활성 창(예: 채팅방)과 Win32 좌표가 겹치면 원래 `GW_OWNER`에서 떼어내 활성 창에 잘못 붙인다.
- 주인 창이 숨겨졌거나 아직 매핑되지 않아 `owner_surface`가 없을 때도 `wayland_win_data_create_wayland_surface`가 `WAYLAND_SURFACE_ROLE_TOPLEVEL`로 폴백해 독립 창으로 띄운다.

**수정** (`dlls/winewayland.drv/window.c`)
- `is_window_managed`: 제목줄·테두리·`WS_EX_APPWINDOW`가 없는 `WS_CHILD` 창(`WS_POPUP | WS_CHILD` 그림자)과 클릭 통과 레이어드 창(`WS_EX_LAYERED | WS_EX_TRANSPARENT`)은 항상 비관리(`FALSE`)로 분류한다.
- `WAYLAND_WindowPosChanged`: `0019`/`0017`의 `popup_owner` 탐색에서 `WS_CHILD` 창을 제외해 원래 `GW_OWNER`에만 붙도록 고정한다 (FL Studio 드롭다운·카톡 말풍선 등 일반 `WS_POPUP`은 그대로 유지).
- `wayland_win_data_create_wayland_surface`: 비관리 `WS_CHILD` 창이나 `WS_EX_LAYERED | WS_EX_TRANSPARENT` 창은 `owner_surface`가 없을 때 `WAYLAND_SURFACE_ROLE_TOPLEVEL` 대신 `WAYLAND_SURFACE_ROLE_NONE`으로 두어 독립 창으로 뜨지 않게 한다 (FL Studio의 빈 `TApplication` 소유 창 `0015`는 영향 없음).

**확인**: `niri msg windows`에 LINE 그림자(`11×11` 등) 독립 창이 생기지 않고, `WINEDEBUG=+waylanddrv`에서 그림자 `hwnd`가 다른 창으로 `attaching the popup` 되지 않는다.

---

## 0027 wpnapps-freedesktop-notifications

**문제**: LINE 등 Windows 10/11 공식 WinRT Toast 알림 API를 쓰는 앱에서 데스크톱 알림이 뜨지 않는다.

**원인**
- Wine 11.21에는 `Windows.Data.Xml.Dom.XmlDocument` 구현 DLL이 없어 알림 XML을 만드는 단계(`RoActivateInstance`)에서 실패한다.
- `dlls/wpnapps/`의 `ToastNotification`·`IToastNotifier::Show`도 `E_NOTIMPL` 스텁 상태라 리눅스 알림 데몬(`org.freedesktop.Notifications`)으로 전달되지 않는다.

**수정** (`dlls/wpnapps/classes.idl`, `main.c`, `private.h`, `toast_notification.c`, `unixlib.h`, `unixlib.c`, `Makefile.in`, `scripts/gen-prefix-reg.py`)
- **`XmlDocument` 및 `ToastNotification` 구현**: `wpnapps.dll`에 `Windows.Data.Xml.Dom.XmlDocument`(`IXmlDocument`, `IXmlDocumentIO::LoadXml`, `IXmlNodeSerializer::GetXml`)와 `IToastNotification`/`IToastNotification2`/`IToastNotification3`를 구현하고 `classes.idl` 및 `scripts/gen-prefix-reg.py`(기존 prefix 반영용)에 `ActivatableClassId`로 등록한다.
- **D-Bus unixlib (`wpnapps.so`)**: `IToastNotifier::Show`에서 Toast XML의 `launch`, `<text>`(제목·본문), `<image src>`(유닉스 경로로 변환해 `image-path` hint 전달)를 파싱해 `org.freedesktop.Notifications.Notify`로 보낸다. `Tag`/`Group`이 같으면 `replaces_id`로 교체하고, `Hide`는 `CloseNotification`을 보낸다.
- **알림 클릭·닫힘 콜백**: 백그라운드 스레드가 D-Bus의 `ActionInvoked` / `NotificationClosed` 시그널을 받아 `Show`를 호출한 UI STA 스레드의 숨은 `HWND_MESSAGE` 창으로 전달한다. 같은 STA 스레드 안에서 `IToastNotification::Activated`/`Dismissed`와 `INotificationActivationCallback::Activate`(레지스트리의 `CustomActivator` 또는 `CLSID\*\LocalServer32` 조회)를 호출해 크로스-아파트먼트 마샬링 없이 알림 클릭으로 해당 채팅방이 바로 열리게 한다.

**확인**: `WINEDEBUG=+wpnapps`에서 `Notify app="LINE" ... id=N`, 클릭 시 `ActionInvoked` → `INotificationActivationCallback::Activate returned 0`이 찍히고 채팅방이 열린다.

---

## 0028 wpnapps-rust-dbus

**문제**: `wpnapps.so`의 `libdbus` C 구현은 메시지 이터레이터·폴링·시그널 필터·재연결 상태 관리 보일러플레이트가 크고 메모리/스레드 실수에 취약하다.

**원인**: `org.freedesktop.Notifications` D-Bus 클라이언트 로직은 Wine 내부 구조체와 무관한 순수 Linux 통신 영역인데 `unixlib.c` 안에서 `libdbus` C API로 직접 작성되어 있었다.

**수정** (`dlls/wpnapps/unixlib.c`, `dlls/wpnapps/Makefile.in`, `rust/crates/wpnapps-rs/` — 상세는 [rust/PATCHES.md](rust/PATCHES.md#wpnapps-rs) 참고)
- `wpnapps.so`의 `org.freedesktop.Notifications` D-Bus 클라이언트를 순수 Rust `zbus`(`libwpnapps_rs.a`)로 이식하고 `libdbus` 의존성을 제거했다.
- `unixlib.c`는 Wine Unixlib 진입점과 `WINEDEBUG=+wpnapps` 로거 콜백만 남긴 얇은 C 어댑터로 줄였다.

**확인**: `wm-rust-test`, `ldd override/lib/wine/x86_64-unix/wpnapps.so` (`libdbus` 없음), `./prefix` LINE 알림·클릭 동작 확인.

---

## 0029 winewayland-rust-sni

**문제**: `wayland_systray.c`의 `libdbus` C 구현은 990줄에 달하며 수동 `DBusMessageIter`·`Introspect` XML·다중 커넥션 `poll()` 루프 관리 비용이 크다.

**원인**: `org.kde.StatusNotifierItem` D-Bus 서버·`StatusNotifierWatcher` 감시·50ms 중복/더블클릭 필터링은 Wine 내부 구조체와 무관한 순수 Linux 통신 영역이다.

**수정** (`dlls/winewayland.drv/wayland_systray.c`, `dlls/winewayland.drv/Makefile.in`, `rust/crates/winewayland-rs/src/systray.rs` — 상세는 [rust/PATCHES.md](rust/PATCHES.md#winewayland-rs) 참고)
- SNI D-Bus 서버와 클릭 디바운스/더블클릭 판정을 `winewayland-rs::systray`(`zbus`)로 이식하고 `libdbus` 의존성을 제거했다.
- `wayland_systray.c`는 `HICON` → ARGB32 변환과 TEB가 필요한 `NtUser*` 호출만 남긴 얇은 C 어댑터로 줄였다.

**확인**: `wm-rust-test`, `ldd override/lib/wine/x86_64-unix/winewayland.so` (`libdbus` 없음), `./prefix` LINE 트레이 아이콘·메뉴·클릭 동작 확인.

---

## 0030 winewayland-rust-policy-grab

**문제**: `window.c`의 `is_window_managed`, `resizeable`, 모니터 클램핑 휴리스틱이 패치 여러 개(0003, 0013, 0014, 0021, 0023, 0026)에 흩어져 있고, 컴포지터 이동/리사이즈 그랩 호출도 3곳에 중복되어 있다.

**수정** (`dlls/winewayland.drv/window.c`, `rust/crates/winewayland-rs/src/geom.rs`, `policy.rs` — 상세는 [rust/PATCHES.md](rust/PATCHES.md#winewayland-rs) 참고)
- `managed`/`resizeable`/모니터 클램핑 판단을 Rust(`winewayland-rs`)로 옮기고 그림자 실행 불일치 0건 확인 후 전환했다.
- `SC_MOVE`/`SC_SIZE`/앱 드래그(`0018`) 그랩 시작을 `wayland_start_compositor_grab()` 헬퍼로 통합했다.

**확인**: `wm-rust-test` 16개 테스트 통과, `./prefix` LINE 그림자 실행 0 mismatch 확인.

---

## 0031 winewayland-rust-configure

**문제**: `wayland_configure_window()`에 크기·전체화면·최대화·리사이즈 패치(0009, 0010, 0013, 0021, 0022)가 겹치면서 상태가 여러 곳에 흩어지고 한 수정이 다른 시나리오를 깨는 회귀가 반복된다.

**수정** (`dlls/winewayland.drv/waylanddrv.h`, `window.c`, `rust/crates/winewayland-rs/src/window_state.rs` — 상세는 [rust/PATCHES.md](rust/PATCHES.md#winewayland-rs) 참고)
- `wayland_win_data`가 소유하는 `WinState` 상태 머신(`step(state, event) -> Commands`)과 6개 회귀 시나리오 단위 테스트를 추가하고, 그림자 실행 불일치 0건 확인 후 전환했다.

**확인**: `wm-rust-test` 22개 테스트 통과, `./prefix` LINE 그림자 실행 0 mismatch 확인.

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
- `HKCU\Software\Wine\Explorer\ShowSystray=0`: explorer의 대체 트레이 창 끄기 (0004가 바로 보낸다).

Wayland 드라이버(`Graphics=wayland`), DXVK DllOverrides, winemenubuilder 끄기는 wiku 토글이 이 파일 **다음에** 적용한다.
이 스크립트를 고치면 다음 실행 때 자동으로 다시 적용된다 (개발 셸에서는 `nix develop`을 다시 할 것).
